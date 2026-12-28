//! Searches a file of any size, part by part. The parts overlap, so that a
//! match on the edge of two is found. A regular expression sees at most
//! `longest` bytes of one match; a longer one is not found, and whoever
//! shows the result can say so, see [`Finder::bounded`].

use std::io;
use std::ops::Range;
use std::sync::atomic::Ordering;

use regex::bytes::{Captures, Regex, RegexBuilder};

use crate::encoding::{Encoding, decode, encode};
use crate::hex;
use crate::rows::Layout;
use crate::source::{Progress, Source};
use crate::tuning;

/// Read at once.
/// Before the place where a search starts, for `^`, `\b` and whole words.
const BEFORE: u64 = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Plain,
    /// `\n`, `\t`, `\\`, `\x41` and `\u{1F600}` stand for characters.
    Escapes,
    Regex,
    /// Bytes as [`crate::hex::pattern`] reads them, wherever they are.
    Bytes,
}

/// What the user looks for.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Query {
    pub text: String,
    pub case: bool,
    pub word: bool,
    pub mode: Mode,
}

/// Does not show what the user wrote.
impl std::fmt::Debug for Query {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Query({:?})", self.mode)
    }
}

pub struct Finder {
    regex: Regex,
    query: Query,
    bounded: bool,
    /// How many bytes a match has, when bytes are looked for.
    raw: Option<usize>,
}

impl std::fmt::Debug for Finder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.query.fmt(f)
    }
}

/// Where a text is, and how it is read.
#[expect(missing_debug_implementations)]
#[derive(Clone, Copy)]
pub struct Text<'a> {
    pub source: &'a dyn Source,
    pub encoding: Encoding,
    /// After the byte-order mark.
    pub start: u64,
    pub progress: &'a Progress,
}

/// Puts characters in the place of their escapes.
pub fn unescape(text: &str) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let digits: String;
        out.push(match chars.next() {
            Some('n') => '\n',
            Some('r') => '\r',
            Some('t') => '\t',
            Some('0') => '\0',
            Some('\\') => '\\',
            Some(kind @ ('x' | 'u')) => {
                let rest = chars.as_str();
                if let Some(inside) = rest.strip_prefix('{') {
                    let end = inside.find('}').ok_or("A } is missing after \\u{")?;
                    digits = inside[..end].into();
                    chars = inside[end + 1..].chars();
                } else {
                    let count = if kind == 'x' { 2 } else { 4 };
                    digits = rest.chars().take(count).collect();
                    if digits.chars().count() < count {
                        return Err(format!("\\{kind} needs {count} hex digits"));
                    }
                    chars.nth(count - 1);
                }
                let code = u32::from_str_radix(&digits, 16).ok();
                code.and_then(char::from_u32)
                    .ok_or_else(|| format!("\\{kind}{digits} is no character"))?
            }
            Some(other) => return Err(format!("\\{other} has no meaning; write \\\\ for \\")),
            None => return Err("The text ends with a single \\".into()),
        });
    }
    Ok(out)
}

pub fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// A part of the file as UTF-8. Bytes that are no characters are there as
/// 0xFF, which nothing matches.
struct Part {
    bytes: Vec<u8>,
    /// The offsets in the file of all bytes and of the end, from `base`; none
    /// when they are the same.
    map: Option<Vec<u32>>,
    base: u64,
    /// The end in the file.
    end: u64,
    /// Bytes as they are, not characters.
    raw: bool,
}

impl Part {
    fn offset(&self, at: usize) -> u64 {
        self.base
            + match &self.map {
                Some(map) => u64::from(map[at]),
                None => at as u64,
            }
    }

    /// The place of an offset that is in this part.
    fn place(&self, offset: u64) -> usize {
        let inside = offset.saturating_sub(self.base);
        match &self.map {
            Some(map) => map
                .partition_point(|&at| u64::from(at) < inside)
                .min(self.bytes.len()),
            None => (inside as usize).min(self.bytes.len()),
        }
    }

    fn next_char(&self, at: usize) -> usize {
        if self.raw {
            return at + 1;
        }
        let more = self.bytes[(at + 1).min(self.bytes.len())..].iter();
        at + 1 + more.take_while(|&&b| b & 0xC0 == 0x80).count()
    }

    fn word(&self, at: usize, back: bool) -> bool {
        let near = if back {
            &self.bytes[at.saturating_sub(4)..at]
        } else {
            &self.bytes[at..(at + 4).min(self.bytes.len())]
        };
        let c = if back {
            let start = near.iter().rposition(|&b| b & 0xC0 != 0x80);
            start.and_then(|start| str::from_utf8(&near[start..]).ok()?.chars().next())
        } else {
            let len = near.first().map_or(0, |&b| match b {
                0xF0.. => 4,
                0xE0.. => 3,
                0xC0.. => 2,
                _ => 1,
            });
            near.get(..len)
                .and_then(|near| str::from_utf8(near).ok()?.chars().next())
        };
        c.is_some_and(is_word)
    }
}

impl<'a> Text<'a> {
    pub fn read(&self, range: Range<u64>) -> io::Result<Vec<u8>> {
        if self.progress.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "it was stopped"));
        }
        let end = range.end.min(self.source.len());
        let mut bytes = vec![0; end.saturating_sub(range.start) as usize];
        let read = self.source.read_at(range.start, &mut bytes)?;
        if read < bytes.len() {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(bytes)
    }

    /// The offset one character on.
    pub fn after(&self, offset: u64) -> io::Result<u64> {
        let layout = Layout::plain(self.encoding, self.start);
        layout
            .after(&Direct(self.source), offset)
            .map_err(|_| io::ErrorKind::UnexpectedEof.into())
    }

    /// The start of the character that has this offset.
    fn align(&self, raw: bool, offset: u64) -> io::Result<u64> {
        if raw {
            return Ok(offset);
        }
        let layout = Layout::plain(self.encoding, self.start);
        Ok(layout
            .character(&Direct(self.source), offset)
            .unwrap_or(offset))
    }

    fn part(&self, bytes: bool, start: u64, end: u64) -> io::Result<Part> {
        let mut raw = self.read(start..end)?;
        let end = start + raw.len() as u64;
        if bytes {
            return Ok(Part {
                base: start,
                end,
                bytes: raw,
                map: None,
                raw: true,
            });
        }
        let at_end = end == self.source.len();
        if self.encoding == Encoding::Utf8 {
            if !at_end {
                // Not the first bytes of a character.
                let cut = (1..=3.min(raw.len())).find(|&n| raw[raw.len() - n] >= 0xC0);
                if let Some(cut) = cut
                    && decode(self.encoding, &raw, raw.len() - cut, false).is_none()
                {
                    raw.truncate(raw.len() - cut);
                }
            }
            return Ok(Part {
                base: start,
                end: start + raw.len() as u64,
                bytes: raw,
                map: None,
                raw: false,
            });
        }
        if self.encoding.unit() == 1 && raw.is_ascii() {
            return Ok(Part {
                base: start,
                end,
                bytes: raw,
                map: None,
                raw: false,
            });
        }
        let (mut bytes, mut map) = (Vec::with_capacity(raw.len()), Vec::new());
        let mut at = 0;
        while let Some((c, n)) = decode(self.encoding, &raw, at, at_end) {
            if c == '\u{FFFD}' {
                bytes.push(0xFF);
            } else {
                bytes.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
            }
            map.resize(bytes.len(), at as u32);
            at += n;
        }
        map.push(at as u32);
        Ok(Part {
            bytes,
            map: Some(map),
            base: start,
            end: start + at as u64,
            raw: false,
        })
    }
}

/// Reads a source without waiting, for [`Layout`].
#[expect(missing_debug_implementations)]
pub struct Direct<'a>(pub &'a dyn Source);

impl crate::pages::Bytes for Direct<'_> {
    fn len(&self) -> u64 {
        self.0.len()
    }

    fn read(&self, start: u64, count: usize) -> Result<Vec<u8>, crate::pages::Miss> {
        let count = self.0.len().saturating_sub(start).min(count as u64);
        let mut bytes = vec![0; count as usize];
        match self.0.read_at(start, &mut bytes) {
            Ok(read) => {
                bytes.truncate(read);
                Ok(bytes)
            }
            Err(error) => Err(crate::pages::Miss::Failed(error.to_string())),
        }
    }
}

impl Finder {
    pub fn new(query: &Query) -> Result<Self, String> {
        if query.text.is_empty() {
            return Err("There is nothing to look for".into());
        }
        if query.mode == Mode::Bytes {
            return Self::of_bytes(query);
        }
        let pattern = match query.mode {
            Mode::Plain => regex::escape(&query.text),
            Mode::Escapes => regex::escape(&unescape(&query.text)?),
            Mode::Regex | Mode::Bytes => query.text.clone(),
        };
        let regex = RegexBuilder::new(&pattern)
            .case_insensitive(!query.case)
            .multi_line(true)
            .crlf(true)
            .build()
            .map_err(|error| {
                let text = error.to_string();
                // The pattern with a mark below it needs a font of one width.
                let last = text.lines().last().unwrap_or_default();
                format!("This is no regular expression: {last}")
            })?;
        // What repeats without a limit can match any length.
        let bounded = query.mode == Mode::Regex
            && regex_syntax::parse(&pattern).is_ok_and(|hir| {
                hir.properties()
                    .maximum_len()
                    .is_none_or(|n| n > tuning::get().longest_match)
            });
        Ok(Self {
            regex,
            query: query.clone(),
            bounded,
            raw: None,
        })
    }

    fn of_bytes(query: &Query) -> Result<Self, String> {
        let wants = hex::pattern(&query.text)?;
        if wants.iter().all(|want| want.mask == 0) {
            return Err("At least one digit has to be known".into());
        }
        if wants.len() > tuning::get().longest_match / 4 {
            return Err("This is too long to look for".into());
        }
        let mut pattern = String::with_capacity(wants.len() * 4);
        for want in &wants {
            let value = want.value;
            match want.mask {
                0 => pattern.push('.'),
                0xF0 => pattern += &format!("[\\x{value:02X}-\\x{:02X}]", value | 15),
                0x0F => {
                    let all = (0..16).map(|high| format!("\\x{:02X}", high << 4 | value));
                    pattern += &format!("[{}]", all.collect::<String>());
                }
                _ => pattern += &format!("\\x{value:02X}"),
            }
        }
        let regex = RegexBuilder::new(&pattern)
            .unicode(false)
            .dot_matches_new_line(true)
            .size_limit(tuning::get().regex_memory)
            .build()
            .map_err(|_| "This is too long to look for")?;
        Ok(Self {
            regex,
            query: Query {
                word: false,
                ..query.clone()
            },
            bounded: false,
            raw: Some(wants.len()),
        })
    }

    /// How many bytes a match has, when bytes are looked for and not text.
    pub fn raw(&self) -> Option<usize> {
        self.raw
    }

    /// Where a search starts in a file whose text starts here: bytes are
    /// looked for in the byte-order mark, too.
    pub fn start(&self, text: u64) -> u64 {
        if self.raw.is_some() { 0 } else { text }
    }

    pub fn query(&self) -> &Query {
        &self.query
    }

    /// Whether matches longer than `longest` are possible and not found.
    pub fn bounded(&self) -> bool {
        self.bounded
    }

    fn whole(&self, part: &Part, range: &Range<usize>) -> bool {
        !self.query.word
            || !(part.word(range.start, true) && part.word(range.start, false)
                || part.word(range.end, true) && part.word(range.end, false))
    }

    /// Hands every match in `range` to `found`, in order and none that
    /// overlaps the one before, until that says `false`.
    fn walk(
        &self,
        text: &Text<'_>,
        range: Range<u64>,
        mut found: impl FnMut(&Part, Range<usize>) -> io::Result<bool>,
    ) -> io::Result<()> {
        let (len, raw) = (text.source.len(), self.raw.is_some());
        let first = self.start(text.start);
        let limit = range.end.min(len);
        let mut from = range.start.max(first);
        // An empty match right after another one is none.
        let mut last = None;
        loop {
            let base = text.align(raw, from.saturating_sub(BEFORE).max(first))?;
            let most = limit.saturating_add(BEFORE).min(len);
            let part = text.part(raw, base, (from + tuning::search_block() as u64).min(most))?;
            let whole = part.end >= most || part.end <= from;
            let sure = if whole {
                part.end
            } else {
                part.end - tuning::get().longest_match as u64
            };
            let mut at = part.place(from);
            let next = loop {
                let hit = match self.regex.find_at(&part.bytes, at) {
                    Some(hit) if at <= part.bytes.len() => hit.range(),
                    _ => break None,
                };
                let (start, end) = (part.offset(hit.start), part.offset(hit.end));
                if start > limit || (start == limit && start < end) {
                    return Ok(());
                }
                if end > sure {
                    if start > from {
                        break Some(start);
                    }
                    return Err(io::Error::other(format!(
                        "a match at offset {start} is longer than {} bytes",
                        tuning::get().longest_match
                    )));
                }
                let again = hit.is_empty() && last == Some(start);
                if end > limit || again || !self.whole(&part, &hit) {
                    at = part.next_char(hit.start);
                    if at > part.bytes.len() {
                        break None;
                    }
                    continue;
                }
                last = Some(end);
                at = if hit.is_empty() {
                    part.next_char(hit.end)
                } else {
                    hit.end
                };
                if !found(&part, hit)? {
                    return Ok(());
                }
                if at > part.bytes.len() {
                    break None;
                }
            };
            text.progress.done.store(part.end, Ordering::Relaxed);
            if whole && next.is_none() {
                return Ok(());
            }
            // What comes next must not be before the end of the last match.
            from = next
                .unwrap_or(text.align(raw, sure)?)
                .max(last.unwrap_or(0))
                .max(from + 1);
        }
    }

    /// The first match that starts at `from` or after it.
    pub fn next(&self, text: &Text<'_>, range: Range<u64>) -> io::Result<Option<Range<u64>>> {
        let mut result = None;
        self.walk(text, range, |part, hit| {
            result = Some(part.offset(hit.start)..part.offset(hit.end));
            Ok(false)
        })?;
        Ok(result)
    }

    /// The last match in a range.
    pub fn last(&self, text: &Text<'_>, range: Range<u64>) -> io::Result<Option<Range<u64>>> {
        let mut high = range.end;
        let mut size = tuning::search_block() as u64;
        while high > range.start {
            let low = high.saturating_sub(size).max(range.start);
            let low = text.align(self.raw.is_some(), low)?.max(range.start);
            let mut result = None;
            // Matches may reach into the part that was looked at before.
            self.walk(text, low..range.end, |part, hit| {
                let start = part.offset(hit.start);
                if start < high || high == range.end {
                    result = Some(start..part.offset(hit.end));
                }
                Ok(start < high)
            })?;
            if result.is_some() {
                return Ok(result);
            }
            high = low;
            size = tuning::search_block() as u64 * 4;
        }
        Ok(None)
    }

    /// Every match in a range, until `found` says `false`.
    pub fn each(
        &self,
        text: &Text<'_>,
        range: Range<u64>,
        mut found: impl FnMut(Range<u64>) -> bool,
    ) -> io::Result<()> {
        self.walk(text, range, |part, hit| {
            Ok(found(part.offset(hit.start)..part.offset(hit.end)))
        })
    }

    /// Every match, and the bytes that take its place.
    pub fn replace(
        &self,
        text: &Text<'_>,
        range: Range<u64>,
        with: &Template,
        mut found: impl FnMut(Range<u64>, Vec<u8>) -> io::Result<()>,
    ) -> io::Result<()> {
        self.walk(text, range, |part, hit| {
            let place = part.offset(hit.start)..part.offset(hit.end);
            let new = match with {
                Template::Bytes(new) => {
                    found(place, new.clone())?;
                    return Ok(true);
                }
                Template::Plain(new) => new.clone(),
                Template::Groups(new) => {
                    let all = self.regex.captures_at(&part.bytes, hit.start);
                    let all: Captures<'_> =
                        all.ok_or_else(|| io::Error::other("a match was lost"))?;
                    let mut out = Vec::new();
                    all.expand(new.as_bytes(), &mut out);
                    String::from_utf8(out).map_err(io::Error::other)?
                }
            };
            let new = encode(text.encoding, &new).map_err(|c| {
                io::Error::other(format!(
                    "{} has no character {c} (U+{:04X})",
                    text.encoding.label(),
                    u32::from(c)
                ))
            })?;
            found(place, new)?;
            Ok(true)
        })
    }

    /// Reads what takes the place of a match.
    pub fn template(&self, with: &str) -> Result<Template, String> {
        Ok(match self.query.mode {
            Mode::Plain => Template::Plain(with.into()),
            Mode::Escapes => Template::Plain(unescape(with)?),
            Mode::Regex => Template::Groups(unescape(with)?),
            Mode::Bytes => Template::Bytes(hex::exact(with)?),
        })
    }
}

/// A match with its line, for a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub range: Range<u64>,
    /// 0 when bytes were looked for; their offset says more.
    pub line: u64,
    /// The line, or what is near the match when it is long; or bytes.
    pub text: String,
}

/// Counts lines while it goes through a text from its start.
struct Lines<'a> {
    text: Text<'a>,
    at: u64,
    line: u64,
    /// Where that line starts.
    start: u64,
    /// The unit before `at` was a CR.
    open: bool,
}

impl Lines<'_> {
    fn reach(&mut self, to: u64) -> io::Result<()> {
        let unit = self.text.encoding.unit();
        while self.at < to {
            let end = to.min(self.at + tuning::search_block() as u64);
            let bytes = self.text.read(self.at..end)?;
            for place in (0..bytes.len()).step_by(unit) {
                let value = self.text.encoding.unit_at(&bytes, place);
                let after = self.at + (place + unit) as u64;
                match value {
                    // The second half of a CR LF.
                    Some(0x0A) if self.open => self.start = after,
                    Some(0x0A | 0x0D) => {
                        self.line += 1;
                        self.start = after;
                    }
                    _ => {}
                }
                self.open = value == Some(0x0D);
            }
            self.at = end;
        }
        Ok(())
    }
}

impl Finder {
    /// Every match in a range with its line, until `found` says `false`. The
    /// lines of matches after the first `most` are not looked up.
    pub fn list(
        &self,
        text: &Text<'_>,
        range: Range<u64>,
        most: usize,
        mut found: impl FnMut(Option<Hit>) -> bool,
    ) -> io::Result<()> {
        let mut lines = Lines {
            text: *text,
            at: text.start,
            line: 1,
            start: text.start,
            open: false,
        };
        let mut count = 0;
        self.walk(text, range, |part, hit| {
            count += 1;
            if count > most {
                return Ok(found(None));
            }
            let range = part.offset(hit.start)..part.offset(hit.end);
            if self.raw.is_some() {
                let bytes = text.read(range.start..range.start.saturating_add(16))?;
                let text = format!("{:<47}  {}", hex::digits(&bytes), hex::characters(&bytes));
                let line = 0;
                return Ok(found(Some(Hit { range, line, text })));
            }
            lines.reach(range.start)?;
            let low = range
                .start
                .saturating_sub(tuning::get().preview_bytes)
                .max(lines.start);
            let low = text.align(false, low)?.max(lines.start);
            let end = range.start.saturating_add(2 * tuning::get().preview_bytes);
            let shown = crate::encoding::text(text.encoding, &text.read(low..end)?);
            // A CR alone ends a line, too.
            let first = shown.split(['\r', '\n']).next().unwrap_or_default();
            let more = if low > lines.start { "…" } else { "" };
            Ok(found(Some(Hit {
                range,
                line: lines.line,
                text: format!("{more}{}", first.trim_end_matches('\u{FFFD}')),
            })))
        })
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum Template {
    Plain(String),
    /// `$1` and `${name}` are parts of the match.
    Groups(String),
    Bytes(Vec<u8>),
}

impl std::fmt::Debug for Template {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Template")
    }
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;
    use crate::source::Memory;

    fn query(text: &str, mode: Mode) -> Query {
        Query {
            text: text.into(),
            case: true,
            word: false,
            mode,
        }
    }

    fn all(encoding: Encoding, bytes: &[u8], query: &Query) -> Vec<Range<u64>> {
        let (source, progress) = (Memory(bytes.to_vec()), Progress::default());
        let text = Text {
            source: &source,
            encoding,
            start: 0,
            progress: &progress,
        };
        let finder = Finder::new(query).unwrap();
        let mut found = Vec::new();
        finder
            .each(&text, 0..u64::MAX, |hit| {
                found.push(hit);
                true
            })
            .unwrap();
        // The other two ways agree.
        let len = bytes.len() as u64;
        assert_eq!(finder.next(&text, 0..len).unwrap(), found.first().cloned());
        assert_eq!(finder.last(&text, 0..len).unwrap(), found.last().cloned());
        found
    }

    #[test]
    fn a_match_on_every_edge_of_two_parts_is_found() {
        for encoding in [Encoding::Utf8, Encoding::Utf16Be, Encoding::ShiftJis] {
            let word = encode(encoding, "näher日本".trim_start_matches("nä")).unwrap();
            let fill = encode(encoding, "ア").unwrap();
            for extra in 0..24 {
                for mode in [Mode::Plain, Mode::Regex] {
                    let mut bytes = fill.repeat((tuning::search_block() - 60) / fill.len() + extra);
                    let mut want = Vec::new();
                    for _ in 0..3 {
                        let at = bytes.len() as u64;
                        want.push(at..at + word.len() as u64);
                        bytes.extend(&word);
                        bytes.extend(fill.repeat(
                            (tuning::search_block() - tuning::get().longest_match) / fill.len(),
                        ));
                    }
                    let found = all(encoding, &bytes, &query("her日本", mode));
                    assert_eq!(found, want, "{encoding:?} {extra}");
                }
            }
        }
    }

    #[test]
    fn case_words_escapes_and_lines_count() {
        let utf8 = |text: &str, query: &Query| all(Encoding::Utf8, text.as_bytes(), query).len();
        let mut plain = query("straße", Mode::Plain);
        assert_eq!(utf8("Straße straße STRASSE", &plain), 1);
        plain.case = false;
        assert_eq!(utf8("Straße straße STRASSE", &plain), 2);
        plain.word = true;
        assert_eq!(utf8("Straßen (straße) _straße", &plain), 1);
        assert_eq!(utf8("a\tb\\t", &query("\\t", Mode::Escapes)), 1);
        assert_eq!(utf8("a.b", &query("a.b", Mode::Plain)), 1);
        assert_eq!(utf8("axb", &query("a.b", Mode::Plain)), 0);
        // Of all line breaks; the last line is empty.
        assert_eq!(utf8("a\r\nb\nc\n", &query("^", Mode::Regex)), 4);
        assert_eq!(utf8("one\r\ntwo\n", &query("[a-z]+$", Mode::Regex)), 2);
        // Bytes that are no text are no character.
        let bytes = b"a\xFFb a-b";
        assert_eq!(
            all(Encoding::Utf8, bytes, &query("a.b", Mode::Regex)).len(),
            1
        );
        assert!(Finder::new(&query("(", Mode::Regex)).is_err());
        assert!(unescape("\\q").is_err() && unescape("a\\").is_err());
        assert_eq!(unescape("\\x41\\u{1F600}\\\\").unwrap(), "A😀\\");
        assert!(Finder::new(&query("a+", Mode::Regex)).unwrap().bounded());
        assert!(!Finder::new(&query("a{3}", Mode::Regex)).unwrap().bounded());
    }

    #[test]
    fn a_list_has_the_lines_of_the_matches() {
        let bytes = [
            b"x\r\nax\r\r".to_vec(),
            vec![b'-'; 2 * tuning::search_block()],
            b"\nx".to_vec(),
        ]
        .concat();
        let (source, progress) = (Memory(bytes), Progress::default());
        let text = Text {
            source: &source,
            encoding: Encoding::Utf8,
            start: 0,
            progress: &progress,
        };
        let finder = Finder::new(&query("x", Mode::Plain)).unwrap();
        let mut all = Vec::new();
        let mut take = |hit: Option<Hit>| {
            all.push(hit.map(|hit| (hit.line, hit.text)));
            true
        };
        finder.list(&text, 0..u64::MAX, 9, &mut take).unwrap();
        finder.list(&text, 0..u64::MAX, 0, &mut take).unwrap();
        let some = |line, text: &str| Some((line, text.to_string()));
        assert_eq!(
            all,
            [some(1, "x"), some(2, "ax"), some(5, "x"), None, None, None]
        );
    }

    #[test]
    fn bytes_are_found_wherever_they_are() {
        // In no encoding do characters or their halves matter.
        for encoding in [Encoding::Utf8, Encoding::Utf16Le, Encoding::ShiftJis] {
            for extra in 0..6 {
                let mut bytes = vec![0x81; tuning::search_block() - 3 + extra];
                bytes.extend([0x48, 0x8B, 0x0A, 0x00, 0x48, 0x8B, 0xFF, 0x00]);
                let at = (tuning::search_block() - 3 + extra) as u64;
                let found = |text| all(encoding, &bytes, &query(text, Mode::Bytes));
                assert_eq!(found("48 8B ?? 00"), [at..at + 4, at + 4..at + 8]);
                assert_eq!(found("4? ?B 0A"), [at..at + 3]);
                assert_eq!(found("?A 00 \"H\""), [at + 2..at + 5]);
            }
        }
        // Also in the byte-order mark; and none overlaps another one.
        let found = all(
            Encoding::Utf8,
            b"\xEF\xBB\xBFaaaaa",
            &query("EF", Mode::Bytes),
        );
        assert_eq!(found, [0..1]);
        let found = all(Encoding::Utf8, b"aaaaa", &query("61 61", Mode::Bytes));
        assert_eq!(found, [0..2, 2..4]);
        for wrong in ["??", "4", " "] {
            assert!(Finder::new(&query(wrong, Mode::Bytes)).is_err(), "{wrong}");
        }
        let finder = Finder::new(&query("61", Mode::Bytes)).unwrap();
        assert!(finder.template("4?").is_err());
        assert!(finder.template("").unwrap() == Template::Bytes(Vec::new()));
    }

    #[test]
    fn a_match_that_is_too_long_is_an_error() {
        let bytes = vec![b'a'; 3 * tuning::search_block()];
        let (source, progress) = (Memory(bytes), Progress::default());
        let text = Text {
            source: &source,
            encoding: Encoding::Utf8,
            start: 0,
            progress: &progress,
        };
        let finder = Finder::new(&query("a+", Mode::Regex)).unwrap();
        assert!(finder.next(&text, 0..u64::MAX).is_err());
    }

    #[test]
    fn groups_are_put_into_the_replacement() {
        let (source, progress) = (Memory(b"key = 1\nx = 2".to_vec()), Progress::default());
        let text = Text {
            source: &source,
            encoding: Encoding::Utf8,
            start: 0,
            progress: &progress,
        };
        let finder = Finder::new(&query(r"(\w+) = (\d)", Mode::Regex)).unwrap();
        let with = finder.template("$2\\t${1}!").unwrap();
        let mut out = Vec::new();
        let keep = |range, new: Vec<u8>| {
            out.push((range, String::from_utf8(new).unwrap()));
            Ok(())
        };
        finder.replace(&text, 0..u64::MAX, &with, keep).unwrap();
        assert_eq!(out, [(0..7, "1\tkey!".into()), (8..13, "2\tx!".into())]);
    }
}
