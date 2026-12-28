//! Finds the colors of what is on screen, on a thread of its own. It goes on
//! from the nearest line whose [`State`] is known; those are noted on the
//! way. Until a result comes, the last one is shown, moved with the edits.

use std::fmt;
use std::io;
use std::ops::Range;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

use crate::document::Change;
use crate::encoding::{Encoding, decode};
use crate::lines::breaks;
use crate::pages::Host;
use crate::source::Source;
use crate::syntax::{self, Kind, Span, State};

const BLOCK: usize = 64 * 1024;
/// A state is noted about this often.
const POINT: u64 = 32 * 1024;
/// What is colored before and after the rows, so that scrolling has it.
const MARGIN: u64 = 16 * 1024;
/// A longer line stays plain.
const MOST_LINE: usize = 32 * 1024;
/// Above this, what a line starts in is guessed at first, ...
const SOON: u64 = 1024 * 1024;
/// ... and above this it is only guessed.
const MOST: u64 = 64 * 1024 * 1024;

pub type Color = (Range<u64>, Kind);

struct Found {
    range: Range<u64>,
    colors: Vec<Color>,
    /// Of an older revision.
    stale: bool,
}

struct Inner {
    source: Arc<dyn Source>,
    /// Goes up with every edit.
    revision: u64,
    /// Starts of lines and what they start in, in order.
    points: Vec<(u64, State)>,
    wanted: Option<Range<u64>>,
    /// What the thread works on.
    doing: Option<Range<u64>>,
    found: Option<Found>,
    closed: bool,
}

struct Shared {
    encoding: Encoding,
    language: &'static str,
    /// After the byte-order mark.
    start: u64,
    inner: Mutex<Inner>,
    work: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Highlighter {
    shared: Arc<Shared>,
}

impl fmt::Debug for Highlighter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let language = self.shared.language;
        f.debug_tuple("Highlighter").field(&language).finish()
    }
}

impl Highlighter {
    pub fn start(
        source: Arc<dyn Source>,
        encoding: Encoding,
        start: u64,
        language: &'static str,
        host: Host,
    ) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            encoding,
            language,
            start,
            inner: Mutex::new(Inner {
                source,
                revision: 0,
                points: vec![(start, State::Plain)],
                wanted: None,
                doing: None,
                found: None,
                closed: false,
            }),
            work: Condvar::new(),
        });
        let theirs = shared.clone();
        let builder = thread::Builder::new().name("colors".into());
        builder.spawn(move || serve(&theirs, &host))?;
        Ok(Self { shared })
    }

    /// Goes on with another revision.
    pub fn edit(&self, source: Arc<dyn Source>, changes: &[Change]) {
        let mut inner = self.shared.lock();
        inner.source = source;
        inner.revision += 1;
        let first = changes.iter().map(|change| change.at).min();
        let keep = first.unwrap_or(u64::MAX);
        let start = self.shared.start;
        inner.points.retain(|&(at, _)| at == start || at < keep);
        if let Some(found) = &mut inner.found {
            // Many at once are not worth it; the result is there soon.
            if changes.len() > 100 {
                found.colors.clear();
            }
            for change in changes.iter().take(100) {
                let moved = |range: &mut Range<u64>| {
                    *range = change.moved(range.start)..change.moved(range.end);
                };
                moved(&mut found.range);
                for (range, _) in &mut found.colors {
                    moved(range);
                }
            }
            found.stale |= !changes.is_empty();
        }
        // That is for nothing now.
        if inner.wanted.is_none() && inner.doing.is_some() {
            inner.wanted = inner.doing.clone();
            self.shared.work.notify_one();
        }
    }

    /// The colors in this range as far as they are known. The host is woken
    /// when there are better ones.
    pub fn colors(&self, range: Range<u64>) -> Vec<Color> {
        let mut inner = self.shared.lock();
        let len = inner.source.len();
        let near = range
            .start
            .saturating_sub(MARGIN / 4)
            .max(self.shared.start)..(range.end + MARGIN / 4).min(len);
        let covers = |found: &Found| {
            !found.stale && found.range.start <= near.start && found.range.end >= near.end
        };
        if !inner.found.as_ref().is_some_and(covers) && inner.wanted.as_ref() != Some(&range) {
            inner.wanted = Some(range.clone());
            self.shared.work.notify_one();
        }
        let colors = inner.found.iter().flat_map(|found| &found.colors);
        let seen = |(one, _): &&Color| one.end > range.start && one.start < range.end;
        colors.filter(seen).cloned().collect()
    }
}

impl Drop for Highlighter {
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.work.notify_one();
    }
}

fn serve(shared: &Shared, host: &Host) {
    loop {
        let mut inner = shared.lock();
        let range = loop {
            if inner.closed {
                return;
            }
            match inner.wanted.take() {
                Some(range) => break inner.doing.insert(range).clone(),
                None => {
                    let waited = shared.work.wait(inner);
                    inner = waited.unwrap_or_else(PoisonError::into_inner);
                }
            }
        };
        let (source, revision) = (inner.source.clone(), inner.revision);
        let from = range.start.saturating_sub(MARGIN).max(shared.start);
        let range = from..(range.end + MARGIN).min(source.len());
        let known = inner.points.partition_point(|&(at, _)| at <= from);
        let known = inner.points[known.saturating_sub(1)];
        drop(inner);
        let work = Work {
            shared,
            source: &*source,
            revision,
            range,
        };
        let publish = |colors| {
            let mut inner = shared.lock();
            if inner.revision == revision {
                inner.found = Some(Found {
                    range: work.range.clone(),
                    colors,
                    stale: false,
                });
                drop(inner);
                (host.wake)();
            }
        };
        let far = from - known.0;
        if far > SOON {
            let near = (from.saturating_sub(MARGIN), State::Plain);
            publish(work.run(near, false).unwrap_or_default());
        }
        if far <= MOST
            && let Some(colors) = work.run(known, true)
        {
            publish(colors);
        }
        shared.lock().doing = None;
    }
}

struct Work<'a> {
    shared: &'a Shared,
    source: &'a dyn Source,
    revision: u64,
    range: Range<u64>,
}

impl Work<'_> {
    /// Goes from a place to the end of the range. Without `exact` the place
    /// is within a line. `None` when something else is wanted by now.
    fn run(&self, (from, mut state): (u64, State), exact: bool) -> Option<Vec<Color>> {
        let encoding = self.shared.encoding;
        let unit = encoding.unit();
        let len = self.source.len();
        // Of UTF-16, only whole units.
        let mut at = from - (from - self.shared.start.min(from)) % unit as u64;
        let mut noted = at;
        // A part of a line is not colored.
        let mut plain = !exact;
        let mut colors = Vec::new();
        let mut buf: Vec<u8> = Vec::new();
        let (mut chars, mut places, mut spans) = (Vec::new(), Vec::new(), Vec::new());
        while at < self.range.end {
            let old = buf.len();
            let next = at + old as u64;
            let count = (len - next).min(BLOCK as u64) as usize;
            buf.resize(old + count, 0);
            match self.source.read_at(next, &mut buf[old..]) {
                Ok(n) if n == count => {}
                // The rest stays plain; the view tells what is wrong.
                _ => return Some(colors),
            }
            let end = next + count as u64 == len;
            let limit = if end {
                buf.len()
            } else {
                buf.len().saturating_sub(unit)
            };
            let mut done = 0;
            let mut points = Vec::new();
            let limit = limit - limit % unit;
            let ends = breaks(encoding, &buf, limit).chain(end.then_some(buf.len()));
            for stop in ends {
                let line = &buf[done..stop];
                let start = at + done as u64;
                if !plain && line.len() <= MOST_LINE {
                    decode_line(encoding, line, &mut chars, &mut places);
                    spans.clear();
                    state = syntax::line(self.shared.language, state, &chars, &mut spans);
                    if at + stop as u64 > self.range.start {
                        let place = |(range, kind): &Span| {
                            let (from, to) = (places[range.start], places[range.end]);
                            (start + from as u64..start + to as u64, *kind)
                        };
                        colors.extend(spans.iter().map(place));
                    }
                }
                plain = false;
                done = stop;
                let next = at + stop as u64;
                if next >= noted + POINT && next < len {
                    points.push((next, state));
                    noted = next;
                }
                if next >= self.range.end {
                    break;
                }
            }
            buf.drain(..done);
            at += done as u64;
            // The start of a line that is too long.
            if buf.len() > MOST_LINE {
                let gone = buf.len() - buf.len() % unit - unit;
                buf.drain(..gone);
                at += gone as u64;
                plain = true;
            }
            let mut inner = self.shared.lock();
            if inner.closed || inner.revision != self.revision {
                return None;
            }
            if exact {
                for point in points {
                    let place = inner.points.partition_point(|&(at, _)| at < point.0);
                    if inner.points.get(place).is_none_or(|&(at, _)| at != point.0) {
                        inner.points.insert(place, point);
                    }
                }
            }
            if inner.wanted.is_some() && at < self.range.start {
                return None;
            }
            if end && buf.len() < unit || at >= len {
                break;
            }
        }
        Some(colors)
    }
}

/// The characters of a line without its end, and where each starts; one more
/// place is the end.
fn decode_line(encoding: Encoding, bytes: &[u8], chars: &mut Vec<char>, places: &mut Vec<usize>) {
    chars.clear();
    places.clear();
    let mut at = 0;
    while at < bytes.len() {
        let (c, count) = decode(encoding, bytes, at, true).unwrap_or(('\u{FFFD}', encoding.unit()));
        if c == '\n' || c == '\r' {
            break;
        }
        chars.push(c);
        places.push(at);
        at += count.max(1);
    }
    places.push(at.min(bytes.len()));
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;

    use super::*;
    use crate::encoding::encode;
    use crate::source::Memory;

    fn start(
        bytes: Vec<u8>,
        encoding: Encoding,
        language: &'static str,
    ) -> (Highlighter, Receiver<()>) {
        let (send, woken) = channel();
        let host = Host {
            wake: Arc::new(move || {
                let _ = send.send(());
            }),
            ..Host::silent()
        };
        let source = Arc::new(Memory(bytes));
        let one = Highlighter::start(source, encoding, 0, language, host).unwrap();
        (one, woken)
    }

    /// Asks until this is the answer.
    fn until(one: &Highlighter, woken: &Receiver<()>, range: Range<u64>, want: &[Color]) {
        loop {
            let colors = one.colors(range.clone());
            if colors == want {
                return;
            }
            let more = woken.recv_timeout(Duration::from_secs(5));
            assert!(more.is_ok(), "{colors:?}, wanted {want:?}");
        }
    }

    #[test]
    fn a_comment_far_above_is_known() {
        // The guess comes first, and then what is right.
        let mut text = String::from("<!--\n");
        while text.len() < 3 * SOON as usize {
            text += "one <b>\n";
        }
        let at = text.len() as u64;
        text += "x --><i>\n";
        let (one, woken) = start(text.clone().into_bytes(), Encoding::Utf8, "XML");
        let want = [
            (at..at + 5, Kind::Comment),
            (at + 5..at + 7, Kind::Tag),
            (at + 7..at + 8, Kind::Tag),
        ];
        until(&one, &woken, at..at + 9, &want);
        // Without its start it is none. The old colors stay meanwhile.
        text.replace_range(0..1, "");
        let change = Change {
            at: 0,
            removed: 1,
            inserted: 0,
        };
        one.edit(Arc::new(Memory(text.into_bytes())), &[change]);
        assert_eq!(
            one.colors(at - 1..at + 8)[0],
            (at - 1..at + 4, Kind::Comment)
        );
        let want = [(at + 4..at + 6, Kind::Tag), (at + 6..at + 7, Kind::Tag)];
        until(&one, &woken, at - 1..at + 8, &want);
    }

    #[test]
    fn a_line_without_an_end_stays_plain() {
        let mut text = vec![b'"'; 5 * BLOCK];
        text.extend(b"\n[1]\n");
        let at = 5 * BLOCK as u64;
        let (one, woken) = start(text, Encoding::Utf8, "JSON");
        until(
            &one,
            &woken,
            at - 9..at + 5,
            &[(at + 2..at + 3, Kind::Constant)],
        );
    }

    #[test]
    fn places_are_bytes_in_every_encoding() {
        for encoding in [Encoding::Utf8, Encoding::Utf16Le, Encoding::Windows1251] {
            let bytes = encode(encoding, "я=\"д\"\r\nб=1").unwrap();
            let size = |text: &str| encode(encoding, text).unwrap().len() as u64;
            let len = bytes.len() as u64;
            let (one, woken) = start(bytes, encoding, "TOML");
            let (key, second) = (size("я="), size("я=\"д\"\r\n"));
            let want = [
                (0..size("я"), Kind::Variable),
                (key..key + size("\"д\""), Kind::String),
                (second..second + size("б"), Kind::Variable),
                (len - size("1")..len, Kind::Constant),
            ];
            until(&one, &woken, 0..len, &want);
        }
    }
}
