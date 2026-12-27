//! Writes a whole document in another encoding or with other line breaks.
//! First it only looks: how long that will be, and what the other encoding
//! lacks. Nothing is replaced by something that looks like it; as long as
//! there is a character that cannot be written, nothing is converted.

use std::io;
use std::ops::Range;
use std::sync::atomic::Ordering;

use crate::document::Snapshot;
use crate::encoding::{Encoding, decode, encode, put};
use crate::pieces::{ADDED, Piece};
use crate::source::{Progress, Source};

/// Read at once. Tests cross the edges often.
const CHUNK: usize = if cfg!(test) { 4096 } else { 1024 * 1024 };
/// Problems that are told one by one.
const TOLD: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    pub from: Encoding,
    pub to: Encoding,
    /// The result has a byte-order mark.
    pub mark: bool,
    /// All line breaks become this one.
    pub breaks: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub offset: u64,
    /// What the other encoding lacks, or `None` where the bytes are none of a
    /// character.
    pub lacks: Option<char>,
    pub bytes: Vec<u8>,
}

/// What a conversion would do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Preview {
    pub invalid: u64,
    pub lacking: u64,
    pub first: Vec<Problem>,
    /// The length afterwards.
    pub len: u64,
    /// Bytes after the byte-order mark become others.
    pub changed: bool,
    /// The byte-order mark comes or goes.
    pub marked: bool,
}

/// A converted document that can take the place of the one it was made from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rewrite {
    pub revision: u64,
    pub range: Range<u64>,
    pub parts: Vec<Piece>,
    pub plan: Plan,
    /// Old offsets and what became of them.
    pub places: Vec<(u64, u64)>,
}

fn head(source: &dyn Source, encoding: Encoding) -> io::Result<u64> {
    let mark = encoding.bom();
    let mut head = vec![0; mark.len()];
    let count = source.read_at(0, &mut head)?;
    let there = !mark.is_empty() && head[..count] == *mark;
    Ok(if there { mark.len() as u64 } else { 0 })
}

/// Bytes at the start that both encodings have as they are, line breaks and
/// other controls not among them.
fn plain(bytes: &[u8]) -> usize {
    let end = bytes.iter().position(|b| !(0x20..0x7F).contains(b));
    end.unwrap_or(bytes.len())
}

/// Hands all of it to `write`, in parts.
fn walk(
    source: &dyn Source,
    plan: &Plan,
    progress: &Progress,
    places: &mut [(u64, u64)],
    mut write: impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<Preview> {
    let mut found = Preview::default();
    let start = head(source, plan.from)?;
    let mark = if plan.mark { plan.to.bom() } else { &[] };
    found.marked = mark.len() as u64 != start || (start > 0 && plan.from != plan.to);
    found.len = mark.len() as u64;
    write(mark)?;
    places.sort_unstable();
    for place in places.iter_mut().filter(|place| place.0 < start) {
        place.1 = 0;
    }
    let mut next = places.partition_point(|place| place.0 < start);
    let same = plan.from == plan.to;
    let quick = plan.from.unit() == 1 && plan.to.unit() == 1;
    let breaks = plan.breaks.map(|text| encode(plan.to, text));
    let breaks = breaks.transpose().unwrap_or_default();
    let (mut bytes, mut at) = (Vec::new(), start);
    let mut out = Vec::with_capacity(CHUNK + CHUNK / 2);
    loop {
        if progress.cancel.load(Ordering::Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let from = at + bytes.len() as u64;
        let count = (source.len() - from).min(CHUNK as u64) as usize;
        let old = bytes.len();
        bytes.resize(old + count, 0);
        if source.read_at(from, &mut bytes[old..])? < count {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let eof = from + count as u64 == source.len();
        let mut pos = 0;
        out.clear();
        loop {
            let run = if quick { plain(&bytes[pos..]) } else { 0 };
            if run > 0 {
                out.extend_from_slice(&bytes[pos..pos + run]);
            }
            let (now, written) = (at + pos as u64, out.len() - run);
            pos += run;
            while let Some(place) = places.get_mut(next).filter(|p| p.0 < now + run as u64) {
                place.1 = found.len + written as u64 + (place.0 - now);
                next += 1;
            }
            let Some((c, mut n)) = decode(plan.from, &bytes, pos, eof) else {
                break;
            };
            let raw = pos;
            let mut is_break = false;
            if breaks.is_some() && matches!(c, '\r' | '\n') {
                is_break = true;
                if c == '\r' {
                    match decode(plan.from, &bytes, pos + n, eof) {
                        Some(('\n', more)) => n += more,
                        None if !eof => break,
                        _ => {}
                    }
                }
            }
            pos += n;
            while let Some(place) = places.get_mut(next).filter(|p| p.0 < at + pos as u64) {
                place.1 = found.len + out.len() as u64;
                next += 1;
            }
            let raw_bytes = &bytes[raw..pos];
            if let (true, Some(breaks)) = (is_break, &breaks) {
                out.extend_from_slice(breaks);
                continue;
            }
            if same {
                out.extend_from_slice(raw_bytes);
                continue;
            }
            // U+FFFD can also be a character of the text.
            let invalid = c == '\u{FFFD}'
                && !encode(plan.from, "\u{FFFD}").is_ok_and(|known| known == raw_bytes);
            if !invalid && put(plan.to, c, &mut out) {
                continue;
            }
            if invalid {
                found.invalid += 1;
            } else {
                found.lacking += 1;
            }
            if found.first.len() < TOLD {
                found.first.push(Problem {
                    offset: at + raw as u64,
                    lacks: (!invalid).then_some(c),
                    bytes: raw_bytes.to_vec(),
                });
            }
        }
        found.changed |= out != bytes[..pos];
        write(&out)?;
        found.len += out.len() as u64;
        bytes.drain(..pos);
        at += pos as u64;
        progress.done.store(at, Ordering::Relaxed);
        if eof {
            break;
        }
    }
    for place in &mut places[next..] {
        place.1 = found.len;
    }
    Ok(found)
}

/// Says what a conversion would do. Reads everything, so it can take long.
pub fn preview(source: &dyn Source, plan: &Plan, progress: &Progress) -> io::Result<Preview> {
    walk(source, plan, progress, &mut [], |_| Ok(()))
}

/// Converts a revision. `places` are offsets whose new place is wanted.
pub fn rewrite(
    snapshot: &Snapshot,
    revision: u64,
    plan: Plan,
    seen: &Preview,
    places: &[u64],
    progress: &Progress,
) -> io::Result<Rewrite> {
    if seen.invalid + seen.lacking > 0 {
        return Err(io::Error::other("some characters cannot be converted"));
    }
    let mut parts: Vec<Piece> = Vec::new();
    let mut add = |bytes: &[u8]| {
        if bytes.is_empty() {
            return Ok(());
        }
        let start = ADDED + snapshot.added().append(bytes)?;
        let len = bytes.len() as u64;
        match parts.last_mut() {
            Some(last) if last.start + last.len == start => last.len += len,
            _ => parts.push(Piece { start, len }),
        }
        Ok(())
    };
    let mut places: Vec<_> = places.iter().map(|&place| (place, 0)).collect();
    places.sort_unstable();
    let range = if seen.changed {
        walk(snapshot, &plan, progress, &mut places, &mut add)?;
        0..snapshot.len()
    } else {
        // The mark is all that changes.
        let old = head(snapshot, plan.from)?;
        let mark = if plan.mark { plan.to.bom() } else { &[] };
        add(mark)?;
        for place in &mut places {
            place.1 = place.0.saturating_sub(old) + mark.len() as u64;
        }
        0..old
    };
    Ok(Rewrite {
        revision,
        range,
        parts,
        plan,
        places,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoding::text;
    use crate::source::Memory;

    fn plan(from: Encoding, to: Encoding, mark: bool) -> Plan {
        Plan {
            from,
            to,
            mark,
            breaks: None,
        }
    }

    fn convert(bytes: &[u8], plan: &Plan, places: &mut [(u64, u64)]) -> (Vec<u8>, Preview) {
        let mut out = Vec::new();
        let source = Memory(bytes.to_vec());
        let add = |part: &[u8]| {
            out.extend_from_slice(part);
            Ok(())
        };
        let found = walk(&source, plan, &Progress::default(), places, add).unwrap();
        assert_eq!(found.len, out.len() as u64);
        assert_eq!(preview(&source, plan, &Progress::default()).unwrap(), found);
        (out, found)
    }

    #[test]
    fn text_survives_a_way_there_and_back() {
        // Combining marks, right-to-left text and characters of two units, at
        // all places around the edges of the parts.
        let word = "e\u{301} שלום 😀 日本\r\n";
        let all = [Encoding::Utf8, Encoding::Utf16Le, Encoding::Utf16Be];
        for extra in 0..4 {
            let mut start = "x".repeat(CHUNK - 20 + extra);
            start.push_str(&word.repeat(3));
            for from in all {
                for to in all.into_iter().chain([Encoding::Gb18030]) {
                    let bytes = encode(from, &start).unwrap();
                    let (there, found) = convert(&bytes, &plan(from, to, false), &mut []);
                    assert_eq!((found.invalid, found.lacking), (0, 0));
                    assert_eq!(text(to, &there), start);
                    let (back, _) = convert(&there, &plan(to, from, false), &mut []);
                    assert_eq!(back, bytes, "{from:?} {to:?}");
                }
            }
        }
    }

    #[test]
    fn marks_come_and_go() {
        let (utf8, utf16) = (Encoding::Utf8, Encoding::Utf16Le);
        let (out, found) = convert(b"\xEF\xBB\xBFab", &plan(utf8, utf16, true), &mut []);
        assert_eq!(out, b"\xFF\xFEa\0b\0");
        assert!(found.marked && found.changed);
        let (out, found) = convert(b"ab", &plan(utf8, utf8, true), &mut []);
        assert_eq!(out, b"\xEF\xBB\xBFab");
        assert!(found.marked && !found.changed);
        // Nothing but a mark, and nothing at all.
        let (out, _) = convert(b"\xFF\xFE", &plan(utf16, utf8, false), &mut []);
        assert_eq!(out, b"");
        let (out, found) = convert(b"", &plan(utf8, Encoding::Windows1252, false), &mut []);
        assert!(out.is_empty() && !found.marked && !found.changed);
    }

    #[test]
    fn what_cannot_be_converted_is_told_with_its_place() {
        let bytes = "aЖ\u{FFFD}\u{301}".as_bytes();
        let bytes = [bytes, b"\xFF"].concat();
        let plan = plan(Encoding::Utf8, Encoding::Windows1251, false);
        let (_, found) = convert(&bytes, &plan, &mut []);
        assert_eq!((found.invalid, found.lacking), (1, 2));
        let told: Vec<_> = found.first.iter().map(|p| (p.offset, p.lacks)).collect();
        let want = [(3, Some('\u{FFFD}')), (6, Some('\u{301}')), (8, None)];
        assert_eq!(told, want);
    }

    #[test]
    fn line_breaks_change_and_nothing_else() {
        let encoding = Encoding::Utf8;
        let plan = Plan {
            breaks: Some("\r\n"),
            ..plan(encoding, encoding, true)
        };
        let old = b"\xEF\xBB\xBFa\n\xFF\r\r\nb\r";
        let mut places = [(3, 0), (5, 0), (8, 0), (9, 0), (99, 0)];
        let (out, found) = convert(old, &plan, &mut places);
        assert_eq!(out, b"\xEF\xBB\xBFa\r\n\xFF\r\n\r\nb\r\n");
        assert_eq!(
            (found.invalid, found.marked, found.changed),
            (0, false, true)
        );
        let new: Vec<u64> = places.iter().map(|place| place.1).collect();
        assert_eq!(new, [3, 6, 9, 11, 14]);
        // A CR LF on the edge of two parts is one.
        let mut long = vec![b'x'; CHUNK - 1];
        long.extend_from_slice(b"\r\nend");
        let (out, found) = convert(
            &long,
            &Plan {
                mark: false,
                ..plan
            },
            &mut [],
        );
        assert!(out == long && !found.changed);
    }
}
