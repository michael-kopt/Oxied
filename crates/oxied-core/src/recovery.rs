//! Keeps changes that are not saved, so that they survive the end of the
//! program, however it comes.
//!
//! Every edited document has a journal: a file that starts with the whole
//! state of the document and goes on with what was done to it since. Each
//! record has a checksum. What a change needs is written before it, in the
//! same go, so whatever can be read from the start on is complete, and the
//! rest is what was being written at the end. When a journal grows too long,
//! another one is written, and only then the old one is deleted.
//!
//! A document that is as on the disk has no journal.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::added::{Added, write_at};
use crate::digest::{self, BLOCK, hash};
use crate::document::{Snapshot, Splice};
use crate::metrics::{self, stage};
use crate::pieces::{ADDED, ORIGINAL, Piece, Pieces};
use crate::source::{
    Evidence, FileSource, Folders, How, Identify, Lasting, Origin, Progress, Source,
};

const MAGIC: &[u8; 8] = b"OXJRNL1\n";
/// The most bytes in one record.
const CHUNK: usize = 1024 * 1024;
/// No record is longer; a larger number is damage.
const LONGEST: usize = 256 * 1024 * 1024;
/// A journal is written anew when it is longer than this and than three
/// times what it began with.
const LONG: u64 = 4 * 1024 * 1024;
/// After a failure it is tried again.
const AGAIN: Duration = Duration::from_secs(5);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A number that no other document has, nor had before.
pub fn fresh() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.map_or(0, |time| time.as_nanos() as u64);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let parts = [now, u64::from(std::process::id()), number];
    let bytes: Vec<u8> = parts.iter().flat_map(|n| n.to_le_bytes()).collect();
    hash(1, &bytes).max(1)
}

// The records.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Kind {
    Head = 1,
    /// Bytes of the store.
    Data = 2,
    /// The checksum of a block of the original that an edit touches.
    Block = 3,
    /// The whole content. A journal is good for something from here on.
    Tree = 4,
    Splice = 5,
    /// A revision is about to take the place of the file.
    Saving = 6,
    /// Of a patch: a range with its old and its new bytes.
    Range = 7,
    /// A patch was written completely.
    Done = 8,
    /// A revision is being written to this new file.
    Begun = 9,
}

impl Kind {
    const ALL: [Kind; 9] = [
        Kind::Head,
        Kind::Data,
        Kind::Block,
        Kind::Tree,
        Kind::Splice,
        Kind::Saving,
        Kind::Range,
        Kind::Done,
        Kind::Begun,
    ];
}

#[derive(Debug, Default)]
pub(crate) struct Out(pub Vec<u8>);

impl Out {
    pub fn number(mut self, number: u64) -> Self {
        self.0.extend_from_slice(&number.to_le_bytes());
        self
    }

    pub fn wide(mut self, number: u128) -> Self {
        self.0.extend_from_slice(&number.to_le_bytes());
        self
    }

    pub fn bytes(self, bytes: &[u8]) -> Self {
        let mut out = self.number(bytes.len() as u64);
        out.0.extend_from_slice(bytes);
        out
    }

    pub fn path(self, path: &Path) -> Self {
        self.bytes(&path_bytes(path))
    }

    pub fn evidence(self, evidence: &Evidence) -> Self {
        let (volume, id) = evidence.id.unwrap_or_default();
        self.number(evidence.len)
            .number(u64::from(evidence.modified.is_some()))
            .wide(evidence.modified.unwrap_or_default() as u128)
            .number(u64::from(evidence.id.is_some()))
            .number(volume)
            .wide(id)
    }

    fn pieces(self, pieces: &[Piece]) -> Self {
        let out = self.number(pieces.len() as u64);
        pieces
            .iter()
            .fold(out, |out, piece| out.number(piece.start).number(piece.len))
    }
}

/// Everything returns `None` when the record is shorter than it should be.
#[derive(Debug)]
pub(crate) struct In<'a>(pub &'a [u8]);

impl<'a> In<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    pub fn number(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn wide(&mut self) -> Option<u128> {
        Some(u128::from_le_bytes(self.take(16)?.try_into().ok()?))
    }

    pub fn bytes(&mut self) -> Option<&'a [u8]> {
        let count = usize::try_from(self.number()?).ok()?;
        self.take(count)
    }

    pub fn path(&mut self) -> Option<PathBuf> {
        Some(bytes_path(self.bytes()?))
    }

    pub fn evidence(&mut self) -> Option<Evidence> {
        let len = self.number()?;
        let known = self.number()? != 0;
        let modified = self.wide()? as i128;
        let named = self.number()? != 0;
        let id = (self.number()?, self.wide()?);
        Some(Evidence {
            len,
            modified: known.then_some(modified),
            id: named.then_some(id),
        })
    }

    fn pieces(&mut self) -> Option<Vec<Piece>> {
        let count = self.number()?;
        (0..count)
            .map(|_| {
                Some(Piece {
                    start: self.number()?,
                    len: self.number()?,
                })
            })
            .collect()
    }
}

#[cfg(windows)]
pub(crate) fn path_bytes(path: &Path) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    let units = path.as_os_str().encode_wide();
    units.flat_map(u16::to_le_bytes).collect()
}

#[cfg(windows)]
pub(crate) fn bytes_path(bytes: &[u8]) -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    let (units, _) = bytes.as_chunks::<2>();
    let units: Vec<u16> = units.iter().map(|b| u16::from_le_bytes(*b)).collect();
    OsString::from_wide(&units).into()
}

#[cfg(unix)]
pub(crate) fn path_bytes(path: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().to_vec()
}

#[cfg(unix)]
pub(crate) fn bytes_path(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    OsString::from_vec(bytes.to_vec()).into()
}

/// Appends a record: its length, kind, content and checksum. The checksum
/// covers the place in the file, too.
pub(crate) fn record(to: &mut Vec<u8>, place: u64, kind: Kind, content: &Out) {
    let start = to.len();
    to.extend_from_slice(&(content.0.len() as u32).to_le_bytes());
    to.push(kind as u8);
    to.extend_from_slice(&content.0);
    let sum = hash(place + start as u64, &to[start..]);
    to.extend_from_slice(&sum.to_le_bytes());
}

/// Reads the records of a file until the first that is not complete.
pub(crate) struct Records {
    file: Box<dyn Read>,
    at: u64,
    len: u64,
}

impl Records {
    pub fn open(path: &Path, magic: &[u8; 8]) -> io::Result<Self> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        Self::of(Box::new(BufReader::new(file)), len, magic)
    }

    fn of(mut file: Box<dyn Read>, len: u64, magic: &[u8; 8]) -> io::Result<Self> {
        let mut start = [0; 8];
        file.read_exact(&mut start)?;
        if start != *magic {
            return Err(io::Error::other("this is no journal"));
        }
        Ok(Self { file, at: 8, len })
    }

    /// Whether there was something after the last complete record.
    pub fn torn(&self) -> bool {
        self.at < self.len
    }

    pub fn next(&mut self) -> Option<(Kind, Vec<u8>)> {
        let mut head = [0; 5];
        self.file.read_exact(&mut head).ok()?;
        let count = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
        if count > LONGEST || (count + 13) as u64 > self.len - self.at {
            return None;
        }
        let mut all = head.to_vec();
        all.resize(5 + count, 0);
        self.file.read_exact(&mut all[5..]).ok()?;
        let mut sum = [0; 8];
        self.file.read_exact(&mut sum).ok()?;
        if u64::from_le_bytes(sum) != hash(self.at, &all) {
            return None;
        }
        let kind = Kind::ALL.into_iter().find(|kind| *kind as u8 == head[4])?;
        self.at += (count + 13) as u64;
        all.drain(..5);
        Some((kind, all))
    }
}

// What a document tells the recorder.

/// Rings when there is something to write.
#[derive(Debug, Default)]
struct Bell {
    rung: Mutex<bool>,
    sound: Condvar,
}

impl Bell {
    fn ring(&self) {
        *lock(&self.rung) = true;
        self.sound.notify_all();
    }
}

struct Latest {
    number: u64,
    snapshot: Snapshot,
    dirty: bool,
}

#[derive(Default)]
struct News {
    splices: Vec<Splice>,
    latest: Option<Latest>,
    /// The journal so far is of no use any more.
    restart: bool,
}

/// What happened to one document and is not written yet.
#[derive(Default)]
pub struct Log {
    news: Mutex<News>,
    bell: Arc<Bell>,
}

impl std::fmt::Debug for Log {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Log")
    }
}

impl Log {
    pub fn push(&self, splice: Splice, snapshot: Snapshot, dirty: bool) {
        let mut news = lock(&self.news);
        news.latest = Some(Latest {
            number: splice.number,
            snapshot,
            dirty,
        });
        news.splices.push(splice);
        drop(news);
        self.bell.ring();
    }

    /// The document is based on another file now.
    pub fn restart(&self, number: u64, snapshot: Snapshot, dirty: bool) {
        let mut news = lock(&self.news);
        news.splices.clear();
        news.restart = true;
        news.latest = Some(Latest {
            number,
            snapshot,
            dirty,
        });
        drop(news);
        self.bell.ring();
    }
}

/// Which document a journal is of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
    /// The number in the name of the journal.
    pub key: u64,
    /// That of `new 1`; 0 for a file.
    pub untitled: u32,
    pub path: PathBuf,
}

// The folder.

/// The folder with the journals, which one program uses at a time.
#[derive(Debug)]
pub struct Store {
    folder: PathBuf,
    /// Held as long as the store is in use.
    _lock: File,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Found {
    key: u64,
    generation: u64,
    path: PathBuf,
}

impl Store {
    /// Fails when another program uses it.
    pub fn open(folder: &Path) -> io::Result<Self> {
        fs::create_dir_all(folder)?;
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(false);
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
        let lock = options.open(folder.join("in-use"))?;
        #[cfg(unix)]
        lock.try_lock().map_err(io::Error::other)?;
        // The program ended before these were good for anything.
        for path in fs::read_dir(folder)?.flatten().map(|entry| entry.path()) {
            if path.extension().is_some_and(|e| e == UNFINISHED) {
                let _ = fs::remove_file(path);
            }
        }
        Ok(Self {
            folder: folder.to_path_buf(),
            _lock: lock,
        })
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }
}

/// The copies of originals. Those that no journal needs can be deleted when
/// all journals were read, but not those that were made since.
pub fn copies(folder: &Path) -> Vec<PathBuf> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    let paths = files.map(|entry| entry.path());
    paths
        .filter(|path| path.extension().is_some_and(|e| e == "base"))
        .collect()
}

const DAMAGED: &str = "damaged";

/// Keeps the journals of a document that cannot be read, but out of the way.
pub fn set_aside(folder: &Path, key: u64) -> io::Result<()> {
    for found in journals(folder)?.iter().filter(|found| found.key == key) {
        fs::rename(&found.path, found.path.with_added_extension(DAMAGED))?;
    }
    Ok(())
}

/// Whether there are such journals. Nobody knows which copies they need.
pub fn any_damaged(folder: &Path) -> bool {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut paths = files.map(|entry| entry.path());
    paths.any(|path| path.extension().is_some_and(|e| e == DAMAGED))
}

/// The documents that have journals.
pub fn keys(folder: &Path) -> io::Result<Vec<u64>> {
    let mut keys: Vec<u64> = journals(folder)?.iter().map(|f| f.key).collect();
    keys.dedup();
    Ok(keys)
}

/// How many documents have changes in there, and the size of all files.
pub fn size(folder: &Path) -> io::Result<(usize, u64)> {
    let mut keys: Vec<u64> = journals(folder)?.iter().map(|found| found.key).collect();
    keys.dedup();
    let mut total = 0;
    for entry in fs::read_dir(folder)? {
        total += entry?.metadata()?.len();
    }
    Ok((keys.len(), total))
}

/// Of a journal that is being begun.
const UNFINISHED: &str = "journal-new";

fn journal_path(folder: &Path, key: u64, generation: u64) -> PathBuf {
    folder.join(format!("{key:016x}-{generation}.journal"))
}

/// All journals, the latest of a document first.
fn journals(folder: &Path) -> io::Result<Vec<Found>> {
    let mut all = Vec::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.extension().is_none_or(|e| e != "journal") {
            continue;
        }
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let Some((key, generation)) = stem.split_once('-') else {
            continue;
        };
        let key = u64::from_str_radix(key, 16);
        if let (Ok(key), Ok(generation)) = (key, generation.parse()) {
            all.push(Found {
                key,
                generation,
                path,
            });
        }
    }
    all.sort_by_key(|found| (found.key, u64::MAX - found.generation));
    Ok(all)
}

/// Deletes all journals of a document.
pub fn discard(folder: &Path, key: u64) -> io::Result<()> {
    for found in journals(folder)?.iter().filter(|found| found.key == key) {
        fs::remove_file(&found.path)?;
    }
    Ok(())
}

// Writing.

/// Ranges of the store that a journal has already.
#[derive(Debug, Default)]
struct Ranges(BTreeMap<u64, u64>);

impl Ranges {
    fn missing(&self, range: Range<u64>) -> Vec<Range<u64>> {
        let mut out = Vec::new();
        let mut at = range.start;
        let before = self.0.range(..=at).next_back();
        let from = before.map_or(at, |(start, _)| *start);
        for (&start, &end) in self.0.range(from..range.end) {
            if start > at {
                out.push(at..start);
            }
            at = at.max(end);
        }
        if at < range.end {
            out.push(at..range.end);
        }
        out
    }

    fn insert(&mut self, mut range: Range<u64>) {
        let touching = self.0.range(..=range.end).rev();
        let touching = touching.take_while(|(_, end)| **end >= range.start);
        let touching: Vec<(u64, u64)> = touching.map(|(s, e)| (*s, *e)).collect();
        for (start, end) in touching {
            self.0.remove(&start);
            range = range.start.min(start)..range.end.max(end);
        }
        self.0.insert(range.start, range.end);
    }
}

struct Journal {
    path: PathBuf,
    file: File,
    len: u64,
    /// How long it was at the beginning.
    first: u64,
    /// Up to which change it goes.
    number: u64,
    have: Ranges,
    blocks: HashSet<u64>,
    origin: Option<Origin>,
}

/// How a journal names a place in the store: the original that the file is
/// now comes first.
pub fn outward(start: u64, base: u64) -> u64 {
    if start >= ADDED {
        start
    } else if start / ORIGINAL == base / ORIGINAL {
        start - base
    } else {
        start + ORIGINAL
    }
}

/// The other way round.
pub fn back(start: u64, base: u64) -> u64 {
    match start {
        _ if start >= ADDED => start,
        _ if start < ORIGINAL => start + base,
        _ => start - ORIGINAL,
    }
}

impl Journal {
    /// Buffers what a change needs that is not there yet: bytes that are not
    /// in the file, and checksums of what is around it in the file.
    fn needs(
        &mut self,
        out: &mut Vec<u8>,
        snapshot: &Snapshot,
        parts: &[Piece],
        around: [u64; 2],
    ) -> io::Result<()> {
        let (base, source) = snapshot.base();
        for part in parts
            .iter()
            .filter(|part| outward(part.start, base) >= ORIGINAL)
        {
            let all = part.start..part.start + part.len;
            for range in self.have.missing(all) {
                let mut at = range.start;
                while at < range.end {
                    let mut bytes = vec![0; CHUNK.min((range.end - at) as usize)];
                    if snapshot.read_store(at, &mut bytes)? < bytes.len() {
                        return Err(io::ErrorKind::UnexpectedEof.into());
                    }
                    let data = Out::default().number(outward(at, base)).bytes(&bytes);
                    record(out, self.len, Kind::Data, &data);
                    at += bytes.len() as u64;
                    if out.len() >= 4 * CHUNK {
                        self.put(out)?;
                    }
                }
                self.have.insert(range);
            }
        }
        // A file that was copied has a checksum of its own.
        let in_place = self.origin.as_ref().is_some_and(|o| o.copy.is_none());
        let Some(source) = source.filter(|_| in_place) else {
            return Ok(());
        };
        for start in around.into_iter().filter(|start| *start < ORIGINAL) {
            let index = start / BLOCK;
            if self.blocks.insert(index) {
                let sum = digest::block(&**source, index)?;
                let block = Out::default().number(index).number(sum);
                record(out, self.len, Kind::Block, &block);
            }
        }
        Ok(())
    }

    /// Writes what is buffered.
    fn put(&mut self, out: &mut Vec<u8>) -> io::Result<()> {
        write_at(&self.file, self.len, out)?;
        self.len += out.len() as u64;
        out.clear();
        Ok(())
    }

    fn begin(folder: &Path, name: &Name, generation: u64, latest: &Latest) -> io::Result<Journal> {
        let path = journal_path(folder, name.key, generation);
        let new = path.with_extension(UNFINISHED);
        let mut options = OpenOptions::new();
        let file = options.write(true).create(true).truncate(true).open(&new)?;
        let (base, source) = latest.snapshot.base();
        let origin = source.and_then(|source| source.origin());
        let mut journal = Journal {
            path,
            file,
            len: 0,
            first: 0,
            number: latest.number,
            have: Ranges::default(),
            blocks: HashSet::new(),
            origin,
        };
        let sample = match (&journal.origin, source) {
            (Some(_), Some(source)) => source.sample()?,
            _ => 0,
        };
        let mut head = Out::default().number(name.key);
        head = head.number(u64::from(name.untitled)).path(&name.path);
        head = match &journal.origin {
            None => head.number(0),
            Some(origin) => {
                let copy = origin.copy.as_ref();
                let copy = copy.and_then(|copy| copy.path.file_name());
                let copy = PathBuf::from(copy.unwrap_or_default());
                head.number(1)
                    .path(&copy)
                    .path(&origin.path)
                    .evidence(&origin.evidence)
                    .number(sample)
            }
        };
        let mut out = MAGIC.to_vec();
        record(&mut out, 0, Kind::Head, &head);
        let pieces = latest.snapshot.pieces();
        // Where the file goes on, beside each change.
        let mut edges = Vec::new();
        for piece in &pieces {
            let start = outward(piece.start, base);
            if start < ORIGINAL {
                edges.extend([start, start + piece.len - 1]);
            }
        }
        journal.needs(&mut out, &latest.snapshot, &pieces, [u64::MAX; 2])?;
        for edge in edges {
            journal.needs(&mut out, &latest.snapshot, &[], [edge, u64::MAX])?;
        }
        journal.put(&mut out)?;
        stage("checkpoint");
        let pieces = outward_all(&pieces, base);
        let tree = Out::default().number(latest.number).pieces(&pieces);
        record(&mut out, journal.len, Kind::Tree, &tree);
        journal.put(&mut out)?;
        journal.file.sync_all()?;
        // It has its name only when it is complete.
        fs::rename(&new, &journal.path)?;
        journal.first = journal.len;
        Ok(journal)
    }

    fn append(&mut self, splices: &[Splice], latest: &Latest) -> io::Result<()> {
        let (base, _) = latest.snapshot.base();
        let (mut out, done) = (Vec::new(), self.number);
        for splice in splices.iter().filter(|splice| splice.number > done) {
            let around = splice
                .around
                .map(|at| at.map_or(u64::MAX, |at| outward(at, base)));
            self.needs(&mut out, &latest.snapshot, &splice.parts, around)?;
            let content = Out::default()
                .number(splice.number)
                .number(splice.at)
                .number(splice.removed)
                .pieces(&outward_all(&splice.parts, base));
            record(&mut out, self.len, Kind::Splice, &content);
        }
        if metrics::staged("journal-half") {
            let half = out.len() / 2;
            out.truncate(half);
            self.put(&mut out)?;
            self.file.sync_data()?;
            stage("journal-half");
        }
        stage("journal-before");
        self.put(&mut out)?;
        self.file.sync_data()?;
        stage("journal-after");
        self.number = latest.number;
        Ok(())
    }
}

fn outward_all(pieces: &[Piece], base: u64) -> Vec<Piece> {
    let one = |piece: &Piece| Piece {
        start: outward(piece.start, base),
        len: piece.len,
    };
    pieces.iter().map(one).collect()
}

/// What will be in the place of a file when a save succeeds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replacement {
    /// The revision, as [`Splice::number`].
    pub number: u64,
    pub target: PathBuf,
    /// The new content, until it has the name of the target.
    pub temporary: PathBuf,
    pub evidence: Evidence,
    pub sample: u64,
}

struct Entry {
    name: Name,
    log: Arc<Log>,
}

#[derive(Default)]
struct Orders {
    entries: Vec<Entry>,
    /// Documents that were closed, and their changes given up.
    dropped: Vec<u64>,
    adopted: Vec<(u64, Arc<Lasting>)>,
    renamed: Vec<Name>,
    session: Option<String>,
    begun: Vec<(u64, PathBuf)>,
    replacements: Vec<(u64, Replacement)>,
    /// Goes up with every flush that is asked for.
    asked: u64,
    done: u64,
    /// By document, or 0 for the session: why it is not safe.
    problems: BTreeMap<u64, String>,
    stop: bool,
}

struct Shared {
    folder: PathBuf,
    orders: Mutex<Orders>,
    finished: Condvar,
    bell: Arc<Bell>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

/// Writes the journals, on a thread of its own.
pub struct Recorder {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for Recorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recorder")
            .field("folder", &self.shared.folder)
            .finish_non_exhaustive()
    }
}

impl Recorder {
    /// Changes are written at the latest this long after they were made, and
    /// the time that writing takes. `wake` is called when a problem comes or
    /// goes.
    pub fn start(
        store: Store,
        every: Duration,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            folder: store.folder.clone(),
            orders: Mutex::default(),
            finished: Condvar::new(),
            bell: Arc::default(),
            wake,
        });
        let theirs = shared.clone();
        let work = move || {
            record_all(&theirs, every);
            drop(store);
        };
        let thread = thread::Builder::new().name("recorder".into()).spawn(work)?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    fn order(&self, change: impl FnOnce(&mut Orders)) {
        change(&mut lock(&self.shared.orders));
        self.shared.bell.ring();
    }

    /// The log of a document, which is written from now on.
    pub fn add(&self, name: Name) -> Arc<Log> {
        let log = Arc::new(Log {
            news: Mutex::default(),
            bell: self.shared.bell.clone(),
        });
        let entry = Entry {
            name,
            log: log.clone(),
        };
        let mut orders = lock(&self.shared.orders);
        orders.entries.retain(|e| e.name.key != entry.name.key);
        orders.entries.push(entry);
        log
    }

    /// This copy is needed by a journal of the last time, until there is
    /// another one.
    pub fn adopt(&self, key: u64, copy: Arc<Lasting>) {
        lock(&self.shared.orders).adopted.push((key, copy));
    }

    /// The document has another name now.
    pub fn rename(&self, name: Name) {
        self.order(|orders| orders.renamed.push(name));
    }

    /// Gives up a document with its changes.
    pub fn discard(&self, key: u64) {
        self.order(|orders| {
            orders.entries.retain(|entry| entry.name.key != key);
            orders.dropped.push(key);
        });
    }

    pub fn set_session(&self, text: String) {
        self.order(|orders| orders.session = Some(text));
    }

    /// Notes that a save is about to replace the file, and waits until that
    /// is on the disk.
    pub fn replacing(&self, key: u64, replacement: Replacement) -> Result<(), String> {
        self.order(|orders| orders.replacements.push((key, replacement)));
        self.flush_one(Some(key))
    }

    /// A save writes to this new file. If the program ends, it is deleted at
    /// the next start.
    pub fn saving(&self, key: u64, temporary: PathBuf) {
        self.order(|orders| orders.begun.push((key, temporary)));
        let _ = self.flush_one(Some(key));
    }

    /// Writes everything now, and waits for it.
    pub fn flush(&self) -> Result<(), String> {
        self.flush_one(None)
    }

    fn flush_one(&self, key: Option<u64>) -> Result<(), String> {
        let mine = {
            let mut orders = lock(&self.shared.orders);
            orders.asked += 1;
            orders.asked
        };
        self.shared.bell.ring();
        let mut orders = lock(&self.shared.orders);
        while orders.done < mine && !orders.stop {
            let waited = self.shared.finished.wait(orders);
            orders = waited.unwrap_or_else(PoisonError::into_inner);
        }
        let mut problems = orders.problems.iter();
        match problems.find(|(of, _)| key.is_none_or(|key| key == **of)) {
            Some((_, why)) => Err(why.clone()),
            None => Ok(()),
        }
    }

    /// Why the changes would not survive a crash now.
    pub fn problem(&self) -> Option<String> {
        let orders = lock(&self.shared.orders);
        orders.problems.values().next().cloned()
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.order(|orders| orders.stop = true);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Writer<'a> {
    shared: &'a Shared,
    journals: HashMap<u64, Journal>,
    adopted: HashMap<u64, Arc<Lasting>>,
    session: Option<String>,
}

fn record_all(shared: &Shared, every: Duration) {
    let mut writer = Writer {
        shared,
        journals: HashMap::new(),
        adopted: HashMap::new(),
        session: None,
    };
    let urgent = || {
        let orders = lock(&shared.orders);
        orders.asked > orders.done || orders.stop
    };
    loop {
        // Sleeps while nothing happens.
        let mut rung = lock(&shared.bell.rung);
        while !*rung {
            let failed = !lock(&shared.orders).problems.is_empty() || writer.session.is_some();
            if failed {
                let waited = shared.bell.sound.wait_timeout(rung, AGAIN);
                rung = waited.unwrap_or_else(PoisonError::into_inner).0;
                break;
            }
            let waited = shared.bell.sound.wait(rung);
            rung = waited.unwrap_or_else(PoisonError::into_inner);
        }
        // What follows soon is written together with it.
        let until = Instant::now() + every;
        loop {
            *rung = false;
            if urgent() {
                break;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let waited = shared.bell.sound.wait_timeout(rung, left);
            rung = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
        drop(rung);
        let asked = {
            let orders = lock(&shared.orders);
            if orders.stop {
                return;
            }
            orders.asked
        };
        let before = lock(&shared.orders).problems.clone();
        let started = Instant::now();
        let written = writer.write();
        if written > 0 && metrics::enabled() {
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            metrics::log(format_args!("journal bytes={written} ms={ms:.2}"));
        }
        let mut orders = lock(&shared.orders);
        orders.done = asked;
        let changed = orders.problems != before;
        drop(orders);
        shared.finished.notify_all();
        if changed {
            (shared.wake)();
        }
    }
}

impl Writer<'_> {
    fn problem(&self, key: u64, result: io::Result<()>) {
        let mut orders = lock(&self.shared.orders);
        match result {
            Ok(()) => orders.problems.remove(&key),
            Err(error) => orders.problems.insert(key, error.to_string()),
        };
    }

    /// Everything that is new. Returns how many bytes that took.
    fn write(&mut self) -> u64 {
        let shared = self.shared;
        let folder = &shared.folder;
        let (entries, dropped, begun, replacements, session) = {
            let mut orders = lock(&self.shared.orders);
            for name in std::mem::take(&mut orders.renamed) {
                let mut entries = orders.entries.iter_mut();
                if let Some(entry) = entries.find(|entry| entry.name.key == name.key) {
                    entry.name = name;
                }
            }
            let entries = orders.entries.iter();
            let entries: Vec<_> = entries.map(|e| (e.name.clone(), e.log.clone())).collect();
            (
                entries,
                std::mem::take(&mut orders.dropped),
                std::mem::take(&mut orders.begun),
                std::mem::take(&mut orders.replacements),
                orders.session.take(),
            )
        };
        let adopted = std::mem::take(&mut lock(&shared.orders).adopted);
        self.adopted.extend(adopted);
        // The tabs first: a journal that no tab has gets one at the end.
        self.session = session.or(self.session.take());
        if let Some(text) = &self.session {
            let result = write_session(folder, text);
            if result.is_ok() {
                self.session = None;
            }
            self.problem(0, result);
        }
        for key in dropped {
            self.release(key, None);
            if let Some(journal) = self.journals.remove(&key) {
                journal.give_up();
            }
            let result = discard(&self.shared.folder, key);
            if result.is_ok() {
                self.problem(key, Ok(()));
            }
        }
        let mut written = 0;
        for (name, log) in entries {
            let news = std::mem::take(&mut *lock(&log.news));
            let failed = lock(&self.shared.orders).problems.contains_key(&name.key);
            let Some(latest) = &news.latest else {
                continue;
            };
            let result = self.write_one(&name, &news, latest, failed);
            if let Ok(count) = &result {
                written += count;
            } else {
                // Keeps it for the next time, unless there is something newer.
                let mut now = lock(&log.news);
                now.restart = true;
                if now.latest.is_none() {
                    now.latest = news.latest;
                }
            }
            self.problem(name.key, result.map(|_| ()));
        }
        for (key, temporary) in begun {
            if let Some(journal) = self.journals.get_mut(&key) {
                let content = Out::default().path(&temporary);
                let result = journal.add(Kind::Begun, &content);
                self.problem(key, result);
            }
        }
        for (key, replacement) in replacements {
            if let Some(journal) = self.journals.get_mut(&key) {
                let result = journal.replacing(&replacement);
                self.problem(key, result);
            }
        }
        written
    }

    /// The journal of the last time is not needed any more.
    fn release(&mut self, key: u64, now: Option<&Arc<Lasting>>) {
        if let Some(copy) = self.adopted.remove(&key)
            && now.is_none_or(|now| !Arc::ptr_eq(now, &copy))
        {
            copy.needed.store(false, Ordering::Relaxed);
        }
    }

    fn write_one(
        &mut self,
        name: &Name,
        news: &News,
        latest: &Latest,
        failed: bool,
    ) -> io::Result<u64> {
        let shared = self.shared;
        let folder = &shared.folder;
        if !latest.dirty {
            // Undone up to what is on the disk, or saved.
            self.release(name.key, None);
            if let Some(journal) = self.journals.remove(&name.key) {
                journal.give_up();
            }
            discard(folder, name.key)?;
            return Ok(0);
        }
        if let Some(journal) = self.journals.get_mut(&name.key)
            && !news.restart
            && !failed
            && (journal.len < LONG || journal.len < journal.first.saturating_mul(3))
        {
            let before = journal.len;
            journal.append(&news.splices, latest)?;
            return Ok(journal.len - before);
        }
        let all = journals(folder)?;
        let last = all.iter().find(|found| found.key == name.key);
        let generation = last.map_or(0, |found| found.generation) + 1;
        let journal = Journal::begin(folder, name, generation, latest);
        let journal = match journal {
            Ok(journal) => journal,
            Err(error) => {
                let path = journal_path(folder, name.key, generation);
                let _ = fs::remove_file(path.with_extension(UNFINISHED));
                return Err(error);
            }
        };
        stage("checkpoint-written");
        let copy = journal.origin.as_ref().and_then(|o| o.copy.clone());
        if let Some(copy) = &copy {
            copy.needed.store(true, Ordering::Relaxed);
        }
        self.release(name.key, copy.as_ref());
        for found in all.iter().filter(|found| found.key == name.key) {
            fs::remove_file(&found.path)?;
        }
        let len = journal.len;
        if let Some(old) = self.journals.insert(name.key, journal) {
            let new = &self.journals[&name.key];
            old.release(new.origin.as_ref());
        }
        Ok(len)
    }
}

impl Journal {
    /// Does not need its copy of the original any more, unless another one
    /// does.
    fn release(&self, other: Option<&Origin>) {
        let copy = |origin: Option<&Origin>| origin.and_then(|o| o.copy.clone());
        if let Some(mine) = copy(self.origin.as_ref())
            && copy(other).is_none_or(|other| !Arc::ptr_eq(&mine, &other))
        {
            mine.needed.store(false, Ordering::Relaxed);
        }
    }

    fn give_up(self) {
        self.release(None);
        drop(self.file);
        let _ = fs::remove_file(self.path);
    }

    fn replacing(&mut self, replacement: &Replacement) -> io::Result<()> {
        let content = Out::default()
            .number(replacement.number)
            .path(&replacement.target)
            .path(&replacement.temporary)
            .evidence(&replacement.evidence)
            .number(replacement.sample);
        self.add(Kind::Saving, &content)
    }

    fn add(&mut self, kind: Kind, content: &Out) -> io::Result<()> {
        let mut out = Vec::new();
        record(&mut out, self.len, kind, content);
        self.put(&mut out)?;
        self.file.sync_data()
    }
}

// The session.

const SESSION: &str = "session.txt";
const SESSION_OLD: &str = "session.old.txt";
/// The last line of a session that is complete.
const END: &str = "end";

fn write_session(folder: &Path, text: &str) -> io::Result<()> {
    let (path, new) = (folder.join(SESSION), folder.join("session.new.txt"));
    let mut file = File::create(&new)?;
    file.write_all(text.as_bytes())?;
    file.write_all(format!("{END}\n").as_bytes())?;
    file.sync_all()?;
    drop(file);
    stage("session");
    if whole(&path).is_some() {
        fs::rename(&path, folder.join(SESSION_OLD))?;
    }
    fs::rename(&new, &path)
}

fn whole(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let text = text.strip_suffix(&format!("{END}\n"))?;
    Some(text.to_owned())
}

/// The session as it was written the last time. `None` when there is none.
pub fn read_session(folder: &Path) -> Option<String> {
    whole(&folder.join(SESSION)).or_else(|| whole(&folder.join(SESSION_OLD)))
}

// Reading.

/// The file under the changes, as a journal describes it.
#[derive(Debug, Clone)]
pub struct Base {
    /// The name of the copy in the folder of the store.
    copy: Option<PathBuf>,
    pub path: PathBuf,
    pub evidence: Evidence,
    sample: u64,
    blocks: Vec<(u64, u64)>,
}

/// What a journal says.
#[derive(Debug)]
pub struct Recovered {
    pub name: Name,
    pub base: Option<Base>,
    pub pieces: Pieces,
    pub added: Arc<Added>,
    /// The end of the journal was not complete.
    pub torn: bool,
    /// A save was under way, or the program ended right after it.
    pub replacement: Option<(Replacement, Vec<Splice>)>,
    /// The temporary file of that save.
    pub leftover: Option<PathBuf>,
}

/// Why the changes cannot be shown now. They are kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    /// The file is not the one that was edited.
    Changed,
    Gone,
    Other(String),
}

impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Trouble::Changed => f.write_str("the file is not the one that was edited"),
            Trouble::Gone => f.write_str("the file is not there"),
            Trouble::Other(why) => f.write_str(why),
        }
    }
}

impl From<io::Error> for Trouble {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::NotFound => Trouble::Gone,
            _ => Trouble::Other(error.to_string()),
        }
    }
}

/// Which document this is, without reading all of the journal.
pub fn name(folder: &Path, key: u64) -> io::Result<Name> {
    let mut last = io::Error::from(io::ErrorKind::NotFound);
    for found in journals(folder)?.iter().filter(|found| found.key == key) {
        let head = Records::open(&found.path, MAGIC).map(|mut records| records.next());
        match head {
            Ok(Some((Kind::Head, head))) => {
                if let Some((name, _)) = read_head(&mut In(&head)) {
                    return Ok(name);
                }
            }
            Ok(_) => {}
            Err(error) => last = error,
        }
    }
    Err(last)
}

/// Reads the last journal of a document that is good for something.
pub fn recover(folder: &Path, key: u64, private: Option<&Path>) -> io::Result<Recovered> {
    let mut last = Err(io::ErrorKind::NotFound.into());
    for found in journals(folder)?.iter().filter(|found| found.key == key) {
        let records = Records::open(&found.path, MAGIC);
        match records.and_then(|records| read(records, private)) {
            Ok(mut recovered) => {
                recovered.torn |= last
                    .as_ref()
                    .is_err_and(|error: &io::Error| error.kind() != io::ErrorKind::NotFound);
                return Ok(recovered);
            }
            Err(error) => last = Err(error),
        }
    }
    last
}

fn read(mut records: Records, private: Option<&Path>) -> io::Result<Recovered> {
    let damaged = || io::Error::other("the journal is damaged at its start");
    let Some((Kind::Head, head)) = records.next() else {
        return Err(damaged());
    };
    let (name, mut base) = read_head(&mut In(&head)).ok_or_else(damaged)?;
    let added = Arc::new(Added::new(private.map(Path::to_path_buf)));
    // Where bytes of the journal's store are in ours.
    let mut places: BTreeMap<u64, (u64, u64)> = BTreeMap::new();
    let mut tree: Option<Pieces> = None;
    let mut number = 0;
    let mut first = 0;
    let mut splices: Vec<Splice> = Vec::new();
    let mut replacement: Option<Replacement> = None;
    let mut leftover = None;
    let mut torn = false;
    while let Some((kind, content)) = records.next() {
        let mut content = In(&content);
        let understood = (|| {
            match (kind, &mut tree) {
                (Kind::Data, _) => {
                    let start = content.number()?;
                    let bytes = content.bytes()?;
                    let Ok(to) = added.append(bytes) else {
                        return None;
                    };
                    places.insert(start, (bytes.len() as u64, to + ADDED));
                }
                (Kind::Block, _) => {
                    let block = (content.number()?, content.number()?);
                    if let Some(base) = &mut base {
                        base.blocks.push(block);
                    }
                }
                (Kind::Tree, None) => {
                    number = content.number()?;
                    first = number;
                    let pieces = inward(&content.pieces()?, &places)?;
                    tree = Some(Pieces::of(&pieces));
                }
                (Kind::Splice, Some(tree)) => {
                    let splice = Splice {
                        number: content.number()?,
                        at: content.number()?,
                        removed: content.number()?,
                        parts: inward(&content.pieces()?, &places)?,
                        around: [None; 2],
                    };
                    let end = splice.at.checked_add(splice.removed)?;
                    if splice.number <= number || end > tree.len() {
                        return None;
                    }
                    number = splice.number;
                    *tree = tree.replace(splice.at..end, &splice.parts);
                    splices.push(splice);
                }
                (Kind::Begun, _) => leftover = Some(content.path()?),
                (Kind::Saving, Some(_)) => {
                    let new = Replacement {
                        number: content.number()?,
                        target: content.path()?,
                        temporary: content.path()?,
                        evidence: content.evidence()?,
                        sample: content.number()?,
                    };
                    leftover = Some(new.temporary.clone());
                    replacement = (new.number >= first).then_some(new);
                }
                _ => return None,
            }
            Some(())
        })();
        if understood.is_none() {
            torn = true;
            break;
        }
    }
    // What was changed while the file was written, or after it.
    let replacement = replacement.map(|new| {
        splices.retain(|splice| splice.number > new.number);
        (new, splices)
    });
    Ok(Recovered {
        name,
        base,
        pieces: tree.ok_or_else(damaged)?,
        added,
        torn: torn || records.torn(),
        replacement,
        leftover,
    })
}

fn read_head(head: &mut In<'_>) -> Option<(Name, Option<Base>)> {
    let name = Name {
        key: head.number()?,
        untitled: u32::try_from(head.number()?).ok()?,
        path: head.path()?,
    };
    if head.number()? == 0 {
        return Some((name, None));
    }
    let copy = head.path()?;
    let base = Base {
        copy: (!copy.as_os_str().is_empty()).then_some(copy),
        path: head.path()?,
        evidence: head.evidence()?,
        sample: head.number()?,
        blocks: Vec::new(),
    };
    Some((name, Some(base)))
}

/// Pieces of the journal's store as pieces of ours.
fn inward(pieces: &[Piece], places: &BTreeMap<u64, (u64, u64)>) -> Option<Vec<Piece>> {
    let mut out = Vec::with_capacity(pieces.len());
    for piece in pieces {
        if piece.start < ORIGINAL {
            out.push(*piece);
            continue;
        }
        let mut at = piece.start;
        let end = piece.start.checked_add(piece.len)?;
        while at < end {
            let (start, (len, to)) = places.range(..=at).next_back()?;
            let part = (start + len).min(end).checked_sub(at).filter(|n| *n > 0)?;
            out.push(Piece {
                start: to + (at - start),
                len: part,
            });
            at += part;
        }
    }
    Some(out)
}

impl Recovered {
    /// Whether the file was replaced by a save that the program did not see
    /// the end of. Then the changes are in it, and only those made since are
    /// left. `true` when nothing is left.
    pub fn settle(&mut self, identify: Identify) -> bool {
        let Some((replacement, since)) = self.replacement.take() else {
            return false;
        };
        let Ok(now) = FileSource::open_with(&replacement.target, identify) else {
            return false;
        };
        let (is, was) = (now.evidence(), replacement.evidence);
        let same = is.len == was.len && (is.id.is_none() || was.id.is_none() || is.id == was.id);
        if !same || now.sample().ok() != Some(replacement.sample) {
            return false;
        }
        self.leftover = None;
        let mut pieces = Pieces::whole(was.len);
        for splice in &since {
            // Bytes that only the old file had are gone, but these changes
            // are none that can need them, unless something was undone.
            if splice.parts.iter().any(|part| part.start < ORIGINAL) {
                return false;
            }
            let end = splice.at + splice.removed;
            pieces = pieces.replace(splice.at..end, &splice.parts);
        }
        self.name.path = replacement.target.clone();
        self.name.untitled = 0;
        self.pieces = pieces;
        self.base = Some(Base {
            copy: None,
            path: replacement.target,
            evidence: is,
            sample: replacement.sample,
            blocks: Vec::new(),
        });
        since.is_empty()
    }

    /// The original, if it is still what was edited. With `at` it is looked
    /// for there. `touched` when this program changed it and put it back.
    pub fn original(
        &self,
        store: &Path,
        at: Option<&Path>,
        touched: bool,
        identify: Identify,
        folders: &Folders<'_>,
    ) -> Result<Arc<dyn Source>, Trouble> {
        let Some(base) = &self.base else {
            return Ok(Arc::new(crate::source::Memory(Vec::new())));
        };
        if let Some(copy) = &base.copy {
            let path = store.join(copy);
            let source = FileSource::from_copy(&path, &base.path, base.evidence, identify)
                .map_err(|error| {
                    Trouble::Other(format!("the copy of the file cannot be read: {error}"))
                })?;
            if source.sample()? != base.sample {
                // It is of no use, but the user may want to look at it.
                return Err(Trouble::Other("the copy of the file is damaged".into()));
            }
            return Ok(Arc::new(source));
        }
        let path = at.unwrap_or(&base.path);
        let source = FileSource::open_with(path, identify)?;
        let is = source.evidence();
        let fits = match at {
            Some(_) => is.len == base.evidence.len,
            None if touched => is.len == base.evidence.len && is.id == base.evidence.id,
            None => is.fits(&base.evidence),
        };
        if !fits || source.sample()? != base.sample {
            return Err(Trouble::Changed);
        }
        for (index, sum) in &base.blocks {
            if digest::block(&source, *index)? != *sum {
                return Err(Trouble::Changed);
            }
        }
        // Nobody else may write to it from now on.
        let safe = source.secure(How::Usual, folders, &Progress::default());
        match safe {
            Ok(Some(safe)) => Ok(safe),
            Ok(None) => Ok(Arc::new(source)),
            Err(crate::source::Refusal::Busy) => Err(Trouble::Other(
                "another program has the file open for writing".into(),
            )),
            Err(crate::source::Refusal::Changed) => Err(Trouble::Changed),
            Err(crate::source::Refusal::Failed(why)) => Err(Trouble::Other(why)),
        }
    }

    /// Bytes that are not in the original.
    pub fn read_added(&self, at: u64, buf: &mut [u8]) -> io::Result<usize> {
        match at.checked_sub(ADDED) {
            Some(at) => self.added.read_at(at, buf),
            None => Err(io::Error::other("the original is not there")),
        }
    }

    /// The files in the store that it needs.
    pub fn copy(&self, store: &Path) -> Option<PathBuf> {
        Some(store.join(self.base.as_ref()?.copy.as_ref()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Document, Edit, Kind as Step};
    use crate::pages::{Bytes, Cache, Host, Pager};
    use crate::source::{COPY_LIMIT, Memory};
    use crate::testing::temp_root;

    fn folder(name: &str) -> PathBuf {
        let folder = temp_root().join(format!("recovery-{name}"));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn start(folder: &Path) -> Recorder {
        let store = Store::open(folder).unwrap();
        Recorder::start(store, Duration::from_secs(60), Arc::new(|| {})).unwrap()
    }

    fn untitled(key: u64) -> Name {
        let path = PathBuf::new();
        let untitled = 1;
        Name {
            key,
            untitled,
            path,
        }
    }

    fn document(source: Arc<dyn Source>) -> Document {
        let pager = Pager::new(source, Cache::new(1 << 20), Host::silent());
        Document::new(pager.unwrap())
    }

    fn put(document: &mut Document, range: Range<u64>, bytes: &[u8]) {
        let bytes = bytes.into();
        let edit = Edit { range, bytes };
        let marks = ((0, 0), (0, 0));
        document.edit(vec![edit], Step::Alone, marks).unwrap();
    }

    fn all(document: &Document) -> Vec<u8> {
        let mut out = vec![0; document.len() as usize];
        assert_eq!(document.snapshot().read_at(0, &mut out).unwrap(), out.len());
        out
    }

    /// The content that a journal gives back.
    fn content(folder: &Path, recovered: &Recovered) -> Result<Vec<u8>, Trouble> {
        if recovered.base.is_none() {
            let mut out = Vec::new();
            for part in recovered.pieces.parts(0..recovered.pieces.len()) {
                let mut bytes = vec![0; part.len as usize];
                recovered.added.read_at(part.start - ADDED, &mut bytes)?;
                out.extend(bytes);
            }
            return Ok(out);
        }
        let folders = Folders {
            private: folder,
            recovery: Some(folder),
            limit: COPY_LIMIT,
        };
        let source = recovered.original(folder, None, false, |_| None, &folders)?;
        let added = recovered.added.clone();
        let pager = Pager::with_added(source, added, Cache::new(1 << 20), Host::silent());
        let pieces = recovered.pieces.clone();
        Ok(all(&Document::restored(pager.unwrap(), pieces)))
    }

    #[test]
    fn a_journal_cut_anywhere_gives_a_state_that_there_was() {
        let folder = folder("cut");
        let recorder = start(&folder);
        let mut document = document(Arc::new(Memory(Vec::new())));
        document.set_log(recorder.add(untitled(5)));
        let mut states = Vec::new();
        for i in 0..30_u64 {
            match i % 5 {
                4 => drop(document.undo()),
                3 => put(&mut document, 1..3, b""),
                _ => put(&mut document, i / 3..i / 3, format!("<{i}>").as_bytes()),
            }
            states.push(all(&document));
            recorder.flush().unwrap();
        }
        let path = journals(&folder).unwrap()[0].path.clone();
        let whole = fs::read(&path).unwrap();
        let mut seen = states.len();
        let mut readable = true;
        let parse = |bytes: &[u8]| {
            let file = Box::new(io::Cursor::new(bytes.to_vec()));
            Records::of(file, bytes.len() as u64, MAGIC).and_then(|records| read(records, None))
        };
        for end in (0..=whole.len()).rev() {
            let Ok(recovered) = parse(&whole[..end]) else {
                readable = false;
                continue;
            };
            assert!(readable, "not longer, but readable at {end}");
            let content = content(&folder, &recovered).unwrap();
            let earlier = states[..seen].iter().rposition(|s| *s == content);
            seen = 1 + earlier.expect("a state that there was, and not a newer one");
            assert_eq!(recovered.torn, recovered.torn && end < whole.len());
        }
        assert!(!readable && seen == 1);
        // One wrong byte ends it there, too.
        for at in 0..whole.len() {
            let mut damaged = whole.clone();
            damaged[at] ^= 0x10;
            if let Ok(recovered) = parse(&damaged) {
                assert!(recovered.torn);
                assert!(states.contains(&content(&folder, &recovered).unwrap()));
            }
        }
    }

    #[test]
    fn a_long_journal_is_written_anew() {
        let folder = folder("long");
        let recorder = start(&folder);
        let mut document = document(Arc::new(Memory(Vec::new())));
        document.set_log(recorder.add(untitled(6)));
        let much = vec![7; 900_000];
        for i in 0..20 {
            // Nothing but the last one stays in the content.
            let len = document.len();
            put(&mut document, 0..len, &much[i..]);
            recorder.flush().unwrap();
        }
        let found = journals(&folder).unwrap();
        assert_eq!(found.len(), 1);
        assert!(found[0].generation > 1);
        assert!(fs::metadata(&found[0].path).unwrap().len() < 3 * LONG);
        let recovered = recover(&folder, 6, None).unwrap();
        assert_eq!(content(&folder, &recovered).unwrap(), all(&document));
        assert!(!recovered.torn);
        // Undo needs what is in no journal any more.
        document.undo();
        document.undo();
        recorder.flush().unwrap();
        let recovered = recover(&folder, 6, None).unwrap();
        assert_eq!(content(&folder, &recovered).unwrap(), all(&document));
        while document.undo().is_some() {}
        recorder.flush().unwrap();
        assert!(journals(&folder).unwrap().is_empty());
    }

    #[test]
    fn changes_to_a_file_come_back_with_its_copy() {
        let folder = folder("copy");
        let path = folder.join("a.txt");
        fs::write(&path, b"one two three").unwrap();
        let folders = Folders {
            private: &folder,
            recovery: Some(&folder),
            limit: COPY_LIMIT,
        };
        let shared = FileSource::open(&path).unwrap();
        let safe = shared.secure(How::Usual, &folders, &Progress::default());
        let safe = safe.unwrap().unwrap();
        let recorder = start(&folder);
        let mut document = document(safe);
        let name = Name {
            key: 7,
            untitled: 0,
            path: path.clone(),
        };
        document.set_log(recorder.add(name.clone()));
        put(&mut document, 4..7, b"2");
        recorder.flush().unwrap();
        drop((document, recorder));
        // Whatever happens to the file.
        fs::write(&path, b"something else").unwrap();
        let recovered = recover(&folder, 7, None).unwrap();
        assert_eq!(recovered.name, name);
        assert_eq!(content(&folder, &recovered).unwrap(), b"one 2 three");
        let copy = recovered.copy(&folder).unwrap();
        assert_eq!(copies(&folder), std::slice::from_ref(&copy));
        fs::write(&copy, b"one two thrEe").unwrap();
        assert!(content(&folder, &recovered).is_err());
        discard(&folder, 7).unwrap();
        assert!(keys(&folder).unwrap().is_empty());
    }

    #[test]
    fn a_large_file_must_be_the_one_that_was_edited() {
        let folder = folder("large");
        let path = folder.join("a.bin");
        let len = COPY_LIMIT + 5_000_000;
        File::create(&path).unwrap().set_len(len).unwrap();
        let recorder = start(&folder);
        let shared = FileSource::open(&path).unwrap();
        let folders = Folders {
            private: &folder,
            recovery: Some(&folder),
            limit: COPY_LIMIT,
        };
        let safe = shared.secure(How::Usual, &folders, &Progress::default());
        let mut document = document(safe.unwrap().unwrap());
        let name = Name {
            key: 8,
            untitled: 0,
            path: path.clone(),
        };
        document.set_log(recorder.add(name));
        // In a block that is no sample.
        let at = 100 * BLOCK + 10;
        put(&mut document, at..at + 3, b"abc");
        recorder.flush().unwrap();
        drop((document, recorder, shared));
        let recovered = recover(&folder, 8, None).unwrap();
        let open = |at: Option<&Path>, touched| {
            let source = recovered.original(&folder, at, touched, |_| None, &folders);
            source.map(|source| source.len())
        };
        assert_eq!(open(None, false), Ok(len));
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        let write = |at, bytes: &[u8]| {
            let file = OpenOptions::new().write(true).open(&path).unwrap();
            write_at(&file, at, bytes).unwrap();
            file.set_modified(modified).unwrap();
        };
        write(at + 50, b"x");
        assert_eq!(open(None, false), Err(Trouble::Changed));
        write(at + 50, b"\0");
        assert_eq!(open(None, false), Ok(len));
        let moved = folder.join("b.bin");
        fs::rename(&path, &moved).unwrap();
        assert_eq!(open(None, false), Err(Trouble::Gone));
        assert_eq!(open(Some(&moved), false), Ok(len));
        fs::remove_file(moved).unwrap();
    }

    #[test]
    fn a_save_is_recognized_when_the_program_ended_after_it() {
        let folder = folder("saved");
        let path = folder.join("a.txt");
        fs::write(&path, b"one two").unwrap();
        for newer in [false, true] {
            fs::write(&path, b"one two").unwrap();
            let recorder = start(&folder);
            let mut document = document(Arc::new(Memory(b"one two".to_vec())));
            document.set_log(recorder.add(untitled(9)));
            put(&mut document, 0..3, b"1");
            recorder.flush().unwrap();
            let number = document.number();
            let new = folder.join("a.new");
            fs::write(&new, all(&document)).unwrap();
            let source = FileSource::open(&new).unwrap();
            let replacement = Replacement {
                number,
                target: path.clone(),
                temporary: new.clone(),
                evidence: source.evidence(),
                sample: source.sample().unwrap(),
            };
            if newer {
                put(&mut document, 0..0, b"0 ");
            }
            recorder.replacing(9, replacement).unwrap();
            // It ended before the file was replaced.
            let mut recovered = recover(&folder, 9, None).unwrap();
            assert!(!recovered.settle(|_| None));
            assert_eq!(recovered.leftover.as_deref(), Some(&*new));
            drop(source);
            fs::rename(&new, &path).unwrap();
            let mut recovered = recover(&folder, 9, None).unwrap();
            assert_eq!(recovered.settle(|_| None), !newer);
            assert_eq!(recovered.leftover, None);
            assert_eq!(recovered.name.path, path);
            assert_eq!(content(&folder, &recovered).unwrap(), all(&document));
            recorder.discard(9);
            recorder.flush().unwrap();
        }
    }

    #[test]
    fn a_failure_is_told_and_mended() {
        let folder = folder("failure");
        let recorder = start(&folder);
        let mut document = document(Arc::new(Memory(Vec::new())));
        document.set_log(recorder.add(untitled(10)));
        // A folder where the journal is to be.
        let blocked = journal_path(&folder, 10, 1).with_extension(UNFINISHED);
        fs::create_dir(&blocked).unwrap();
        put(&mut document, 0..0, b"abc");
        assert!(recorder.flush().is_err());
        assert!(recorder.problem().is_some());
        put(&mut document, 3..3, b"def");
        fs::remove_dir(&blocked).unwrap();
        assert_eq!(recorder.flush(), Ok(()));
        assert_eq!(recorder.problem(), None);
        let recovered = recover(&folder, 10, None).unwrap();
        assert_eq!(content(&folder, &recovered).unwrap(), b"abcdef");
    }

    #[test]
    fn a_session_that_is_damaged_gives_the_one_before() {
        let folder = folder("session");
        assert_eq!(read_session(&folder), None);
        write_session(&folder, "first\n").unwrap();
        write_session(&folder, "second\n").unwrap();
        assert_eq!(read_session(&folder).as_deref(), Some("second\n"));
        fs::write(folder.join(SESSION), "sec").unwrap();
        assert_eq!(read_session(&folder).as_deref(), Some("first\n"));
        write_session(&folder, "third\n").unwrap();
        assert_eq!(read_session(&folder).as_deref(), Some("third\n"));
        #[cfg(windows)]
        {
            let store = Store::open(&folder).unwrap();
            assert!(Store::open(&folder).is_err());
            drop(store);
            assert!(Store::open(&folder).is_ok());
        }
    }
}
