//! Writes changes that keep the length into the file itself, for files that
//! are too large to be written anew.
//!
//! This is the only way in which a file can be left half changed. So the old
//! and the new bytes are put on the disk first, and the next start can finish
//! the work or take it back. Nothing is written where the file has neither.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use crate::added::write_at;
use crate::document::{Moved, Snapshot};
use crate::metrics::stage;
use crate::pieces::{ADDED, ORIGINAL, Piece};
use crate::recovery::{In, Kind, Out, Records, record};
use crate::source::{Evidence, FileSource, Folders, How, Identify, Origin, Progress, Source};
use crate::text;
use crate::tuning;

const MAGIC: &[u8; 8] = b"OXPATCH1";

/// The ranges that differ from the file, if it can be patched.
pub fn plan(snapshot: &Snapshot) -> Result<Vec<Range<u64>>, String> {
    let (base, source) = snapshot.base();
    let mut out: Vec<Range<u64>> = Vec::new();
    let mut at = 0;
    let moved = "The changes move other bytes, so the file has to be saved as a whole";
    for piece in snapshot.pieces() {
        let end = at + piece.len;
        if (base..base + ORIGINAL).contains(&piece.start) {
            if piece.start - base != at {
                return Err(moved.into());
            }
        } else {
            match out.last_mut() {
                Some(last) if last.end == at => last.end = end,
                _ => out.push(at..end),
            }
        }
        at = end;
    }
    if source.is_none_or(|source| source.len() != at) {
        return Err(moved.into());
    }
    let total: u64 = out.iter().map(|range| range.end - range.start).sum();
    if total > tuning::get().in_place {
        return Err(format!(
            "More than {} changed",
            text::length(tuning::get().in_place)
        ));
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Part {
    at: u64,
    old: Vec<u8>,
    new: Vec<u8>,
}

pub struct Job {
    pub snapshot: Snapshot,
    pub ranges: Vec<Range<u64>>,
    /// The number of the document, for the name of the record.
    pub key: u64,
    pub folder: PathBuf,
    pub private: PathBuf,
    /// See [`Folders::limit`].
    pub limit: u64,
    pub identify: Identify,
}

impl std::fmt::Debug for Job {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Job")
            .field("ranges", &self.ranges)
            .finish_non_exhaustive()
    }
}

/// Why a file was not patched.
pub struct Failure {
    pub why: String,
    /// The file as it is open now, when the old one is of no use.
    pub source: Option<Arc<dyn Source>>,
}

impl std::fmt::Debug for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.why)
    }
}

fn whole(source: &dyn Source, range: &Range<u64>) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0; (range.end - range.start) as usize];
    match source.read_at(range.start, &mut bytes)? {
        read if read == bytes.len() => Ok(bytes),
        _ => Err(io::ErrorKind::UnexpectedEof.into()),
    }
}

/// Opens a file for this program alone; others may at most read it.
fn alone(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 1);
    options.open(path)
}

fn read_file(file: &File, at: u64, count: usize) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0; count];
    let mut done = 0;
    while done < count {
        let (part, at) = (&mut bytes[done..], at + done as u64);
        #[cfg(windows)]
        let read = std::os::windows::fs::FileExt::seek_read(file, part, at)?;
        #[cfg(unix)]
        let read = std::os::unix::fs::FileExt::read_at(file, part, at)?;
        if read == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        done += read;
    }
    Ok(bytes)
}

fn put(file: &File, parts: &[Part], new: bool) -> io::Result<()> {
    for part in parts {
        write_at(file, part.at, if new { &part.new } else { &part.old })?;
        if new {
            stage("patch-writing");
        }
    }
    // Set by hand, it stays the same when the file is closed.
    let _ = file.set_modified(SystemTime::now());
    file.sync_all()?;
    for part in parts {
        let wanted = if new { &part.new } else { &part.old };
        if read_file(file, part.at, wanted.len())? != *wanted {
            return Err(io::Error::other(
                "the disk does not give back what was written",
            ));
        }
    }
    Ok(())
}

fn record_path(folder: &Path, key: u64) -> PathBuf {
    folder.join(format!("{key:016x}.patch"))
}

/// Can take long. On success returns the file as it is now, and where the
/// old bytes are kept.
pub fn patch(job: &Job) -> Result<(Arc<dyn Source>, Moved), Failure> {
    let plain = |error: io::Error| Failure {
        why: error.to_string(),
        source: None,
    };
    let (base, source) = job.snapshot.base();
    let origin = source.and_then(|source| Some((source.clone(), source.origin()?)));
    let Some((source, origin)) = origin.filter(|(_, origin)| origin.evidence.id.is_some()) else {
        return Err(Failure {
            why: "it cannot be told for sure which file this is".into(),
            source: None,
        });
    };
    let mut parts = Vec::new();
    for range in &job.ranges {
        parts.push(Part {
            at: range.start,
            old: whole(&*source, range).map_err(plain)?,
            new: whole(&job.snapshot, range).map_err(plain)?,
        });
    }
    let mut moved = Moved::new();
    for part in &parts {
        let to = job.snapshot.added().append(&part.old).map_err(plain)?;
        moved.push((base + part.at, part.old.len() as u64, to + ADDED));
    }
    let path = record_path(&job.folder, job.key);
    let mut log = write_record(&path, job.key, &origin, &parts).map_err(plain)?;
    stage("patch-recorded");
    let mut result = None;
    source.exclusively(&mut || {
        result = Some(change(&origin, &parts, &mut log, job.identify));
    });
    drop(log);
    match result {
        Some(Ok(new)) => {
            // The journal of the document goes first: until then the record
            // says that its changes are in the file.
            Ok((Arc::new(new), moved))
        }
        Some(Err((error, touched))) => {
            let mut now: Option<Arc<dyn Source>> = None;
            if touched {
                let folders = Folders {
                    private: &job.private,
                    recovery: Some(&job.folder),
                    limit: job.limit,
                };
                // It has its old bytes, but another time.
                now = FileSource::open_with(&origin.path, job.identify)
                    .ok()
                    .and_then(|file| {
                        let safe = file.secure(How::Usual, &folders, &Progress::default());
                        safe.ok()?
                    });
            }
            let mut why = error.to_string();
            if touched && now.is_none() {
                why.push_str(". The next start of Oxied offers to repair the file");
            } else {
                let _ = fs::remove_file(&path);
            }
            Err(Failure { why, source: now })
        }
        None => Err(plain(io::Error::other("nothing was written"))),
    }
}

/// Forgets the record of a patch that is complete.
pub fn forget(folder: &Path, key: u64) {
    let _ = fs::remove_file(record_path(folder, key));
}

/// With `true` the error came after something was written and taken back, or
/// that failed, too.
fn change(
    origin: &Origin,
    parts: &[Part],
    log: &mut (File, u64),
    identify: Identify,
) -> Result<FileSource, (io::Error, bool)> {
    let before = |error| (error, false);
    let file = alone(&origin.path).map_err(before)?;
    let now = Evidence::of(&file, identify).map_err(before)?;
    let changed = || io::Error::other("another program changed the file");
    if now != origin.evidence {
        return Err(before(changed()));
    }
    for part in parts {
        let there = read_file(&file, part.at, part.old.len()).map_err(before)?;
        if there != part.old {
            return Err(before(changed()));
        }
    }
    let written = put(&file, parts, true).and_then(|()| {
        stage("patch-written");
        let mut out = Vec::new();
        record(&mut out, log.1, Kind::Done, &Out::default());
        log.0.write_all(&out)?;
        log.0.sync_all()?;
        stage("patch-done");
        // While nobody else can write to it yet.
        FileSource::of(File::open(&origin.path)?, &origin.path, identify)
    });
    written.map_err(|error| match put(&file, parts, false) {
        Ok(()) => (error, true),
        Err(worse) => {
            let why = format!("{error}, and then its old bytes could not be written: {worse}");
            (io::Error::other(why), true)
        }
    })
}

/// Returns the open record and its length.
fn write_record(path: &Path, key: u64, origin: &Origin, parts: &[Part]) -> io::Result<(File, u64)> {
    let mut out = MAGIC.to_vec();
    let head = Out::default().number(key).path(&origin.path);
    record(&mut out, 0, Kind::Head, &head.evidence(&origin.evidence));
    let mut count = 0;
    for part in parts {
        // In portions, so that no record is too long.
        let size = 16 * 1024 * 1024;
        for (n, (old, new)) in part.old.chunks(size).zip(part.new.chunks(size)).enumerate() {
            let at = part.at + (n * size) as u64;
            let content = Out::default().number(at).bytes(old).bytes(new);
            record(&mut out, 0, Kind::Range, &content);
            count += 1;
        }
    }
    record(&mut out, 0, Kind::Tree, &Out::default().number(count));
    let mut file = File::create(path)?;
    file.write_all(&out)?;
    file.sync_all()?;
    Ok((file, out.len() as u64))
}

/// A patch that the program did not see the end of.
#[derive(Debug)]
pub struct Pending {
    pub key: u64,
    pub path: PathBuf,
    evidence: Evidence,
    parts: Vec<Part>,
    record: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// The file has its old bytes.
    Old,
    New,
    /// Some of both.
    Partly,
    /// Something else is there, or the file is not.
    Unknown(String),
}

/// The patches that were interrupted. Records that are not complete are
/// deleted: nothing was written then.
pub fn pending(folder: &Path) -> Vec<Pending> {
    let Ok(files) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let paths = files.flatten().map(|entry| entry.path());
    let paths = paths.filter(|path| path.extension().is_some_and(|e| e == "patch"));
    let mut out = Vec::new();
    for path in paths {
        match read(&path) {
            Ok(Some(pending)) => out.push(pending),
            Ok(None) => {
                let _ = fs::remove_file(path);
            }
            // Out of reach for now.
            Err(_) => {}
        }
    }
    out
}

fn read(path: &Path) -> io::Result<Option<Pending>> {
    let mut records = match Records::open(path, MAGIC) {
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        other => other?,
    };
    let mut head = None;
    let mut parts = Vec::new();
    while let Some((kind, content)) = records.next() {
        let mut content = In(&content);
        match kind {
            Kind::Head => {
                head = (|| Some((content.number()?, content.path()?, content.evidence()?)))();
            }
            Kind::Range => {
                let part = (|| {
                    Some(Part {
                        at: content.number()?,
                        old: content.bytes()?.to_vec(),
                        new: content.bytes()?.to_vec(),
                    })
                })();
                parts.extend(part);
            }
            Kind::Tree if content.number() == Some(parts.len() as u64) => {
                return Ok(head.map(|(key, target, evidence)| Pending {
                    key,
                    path: target,
                    evidence,
                    parts,
                    record: path.to_path_buf(),
                }));
            }
            _ => return Ok(None),
        }
    }
    Ok(None)
}

impl Pending {
    pub fn bytes(&self) -> u64 {
        self.parts.iter().map(|part| part.new.len() as u64).sum()
    }

    pub fn state(&self, identify: Identify) -> State {
        match File::open(&self.path).and_then(|file| self.look(&file, identify)) {
            Ok(state) => state,
            Err(error) => State::Unknown(error.to_string()),
        }
    }

    fn look(&self, file: &File, identify: Identify) -> io::Result<State> {
        let now = Evidence::of(file, identify)?;
        if now.len != self.evidence.len || now.id != self.evidence.id {
            return Ok(State::Unknown("it is another file now".into()));
        }
        let (mut old, mut new) = (true, true);
        for part in &self.parts {
            let there = read_file(file, part.at, part.old.len())?;
            old &= there == part.old;
            new &= there == part.new;
            // A disk can stop in the middle of a range.
            let pairs = part.old.iter().zip(&part.new);
            if !there.iter().zip(pairs).all(|(b, (o, n))| b == o || b == n) {
                let why = format!("something else was written at {}", part.at);
                return Ok(State::Unknown(why));
            }
        }
        Ok(match (old, new) {
            (_, true) => State::New,
            (true, _) => State::Old,
            _ => State::Partly,
        })
    }

    /// Writes the new bytes, or the old ones again.
    pub fn finish(&self, new: bool, identify: Identify) -> io::Result<()> {
        let file = alone(&self.path)?;
        if let State::Unknown(why) = self.look(&file, identify)? {
            return Err(io::Error::other(why));
        }
        put(&file, &self.parts, new)
    }

    /// Call it when nothing is left to be done.
    pub fn forget(&self) {
        let _ = fs::remove_file(&self.record);
    }
}

/// How bytes of the store are read.
pub type Read<'a> = &'a dyn Fn(u64, &mut [u8]) -> io::Result<usize>;

fn rows(out: &mut dyn Write, sign: char, start: u64, len: u64, read: Read<'_>) -> io::Result<()> {
    let mut bytes = vec![0; 32 * 1024];
    let mut at = 0;
    while at < len {
        let count = bytes.len().min((len - at) as usize);
        if read(start + at, &mut bytes[..count])? < count {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        for row in bytes[..count].chunks(32) {
            writeln!(out, "{sign} {}", crate::hex::digits(row))?;
        }
        at += count as u64;
    }
    Ok(())
}

/// Writes the differences to a file as text. `pieces` say what is where,
/// with the original at 0. `old` is the original, if it is there.
pub fn describe(
    out: &mut dyn Write,
    path: &Path,
    old_len: u64,
    pieces: &[Piece],
    read: Read<'_>,
    old: Option<&dyn Source>,
) -> io::Result<()> {
    let new_len: u64 = pieces.iter().map(|piece| piece.len).sum();
    writeln!(out, "Oxied changes 1")?;
    writeln!(out, "file {}", path.display())?;
    writeln!(out, "length {old_len} {new_len}")?;
    writeln!(
        out,
        "# At an offset of the old file, bytes are taken out (-) and put in (+)."
    )?;
    let mut told: Vec<(u64, u64, Vec<Piece>)> = Vec::new();
    let mut at = 0;
    let mut added: Vec<Piece> = Vec::new();
    let end = Piece {
        start: old_len,
        len: 0,
    };
    for piece in pieces.iter().chain([&end]) {
        if piece.start >= ORIGINAL || piece.start < at {
            added.push(*piece);
            continue;
        }
        if piece.start > at || !added.is_empty() {
            told.push((at, piece.start - at, std::mem::take(&mut added)));
        }
        at = piece.start + piece.len;
    }
    for (at, removed, added) in told {
        let count: u64 = added.iter().map(|piece| piece.len).sum();
        writeln!(out, "@ {at} -{removed} +{count}")?;
        if let Some(old) = old {
            rows(out, '-', at, removed, &|at, buf| old.read_at(at, buf))?;
        }
        for piece in added {
            rows(out, '+', piece.start, piece.len, read)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Document, Edit, Kind as Step};
    use crate::pages::{Cache, Host, Pager};
    use crate::testing::temp_root;

    const LIMIT: u64 = 100;

    /// Any file is another one, as on Windows; std cannot tell them apart.
    fn identify(_: &File) -> Option<crate::source::FileId> {
        Some((1, 1))
    }

    fn folder(name: &str) -> PathBuf {
        let folder = temp_root().join(format!("patch-{name}"));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn open(folder: &Path, len: usize) -> (PathBuf, Vec<u8>, Document) {
        let path = folder.join("a.bin");
        let bytes: Vec<u8> = (0..len).map(|i| (i * 7) as u8).collect();
        fs::write(&path, &bytes).unwrap();
        let folders = Folders {
            private: folder,
            recovery: Some(folder),
            limit: LIMIT,
        };
        let source = FileSource::open_with(&path, identify).unwrap();
        let safe = source.secure(How::Usual, &folders, &Progress::default());
        let safe = safe.unwrap().unwrap();
        let pager = Pager::new(safe, Cache::new(1 << 20), Host::silent()).unwrap();
        (path, bytes, Document::new(pager))
    }

    fn put(document: &mut Document, at: u64, removed: u64, bytes: &[u8]) {
        let edit = Edit {
            range: at..at + removed,
            bytes: bytes.into(),
        };
        let marks = ((0, 0), (0, 0));
        document.edit(vec![edit], Step::Alone, marks).unwrap();
    }

    fn all(document: &Document) -> Vec<u8> {
        whole(&document.snapshot(), &(0..document.snapshot().len())).unwrap()
    }

    fn job(document: &mut Document, folder: &Path) -> Job {
        document.start_saving();
        Job {
            ranges: plan(&document.snapshot()).unwrap(),
            snapshot: document.snapshot(),
            key: 3,
            folder: folder.to_path_buf(),
            private: folder.to_path_buf(),
            limit: LIMIT,
            identify,
        }
    }

    #[test]
    fn only_changes_that_keep_the_length_can_be_written() {
        let folder = folder("plan");
        let (_, _, mut document) = open(&folder, 500);
        put(&mut document, 10, 2, b"ab");
        put(&mut document, 12, 1, b"c");
        put(&mut document, 499, 1, b"z");
        let ranges = [10..13, 499..500];
        assert_eq!(plan(&document.snapshot()).unwrap(), ranges);
        put(&mut document, 100, 0, b"x");
        assert!(plan(&document.snapshot()).is_err());
        // The same length again, but the bytes between moved.
        put(&mut document, 200, 1, b"");
        assert!(plan(&document.snapshot()).is_err());
        document.undo();
        document.undo();
        assert_eq!(plan(&document.snapshot()).unwrap(), ranges);
    }

    #[test]
    fn a_patch_changes_its_ranges_and_undo_still_works() {
        // One that is copied, and one that is locked.
        for len in [90, 5000] {
            let folder = folder(&format!("undo-{len}"));
            let (path, old, mut document) = open(&folder, len);
            put(&mut document, 10, 3, b"abc");
            put(&mut document, 80, 2, b"yz");
            let new = all(&document);
            let job = job(&mut document, &folder);
            let (source, moved) = patch(&job).unwrap();
            drop(job);
            document.saved_as(source, moved, true);
            forget(&folder, 3);
            assert_eq!(fs::read(&path).unwrap(), new);
            assert!(!document.dirty() && all(&document) == new);
            document.undo();
            document.undo();
            assert_eq!(all(&document), old);
            document.redo();
            document.redo();
            assert_eq!(all(&document), new);
            assert!(!document.dirty());
            assert!(pending(&folder).is_empty());
        }
    }

    #[test]
    fn a_patch_of_a_changed_file_writes_nothing() {
        let folder = folder("changed");
        let (path, _, mut document) = open(&folder, 90);
        put(&mut document, 10, 3, b"abc");
        fs::write(&path, vec![5; 90]).unwrap();
        let failure = patch(&job(&mut document, &folder)).err().unwrap();
        assert!(failure.why.contains("another program"), "{failure:?}");
        assert_eq!(fs::read(&path).unwrap(), vec![5; 90]);
        assert!(pending(&folder).is_empty());
    }

    #[test]
    fn an_interrupted_patch_is_finished_or_taken_back() {
        let folder = folder("pending");
        let (path, old, document) = open(&folder, 300);
        let origin = document.pager().source().origin().unwrap();
        drop(document);
        let part = |at: usize, new: &[u8]| Part {
            at: at as u64,
            old: old[at..at + new.len()].to_vec(),
            new: new.to_vec(),
        };
        let parts = [part(5, b"first"), part(200, b"second")];
        let record = record_path(&folder, 3);
        drop(write_record(&record, 3, &origin, &parts).unwrap());
        let look = || {
            let pending = pending(&folder).pop().unwrap();
            let state = pending.state(identify);
            (pending, state)
        };
        assert_eq!(look().1, State::Old);
        // It stopped in the middle of the first range.
        let mut bytes = old.clone();
        bytes[5..8].copy_from_slice(b"fir");
        // The thread that read it may still be on its way out.
        while fs::write(&path, &bytes).is_err() {
            std::thread::yield_now();
        }
        let (stopped, state) = look();
        assert_eq!(state, State::Partly);
        stopped.finish(false, identify).unwrap();
        assert_eq!(fs::read(&path).unwrap(), old);
        fs::write(&path, &bytes).unwrap();
        stopped.finish(true, identify).unwrap();
        assert_eq!(look().1, State::New);
        let new = fs::read(&path).unwrap();
        assert_eq!(
            (&new[5..10], &new[200..206]),
            (&b"first"[..], &b"second"[..])
        );
        assert_eq!(new[..5], old[..5]);
        assert_eq!(new[10..200], old[10..200]);
        // Something else is there: nothing is written.
        bytes[202] ^= 0xFF;
        fs::write(&path, &bytes).unwrap();
        assert!(matches!(look().1, State::Unknown(_)));
        assert!(stopped.finish(true, identify).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        // A record that is not complete: the file was not touched yet.
        let whole = fs::read(&record).unwrap();
        for end in 0..whole.len() {
            fs::write(&record, &whole[..end]).unwrap();
            assert!(pending(&folder).is_empty(), "{end}");
            assert!(!record.exists(), "{end}");
        }
    }

    #[test]
    fn changes_are_written_as_text() {
        let old = crate::source::Memory(b"0123456789".to_vec());
        let store = b"abcXY";
        let read = |start: u64, buf: &mut [u8]| {
            let at = (start - ADDED) as usize;
            buf.copy_from_slice(&store[at..at + buf.len()]);
            Ok(buf.len())
        };
        let piece = |start, len| Piece { start, len };
        let pieces = [
            piece(ADDED, 3),
            piece(0, 4),
            piece(ADDED + 3, 2),
            piece(6, 3),
        ];
        let mut out = Vec::new();
        let path = Path::new("a.bin");
        describe(&mut out, path, 10, &pieces, &read, Some(&old)).unwrap();
        let text = String::from_utf8(out).unwrap();
        let changes: Vec<&str> = text.lines().skip(4).collect();
        assert_eq!(
            changes,
            [
                "@ 0 -0 +3",
                "+ 61 62 63",
                "@ 4 -2 +2",
                "- 34 35",
                "+ 58 59",
                "@ 9 -1 +0",
                "- 39"
            ]
        );
    }
}
