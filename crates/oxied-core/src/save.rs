//! Writes a revision to the disk: to a new file beside the old one, which
//! takes its place when it is complete. Until then the old file is as it was.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::digest::Hasher;
use crate::document::{Moved, Snapshot};
use crate::metrics::stage;
use crate::pieces::ADDED;
use crate::recovery::{Replacement, fresh};
use crate::source::{FileSource, Identify, OnDisk, Progress, Source};
use crate::text;

/// What undo needs of an old file is copied up to this size. If it is more,
/// the old file stays open, and takes its space until the tab is closed.
const COPY_FOR_UNDO: u64 = 64 * 1024 * 1024;
/// Left free on the disk.
const SPARE: u64 = 1024 * 1024;

/// What the frontend does with files.
#[derive(Debug, Clone, Copy)]
pub struct Files {
    pub identify: Identify,
    /// Gives the first file the name of the second. One that is there is
    /// replaced and passes on what belongs to its name, such as permissions.
    /// After an error the old file is there.
    pub replace: fn(&Path, &Path) -> io::Result<()>,
    /// How much space the folder has.
    pub free: fn(&Path) -> Option<u64>,
    /// How many names the file has.
    pub links: fn(&Path) -> u32,
}

pub type Begun = Box<dyn Fn(&Path) + Send>;
pub type Note = Box<dyn Fn(Replacement) -> Result<(), String> + Send>;

pub struct Job {
    pub snapshot: Snapshot,
    /// The revision, as [`crate::document::Splice::number`].
    pub number: u64,
    pub target: PathBuf,
    /// Parts of older files that undo needs, in order.
    pub old: Vec<Range<u64>>,
    /// The file that must still be as it was. `None` when the user does not
    /// mind, or knows better.
    pub expected: Option<Arc<dyn Source>>,
    /// The file may lose its connection to its other names.
    pub part: bool,
    pub files: Files,
    pub progress: Arc<Progress>,
    /// Called with the name of the new file before it is written.
    pub begun: Option<Begun>,
    /// Called right before the file is replaced.
    pub note: Option<Note>,
}

impl std::fmt::Debug for Job {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Job")
            .field("target", &self.target)
            .finish_non_exhaustive()
    }
}

pub struct Saved {
    pub source: Arc<dyn Source>,
    pub moved: Moved,
}

impl std::fmt::Debug for Saved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Saved")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// Another program changed the file.
    Changed,
    /// The file has this many names, which are not saved with it.
    Linked(u32),
    Cancelled,
    Failed(String),
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::Interrupted => Failure::Cancelled,
            _ => Failure::Failed(error.to_string()),
        }
    }
}

/// A new file that is deleted unless it is used.
struct Temporary {
    path: PathBuf,
    used: bool,
}

impl Drop for Temporary {
    fn drop(&mut self) {
        if !self.used {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn each_chunk(
    source: &dyn Source,
    range: Range<u64>,
    progress: &Progress,
    mut work: impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<()> {
    let mut bytes = vec![0; 1024 * 1024];
    let mut at = range.start;
    while at < range.end {
        if progress.cancel.load(Ordering::Relaxed) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let count = bytes.len().min((range.end - at) as usize);
        let read = source.read_at(at, &mut bytes[..count])?;
        if read == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        work(&bytes[..read])?;
        at += read as u64;
    }
    Ok(())
}

/// Writes a range beside the target, and reads it again.
fn write_beside(
    source: &dyn Source,
    range: Range<u64>,
    target: &Path,
    files: &Files,
    progress: &Progress,
    begun: Option<&Begun>,
) -> Result<Temporary, Failure> {
    let missing = || Failure::Failed("there is no such folder".into());
    let folder = target.parent().ok_or_else(missing)?;
    let need = range.end - range.start;
    if let Some(free) = (files.free)(folder)
        && free < need.saturating_add(SPARE)
    {
        let (need, free) = (text::length(need), text::length(free));
        let why = format!("the disk has {free} free, but {need} are needed");
        return Err(Failure::Failed(why));
    }
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{:08x}.ox-new", fresh() as u32));
    let path = folder.join(name);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    // Nobody reads it before it has the permissions of the old file.
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
    // Declared before the file, so that it is deleted after that is closed.
    let mut temporary = Temporary { path, used: true };
    let mut file = options.open(&temporary.path)?;
    temporary.used = false;
    if let Some(begun) = begun {
        begun(&temporary.path);
    }
    let mut written = Hasher::new(0);
    each_chunk(source, range, progress, |bytes| {
        file.write_all(bytes)?;
        written.write(bytes);
        progress
            .done
            .fetch_add(bytes.len() as u64, Ordering::Relaxed);
        stage("save-writing");
        Ok(())
    })?;
    file.sync_all()?;
    drop(file);
    stage("save-written");
    let again = FileSource::open(&temporary.path)?;
    let mut read = Hasher::new(0);
    each_chunk(&again, 0..again.len(), progress, |bytes| {
        read.write(bytes);
        Ok(())
    })?;
    if read.finish() != written.finish() {
        let why = "the disk does not give back what was written";
        return Err(Failure::Failed(why.into()));
    }
    Ok(temporary)
}

/// The file itself, where the path is a link to it.
fn real(path: &Path) -> io::Result<PathBuf> {
    match fs::canonicalize(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(path.to_path_buf()),
        other => other,
    }
}

fn give_name(temporary: &mut Temporary, target: &Path, files: &Files) -> Result<(), Failure> {
    let result = (files.replace)(&temporary.path, target);
    // Should the old file be gone, the new one is all there is.
    temporary.used = result.is_ok() || !target.exists();
    if let Err(error) = result {
        let mut why = error.to_string();
        if temporary.used {
            why = format!("{why}. The content is in {}", temporary.path.display());
        }
        return Err(Failure::Failed(why));
    }
    stage("save-replaced");
    // Puts the new name on the disk, too. It is there anyway if this fails.
    let file = OpenOptions::new().write(true).open(target);
    let _ = file.and_then(|file| file.sync_all());
    Ok(())
}

/// Can take long.
pub fn save(job: &Job) -> Result<Saved, Failure> {
    let target = real(&job.target)?;
    if fs::metadata(&target).is_ok_and(|data| data.permissions().readonly()) {
        return Err(Failure::Failed("the file is read-only".into()));
    }
    let same = || {
        let source = job.expected.as_ref();
        source.is_none_or(|source| source.on_disk() != OnDisk::Changed)
    };
    if !same() {
        return Err(Failure::Changed);
    }
    let links = (job.files.links)(&target);
    if links > 1 && !job.part {
        return Err(Failure::Linked(links));
    }
    let all = 0..job.snapshot.len();
    let mut new = write_beside(
        &job.snapshot,
        all,
        &target,
        &job.files,
        &job.progress,
        job.begun.as_ref(),
    )?;
    let moved = keep_for_undo(job)?;
    let (evidence, sample) = {
        // Closed before the file is replaced: Windows demands that.
        let source = FileSource::open_with(&new.path, job.files.identify)?;
        (source.evidence(), source.sample()?)
    };
    if !same() {
        return Err(Failure::Changed);
    }
    if let Some(note) = &job.note {
        let replacement = Replacement {
            number: job.number,
            target: job.target.clone(),
            temporary: new.path.clone(),
            evidence,
            sample,
        };
        // Without it a crash right now would only cost some comfort.
        let _ = note(replacement);
    }
    stage("save-noted");
    give_name(&mut new, &target, &job.files)?;
    let source = FileSource::open_with(&job.target, job.files.identify)?;
    let is = source.evidence();
    let other = is.len != evidence.len || (evidence.id.is_some() && is.id != evidence.id);
    if other || source.sample()? != sample {
        let why = "another program changed the file right after it was written";
        return Err(Failure::Failed(why.into()));
    }
    Ok(Saved {
        source: Arc::new(source),
        moved,
    })
}

/// Copies what undo needs to what was added.
fn keep_for_undo(job: &Job) -> io::Result<Moved> {
    let mut moved = Moved::new();
    let total: u64 = job.old.iter().map(|range| range.end - range.start).sum();
    if total > COPY_FOR_UNDO {
        return Ok(moved);
    }
    for range in &job.old {
        let mut at = range.start;
        while at < range.end {
            let mut bytes = vec![0; (1024 * 1024).min((range.end - at) as usize)];
            if job.snapshot.read_store(at, &mut bytes)? < bytes.len() {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            let to = ADDED + job.snapshot.added().append(&bytes)?;
            moved.push((at, bytes.len() as u64, to));
            at += bytes.len() as u64;
        }
    }
    Ok(moved)
}

/// Writes a part of a revision to another file.
pub fn export(
    source: &dyn Source,
    range: Range<u64>,
    target: &Path,
    files: &Files,
    progress: &Progress,
) -> Result<(), Failure> {
    let target = real(target)?;
    let mut new = write_beside(source, range, &target, files, progress, None)?;
    give_name(&mut new, &target, files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{Document, Edit, Kind};
    use crate::pages::{Bytes, Cache, Host, Pager};
    use crate::testing::{files, temp_root};

    fn folder(name: &str) -> PathBuf {
        let folder = temp_root().join(format!("save-{name}"));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn open(path: &Path) -> Document {
        let source = Arc::new(FileSource::open(path).unwrap());
        Document::new(Pager::new(source, Cache::new(1 << 20), Host::silent()).unwrap())
    }

    fn put(document: &mut Document, range: Range<u64>, bytes: &[u8]) {
        let bytes = bytes.into();
        let edit = Edit { range, bytes };
        let marks = ((0, 0), (0, 0));
        document.edit(vec![edit], Kind::Alone, marks).unwrap();
    }

    fn all(document: &Document) -> Vec<u8> {
        let mut out = vec![0; document.len() as usize];
        assert_eq!(document.snapshot().read_at(0, &mut out).unwrap(), out.len());
        out
    }

    fn job(document: &mut Document, target: &Path) -> Job {
        Job {
            snapshot: document.snapshot(),
            number: document.number(),
            target: target.to_path_buf(),
            old: document.start_saving(),
            expected: Some(document.pager().source()),
            part: false,
            files: files(),
            progress: Arc::default(),
            begun: None,
            note: None,
        }
    }

    fn names(folder: &Path) -> Vec<String> {
        let all = fs::read_dir(folder).unwrap().flatten();
        all.map(|e| e.file_name().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn undo_goes_on_across_saves() {
        let folder = folder("undo");
        let path = folder.join("a.txt");
        fs::write(&path, b"one two three").unwrap();
        let mut document = open(&path);
        put(&mut document, 0..3, b"1");
        let first = job(&mut document, &path);
        // Edited while it is saved.
        put(&mut document, 2..5, b"2");
        let saved = save(&first).unwrap();
        document.saved_as(saved.source, saved.moved, false);
        assert_eq!(fs::read(&path).unwrap(), b"1 two three");
        assert_eq!(all(&document), b"1 2 three");
        assert!(document.dirty());
        document.undo();
        assert!(!document.dirty());
        document.undo();
        assert_eq!(all(&document), b"one two three");
        assert!(document.dirty());
        let second = job(&mut document, &path);
        let saved = save(&second).unwrap();
        document.saved_as(saved.source, saved.moved, false);
        assert_eq!(fs::read(&path).unwrap(), b"one two three");
        document.redo();
        document.redo();
        assert_eq!(all(&document), b"1 2 three");
        // Only the last file is still open.
        let open = document.pager().originals();
        assert_eq!(open.iter().filter(|(_, s)| s.is_some()).count(), 1);
        assert_eq!(names(&folder), ["a.txt"]);
    }

    #[test]
    fn random_edits_and_saves_keep_all_revisions() {
        let folder = folder("random");
        let path = folder.join("a.bin");
        fs::write(&path, (0..200).collect::<Vec<u8>>()).unwrap();
        let mut document = open(&path);
        let mut past = vec![all(&document)];
        let mut at = 0;
        let mut seed = 77_u64;
        let mut below = |limit: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as usize % limit.max(1)
        };
        for round in 0..400 {
            let running = (round % 7 == 0).then(|| job(&mut document, &path));
            for _ in 0..below(4) {
                match below(4) {
                    0 if at > 0 => {
                        document.undo();
                        at -= 1;
                    }
                    1 if at + 1 < past.len() => {
                        document.redo();
                        at += 1;
                    }
                    _ => {
                        let mut plain = past[at].clone();
                        let start = below(plain.len() + 1);
                        let end = start + below((plain.len() - start).min(9) + 1);
                        let bytes = vec![round as u8; 1 + below(9)];
                        plain.splice(start..end, bytes.iter().copied());
                        put(&mut document, start as u64..end as u64, &bytes);
                        past.truncate(at + 1);
                        past.push(plain);
                        at += 1;
                    }
                }
            }
            if let Some(job) = running {
                let saved = save(&job).unwrap();
                document.saved_as(saved.source, saved.moved, false);
                if !document.dirty() {
                    assert!(fs::read(&path).unwrap() == past[at], "round {round}");
                }
            }
            assert!(all(&document) == past[at], "round {round}");
        }
        while document.undo().is_some() {}
        assert!(all(&document) == past[0]);
    }

    #[test]
    fn a_save_that_fails_leaves_the_file_alone() {
        let folder = folder("fails");
        let path = folder.join("a.txt");
        fs::write(&path, b"old").unwrap();
        let mut document = open(&path);
        put(&mut document, 0..0, b"new ");
        let fails = |change: &dyn Fn(&mut Job), document: &mut Document| {
            let mut job = job(document, &path);
            change(&mut job);
            let failure = save(&job).unwrap_err();
            document.saving_failed();
            assert_eq!(fs::read(&path).unwrap(), b"old");
            assert_eq!(names(&folder), ["a.txt"]);
            failure
        };
        let full = fails(&|job| job.files.free = |_| Some(1000), &mut document);
        assert!(matches!(full, Failure::Failed(why) if why.contains("free")));
        let refused = fails(
            &|job| job.files.replace = |_, _| Err(io::ErrorKind::PermissionDenied.into()),
            &mut document,
        );
        assert!(matches!(refused, Failure::Failed(_)));
        let cancel = |job: &mut Job| job.progress.cancel.store(true, Ordering::Relaxed);
        assert_eq!(fails(&cancel, &mut document), Failure::Cancelled);
        assert!(document.dirty());
        let job = job(&mut document, &path);
        fs::write(&path, b"other").unwrap();
        assert_eq!(save(&job).unwrap_err(), Failure::Changed);
        assert_eq!(fs::read(&path).unwrap(), b"other");
    }
}
