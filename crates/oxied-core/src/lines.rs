//! Counts the lines of a file in the background, so that any offset has a
//! line number and any line an offset. Only the count of every block is kept:
//! 24 MB for 2 TiB. After an edit, only the blocks it touched are counted
//! again.
//!
//! A line ends with LF, CR or CRLF. The LF of a CRLF belongs to the line.

use std::fmt;
use std::io;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::document::Change;
use crate::encoding::Encoding;
use crate::metrics;
use crate::pages::Host;
use crate::source::Source;
use crate::tuning;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    At(u64),
    /// The scan has not come that far.
    Waiting,
    /// The file has only so many lines.
    TooFar(u64),
}

/// Not counted yet.
const UNKNOWN: u32 = u32::MAX;

#[derive(Debug, Clone, Copy)]
struct Block {
    len: u32,
    /// Line breaks in it.
    breaks: u32,
    /// Which kinds of them: a bit for each of [`Kinds`].
    kinds: u8,
}

/// Whether there are line breaks with CR LF, LF and CR.
pub type Kinds = [bool; 3];

struct State {
    source: Arc<dyn Source>,
    /// Goes up with every edit; counts of an older one are dropped.
    revision: u64,
    /// The first `covered` bytes.
    blocks: Vec<Block>,
    covered: u64,
    /// How many of them are not counted.
    holes: usize,
    /// How many of them have each kind of line break.
    seen: [usize; 3],
    error: Option<String>,
    closed: bool,
    /// Something was asked or edited that the thread has not looked at.
    news: bool,
    ask_line: Option<u64>,
    line: Option<(u64, u64)>,
    ask_offset: Option<u64>,
    offset: Option<(u64, Found)>,
}

fn tally(seen: &mut [usize; 3], kinds: u8, more: bool) {
    for (i, count) in seen.iter_mut().enumerate() {
        let one = usize::from(kinds >> i & 1);
        *count = if more { *count + one } else { *count - one };
    }
}

impl State {
    fn done(&self) -> bool {
        self.covered >= self.source.len()
    }

    /// The block that has this offset and where it starts, or the end.
    fn block_at(&self, offset: u64) -> (usize, u64) {
        let mut start = 0;
        for (index, block) in self.blocks.iter().enumerate() {
            let end = start + u64::from(block.len);
            if offset < end {
                return (index, start);
            }
            start = end;
        }
        (self.blocks.len(), start)
    }

    /// Replaces blocks by as many as this length needs, not counted.
    fn put(&mut self, from: usize, to: usize, len: u64) {
        let old = &self.blocks[from..to];
        self.holes -= old.iter().filter(|block| block.breaks == UNKNOWN).count();
        for block in old {
            tally(&mut self.seen, block.kinds, false);
        }
        let old_len: u64 = old.iter().map(|block| u64::from(block.len)).sum();
        self.covered = self.covered - old_len + len;
        let mut left = len;
        let mut new = Vec::new();
        while left > 0 {
            // A little more than usual is no reason for another block.
            let most = 2 * tuning::get().line_block as u64;
            let len = if left <= most {
                left
            } else {
                tuning::get().line_block as u64
            };
            new.push(Block {
                len: len as u32,
                breaks: UNKNOWN,
                kinds: 0,
            });
            left -= len;
        }
        self.holes += new.len();
        self.blocks.splice(from..to, new);
    }

    fn change(&mut self, change: Change, unit: u64) {
        let Change {
            at,
            removed,
            inserted,
        } = change;
        // Whether a CR counts depends on what follows it, which may be in the
        // next block.
        let (mut first, mut start) = self.block_at(at.min(self.covered));
        if first > 0 && at < start + unit {
            first -= 1;
            start -= u64::from(self.blocks[first].len);
        }
        if first == self.blocks.len() {
            return;
        }
        let odd = !removed.abs_diff(inserted).is_multiple_of(unit);
        if at + removed >= self.covered || odd {
            // The rest is counted anew, like what was never reached.
            self.put(first, self.blocks.len(), 0);
            return;
        }
        let (mut last, mut end) = (first, start);
        // The LF of a CR LF may be the start of the next one.
        let until = (at + removed + unit).max(start + 1);
        while end < until && last < self.blocks.len() {
            end += u64::from(self.blocks[last].len);
            last += 1;
        }
        self.put(first, last, end - start - removed + inserted);
    }
}

struct Shared {
    encoding: Encoding,
    state: Mutex<State>,
    work: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct LineIndex {
    shared: Arc<Shared>,
}

impl fmt::Debug for LineIndex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LineIndex")
            .field("scanned", &self.scanned())
            .finish()
    }
}

impl LineIndex {
    pub fn start(source: Arc<dyn Source>, encoding: Encoding, host: Host) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            encoding,
            state: Mutex::new(State {
                source,
                revision: 0,
                blocks: Vec::new(),
                covered: 0,
                holes: 0,
                seen: [0; 3],
                error: None,
                closed: false,
                news: false,
                ask_line: None,
                line: None,
                ask_offset: None,
                offset: None,
            }),
            work: Condvar::new(),
        });
        let theirs = shared.clone();
        thread::Builder::new().name("lines".into()).spawn(move || {
            (host.background)();
            serve(&theirs, &host);
        })?;
        Ok(Self { shared })
    }

    /// Goes on with another revision. The changes that led to it were made
    /// one after the other.
    pub fn edit(&self, source: Arc<dyn Source>, changes: &[Change]) {
        let mut state = self.shared.lock();
        state.source = source;
        state.revision += 1;
        for &change in changes {
            state.change(change, self.shared.encoding.unit() as u64);
        }
        state.error = None;
        (state.line, state.offset) = (None, None);
        (state.ask_line, state.ask_offset) = (None, None);
        state.news = true;
        self.shared.work.notify_one();
    }

    /// Bytes reached so far; all of them when it is done.
    pub fn scanned(&self) -> u64 {
        self.shared.lock().covered
    }

    pub fn done(&self) -> bool {
        self.shared.lock().done()
    }

    /// Whether everything is counted, edited parts too.
    pub fn settled(&self) -> bool {
        let state = self.shared.lock();
        state.done() && state.holes == 0
    }

    pub fn error(&self) -> Option<String> {
        self.shared.lock().error.clone()
    }

    /// The kinds of line breaks that were found so far.
    pub fn kinds(&self) -> Kinds {
        self.shared.lock().seen.map(|count| count > 0)
    }

    /// The number of the line with this offset, from 1. `None` until it was
    /// counted; the host is woken then.
    pub fn line_at(&self, offset: u64) -> Option<u64> {
        let mut state = self.shared.lock();
        if let Some((known, line)) = state.line
            && known == offset
        {
            return Some(line);
        }
        if state.ask_line != Some(offset) {
            state.ask_line = Some(offset);
            state.news = true;
            self.shared.work.notify_one();
        }
        None
    }

    /// Where this line starts, counted from 1. The host is woken when the
    /// answer is there.
    pub fn offset_of(&self, line: u64) -> Found {
        let mut state = self.shared.lock();
        if let Some((known, found)) = state.offset
            && known == line
        {
            return found;
        }
        if state.ask_offset != Some(line) {
            state.ask_offset = Some(line);
            state.news = true;
            self.shared.work.notify_one();
        }
        Found::Waiting
    }
}

impl Drop for LineIndex {
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.work.notify_one();
    }
}

/// The ends of the line breaks in `bytes[..limit]`, whose last unit may need
/// the unit after it: a CR counts only if no LF follows.
pub(crate) fn breaks(
    encoding: Encoding,
    bytes: &[u8],
    limit: usize,
) -> impl Iterator<Item = usize> + '_ {
    let unit = encoding.unit();
    (0..limit).step_by(unit).filter_map(move |at| {
        match encoding.unit_at(bytes, at)? {
            0x0A => {}
            0x0D if encoding.unit_at(bytes, at + unit) != Some(0x0A) => {}
            _ => return None,
        }
        Some(at + unit)
    })
}

/// How many line breaks are in `bytes[..limit]`, and which kinds of them.
/// `after_cr` when it follows a CR, so that a LF at its start is not alone.
fn count_kinds(encoding: Encoding, bytes: &[u8], limit: usize, after_cr: bool) -> (u64, u8) {
    let unit = encoding.unit();
    if unit == 1 {
        // Plain counting is several times as fast, and most files have no CR.
        let part = &bytes[..limit];
        let feeds = part.iter().filter(|&&b| b == b'\n').count();
        let returns = part.iter().filter(|&&b| b == b'\r').count();
        let inside = if returns == 0 {
            0
        } else {
            let pairs = part.iter().zip(part.iter().skip(1));
            pairs.filter(|&(&a, &b)| a == b'\r' && b == b'\n').count()
        };
        // The other half can be before or after this part.
        let first = after_cr && part.first() == Some(&b'\n');
        let last = part.last() == Some(&b'\r') && bytes.get(limit) == Some(&b'\n');
        let (first, last) = (usize::from(first), usize::from(last));
        let (pairs, alone) = (inside + first, returns - inside - last);
        let kinds = u8::from(pairs > 0) | u8::from(feeds > pairs) << 1 | u8::from(alone > 0) << 2;
        return ((feeds + alone) as u64, kinds);
    }
    let mut kinds = 0;
    let mut cr = after_cr;
    for at in (0..limit).step_by(unit) {
        let value = encoding.unit_at(bytes, at);
        kinds |= match value {
            Some(0x0A) if cr => 1,
            Some(0x0A) => 2,
            Some(0x0D) if encoding.unit_at(bytes, at + unit) != Some(0x0A) => 4,
            _ => 0,
        };
        cr = value == Some(0x0D);
        if kinds == 7 {
            break;
        }
    }
    (breaks(encoding, bytes, limit).count() as u64, kinds)
}

fn count_breaks(encoding: Encoding, bytes: &[u8], limit: usize) -> u64 {
    count_kinds(encoding, bytes, limit, false).0
}

/// Reads `count` bytes at `start` and one unit more, where there is one.
fn read(
    source: &dyn Source,
    unit: usize,
    start: u64,
    count: usize,
    buf: &mut Vec<u8>,
) -> Result<usize, String> {
    let left = source.len().saturating_sub(start);
    let count = left.min(count as u64) as usize;
    let more = left.min((count + unit) as u64) as usize;
    buf.resize(more, 0);
    match source.read_at(start, buf) {
        Ok(n) if n == more => Ok(count),
        Ok(_) => Err("the file is shorter than it was".into()),
        Err(error) => Err(error.to_string()),
    }
}

fn serve(shared: &Shared, host: &Host) {
    let mut buf = Vec::with_capacity(tuning::get().line_block + 2);
    let started = Instant::now();
    let mut told = started;
    let mut first = true;
    let unit = shared.encoding.unit();
    loop {
        let answered = answer(shared, &mut buf);
        if answered {
            (host.wake)();
        }
        let mut state = shared.lock();
        if state.closed {
            return;
        }
        // Holes first: they are what the user works on.
        let hole = (state.holes > 0).then(|| {
            let mut start = 0;
            let index = state.blocks.iter().position(|block| {
                let found = block.breaks == UNKNOWN;
                start += if found { 0 } else { u64::from(block.len) };
                found
            });
            (index, start)
        });
        let (index, start, count) = match hole {
            Some((Some(index), start)) => (Some(index), start, state.blocks[index].len as usize),
            _ if !state.done() => (None, state.covered, tuning::get().line_block),
            _ => (None, 0, 0),
        };
        if count == 0 || state.error.is_some() {
            if !state.news {
                drop(shared.work.wait(state));
            }
            continue;
        }
        let (source, revision) = (state.source.clone(), state.revision);
        drop(state);
        let read = read(&*source, unit, start, count, &mut buf);
        let counted = read.map(|n| {
            let mut before = [0; 2];
            let before = &mut before[..unit];
            let after_cr = start >= unit as u64
                && source.read_at(start - unit as u64, before).is_ok()
                && shared.encoding.unit_at(before, 0) == Some(0x0D);
            let (breaks, kinds) = count_kinds(shared.encoding, &buf, n, after_cr);
            (n, breaks, kinds)
        });
        state = shared.lock();
        if state.revision != revision {
            continue;
        }
        match (counted, index) {
            (Err(reason), _) => state.error = Some(reason),
            (Ok((_, breaks, kinds)), Some(index)) => {
                state.blocks[index].breaks = breaks as u32;
                state.blocks[index].kinds = kinds;
                tally(&mut state.seen, kinds, true);
                state.holes -= 1;
            }
            (Ok((n, breaks, kinds)), None) => {
                tally(&mut state.seen, kinds, true);
                state.blocks.push(Block {
                    len: n as u32,
                    breaks: breaks as u32,
                    kinds,
                });
                state.covered += n as u64;
            }
        }
        let done = state.done() && state.holes == 0 || state.error.is_some();
        if done && std::mem::take(&mut first) && metrics::enabled() {
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            let at = state.covered;
            metrics::log(format_args!("lines ms={ms:.0} bytes={at}"));
        }
        drop(state);
        if done || told.elapsed() >= Duration::from_millis(tuning::get().lines_tell) {
            told = Instant::now();
            (host.wake)();
        }
    }
}

/// Answers what can be answered by now.
fn answer(shared: &Shared, buf: &mut Vec<u8>) -> bool {
    let (ask_line, ask_offset, revision) = {
        let mut state = shared.lock();
        state.news = false;
        (state.ask_line, state.ask_offset, state.revision)
    };
    let mut answered = false;
    if let Some(offset) = ask_line
        && let Some(line) = count_to(shared, offset, buf)
    {
        let mut state = shared.lock();
        // Not if something else was asked meanwhile.
        if state.ask_line == Some(offset) && state.revision == revision {
            state.ask_line = None;
            state.line = Some((offset, line));
            answered = true;
        }
    }
    if let Some(line) = ask_offset {
        let found = find_line(shared, line, buf);
        let mut state = shared.lock();
        let still = state.ask_offset == Some(line) && state.revision == revision;
        if found != Found::Waiting && still {
            state.ask_offset = None;
            state.offset = Some((line, found));
            answered = true;
        }
    }
    answered
}

fn count_to(shared: &Shared, offset: u64, buf: &mut Vec<u8>) -> Option<u64> {
    let (source, start, before) = {
        let state = shared.lock();
        if offset > state.covered {
            return None;
        }
        let (index, start) = state.block_at(offset);
        let mut before = 0;
        for block in &state.blocks[..index] {
            if block.breaks == UNKNOWN {
                return None;
            }
            before += u64::from(block.breaks);
        }
        (state.source.clone(), start, before)
    };
    let limit = (offset - start) as usize;
    let n = read(&*source, shared.encoding.unit(), start, limit, buf).ok()?;
    Some(before + count_breaks(shared.encoding, buf, n) + 1)
}

fn find_line(shared: &Shared, line: u64, buf: &mut Vec<u8>) -> Found {
    let wanted = line.saturating_sub(1);
    if wanted == 0 {
        return Found::At(0);
    }
    let (mut start, mut before) = (0, 0);
    let (source, len) = {
        let state = shared.lock();
        let mut found = None;
        for block in &state.blocks {
            if block.breaks == UNKNOWN {
                if state.error.is_some() {
                    return Found::TooFar(before + 1);
                }
                return Found::Waiting;
            }
            if before + u64::from(block.breaks) >= wanted {
                found = Some(block.len as usize);
                break;
            }
            before += u64::from(block.breaks);
            start += u64::from(block.len);
        }
        match found {
            Some(len) => (state.source.clone(), len),
            None if state.done() || state.error.is_some() => return Found::TooFar(before + 1),
            None => return Found::Waiting,
        }
    };
    let Ok(n) = read(&*source, shared.encoding.unit(), start, len, buf) else {
        return Found::TooFar(before + 1);
    };
    let nth = (wanted - before - 1) as usize;
    match breaks(shared.encoding, buf, n).nth(nth) {
        Some(end) => Found::At(start + end as u64),
        None => Found::TooFar(before + 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Memory;
    use std::sync::mpsc;

    struct Rig {
        index: LineIndex,
        woken: mpsc::Receiver<()>,
    }

    fn rig(bytes: Vec<u8>, encoding: Encoding) -> Rig {
        let (tell, woken) = mpsc::channel();
        let tell = Mutex::new(tell);
        let host = Host {
            wake: Arc::new(move || {
                let _ = tell.lock().unwrap().send(());
            }),
            ..Host::silent()
        };
        let index = LineIndex::start(Arc::new(Memory(bytes)), encoding, host).unwrap();
        Rig { index, woken }
    }

    impl Rig {
        fn wait<T>(&self, ask: impl Fn(&LineIndex) -> Option<T>) -> T {
            loop {
                if let Some(answer) = ask(&self.index) {
                    return answer;
                }
                self.woken.recv_timeout(Duration::from_secs(10)).unwrap();
            }
        }

        fn line(&self, offset: u64) -> u64 {
            self.wait(|index| index.line_at(offset))
        }

        fn offset(&self, line: u64) -> Found {
            self.wait(|index| Some(index.offset_of(line)).filter(|f| *f != Found::Waiting))
        }
    }

    #[test]
    fn every_kind_of_line_break_counts_once() {
        let rig = rig(b"a\nb\r\nc\rd\n\ne".to_vec(), Encoding::Utf8);
        let lines: Vec<u64> = (0..12).map(|at| rig.line(at)).collect();
        // Offset 4 is the LF of the CRLF.
        assert_eq!(lines, [1, 1, 2, 2, 2, 3, 3, 4, 4, 5, 6, 6]);
        let offsets: Vec<Found> = (1..8).map(|line| rig.offset(line)).collect();
        let at = Found::At;
        let want = [at(0), at(2), at(5), at(7), at(9), at(10), Found::TooFar(6)];
        assert_eq!(offsets, want);
    }

    #[test]
    fn a_line_break_across_two_blocks_counts_once() {
        let mut bytes = vec![b'x'; 2 * tuning::get().line_block + 10];
        bytes[tuning::get().line_block - 1] = b'\r';
        bytes[tuning::get().line_block] = b'\n';
        bytes[2 * tuning::get().line_block - 1] = b'\r';
        let rig = rig(bytes, Encoding::Windows1252);
        let block = tuning::get().line_block as u64;
        assert_eq!(rig.line(block - 1), 1);
        assert_eq!(rig.line(block), 1);
        assert_eq!(rig.line(block + 1), 2);
        assert_eq!(rig.line(2 * block), 3);
        assert_eq!(rig.offset(2), Found::At(block + 1));
        assert_eq!(rig.offset(3), Found::At(2 * block));
        assert_eq!(rig.offset(4), Found::TooFar(3));
    }

    #[test]
    fn the_kinds_of_line_breaks_are_known() {
        let mut bytes = vec![b'x'; tuning::get().line_block + 10];
        (
            bytes[tuning::get().line_block - 1],
            bytes[tuning::get().line_block],
        ) = (b'\r', b'\n');
        for (last, want) in [
            (b'x', [true, false, false]),
            (b'\n', [true, true, false]),
            (b'\r', [true, false, true]),
        ] {
            bytes[tuning::get().line_block + 9] = last;
            let rig = rig(bytes.clone(), Encoding::Utf8);
            assert_eq!(rig.line(tuning::get().line_block as u64 + 8), 2);
            assert_eq!(rig.wait(|i| i.settled().then(|| i.kinds())), want);
        }
    }

    #[test]
    fn both_ways_find_the_same_kinds() {
        // All sequences of five; the slow way sees them as UTF-16.
        for number in 0..3_usize.pow(5) {
            let at = |i: u32| b"x\r\n"[number / 3_usize.pow(i) % 3];
            let bytes: Vec<u8> = (0..5).map(at).collect();
            let wide: Vec<u8> = bytes.iter().flat_map(|&b| [b, 0]).collect();
            for (limit, after_cr) in [(4, false), (4, true), (5, false), (5, true)] {
                let fast = count_kinds(Encoding::Utf8, &bytes, limit, after_cr);
                let slow = count_kinds(Encoding::Utf16Le, &wide, 2 * limit, after_cr);
                assert_eq!(fast, slow, "{bytes:?} {limit} {after_cr}");
            }
        }
    }

    #[test]
    fn utf16_counts_units_not_bytes() {
        // U+0A0A has two bytes that look like line feeds.
        let text: Vec<u8> = "a\u{A0A}\r\nb\n"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        let rig = rig(text, Encoding::Utf16Be);
        assert_eq!(rig.offset(2), Found::At(8));
        assert_eq!(rig.offset(3), Found::At(12));
        assert_eq!(rig.offset(4), Found::TooFar(3));
    }

    #[test]
    fn an_empty_file_has_one_line() {
        let rig = rig(Vec::new(), Encoding::Utf8);
        assert_eq!(rig.line(0), 1);
        assert_eq!(rig.offset(2), Found::TooFar(1));
    }

    #[test]
    fn after_edits_the_lines_are_those_of_a_new_count() {
        let mut seed = 77_u64;
        let mut below = |limit: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed as usize % limit.max(1)
        };
        for encoding in [Encoding::Utf8, Encoding::Utf16Le] {
            let mut bytes: Vec<u8> = (0..3 * tuning::get().line_block)
                .map(|_| b"a\r\n\0"[below(4)])
                .collect();
            let rig = rig(bytes.clone(), encoding);
            for round in 0..40 {
                // At the edges of blocks more often than elsewhere.
                let near = (below(4) * tuning::get().line_block + below(5)).saturating_sub(2);
                let at = if round % 2 == 0 {
                    near
                } else {
                    below(bytes.len())
                };
                let at = at.min(bytes.len());
                let most = [3, 3, tuning::get().line_block + 9][below(3)];
                let removed = below(most).min(bytes.len() - at);
                let new: Vec<u8> = (0..below(most)).map(|_| b"b\r\n\0"[below(4)]).collect();
                let change = Change {
                    at: at as u64,
                    removed: removed as u64,
                    inserted: new.len() as u64,
                };
                bytes.splice(at..at + removed, new);
                rig.index.edit(Arc::new(Memory(bytes.clone())), &[change]);
                let ask = below(bytes.len());
                let expected = count_breaks(encoding, &bytes, ask / 2 * 2) + 1;
                let ask = (ask / 2 * 2) as u64;
                let line = loop {
                    match rig.index.line_at(ask) {
                        Some(line) => break line,
                        None => rig.woken.recv_timeout(Duration::from_secs(10)).unwrap(),
                    }
                };
                assert_eq!(line, expected, "round {round} {encoding:?} {change:?}");
                if round % 8 == 7 {
                    while !rig.index.settled() {
                        rig.woken.recv_timeout(Duration::from_secs(10)).unwrap();
                    }
                    let now = count_kinds(encoding, &bytes, bytes.len(), false).1;
                    let known = [1, 2, 4].map(|bit| now & bit > 0);
                    assert_eq!(rig.index.kinds(), known, "round {round}");
                }
            }
        }
    }
}
