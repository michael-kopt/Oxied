//! What the Edit menu does to text: whole lines, the case of letters, spaces,
//! comments, and replacing. An operation reads a revision, and answers with
//! the edits that make the next one. It works on a thread, so that it may be
//! as long as it likes. Bytes that it does not mean to change stay as they
//! are, those that are no characters and line endings, too.

use std::io;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::document::Snapshot;
use crate::encoding::{Encoding, decode, encode, put};
use crate::find::{Finder, Template, Text, is_word};
use crate::format::{self, Look, blank};
use crate::pieces::{ADDED, Piece};
use crate::rows::width;
use crate::source::{FileSource, Progress, Source};
use crate::tool::Tool;
use crate::tuning;

/// One of several selections, or the only one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sel {
    pub anchor: u64,
    pub caret: u64,
    /// Columns that the caret is past the end of its line, in a rectangle.
    pub pad: usize,
}

impl Sel {
    pub fn at(caret: u64) -> Self {
        Self {
            anchor: caret,
            caret,
            pad: 0,
        }
    }

    pub fn range(self) -> Range<u64> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Case {
    Upper,
    Lower,
    Title,
    Sentence,
    Invert,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Text,
    /// Without regard to case.
    Letters,
    Integers,
    /// With a dot or a comma.
    Decimals,
    Length,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trim {
    End,
    Start,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comment {
    Toggle,
    Add,
    Remove,
}

#[derive(Debug, Clone)]
pub enum Op {
    Case(Case),
    Indent,
    Outdent,
    Duplicate,
    MoveUp,
    MoveDown,
    DeleteLines,
    Join,
    /// At this many columns, between words where that is possible.
    Split(usize),
    /// With `true` the largest comes first.
    Sort(Sort, bool),
    Reverse,
    /// Lines that are there before; with `true` only right before.
    Unique(bool),
    Trim(Trim),
    BreaksToSpaces,
    /// With `true` also lines that have only blanks.
    RemoveEmpty(bool),
    /// An empty line; with `true` below this one.
    AddLine(bool),
    TabsToSpaces,
    /// With `true` only at the start of a line.
    SpacesToTabs(bool),
    Comment(Comment, &'static str),
    /// The same text or a row of numbers, in every selection. With only one:
    /// at its column in all its lines, or from the caret's line to the last.
    Fill(Fill),
    /// One below the other, from the caret's column in its line.
    Column(Vec<String>),
    /// Around what is selected; with `false` they are taken away.
    Block(bool, &'static str, &'static str),
    Replace {
        finder: Arc<Finder>,
        with: Template,
        /// Only in what is selected.
        selected: bool,
        /// Only the match that is selected.
        one: bool,
    },
    /// Bytes in the place of the selection. With `true` they overwrite as
    /// many as they are, from its start.
    Put(Supply, bool),
    /// The selection, or everything.
    Format(Style),
}

/// How a text is laid out anew.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Style {
    Json,
    /// JSON on one line.
    Small,
    Xml,
    /// By another program.
    Tool(Tool),
}

/// Where bytes come from that may be very many.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Supply {
    /// The same ones again and again, until there are so many.
    Fill(Vec<u8>, u64),
    File(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fill {
    Text(String),
    Number {
        start: i64,
        step: i64,
        /// 2, 8, 10 or 16.
        base: u32,
        /// At least so many digits, with zeros or spaces before them.
        digits: usize,
        zeros: bool,
    },
}

impl Fill {
    pub fn text(&self, place: u64) -> String {
        let Fill::Number {
            start,
            step,
            base,
            digits,
            zeros,
        } = self
        else {
            let Fill::Text(text) = self else {
                return String::new();
            };
            return text.clone();
        };
        let value = i128::from(*start) + i128::from(*step) * i128::from(place);
        let size = value.unsigned_abs();
        let number = match base {
            2 => format!("{size:b}"),
            8 => format!("{size:o}"),
            16 => format!("{size:X}"),
            _ => size.to_string(),
        };
        let sign = if value < 0 { "-" } else { "" };
        if *zeros {
            format!("{sign}{number:0>digits$}")
        } else {
            format!("{:>digits$}", format!("{sign}{number}"))
        }
    }
}

/// How to work.
#[derive(Debug, Clone, Copy)]
pub struct Setup {
    pub encoding: Encoding,
    pub start: u64,
    pub line_break: &'static str,
    pub tab: usize,
    /// Indents with spaces.
    pub spaces: bool,
}

#[derive(Debug, Default)]
pub struct Outcome {
    /// In order, and they do not overlap.
    pub edits: Vec<(Range<u64>, Vec<Piece>)>,
    pub sels: Vec<Sel>,
    /// How many places were changed.
    pub count: u64,
    pub note: Option<String>,
}

type Done<T> = Result<T, String>;

fn told(error: io::Error) -> String {
    error.to_string()
}

/// Gathers the edits. When there are very many, those that are near become
/// one, and so do the bytes between them.
struct Out<'a> {
    source: &'a Snapshot,
    done: Vec<(Range<u64>, Vec<Piece>)>,
    run: Option<(Range<u64>, Vec<Piece>)>,
    bytes: Vec<u8>,
    /// Bytes of the source from an offset on, as the gaps are small and many.
    near: (u64, Vec<u8>),
}

impl Out<'_> {
    /// Adds bytes of the source as they are.
    fn copy(&mut self, range: Range<u64>) -> io::Result<()> {
        const NEAR: u64 = 256 * 1024;
        let (start, bytes) = &mut self.near;
        if range.start < *start || range.end > *start + bytes.len() as u64 {
            let count = NEAR.max(range.end - range.start);
            bytes.resize(count as usize, 0);
            let read = self.source.read_at(range.start, bytes)?;
            bytes.truncate(read);
            *start = range.start;
        }
        let from = (range.start - *start) as usize;
        let to = from + (range.end - range.start) as usize;
        let gap = bytes.get(from..to).ok_or(io::ErrorKind::UnexpectedEof)?;
        self.bytes.extend_from_slice(gap);
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Some((_, parts)) = &mut self.run
            && !self.bytes.is_empty()
        {
            let start = ADDED + self.source.added().append(&self.bytes)?;
            let len = self.bytes.len() as u64;
            match parts.last_mut() {
                Some(last) if last.start + last.len == start => last.len += len,
                _ => parts.push(Piece { start, len }),
            }
            self.bytes.clear();
        }
        Ok(())
    }

    fn finish(&mut self) -> io::Result<()> {
        self.flush()?;
        self.done.extend(self.run.take());
        Ok(())
    }

    fn push(&mut self, range: Range<u64>, new: &[u8]) -> io::Result<()> {
        let gap = match self.done.len() {
            0..4096 => 0,
            4096..65536 => 256,
            _ => 65536,
        };
        let before = self.run.as_ref().map(|(run, _)| run.end);
        match before {
            Some(end) if range.start - end <= gap => {
                self.copy(end..range.start)?;
                if let Some((run, _)) = &mut self.run {
                    run.end = range.end;
                }
            }
            _ => {
                self.finish()?;
                self.run = Some((range, Vec::new()));
            }
        }
        self.bytes.extend_from_slice(new);
        if self.bytes.len() >= 1024 * 1024 {
            self.flush()?;
        }
        Ok(())
    }
}

/// Where offsets are after edits; asked in any order.
struct Moves(Vec<(u64, u64, i64)>);

impl Moves {
    fn of(edits: &[(Range<u64>, Vec<Piece>)]) -> Self {
        let mut by = 0;
        let all = edits.iter().map(|(range, parts)| {
            let len: u64 = parts.iter().map(|part| part.len).sum();
            by += len as i64 - (range.end - range.start) as i64;
            (range.start, range.end, by)
        });
        Self(all.collect())
    }

    /// With `after` an insertion at the offset is before it afterwards.
    fn at(&self, offset: u64, after: bool) -> u64 {
        let past = self.0.partition_point(|&(start, end, _)| {
            end < offset || (end == offset && (after || start < end))
        });
        let before = past.checked_sub(1).map_or(0, |i| self.0[i].2);
        // Inside of an edit: its start.
        let base = match self.0.get(past) {
            Some(&(start, end, _)) if start < offset && offset < end => start,
            _ => offset,
        };
        base.saturating_add_signed(before)
    }
}

struct Line {
    start: usize,
    /// Before the line break.
    end: usize,
    next: usize,
}

struct Work<'a> {
    text: Text<'a>,
    snapshot: &'a Snapshot,
    setup: Setup,
    out: Out<'a>,
    count: u64,
    lacking: u64,
}

impl Work<'_> {
    fn len(&self) -> u64 {
        self.snapshot.len()
    }

    fn unit(&self) -> usize {
        self.setup.encoding.unit()
    }

    fn bytes(&self, text: &str) -> Done<Vec<u8>> {
        let encoding = self.setup.encoding;
        encode(encoding, text).map_err(|c| format!("{} has no character {c}", encoding.label()))
    }

    fn read(&self, range: Range<u64>) -> Done<Vec<u8>> {
        self.text.read(range).map_err(told)
    }

    fn edit(&mut self, range: Range<u64>, new: &[u8]) -> Done<()> {
        self.count += 1;
        self.out.push(range, new).map_err(told)
    }

    /// The start of the line that has this offset.
    fn line_start(&self, pos: u64) -> Done<u64> {
        let (first, unit) = (self.setup.start, self.unit());
        let mut high = pos - pos.saturating_sub(first) % unit as u64;
        while high > first {
            let low = high.saturating_sub(64 * 1024).max(first);
            // One more, to know a CR LF.
            let part = self.read(low..high + unit as u64)?;
            let count = (high - low) as usize;
            for at in (0..count / unit).rev().map(|i| i * unit) {
                let end = low + (at + unit) as u64;
                match self.setup.encoding.unit_at(&part, at) {
                    Some(0x0A) => return Ok(end),
                    Some(0x0D) if self.setup.encoding.unit_at(&part, at + unit) != Some(0x0A) => {
                        return Ok(end);
                    }
                    _ => {}
                }
            }
            high = low;
        }
        Ok(first)
    }

    /// The start of the next line, or the end.
    fn line_next(&self, pos: u64) -> Done<u64> {
        let (len, unit) = (self.len(), self.unit());
        let mut low = pos;
        while low < len {
            let part = self.read(low..low + 64 * 1024 + unit as u64)?;
            let count = part.len().min(64 * 1024);
            for at in (0..count).step_by(unit) {
                match self.setup.encoding.unit_at(&part, at) {
                    Some(0x0A) => return Ok(low + (at + unit) as u64),
                    Some(0x0D) => {
                        let feed = self.setup.encoding.unit_at(&part, at + unit) == Some(0x0A);
                        return Ok(low + (at + if feed { 2 * unit } else { unit }) as u64);
                    }
                    _ => {}
                }
            }
            low += count as u64;
        }
        Ok(len)
    }

    /// The whole lines of a selection. Its last line does not count when the
    /// caret is only at its start.
    fn lines_of(&self, range: &Range<u64>) -> Done<Range<u64>> {
        let start = self.line_start(range.start.max(self.setup.start))?;
        let last = self.line_start(range.end.max(self.setup.start))?;
        let end = if last == range.end && range.end > range.start {
            last
        } else {
            self.line_next(range.end)?
        };
        Ok(start..end.max(start))
    }

    fn split(&self, bytes: &[u8]) -> Vec<Line> {
        let (unit, encoding) = (self.unit(), self.setup.encoding);
        let (mut lines, mut start, mut at) = (Vec::new(), 0, 0);
        while at + unit <= bytes.len() {
            let value = encoding.unit_at(bytes, at);
            if !matches!(value, Some(0x0A | 0x0D)) {
                at += unit;
                continue;
            }
            let feed = value == Some(0x0D) && encoding.unit_at(bytes, at + unit) == Some(0x0A);
            let next = at + if feed { 2 * unit } else { unit };
            lines.push(Line {
                start,
                end: at,
                next,
            });
            (start, at) = (next, next);
        }
        if start < bytes.len() {
            lines.push(Line {
                start,
                end: bytes.len(),
                next: bytes.len(),
            });
        }
        lines
    }

    /// Hands over the lines of a range one by one, with their offset.
    fn each_line(
        &mut self,
        range: Range<u64>,
        mut work: impl FnMut(&mut Self, u64, &[u8], &[u8]) -> Done<()>,
    ) -> Done<()> {
        let mut at = range.start;
        while at < range.end {
            let mut size = tuning::get().edit_block;
            let (bytes, lines) = loop {
                let end = (at + size).min(range.end);
                let mut bytes = self.read(at..end)?;
                let mut lines = self.split(&bytes);
                if end < range.end {
                    // The last one may go on; and so may the CR of a CR LF.
                    let cut = lines.pop().map_or(0, |line| line.start);
                    bytes.truncate(cut);
                }
                if !lines.is_empty() {
                    break (bytes, lines);
                }
                size *= 4;
                if size > tuning::get().most_sorted {
                    return Err("A line is too long for this".into());
                }
            };
            for line in &lines {
                let (content, rest) = (&bytes[line.start..line.end], &bytes[line.end..line.next]);
                work(self, at + line.start as u64, content, rest)?;
            }
            at += bytes.len() as u64;
            self.text.progress.done.store(at, Ordering::Relaxed);
        }
        Ok(())
    }

    /// All lines of a range, for what needs them at once: their contents, and
    /// how each ends.
    fn all_lines(&self, range: &Range<u64>) -> Done<(Vec<u8>, Vec<Line>)> {
        if range.end - range.start > tuning::get().most_sorted {
            return Err("This works on up to 512 MB; select less".into());
        }
        let bytes = self.read(range.clone())?;
        let lines = self.split(&bytes);
        Ok((bytes, lines))
    }

    /// Puts lines in the place of a range. Each has the line break that was at
    /// its place, so the last one has none if there was none.
    fn put_lines(
        &mut self,
        range: Range<u64>,
        old: &[u8],
        lines: &[Line],
        new: &[&[u8]],
    ) -> Done<()> {
        let mut bytes = Vec::with_capacity(old.len());
        for (i, content) in new.iter().enumerate() {
            let place = if i + 1 == new.len() {
                lines.len() - 1
            } else {
                i
            };
            let line = &lines[place];
            bytes.extend_from_slice(content);
            bytes.extend_from_slice(&old[line.end..line.next]);
        }
        if bytes == old {
            return Ok(());
        }
        // Only from the first difference to the last, at whole lines.
        self.edit(range, &bytes)
    }

    /// The characters of a line with their places; what is no character is
    /// U+FFFD and has its bytes, too.
    fn chars<'b>(&self, bytes: &'b [u8]) -> impl Iterator<Item = (usize, char, usize)> + use<'b> {
        let (encoding, mut at) = (self.setup.encoding, 0);
        std::iter::from_fn(move || {
            let (c, n) = decode(encoding, bytes, at, true)?;
            at += n;
            Some((at - n, c, n))
        })
    }

    /// The end of the blanks at the start of a line, and the start of those
    /// at its end.
    fn blanks(&self, content: &[u8]) -> (usize, usize) {
        let (mut first, mut last) = (None, 0);
        for (at, c, n) in self.chars(content) {
            if !matches!(c, ' ' | '\t') {
                first = first.or(Some(at));
                last = at + n;
            }
        }
        (first.unwrap_or(content.len()), last)
    }

    fn case(&mut self, case: Case, sels: &[Sel]) -> Done<()> {
        for sel in sels {
            let range = sel.range();
            let (mut at, mut inside, mut sentence) = (range.start, false, true);
            while at < range.end {
                let bytes = self.read(at..(at + tuning::get().edit_block).min(range.end))?;
                let ends = at + bytes.len() as u64 == range.end;
                let mut done = 0;
                while let Some((c, n)) = decode(self.setup.encoding, &bytes, done, ends) {
                    let upper = match case {
                        Case::Upper => true,
                        Case::Lower => false,
                        Case::Title => !inside,
                        Case::Sentence => sentence,
                        Case::Invert => c.is_lowercase(),
                    };
                    let letter = c.is_alphabetic();
                    if c != '\u{FFFD}' && letter {
                        let new: String = match upper {
                            // One capital letter only: ǆ becomes ǅ, not Ǆ.
                            true if matches!(case, Case::Title | Case::Sentence) => title(c),
                            true => c.to_uppercase().collect(),
                            false => c.to_lowercase().collect(),
                        };
                        if !new.chars().eq([c]) {
                            let mut to = Vec::new();
                            if new.chars().all(|c| put(self.setup.encoding, c, &mut to)) {
                                let place = at + done as u64;
                                self.edit(place..place + n as u64, &to)?;
                            } else {
                                self.lacking += 1;
                            }
                        }
                    }
                    // An apostrophe does not start a word.
                    inside = is_word(c) || (inside && matches!(c, '\'' | '’'));
                    if is_word(c) {
                        sentence = false;
                    } else if matches!(c, '.' | '!' | '?' | '\n' | '\r') {
                        sentence = true;
                    }
                    done += n;
                }
                if done == 0 {
                    break;
                }
                at += done as u64;
                self.text.progress.done.store(at, Ordering::Relaxed);
            }
        }
        Ok(())
    }

    fn indent(&mut self, range: Range<u64>, more: bool) -> Done<()> {
        let tab = self.setup.tab;
        let step = if self.setup.spaces {
            self.bytes(&" ".repeat(tab))?
        } else {
            self.bytes("\t")?
        };
        self.each_line(range, |work, at, content, _| {
            if more {
                return if content.is_empty() {
                    Ok(())
                } else {
                    work.edit(at..at, &step)
                };
            }
            let (mut columns, mut end) = (0, 0);
            for (place, c, n) in work.chars(content) {
                match c {
                    ' ' if columns < tab => columns += 1,
                    '\t' if columns < tab => columns = tab,
                    _ => break,
                }
                end = place + n;
            }
            if end > 0 {
                work.edit(at..at + end as u64, &[])?;
            }
            Ok(())
        })
    }

    fn trim(&mut self, range: Range<u64>, which: Trim) -> Done<()> {
        self.each_line(range, |work, at, content, _| {
            let (first, last) = work.blanks(content);
            let len = content.len();
            if which != Trim::Start && last < len {
                let last = if which == Trim::End {
                    last
                } else {
                    last.max(first.min(last))
                };
                if which == Trim::Both && first > 0 && first < len {
                    work.edit(at..at + first as u64, &[])?;
                }
                return work.edit(at + last as u64..at + len as u64, &[]);
            }
            if which != Trim::End && first > 0 {
                return work.edit(at..at + first as u64, &[]);
            }
            Ok(())
        })
    }

    fn tabs(&mut self, range: Range<u64>, to_spaces: bool, leading: bool) -> Done<()> {
        let (space, tab) = (self.bytes(" ")?, self.bytes("\t")?);
        let stop = self.setup.tab;
        self.each_line(range, |work, at, content, _| {
            let mut column = 0;
            // The blanks before this character: where, and from which column.
            let mut blank: Option<(usize, usize, bool)> = None;
            let mut edits: Vec<(Range<usize>, Vec<u8>)> = Vec::new();
            let mut close = |blank: &mut Option<(usize, usize, bool)>, end: usize, to: usize| {
                let Some((from, first, tabbed)) = blank.take() else {
                    return;
                };
                let new = if to_spaces {
                    if !tabbed {
                        return;
                    }
                    space.repeat(to - first)
                } else {
                    let stops = to / stop - first / stop;
                    // A single space between words stays one.
                    if stops == 0 || (to - first == 1 && !tabbed) {
                        return;
                    }
                    let mut new = tab.repeat(stops);
                    new.extend(space.repeat(to % stop));
                    new
                };
                edits.push((from..end, new));
            };
            for (place, c, n) in work.chars(content) {
                match c {
                    ' ' | '\t' => {
                        let (_, _, tabbed) = blank.get_or_insert((place, column, false));
                        *tabbed |= c == '\t';
                        column += if c == '\t' { stop - column % stop } else { 1 };
                    }
                    _ => {
                        close(&mut blank, place, column);
                        if leading {
                            break;
                        }
                        column += width(c);
                    }
                }
                let _ = n;
            }
            close(&mut blank, content.len(), column);
            for (range, new) in edits {
                if content[range.clone()] != new {
                    work.edit(at + range.start as u64..at + range.end as u64, &new)?;
                }
            }
            Ok(())
        })
    }

    fn sort(&mut self, range: Range<u64>, by: Sort, down: bool) -> Done<()> {
        let (bytes, lines) = self.all_lines(&range)?;
        if lines.is_empty() {
            return Ok(());
        }
        let content = |line: &Line| &bytes[line.start..line.end];
        let text =
            |line: &Line| -> String { self.chars(content(line)).map(|(_, c, _)| c).collect() };
        let mut order: Vec<usize> = (0..lines.len()).collect();
        fn arrange<K: Ord>(order: &mut [usize], down: bool, key: Vec<K>) {
            order.sort_by(|&a, &b| {
                let way = key[a].cmp(&key[b]);
                if down { way.reverse() } else { way }
            });
        }
        match by {
            Sort::Text => arrange(&mut order, down, lines.iter().map(text).collect()),
            Sort::Letters => {
                let keys = lines.iter().map(|line| text(line).to_lowercase());
                arrange(&mut order, down, keys.collect());
            }
            Sort::Length => {
                let keys = lines.iter().map(|line| self.chars(content(line)).count());
                arrange(&mut order, down, keys.collect());
            }
            Sort::Integers | Sort::Decimals => {
                let keys = lines
                    .iter()
                    .map(|line| Number::of(&text(line), by == Sort::Decimals));
                arrange(&mut order, down, keys.collect());
            }
        }
        let new: Vec<&[u8]> = order.iter().map(|&i| content(&lines[i])).collect();
        self.put_lines(range, &bytes, &lines, &new)
    }

    fn rearrange(
        &mut self,
        range: Range<u64>,
        work: impl for<'b> FnOnce(Vec<&'b [u8]>) -> Vec<&'b [u8]>,
    ) -> Done<()> {
        let (bytes, lines) = self.all_lines(&range)?;
        if lines.is_empty() {
            return Ok(());
        }
        let old = lines.iter().map(|line| &bytes[line.start..line.end]);
        let new = work(old.collect());
        self.put_lines(range, &bytes, &lines, &new)
    }

    fn join(&mut self, range: Range<u64>, spaces: bool) -> Done<()> {
        let space = self.bytes(" ")?;
        let end = range.end;
        // Whether the line before ended with a blank.
        let mut before = true;
        let mut pending: Option<Range<u64>> = None;
        self.each_line(range, |work, at, content, rest| {
            let (first, last) = work.blanks(content);
            if let Some(gap) = pending.take() {
                let apart = spaces || !(before || first > 0 || content.is_empty());
                work.edit(gap, if apart { &space } else { &[] })?;
            }
            before = content.is_empty() || last < content.len();
            let from = at + content.len() as u64;
            let to = from + rest.len() as u64;
            if !rest.is_empty() && to < end {
                pending = Some(from..to);
            }
            Ok(())
        })
    }

    fn wrap(&mut self, range: Range<u64>, columns: usize) -> Done<()> {
        let (columns, stop) = (columns.max(1), self.setup.tab);
        let feed = self.bytes(self.setup.line_break)?;
        self.each_line(range, |work, at, content, _| {
            let (mut column, mut space) = (0, None::<(usize, usize, usize)>);
            let mut cuts = Vec::new();
            for (place, c, n) in work.chars(content) {
                let wide = if c == '\t' {
                    stop - column % stop
                } else {
                    width(c)
                };
                if column + wide > columns && column > 0 && !matches!(c, ' ' | '\t') {
                    match space.take() {
                        // The blanks where the line breaks go.
                        Some((from, to, after)) => {
                            cuts.push(from..to);
                            column -= after;
                        }
                        None => {
                            cuts.push(place..place);
                            column = 0;
                        }
                    }
                }
                column += wide;
                if matches!(c, ' ' | '\t') {
                    space = Some(match space {
                        Some((from, to, _)) if to == place => (from, place + n, column),
                        _ => (place, place + n, column),
                    });
                }
            }
            for cut in cuts {
                work.edit(at + cut.start as u64..at + cut.end as u64, &feed)?;
            }
            Ok(())
        })
    }

    fn comment(&mut self, range: Range<u64>, what: Comment, mark: &str) -> Done<()> {
        let sign = self.bytes(mark)?;
        let (with, space) = (self.bytes(&format!("{mark} "))?, self.bytes(" ")?);
        // A mark that is a word, as `rem`, ends where the word does.
        let tab = self.bytes("\t")?;
        let name = mark.ends_with(char::is_alphabetic);
        let marked = |text: &[u8]| {
            let after = text.get(sign.len()..).unwrap_or_default();
            text.get(..sign.len())
                .is_some_and(|text| text.eq_ignore_ascii_case(&sign))
                && (!name
                    || after.is_empty()
                    || after.starts_with(&space)
                    || after.starts_with(&tab))
        };
        let mut remove = what == Comment::Remove;
        if what == Comment::Toggle {
            remove = true;
            self.each_line(range.clone(), |work, _, content, _| {
                let (first, last) = work.blanks(content);
                if first < last && !marked(&content[first..]) {
                    remove = false;
                }
                Ok(())
            })?;
        }
        self.each_line(range, |work, at, content, _| {
            let (first, last) = work.blanks(content);
            if first >= last {
                return Ok(());
            }
            let place = at + first as u64;
            if !remove {
                return work.edit(place..place, &with);
            }
            if marked(&content[first..]) {
                let mut len = sign.len();
                if content[first + len..].starts_with(&space) {
                    len += space.len();
                }
                return work.edit(place..place + len as u64, &[]);
            }
            Ok(())
        })
    }

    /// The column of an offset in its line.
    fn column_of(&self, at: u64) -> Done<usize> {
        let start = self.line_start(at)?;
        if at - start > tuning::get().edit_block.max(1 << 20) {
            return Err("A line is too long for this".into());
        }
        let bytes = self.read(start..at)?;
        let stop = self.setup.tab;
        let mut column = 0;
        for (_, c, _) in self.chars(&bytes) {
            column += if c == '\t' {
                stop - column % stop
            } else {
                width(c)
            };
        }
        Ok(column)
    }

    /// Puts texts at one column of the lines in a range, as long as there
    /// are any. Returns how many were put in.
    fn stack(
        &mut self,
        range: Range<u64>,
        column: usize,
        mut next: impl FnMut(u64) -> Option<String>,
    ) -> Done<u64> {
        let (space, stop) = (self.bytes(" ")?, self.setup.tab);
        let mut count = 0;
        self.each_line(range, |work, at, content, _| {
            let Some(text) = next(count) else {
                return Ok(());
            };
            count += 1;
            let (mut reached, mut place) = (0, content.len());
            for (start, c, _) in work.chars(content) {
                let wide = if c == '\t' {
                    stop - reached % stop
                } else {
                    width(c)
                };
                if reached + wide > column {
                    place = start;
                    break;
                }
                reached += wide;
            }
            let mut new = Vec::new();
            if place == content.len() {
                new = space.repeat(column.saturating_sub(reached));
            }
            new.extend(work.bytes(&text)?);
            let at = at + place as u64;
            work.edit(at..at, &new)
        })?;
        Ok(count)
    }

    fn block(&mut self, sel: Sel, add: bool, open: &str, close: &str) -> Done<()> {
        let mut range = sel.range();
        if range.is_empty() {
            let line = self.lines_of(&range)?;
            let bytes = self.read(line.clone())?;
            let end = self.split(&bytes).first().map_or(0, |first| first.end);
            range = line.start..line.start + end as u64;
        }
        let (open, close) = (self.bytes(open)?, self.bytes(close)?);
        if add {
            self.edit(range.start..range.start, &open)?;
            return self.edit(range.end..range.end, &close);
        }
        let head = self.read(range.start..range.end.min(range.start + 4096))?;
        let from = range.end.saturating_sub(4096).max(range.start);
        let from = from + (from - range.start) % self.unit() as u64;
        let tail = self.read(from..range.end)?;
        let blank = |bytes: &[u8]| self.chars(bytes).all(|(_, c, _)| c.is_whitespace());
        let find = |bytes: &[u8], sign: &[u8]| bytes.windows(sign.len()).position(|w| w == sign);
        let first = find(&head, &open).filter(|&at| blank(&head[..at]));
        let last = tail.windows(close.len()).rposition(|w| w == close);
        let last = last.filter(|&at| blank(&tail[at + close.len()..]));
        let (Some(first), Some(last)) = (first, last) else {
            return Err("What is selected is no comment".into());
        };
        let (first, last) = (range.start + first as u64, from + last as u64);
        if first + open.len() as u64 > last {
            return Err("What is selected is no comment".into());
        }
        self.edit(first..first + open.len() as u64, &[])?;
        self.edit(last..last + close.len() as u64, &[])
    }
}

fn title(c: char) -> String {
    let upper: String = c.to_uppercase().collect();
    let mut all = upper.chars();
    match (all.next(), all.as_str()) {
        (Some(first), rest) if !rest.is_empty() => first.to_string() + &rest.to_lowercase(),
        _ => upper,
    }
}

/// A number of any length, for sorting. Lines without one come first.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Number {
    None(String),
    /// Of a negative one, everything is turned around.
    Below(std::cmp::Reverse<(usize, String, String)>),
    Above((usize, String, String)),
}

impl Number {
    fn of(line: &str, decimals: bool) -> Self {
        let text = line.trim_start();
        let (minus, text) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text.strip_prefix('+').unwrap_or(text)),
        };
        let count = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
        let whole = count(text);
        let rest = &text[whole..];
        let part = match rest.strip_prefix(['.', ',']) {
            Some(part) if decimals => &part[..count(part)],
            _ => "",
        };
        if whole + part.len() == 0 {
            return Number::None(line.into());
        }
        let digits = text[..whole].trim_start_matches('0');
        let part = part.trim_end_matches('0');
        let key = (digits.len(), digits.to_string(), part.to_string());
        if minus && key.0 + part.len() > 0 {
            Number::Below(std::cmp::Reverse(key))
        } else {
            Number::Above(key)
        }
    }
}

impl Work<'_> {
    /// Lays out a range anew. Where only blanks differ, only those are
    /// edited, so that bookmarks and the caret stay where they are. Returns
    /// what is selected then, and a note.
    fn format(&mut self, sel: Sel, style: &Style) -> Done<(Option<Sel>, Option<String>)> {
        let whole = sel.range().is_empty();
        let range = if whole {
            self.setup.start..self.len()
        } else {
            sel.range()
        };
        let most = tuning::get().most_formatted;
        if range.end - range.start > most {
            let most = most >> 20;
            return Err(format!("Format takes up to {most} MB (most_formatted_mb)"));
        }
        let bytes = self.read(range.clone())?;
        let mut old = String::with_capacity(bytes.len());
        for (at, c, len) in self.chars(&bytes) {
            if c == '\u{FFFD}'
                && encode(self.setup.encoding, "\u{FFFD}").as_deref() != Ok(&bytes[at..at + len])
            {
                let place = range.start + at as u64;
                return Err(format!("the bytes at offset {place} are no text"));
            }
            old.push(c);
        }
        let inner = old.trim_matches(blank);
        if inner.is_empty() {
            return Ok((None, None));
        }
        // A selection may start within a line; new lines begin as that does.
        let mut base = String::new();
        if !whole {
            let line = self.line_start(range.start)?;
            let head = self.read(line..range.start.min(line + 4096))?;
            let head: String = self.chars(&head).map(|(_, c, _)| c).collect();
            let all = head + &old;
            base = all.chars().take_while(|&c| c == ' ' || c == '\t').collect();
        }
        let step = if self.setup.spaces {
            " ".repeat(self.setup.tab)
        } else {
            "\t".into()
        };
        let line_break = self.setup.line_break;
        let look = Look {
            step: &step,
            line_break,
            base: &base,
        };
        let mut note = None;
        let new = match style {
            Style::Json => format::json(inner, look),
            Style::Xml => format::xml(inner, look),
            Style::Small => format::minify(inner).map(|(new, lost)| {
                note = lost.then(|| "The comments were removed".into());
                new
            }),
            Style::Tool(tool) => {
                if !base.is_empty() || !whole && self.line_start(range.start)? != range.start {
                    return Err("select whole lines that are not indented, or nothing".into());
                }
                let text = old.replace("\r\n", "\n").replace('\r', "\n");
                let wait = std::time::Duration::from_millis(tuning::get().format_wait);
                let new = tool.run(text, 4 * most, wait, self.text.progress)?;
                let new = new.replace("\r\n", "\n");
                let new = new.trim_matches(blank);
                if new.is_empty() {
                    return Err("nothing came back".into());
                }
                Ok(new.replace('\n', line_break))
            }
        };
        let mut new = new.map_err(|why| match whole {
            true => why,
            false => format!("in the selection, {why}"),
        })?;
        // What is around it stays; at the end of a file only a line break.
        let tail = &old[old.trim_end_matches(blank).len()..];
        if whole {
            if tail.contains(['\r', '\n']) || matches!(style, Style::Tool(_)) {
                new.push_str(line_break);
            }
        } else {
            let head = old.len() - old.trim_start_matches(blank).len();
            new = format!("{}{new}{tail}", &old[..head]);
        }
        if let Some(edits) = self.blanks_between(&bytes, &new) {
            for (place, text) in edits {
                let text = self.bytes(&text)?;
                self.edit(
                    range.start + place.start as u64..range.start + place.end as u64,
                    &text,
                )?;
            }
            // At the end it stays behind the last character, not on a new line.
            let last = whole && tail.is_empty() && sel.caret == range.end;
            let text = new.trim_end_matches(blank);
            let place = range.start + self.bytes(text)?.len() as u64;
            return Ok((last.then(|| Sel::at(place)), note));
        }
        if matches!(style, Style::Json | Style::Xml) {
            return Err("this would change more than blanks".into());
        }
        let sel = self.exchange(range, &bytes, &old, &new, (sel.caret, whole))?;
        Ok((Some(sel), note))
    }

    /// The edits that make one text the other, if only blanks differ.
    fn blanks_between(&self, bytes: &[u8], new: &str) -> Option<Vec<(Range<usize>, String)>> {
        let mut old = self.chars(bytes).peekable();
        let mut new = new.chars().peekable();
        let (mut edits, mut at) = (Vec::new(), 0);
        loop {
            let start = at;
            let (mut before, mut after) = (String::new(), String::new());
            while let Some((_, c, len)) = old.next_if(|(_, c, _)| blank(*c)) {
                before.push(c);
                at += len;
            }
            while let Some(c) = new.next_if(|c| blank(*c)) {
                after.push(c);
            }
            if before != after {
                edits.push((start..at, after));
            }
            match (old.next(), new.next()) {
                (None, None) => return Some(edits),
                (Some((_, a, len)), Some(b)) if a == b => at += len,
                _ => return None,
            }
        }
    }

    /// Puts a text in the place of another, from the first to the last
    /// difference. The caret goes behind as many characters as before.
    fn exchange(
        &mut self,
        range: Range<u64>,
        bytes: &[u8],
        old: &str,
        new: &str,
        (at, whole): (u64, bool),
    ) -> Done<Sel> {
        let same = |pair: &(char, char)| pair.0 == pair.1;
        let first = old.chars().zip(new.chars()).take_while(same).count();
        let most = old.chars().count().min(new.chars().count()) - first;
        let backwards = old.chars().rev().zip(new.chars().rev());
        let last = backwards.take(most).take_while(same).count();
        let (count, total) = (old.chars().count(), new.chars().count());
        // Counted, as an encoding can have two forms of a character.
        let place = |n: usize| {
            let found = self.chars(bytes).nth(n);
            found.map_or(bytes.len(), |(at, ..)| at) as u64
        };
        let cut = range.start + place(first)..range.start + place(count - last);
        let middle = total - last - first;
        let part: String = new.chars().skip(first).take(middle).collect();
        // The caret stays where nothing changed; else it goes by the characters.
        let before = self.chars(bytes);
        let before = before.take_while(|(place, ..)| range.start + (*place as u64) < at);
        let (mut n, mut left) = (0, 0);
        for (_, c, _) in before {
            n += 1;
            left += usize::from(!blank(c));
        }
        // A line break may have come or gone at the end.
        let ends = [old, new].map(|text| text.trim_end_matches(blank));
        let [before, after] = ends.map(|text| text.chars().count());
        let backwards = ends[0].chars().rev().zip(ends[1].chars().rev());
        let alike = backwards.take_while(same).count();
        let to = if n <= first {
            new.char_indices().nth(n)
        } else if (before - alike..=before).contains(&n) {
            new.char_indices().nth(after - (before - n))
        } else {
            new.char_indices().find(|(_, c)| {
                if left == 0 {
                    return true;
                }
                left -= usize::from(!blank(*c));
                false
            })
        };
        let to = to.map_or(new.len(), |(at, _)| at);
        let length = |text: &str| self.bytes(text).map(|bytes| bytes.len() as u64);
        let sel = match whole {
            false => Sel {
                anchor: range.start,
                caret: range.start + length(new)?,
                pad: 0,
            },
            true => Sel::at(range.start + length(&new[..to])?),
        };
        let part = self.bytes(&part)?;
        self.edit(cut, &part)?;
        Ok(sel)
    }
}

/// The bytes as pieces of what was added.
fn supply(snapshot: &Snapshot, from: &Supply, progress: &Progress) -> Done<Vec<Piece>> {
    const BLOCK: usize = 4 * 1024 * 1024;
    let mut parts: Vec<Piece> = Vec::new();
    let add = |bytes: &[u8]| -> Done<Piece> {
        Ok(Piece {
            start: ADDED + snapshot.added().append(bytes).map_err(told)?,
            len: bytes.len() as u64,
        })
    };
    match from {
        Supply::Fill(pattern, len) => {
            if pattern.is_empty() {
                return Err("The pattern is empty".into());
            }
            if *len > tuning::get().most_filled {
                return Err("This is more than 64 GB".into());
            }
            if *len == 0 {
                return Ok(parts);
            }
            // One block is there many times.
            let whole = (BLOCK / pattern.len()).max(1) * pattern.len();
            let size = (whole as u64).min(*len);
            let block: Vec<u8> = pattern
                .iter()
                .copied()
                .cycle()
                .take(size as usize)
                .collect();
            let block = add(&block)?;
            let mut rest = *len;
            while rest > 0 {
                let len = rest.min(block.len);
                parts.push(Piece { len, ..block });
                rest -= len;
            }
        }
        Supply::File(path) => {
            let source = FileSource::open(path).map_err(told)?;
            let (mut at, len) = (0, source.len());
            let mut bytes = vec![0; BLOCK];
            while at < len {
                if progress.cancel.load(Ordering::Relaxed) {
                    return Err("it was stopped".into());
                }
                let count = (BLOCK as u64).min(len - at) as usize;
                let read = source.read_at(at, &mut bytes[..count]).map_err(told)?;
                if read == 0 {
                    return Err("the file is shorter than it was".into());
                }
                let new = add(&bytes[..read])?;
                match parts.last_mut() {
                    Some(last) if last.start + last.len == new.start => last.len += new.len,
                    _ => parts.push(new),
                }
                at += read as u64;
                progress.done.store(at, Ordering::Relaxed);
            }
        }
    }
    Ok(parts)
}

fn put_bytes(
    snapshot: &Snapshot,
    from: &Supply,
    over: bool,
    sel: Sel,
    progress: &Progress,
) -> Done<Outcome> {
    let mut range = sel.range();
    let parts = supply(snapshot, from, progress)?;
    let len: u64 = parts.iter().map(|part| part.len).sum();
    if over {
        let end = range.start.checked_add(len);
        range.end = end
            .filter(|end| *end <= snapshot.len())
            .ok_or("Too long to overwrite what follows; press Insert first")?;
    }
    if range.is_empty() && len == 0 {
        return Ok(Outcome {
            sels: vec![sel],
            ..Default::default()
        });
    }
    Ok(Outcome {
        sels: vec![Sel {
            anchor: range.start,
            caret: range.start + len,
            pad: 0,
        }],
        edits: vec![(range, parts)],
        count: 1,
        note: None,
    })
}

/// Finds out what an operation does to a revision.
pub fn run(
    snapshot: &Snapshot,
    setup: Setup,
    op: &Op,
    sels: &[Sel],
    progress: &Progress,
) -> Done<Outcome> {
    let mut sels = sels.to_vec();
    sels.sort_by_key(|sel| sel.range().start);
    if let Op::Put(from, over) = op {
        return put_bytes(snapshot, from, *over, sels[0], progress);
    }
    let mut work = Work {
        text: Text {
            source: snapshot,
            encoding: setup.encoding,
            start: setup.start,
            progress,
        },
        snapshot,
        setup,
        out: Out {
            source: snapshot,
            done: Vec::new(),
            run: None,
            bytes: Vec::new(),
            near: (0, Vec::new()),
        },
        count: 0,
        lacking: 0,
    };
    let some = sels.iter().any(|sel| !sel.range().is_empty());
    let everything = setup.start..snapshot.len();
    // The lines that are touched, each once.
    let mut lines: Vec<Range<u64>> = Vec::new();
    // Not for bytes: a line of them can be as long as the file.
    let needed = !matches!(op, Op::Replace { .. } | Op::Format(_));
    for sel in sels.iter().filter(|_| needed) {
        let range = work.lines_of(&sel.range())?;
        match lines.last_mut() {
            Some(last) if range.start < last.end => last.end = last.end.max(range.end),
            _ => lines.push(range),
        }
    }
    // Without a selection, some mean the line, and others all of the text.
    let regions = if some || sels.len() > 1 {
        lines.clone()
    } else {
        vec![everything.clone()]
    };
    let (mut keep, mut told_so) = (None, None);
    match op {
        Op::Case(case) => {
            if !some {
                return Err("Select the text first".into());
            }
            work.case(*case, &sels)?;
        }
        Op::Indent | Op::Outdent => {
            for range in lines {
                work.indent(range, matches!(op, Op::Indent))?;
            }
        }
        Op::Comment(what, mark) => {
            for range in lines {
                work.comment(range, *what, mark)?;
            }
        }
        Op::Fill(fill) if sels.len() > 1 => {
            let space = work.bytes(" ")?;
            for (i, sel) in sels.iter().enumerate() {
                let mut new = space.repeat(sel.pad);
                new.extend(work.bytes(&fill.text(i as u64))?);
                work.edit(sel.range(), &new)?;
            }
        }
        Op::Fill(fill) => {
            let range = sels[0].range();
            let column = work.column_of(range.start)?;
            let end = if range.is_empty() {
                snapshot.len()
            } else {
                lines[0].end
            };
            let count = work.stack(lines[0].start..end, column, |i| Some(fill.text(i)))?;
            if count == 0 {
                let new = work.bytes(&fill.text(0))?;
                work.edit(range.start..range.start, &new)?;
            }
        }
        Op::Column(texts) => {
            let range = sels[0].range();
            let column = work.column_of(range.start)?;
            let first = lines[0].start;
            let mut end = first;
            for _ in texts {
                end = work.line_next(end)?;
            }
            let put = work.stack(first..end, column, |i| texts.get(i as usize).cloned())?;
            let mut new = Vec::new();
            let mut fresh = work.line_start(end)? == end;
            for text in texts.iter().skip(put as usize) {
                if !fresh {
                    new.extend(work.bytes(setup.line_break)?);
                }
                fresh = false;
                new.extend(work.bytes(&" ".repeat(column))?);
                new.extend(work.bytes(text)?);
            }
            if !new.is_empty() {
                work.edit(end..end, &new)?;
            }
        }
        Op::Block(add, open, close) => {
            for &sel in &sels {
                work.block(sel, *add, open, close)?;
            }
        }
        Op::Trim(which) => {
            for range in regions {
                work.trim(range, *which)?;
            }
        }
        Op::TabsToSpaces | Op::SpacesToTabs(_) => {
            let leading = matches!(op, Op::SpacesToTabs(true));
            for range in regions {
                work.tabs(range, matches!(op, Op::TabsToSpaces), leading)?;
            }
        }
        Op::Sort(by, down) => {
            for range in regions {
                work.sort(range, *by, *down)?;
            }
        }
        Op::Reverse => {
            for range in regions {
                work.rearrange(range, |mut all| {
                    all.reverse();
                    all
                })?;
            }
        }
        Op::Unique(near) => {
            for range in regions {
                work.rearrange(range, |mut all| {
                    if *near {
                        all.dedup();
                    } else {
                        let mut seen = std::collections::HashSet::new();
                        all.retain(|line| seen.insert(*line));
                    }
                    all
                })?;
            }
        }
        Op::Join => {
            for range in lines {
                // One line alone is joined with the next.
                let end = if some {
                    range.end
                } else {
                    work.line_next(range.end)?
                };
                work.join(range.start..end, false)?;
            }
        }
        Op::BreaksToSpaces => {
            for range in regions {
                work.join(range, true)?;
            }
        }
        Op::Split(columns) => {
            for range in lines {
                work.wrap(range, *columns)?;
            }
        }
        Op::RemoveEmpty(blank) => {
            for range in regions {
                work.each_line(range, |work, at, content, rest| {
                    let (first, last) = work.blanks(content);
                    if content.is_empty() || (*blank && first >= last) {
                        let end = at + (content.len() + rest.len()) as u64;
                        work.edit(at..end, &[])?;
                    }
                    Ok(())
                })?;
            }
        }
        Op::AddLine(below) => {
            let feed = work.bytes(setup.line_break)?;
            let sel = sels[0].range().start;
            let line = work.lines_of(&(sel..sel))?;
            let bytes = work.read(line.clone())?;
            let end = work.split(&bytes).first().map_or(0, |first| first.end) as u64;
            let at = if *below { line.start + end } else { line.start };
            work.edit(at..at, &feed)?;
            keep = Some(vec![Sel::at(if *below {
                at + feed.len() as u64
            } else {
                at
            })]);
        }
        Op::Duplicate => {
            let feed = work.bytes(setup.line_break)?;
            for range in lines {
                let mut bytes = work.read(range.clone())?;
                let ended = work
                    .split(&bytes)
                    .last()
                    .is_some_and(|last| last.end < last.next);
                if !ended {
                    let mut new = feed.clone();
                    new.append(&mut bytes);
                    bytes = new;
                }
                work.edit(range.end..range.end, &bytes)?;
            }
            // The new lines are selected as the old ones were.
            keep = Some(Vec::new());
        }
        Op::DeleteLines => {
            for range in lines {
                if !range.is_empty() {
                    work.edit(range, &[])?;
                }
            }
        }
        Op::MoveUp | Op::MoveDown => {
            let up = matches!(op, Op::MoveUp);
            let range = lines[0].start..lines[lines.len() - 1].end;
            let whole = if up {
                if range.start <= setup.start {
                    return Ok(Outcome {
                        sels,
                        ..Default::default()
                    });
                }
                work.line_start(range.start - work.unit() as u64)?..range.end
            } else {
                // Behind the last line there is nothing, not even an empty one.
                let ended = work.line_start(range.end)? == range.end;
                if range.end >= snapshot.len() && !(ended && range.is_empty()) {
                    return Ok(Outcome {
                        sels,
                        ..Default::default()
                    });
                }
                range.start..work.line_next(range.end)?
            };
            let edge = range.start - whole.start;
            work.rearrange(whole.clone(), |mut all| {
                if up {
                    all.rotate_left(1);
                } else {
                    all.rotate_right(1);
                }
                all
            })?;
            // They keep their place in the lines that moved.
            let by = if up {
                -(edge as i64)
            } else {
                let next = work.read(range.end..whole.end)?;
                let last = work.read(range.clone())?;
                let split = |bytes: &[u8]| work.split(bytes).last().map(|l| l.end).unwrap_or(0);
                let first = work.split(&last);
                let ending = first.first().map_or(0, |line| line.next - line.end);
                (split(&next) + ending) as i64
            };
            let moved = |at: u64| at.saturating_add_signed(by);
            keep = Some(
                sels.iter()
                    .map(|sel| Sel {
                        anchor: moved(sel.anchor),
                        caret: moved(sel.caret),
                        pad: 0,
                    })
                    .collect(),
            );
        }
        Op::Replace {
            finder,
            with,
            selected,
            one,
        } => {
            let text = work.text;
            let ranges = if *one {
                let here = sels[sels.len() - 1].range();
                match finder.next(&text, here.clone()).map_err(told)? {
                    Some(found) if found == here => vec![here],
                    _ => {
                        return Ok(Outcome {
                            sels,
                            ..Default::default()
                        });
                    }
                }
            } else if *selected {
                sels.iter().map(|sel| sel.range()).collect()
            } else {
                let all = finder.start(setup.start)..snapshot.len();
                vec![all]
            };
            let mut count = 0;
            for range in ranges {
                finder
                    .replace(&text, range, with, |place, new| {
                        count += 1;
                        work.out.push(place, &new)
                    })
                    .map_err(told)?;
            }
            work.count = count;
        }
        Op::Format(style) => {
            if sels.len() > 1 {
                return Err("Format takes one selection".into());
            }
            let (sel, note) = work.format(sels[0], style)?;
            keep = sel.map(|sel| vec![sel]);
            told_so = note;
        }
        // Done above.
        Op::Put(..) => {}
    }
    work.out.finish().map_err(told)?;
    let edits = std::mem::take(&mut work.out.done);
    let moves = Moves::of(&edits);
    let sels = match keep {
        Some(all) if !all.is_empty() => all,
        // Duplicated: what is after the insertion.
        Some(_) => sels
            .iter()
            .map(|sel| {
                let end = work.lines_of(&sel.range())?.end;
                let len = moves.at(end, true) - moves.at(end, false);
                Ok(Sel {
                    anchor: moves.at(sel.anchor, false) + len,
                    caret: moves.at(sel.caret, false) + len,
                    pad: 0,
                })
            })
            .collect::<Done<Vec<_>>>()?,
        None => sels
            .iter()
            .map(|sel| {
                // What is put in at the start of a selection belongs to it.
                let range = sel.range();
                let empty = range.is_empty();
                let (from, to) = (moves.at(range.start, empty), moves.at(range.end, true));
                let to = to.max(from);
                if sel.anchor <= sel.caret {
                    Sel {
                        anchor: from,
                        caret: to,
                        pad: 0,
                    }
                } else {
                    Sel {
                        anchor: to,
                        caret: from,
                        pad: 0,
                    }
                }
            })
            .collect(),
    };
    let note = (work.lacking > 0).then(|| {
        format!(
            "{} letters stayed: {} has no other case of them",
            work.lacking,
            setup.encoding.label()
        )
    });
    Ok(Outcome {
        edits,
        sels,
        count: work.count,
        note: note.or(told_so),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Document, Kind};
    use crate::find::{Mode, Query};
    use crate::pages::{Cache, Host, Pager};
    use crate::source::Memory;

    fn all(source: &dyn Source) -> Vec<u8> {
        let mut bytes = vec![0; source.len() as usize];
        assert_eq!(source.read_at(0, &mut bytes).unwrap(), bytes.len());
        bytes
    }

    /// Does it in this encoding; `<` and `>` are the selection, `|` a caret.
    fn try_in(encoding: Encoding, op: &Op, text: &str) -> Done<String> {
        let mut sels = Vec::new();
        let (mut plain, mut open) = (String::new(), 0);
        for c in text.chars() {
            if !matches!(c, '<' | '>' | '|') {
                plain.push(c);
                continue;
            }
            let at = encode(encoding, &plain).unwrap().len() as u64;
            match c {
                '<' => open = at,
                '>' => sels.push(Sel {
                    anchor: open,
                    caret: at,
                    pad: 0,
                }),
                _ => sels.push(Sel::at(at)),
            }
        }
        let bytes = encode(encoding, &plain).unwrap();
        let pager = Pager::new(
            Arc::new(Memory(bytes.clone())),
            Cache::new(1 << 20),
            Host::silent(),
        )
        .unwrap();
        let mut doc = Document::new(pager);
        let setup = Setup {
            encoding,
            start: 0,
            line_break: "\n",
            tab: 4,
            spaces: false,
        };
        let done = run(&doc.snapshot(), setup, op, &sels, &Progress::default())?;
        doc.replace(done.edits, Kind::Alone, ((0, 0), (0, 0)));
        let new = all(&doc.snapshot());
        let mut signs: Vec<(u64, char)> = Vec::new();
        for sel in &done.sels {
            let range = sel.range();
            if range.is_empty() {
                signs.push((range.start, '|'));
            } else {
                signs.extend([(range.start, '<'), (range.end, '>')]);
            }
        }
        let mut out = String::new();
        let mut at = 0;
        for (place, sign) in signs {
            out += &crate::encoding::text(encoding, &new[at..place as usize]);
            out.push(sign);
            at = place as usize;
        }
        out += &crate::encoding::text(encoding, &new[at..]);
        doc.undo();
        assert_eq!(all(&doc.snapshot()), bytes);
        Ok(out)
    }

    fn does(op: Op, text: &str, want: &str) {
        for encoding in [Encoding::Utf8, Encoding::Utf16Le, Encoding::Gb18030] {
            assert_eq!(
                try_in(encoding, &op, text).as_deref(),
                Ok(want),
                "{op:?} {encoding:?}"
            );
        }
    }

    #[test]
    fn letters_change_their_case() {
        does(Op::Case(Case::Upper), "a<bé日c>d", "a<BÉ日C>d");
        does(Op::Case(Case::Lower), "<ÀB> C", "<àb> C");
        does(Op::Case(Case::Title), "<it's THE end>", "<It's The End>");
        does(
            Op::Case(Case::Sentence),
            "<ONE. two\nthree>",
            "<One. Two\nThree>",
        );
        does(Op::Case(Case::Invert), "<aB>", "<Ab>");
        assert_eq!(
            try_in(Encoding::Utf8, &Op::Case(Case::Upper), "<straße>").unwrap(),
            "<STRASSE>"
        );
        // Latin 1 has no Ÿ. Nothing else takes its place.
        assert_eq!(
            try_in(Encoding::Iso8859_1, &Op::Case(Case::Upper), "<ÿa>").unwrap(),
            "<ÿA>"
        );
        assert!(try_in(Encoding::Utf8, &Op::Case(Case::Upper), "a|").is_err());
    }

    #[test]
    fn lines_go_in_and_out() {
        does(Op::Indent, "a\nb<b\nc>c\n", "a\n\tb<b\n\tc>c\n");
        does(Op::Outdent, "\t<a\n  b\n      c>", "<a\nb\n  c>");
        // The line that only has the caret at its start is not meant.
        does(Op::Indent, "<a\n\n>b", "<\ta\n\n>b");
    }

    #[test]
    fn whole_lines_move() {
        does(Op::Duplicate, "a\nb|b\nc", "a\nbb\nb|b\nc");
        does(Op::Duplicate, "a|b", "ab\na|b");
        does(Op::MoveUp, "a\r\nb|b\nc", "b|b\r\na\nc");
        does(Op::MoveUp, "a\nbb\nc|c", "a\nc|c\nbb");
        does(Op::MoveUp, "a|\nb", "a|\nb");
        does(Op::MoveDown, "a|a\nbbb\nc", "bbb\na|a\nc");
        does(Op::MoveDown, "x\na|a\nbbb", "x\nbbb\na|a");
        does(Op::MoveDown, "x\na|a", "x\na|a");
        does(Op::DeleteLines, "a\nb<b\nc>c\nd", "a\n|d");
        does(Op::AddLine(true), "a|a\nb", "aa\n|\nb");
        does(Op::AddLine(false), "x\na|a", "x\n|\naa");
    }

    #[test]
    fn lines_are_sorted_and_line_breaks_stay_where_they_are() {
        does(Op::Sort(Sort::Text, false), "|b\r\na\nC", "|C\r\na\nb");
        does(Op::Sort(Sort::Letters, false), "|b\r\na\nC", "|a\r\nb\nC");
        does(
            Op::Sort(Sort::Integers, false),
            "|10\n9\nx\n-3\n-20\n009",
            "|x\n-20\n-3\n9\n009\n10",
        );
        does(
            Op::Sort(Sort::Decimals, true),
            "|1.5\n1,25\n-0.5\n12",
            "|12\n1.5\n1,25\n-0.5",
        );
        does(Op::Sort(Sort::Length, false), "|ccc\na\nbb", "|a\nbb\nccc");
        does(Op::Reverse, "x\n<a\nb\n>c", "x\n<b\na\n>c");
        does(Op::Unique(false), "|a\nb\na", "|a\nb");
        does(Op::Unique(true), "|a\na\nb\na\n", "|a\nb\na\n");
    }

    #[test]
    fn lines_are_joined_and_split() {
        does(Op::Join, "<a\nb \n c>\nd", "<a b  c>\nd");
        does(Op::Join, "x\na|\nb\nc", "x\na| b\nc");
        does(Op::BreaksToSpaces, "<a\nb>", "<a b>");
        does(Op::Split(1), "ab\nc|d", "ab\nc\n|d");
        does(
            Op::Split(5),
            "<one two threefour\nx>",
            "<one\ntwo\nthree\nfour\nx>",
        );
        does(Op::RemoveEmpty(false), "|a\n\n \nb", "|a\n \nb");
        does(Op::RemoveEmpty(true), "|a\n\n \nb", "|a\nb");
    }

    #[test]
    fn blanks_change() {
        does(Op::Trim(Trim::End), "| a \t\n  \nb", "| a\n\nb");
        does(Op::Trim(Trim::Start), "| a \t\n  \nb", "|a \t\n\nb");
        does(Op::Trim(Trim::Both), "| a \t\n  \nb", "|a\n\nb");
        does(Op::TabsToSpaces, "|\ta\tb \tc", "|    a   b   c");
        does(Op::SpacesToTabs(false), "|     a   b c", "|\t a\t b c");
        does(Op::SpacesToTabs(true), "|    a   b", "|\ta   b");
    }

    #[test]
    fn comments_come_and_go() {
        let toggle = Op::Comment(Comment::Toggle, "#");
        does(toggle.clone(), "<a\n\n  b>", "<# a\n\n  # b>");
        does(toggle.clone(), "<# a\n\n  #b>", "<a\n\n  b>");
        does(toggle, "<# a\nb>", "<# # a\n# b>");
        let toggle = Op::Comment(Comment::Toggle, "rem");
        does(toggle.clone(), "<REM a\nrem>", "<a\n>");
        does(toggle, "<remove a>", "<rem remove a>");
        does(
            Op::Block(true, "<!--", "-->").clone(),
            "x|",
            "<!--x|-->".replace("|-->", "-->|").as_str(),
        );
        let away = Op::Block(false, "/*", "*/");
        does(away, "a < /* b */ >c", "a <  b  >c");
    }

    #[test]
    fn json_is_laid_out() {
        let json = || Op::Format(Style::Json);
        does(
            json(),
            "{\"é\":1,|\"b\":2}",
            "{\n\t\"é\": 1,\n\t|\"b\": 2\n}",
        );
        does(json(), "|\n [ ] \n\n", "|[]\n");
        does(
            json(),
            "x\n  y = < {\"a\":1}\n>;",
            "x\n  y = < {\n  \t\"a\": 1\n  }\n>;",
        );

        let small = || Op::Format(Style::Small);
        does(small(), "{ \"a\" : [ 1,| 2 ] }\n", "{\"a\":[1,|2]}\n");
        does(small(), "[ 1, // é\n 2 ]|\n", "[1,2]|\n");
        let fails = |op: Op, text: &str| try_in(Encoding::Utf8, &op, text).unwrap_err();
        assert_eq!(
            fails(json(), "[1|"),
            "line 1, column 3: a closing bracket is missing"
        );
        assert_eq!(
            fails(json(), "x\n<[1>"),
            "in the selection, line 1, column 3: a closing bracket is missing"
        );
        assert_eq!(fails(json(), "[|1|]"), "Format takes one selection");
    }

    #[cfg(windows)]
    #[test]
    fn a_program_lays_out_a_text() {
        // It keeps the lines with an x.
        let config = std::env::temp_dir().join("none.json");
        let op =
            |line: &str| Op::Format(Style::Tool(Tool::parse(line, "text.ts", &config).unwrap()));
        let some = || op("findstr x");
        does(some(), "ax\nb\nc|x\ndx", "ax\nc|x\ndx\n");
        does(some(), "ax\nxx|", "ax\nxx|\n");
        does(some(), "a|x\nb\ncx\n", "a|x\ncx\n");
        does(some(), "ax\nb|b\ncx\n", "ax\nc|x\n");
        does(some(), "a\n<b\ncx\n>d", "a\n<cx\n>d");
        let fails = |op: Op, text: &str| try_in(Encoding::Utf8, &op, text).unwrap_err();
        let why = "select whole lines that are not indented, or nothing";
        assert_eq!(fails(some(), "a<x>"), why);
        assert_eq!(fails(some(), "a\n< x>"), why);
        assert_eq!(fails(some(), "a|"), "findstr: it failed with the code 1");
    }

    #[test]
    fn columns_are_filled() {
        let number = |start, step, base, digits, zeros| {
            Op::Fill(Fill::Number {
                start,
                step,
                base,
                digits,
                zeros,
            })
        };
        does(
            number(8, 1, 10, 2, true),
            "a|b\n\nabc\n",
            "a08|b\n 09\na10bc\n",
        );
        does(number(-1, 1, 10, 3, false), "<a\nb>", "<\u{20}-1a\n  0b>");
        does(number(10, 6, 16, 0, true), "a|\nb|\nc|", "aA|\nb10|\nc16|");
        does(
            Op::Fill(Fill::Text("x".into())),
            "\ta|\n     b",
            "\tax|\n     xb",
        );
        does(Op::Fill(Fill::Text("x".into())), "|", "x|");
        let rows = Op::Column(vec!["1".into(), "2".into(), "3".into()]);
        does(rows.clone(), "ab|c\nd", "ab1|c\nd 2\n  3");
        does(rows, "a|\n", "a1|\n 2\n 3");
        let least = Fill::Number {
            start: i64::MIN,
            step: -1,
            base: 10,
            digits: 0,
            zeros: false,
        };
        assert_eq!(least.text(1), "-9223372036854775809");
    }

    #[test]
    fn matches_are_replaced_in_one_step() {
        let query = Query {
            text: "a".into(),
            case: true,
            ..Default::default()
        };
        let finder = Arc::new(Finder::new(&query).unwrap());
        let replace = |selected, one| Op::Replace {
            finder: finder.clone(),
            with: Template::Plain("bb".into()),
            selected,
            one,
        };
        does(replace(false, false), "|a xa", "|bb xbb");
        does(replace(true, false), "a <xa >a", "a <xbb >a");
        does(replace(true, true), "a <a>a", "a <bb>a");
        does(replace(true, true), "a <x>a", "a <x>a");
        let none = Op::Replace {
            finder: Arc::new(
                Finder::new(&Query {
                    mode: Mode::Regex,
                    ..query
                })
                .unwrap(),
            ),
            with: Template::Plain("日".into()),
            selected: false,
            one: false,
        };
        let refused = try_in(Encoding::Windows1252, &none, "|a").unwrap_err();
        assert!(refused.contains('日'));
    }

    #[test]
    fn bytes_are_filled_and_read_from_files() {
        let start: Vec<u8> = (0..100).collect();
        let folder = crate::testing::temp_root().join("put");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("part.bin");
        std::fs::write(&file, b"part").unwrap();
        let setup = Setup {
            encoding: Encoding::Utf16Le,
            start: 0,
            line_break: "\n",
            tab: 4,
            spaces: true,
        };
        let put = |from: Supply, over, range: Range<u64>| {
            let source = Arc::new(Memory(start.clone()));
            let pager = Pager::new(source, Cache::new(1 << 20), Host::silent()).unwrap();
            let mut doc = Document::new(pager);
            let sel = Sel {
                anchor: range.start,
                caret: range.end,
                pad: 0,
            };
            let op = Op::Put(from, over);
            let done = run(&doc.snapshot(), setup, &op, &[sel], &Progress::default())?;
            let sel = done.sels[0].range();
            doc.replace(done.edits, Kind::Alone, ((0, 0), (0, 0)));
            Ok::<_, String>((all(&doc.snapshot()), sel))
        };
        let fill = |len| Supply::Fill(vec![1, 2, 3], len);
        let (new, sel) = put(fill(5), true, 90..90).unwrap();
        assert_eq!(
            (new.len(), &new[89..96], sel),
            (100, &[89, 1, 2, 3, 1, 2, 95][..], 90..95)
        );
        let (new, _) = put(fill(4), false, 10..12).unwrap();
        assert_eq!((new.len(), &new[9..15]), (102, &[9, 1, 2, 3, 1, 12][..]));
        assert!(put(fill(11), true, 90..90).is_err());
        assert!(put(fill(tuning::get().most_filled + 1), false, 0..0).is_err());
        // More than one block, and the pattern goes on where one ends.
        let (new, _) = put(fill(9_000_001), false, 0..0).unwrap();
        let right = |(i, byte): (usize, &u8)| usize::from(*byte) == i % 3 + 1;
        assert!(new[..9_000_001].iter().enumerate().all(right) && new.len() == 9_000_101);
        let (new, _) = put(Supply::File(file.clone()), false, 0..100).unwrap();
        assert_eq!(new, b"part");
        assert!(put(Supply::File(folder.join("none")), false, 0..0).is_err());
    }

    #[test]
    fn very_many_edits_become_fewer() {
        let text = format!("|{}", "a-".repeat(300_000));
        let query = Query {
            text: "a".into(),
            ..Default::default()
        };
        let op = Op::Replace {
            finder: Arc::new(Finder::new(&query).unwrap()),
            with: Template::Plain("xy".into()),
            selected: false,
            one: false,
        };
        let new = try_in(Encoding::Utf8, &op, &text).unwrap();
        assert!(new[1..] == "xy-".repeat(300_000));
    }

    #[test]
    fn malformed_bytes_stay() {
        let bytes = b"b\xFF \r\na\xC3\n".to_vec();
        let pager =
            Pager::new(Arc::new(Memory(bytes)), Cache::new(1 << 20), Host::silent()).unwrap();
        let mut doc = Document::new(pager);
        let setup = Setup {
            encoding: Encoding::Utf8,
            start: 0,
            line_break: "\n",
            tab: 4,
            spaces: true,
        };
        for op in [Op::Sort(Sort::Text, false), Op::Trim(Trim::End), Op::Indent] {
            let sel = Sel {
                anchor: 0,
                caret: doc.snapshot().len(),
                pad: 0,
            };
            let done = run(&doc.snapshot(), setup, &op, &[sel], &Progress::default()).unwrap();
            doc.replace(done.edits, Kind::Alone, ((0, 0), (0, 0)));
        }
        assert_eq!(all(&doc.snapshot()), b"    a\xC3\r\n    b\xFF\n");
    }
}
