//! Counts the lines of a file in the background, so that any offset has a
//! line number and any line an offset. Only the count at every [`BLOCK`]
//! bytes is kept: 16 MB for 2 TiB.
//!
//! A line ends with LF, CR or CRLF. The LF of a CRLF belongs to the line.

use std::fmt;
use std::io;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::encoding::Encoding;
use crate::metrics;
use crate::pages::Host;
use crate::source::Source;

pub const BLOCK: usize = 1024 * 1024;
/// How often progress is told.
const TELL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    At(u64),
    /// The scan has not come that far.
    Waiting,
    /// The file has only so many lines.
    TooFar(u64),
}

#[derive(Debug, Default)]
struct State {
    /// Line breaks before each block that was reached.
    before: Vec<u64>,
    scanned: u64,
    done: bool,
    error: Option<String>,
    closed: bool,
    ask_line: Option<u64>,
    line: Option<(u64, u64)>,
    ask_offset: Option<u64>,
    offset: Option<(u64, Found)>,
}

struct Shared {
    source: Arc<dyn Source>,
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
            .field("scanned", &self.shared.lock().scanned)
            .finish()
    }
}

impl LineIndex {
    pub fn start(source: Arc<dyn Source>, encoding: Encoding, host: Host) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            source,
            encoding,
            state: Mutex::default(),
            work: Condvar::new(),
        });
        let theirs = shared.clone();
        thread::Builder::new().name("lines".into()).spawn(move || {
            (host.background)();
            scan(&theirs, &host);
        })?;
        Ok(Self { shared })
    }

    /// Bytes scanned so far; all of them when it is done.
    pub fn scanned(&self) -> u64 {
        self.shared.lock().scanned
    }

    pub fn done(&self) -> bool {
        self.shared.lock().done
    }

    pub fn error(&self) -> Option<String> {
        self.shared.lock().error.clone()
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
fn breaks(encoding: Encoding, bytes: &[u8], limit: usize) -> impl Iterator<Item = usize> + '_ {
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

fn count(encoding: Encoding, bytes: &[u8], limit: usize) -> u64 {
    if encoding.unit() == 1 {
        // Plain counting is several times as fast, and most files have no CR.
        let part = &bytes[..limit];
        let feeds = part.iter().filter(|&&b| b == b'\n').count();
        let returns = part.iter().filter(|&&b| b == b'\r').count();
        let pairs = if returns == 0 {
            0
        } else {
            let after = bytes.iter().skip(1);
            let pairs = part.iter().zip(after);
            pairs.filter(|&(&a, &b)| a == b'\r' && b == b'\n').count()
        };
        (feeds + returns - pairs) as u64
    } else {
        breaks(encoding, bytes, limit).count() as u64
    }
}

/// Reads `count` bytes at `start` and one unit more, where there is one.
fn read(shared: &Shared, start: u64, count: usize, buf: &mut Vec<u8>) -> Result<usize, String> {
    let left = shared.source.len().saturating_sub(start);
    let count = left.min(count as u64) as usize;
    let more = left.min((count + shared.encoding.unit()) as u64) as usize;
    buf.resize(more, 0);
    match shared.source.read_at(start, buf) {
        Ok(n) if n == more => Ok(count),
        Ok(_) => Err("the file is shorter than it was".into()),
        Err(error) => Err(error.to_string()),
    }
}

fn scan(shared: &Shared, host: &Host) {
    let len = shared.source.len();
    let mut buf = Vec::with_capacity(BLOCK + 2);
    let (mut at, mut lines) = (0, 0);
    let started = Instant::now();
    let mut told = started;
    shared.lock().before.push(0);
    while at < len {
        answer(shared, host, &mut buf);
        match read(shared, at, BLOCK, &mut buf) {
            Ok(n) => {
                lines += count(shared.encoding, &buf, n);
                at += n as u64;
            }
            Err(reason) => {
                shared.lock().error = Some(reason);
                break;
            }
        }
        let mut state = shared.lock();
        if state.closed {
            return;
        }
        state.scanned = at;
        state.before.push(lines);
        drop(state);
        if told.elapsed() >= TELL {
            told = Instant::now();
            (host.wake)();
        }
    }
    shared.lock().done = at >= len;
    if metrics::enabled() {
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        metrics::log(format_args!("lines ms={ms:.0} bytes={at} count={lines}"));
    }
    (host.wake)();
    loop {
        answer(shared, host, &mut buf);
        let state = shared.lock();
        if state.closed {
            return;
        }
        if state.ask_line.is_none() && state.ask_offset.is_none() {
            drop(shared.work.wait(state));
        }
    }
}

/// Answers what can be answered by now.
fn answer(shared: &Shared, host: &Host, buf: &mut Vec<u8>) {
    let (ask_line, ask_offset, stopped) = {
        let state = shared.lock();
        let stopped = state.done || state.error.is_some();
        (state.ask_line, state.ask_offset, stopped)
    };
    let mut answered = false;
    if let Some(offset) = ask_line {
        let line = count_to(shared, offset, buf);
        let mut state = shared.lock();
        // Not if something else was asked meanwhile.
        if state.ask_line == Some(offset) && (line.is_some() || stopped) {
            state.ask_line = None;
            if let Some(line) = line {
                state.line = Some((offset, line));
                answered = true;
            }
        }
    }
    if let Some(line) = ask_offset {
        let found = find_line(shared, line, stopped, buf);
        let mut state = shared.lock();
        if found != Found::Waiting && state.ask_offset == Some(line) {
            state.ask_offset = None;
            state.offset = Some((line, found));
            answered = true;
        }
    }
    if answered {
        (host.wake)();
    }
}

fn count_to(shared: &Shared, offset: u64, buf: &mut Vec<u8>) -> Option<u64> {
    let block = offset / BLOCK as u64;
    let before = {
        let state = shared.lock();
        *state.before.get(usize::try_from(block).ok()?)?
    };
    let start = block * BLOCK as u64;
    let limit = (offset - start) as usize;
    let n = read(shared, start, limit, buf).ok()?;
    Some(before + count(shared.encoding, buf, n) + 1)
}

fn find_line(shared: &Shared, line: u64, stopped: bool, buf: &mut Vec<u8>) -> Found {
    let breaks_before = line.saturating_sub(1);
    if breaks_before == 0 {
        return Found::At(0);
    }
    let (block, before) = {
        let state = shared.lock();
        let last = state.before.last().copied().unwrap_or(0);
        if breaks_before > last {
            return if stopped {
                Found::TooFar(last + 1)
            } else {
                Found::Waiting
            };
        }
        // The break lies in the last block with fewer breaks before it.
        let block = state.before.partition_point(|&n| n < breaks_before) - 1;
        (block as u64, state.before[block])
    };
    let start = block * BLOCK as u64;
    let Ok(n) = read(shared, start, BLOCK, buf) else {
        return Found::TooFar(before + 1);
    };
    let nth = (breaks_before - before - 1) as usize;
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
            background: || {},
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
        let mut bytes = vec![b'x'; 2 * BLOCK + 10];
        bytes[BLOCK - 1] = b'\r';
        bytes[BLOCK] = b'\n';
        bytes[2 * BLOCK - 1] = b'\r';
        let rig = rig(bytes, Encoding::Windows1252);
        let block = BLOCK as u64;
        assert_eq!(rig.line(block - 1), 1);
        assert_eq!(rig.line(block), 1);
        assert_eq!(rig.line(block + 1), 2);
        assert_eq!(rig.line(2 * block), 3);
        assert_eq!(rig.offset(2), Found::At(block + 1));
        assert_eq!(rig.offset(3), Found::At(2 * block));
        assert_eq!(rig.offset(4), Found::TooFar(3));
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
}
