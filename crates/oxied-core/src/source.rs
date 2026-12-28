//! Random-access bytes. Reads name their offset, so several threads can use
//! one source at once and none of them moves a shared file position.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, PoisonError, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::added::{private_file, write_at};
use crate::digest;
use crate::recovery::fresh;

/// A file up to this length is copied before it is edited.
pub const COPY_LIMIT: u64 = 64 * 1024 * 1024;

pub trait Source: Send + Sync {
    fn len(&self) -> u64;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Reads up to `buf.len()` bytes at `offset`; fewer only at the end.
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize>;

    /// Whether another program can change these bytes.
    fn exposed(&self) -> bool {
        false
    }

    /// The same bytes from where no other program can change them. `None`
    /// when they are safe already. This can take long.
    fn secure(
        &self,
        _: How,
        _: &Folders<'_>,
        _: &Progress,
    ) -> Result<Option<Arc<dyn Source>>, Refusal> {
        Ok(None)
    }

    /// The file on the disk that this is, or was copied from.
    fn origin(&self) -> Option<Origin> {
        None
    }

    /// See [`digest::sample`].
    fn sample(&self) -> io::Result<u64> {
        Err(io::ErrorKind::Unsupported.into())
    }

    /// Runs this while nobody else, not even this program, has the file open
    /// for longer than it takes. The bytes stay the same where they were not
    /// edited.
    fn exclusively(&self, work: &mut dyn FnMut()) {
        work();
    }

    /// The file has another name from now on, and is still the same.
    fn moved(&self, _: &Path) {}

    /// Whether the file is another one now. This can take long.
    fn on_disk(&self) -> OnDisk {
        OnDisk::Same
    }
}

/// Where copies are put.
#[derive(Debug, Clone, Copy)]
pub struct Folders<'a> {
    pub private: &'a Path,
    /// For copies that are to be there after a crash.
    pub recovery: Option<&'a Path>,
    /// Files up to this length are copied.
    pub limit: u64,
}

/// A copy that stays when the program ends, if it is needed then.
#[derive(Debug)]
pub struct Lasting {
    pub path: PathBuf,
    pub needed: AtomicBool,
}

impl Drop for Lasting {
    fn drop(&mut self) {
        if !self.needed.load(Ordering::Relaxed) {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[derive(Debug, Clone)]
pub struct Origin {
    pub path: PathBuf,
    pub evidence: Evidence,
    pub copy: Option<Arc<Lasting>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// A small file is copied, a large one closed to writing.
    Usual,
    /// Copied, however large it is.
    Copy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Another program has it open for writing.
    Busy,
    /// It is not the file that was opened any more.
    Changed,
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnDisk {
    Same,
    Changed,
    Gone,
}

/// How far a copy is, and whether it is still wanted.
#[derive(Debug, Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub cancel: AtomicBool,
}

/// The volume and the number of a file on it.
pub type FileId = (u64, u128);

/// What tells one state of a file from another.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Evidence {
    pub len: u64,
    /// In nanoseconds since 1970.
    pub modified: Option<i128>,
    /// Some file systems have none.
    pub id: Option<FileId>,
}

fn since_1970(time: SystemTime) -> i128 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => after.as_nanos() as i128,
        Err(before) => -(before.duration().as_nanos() as i128),
    }
}

impl Evidence {
    pub fn of(file: &File, identify: Identify) -> io::Result<Self> {
        let data = file.metadata()?;
        Ok(Self {
            len: data.len(),
            modified: data.modified().ok().map(since_1970),
            id: identify(file),
        })
    }

    pub fn fits(&self, other: &Self) -> bool {
        let id = self.id.is_none() || other.id.is_none() || self.id == other.id;
        id && self.len == other.len && self.modified == other.modified
    }
}

/// How the frontend finds out which file one is.
pub type Identify = fn(&File) -> Option<FileId>;

/// A file opened for reading. Std opens files with full sharing on Windows,
/// so other programs can still change, rename or delete it.
#[derive(Debug)]
pub struct FileSource {
    /// Not open only while the file is patched.
    file: RwLock<Option<File>>,
    /// The file that the user opened. Those made from this source share it.
    path: Arc<RwLock<PathBuf>>,
    evidence: Evidence,
    identify: Identify,
    safety: Safety,
    copy: Option<Arc<Lasting>>,
    sample: OnceLock<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Safety {
    /// Everybody may write to it, so every read is checked.
    Shared,
    /// Nobody else can write to it.
    Locked,
    /// This is a private copy of it.
    Copied,
}

impl FileSource {
    pub fn open(path: &Path) -> io::Result<Self> {
        Self::open_with(path, |_| None)
    }

    pub fn open_with(path: &Path, identify: Identify) -> io::Result<Self> {
        // Windows refuses to open a folder with a misleading "access denied".
        if fs::metadata(path)?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::IsADirectory,
                "this is a folder",
            ));
        }
        Self::of(File::open(path)?, path, identify)
    }

    /// An open file, which has this path now or soon.
    pub fn of(file: File, path: &Path, identify: Identify) -> io::Result<Self> {
        Ok(Self {
            evidence: Evidence::of(&file, identify)?,
            file: RwLock::new(Some(file)),
            path: Arc::new(RwLock::new(path.to_path_buf())),
            identify,
            safety: Safety::Shared,
            copy: None,
            sample: OnceLock::new(),
        })
    }

    /// A copy that was made of a file before the program ended.
    pub fn from_copy(
        path: &Path,
        origin: &Path,
        evidence: Evidence,
        identify: Identify,
    ) -> io::Result<Self> {
        let file = File::open(path)?;
        if file.metadata()?.len() != evidence.len {
            return Err(io::Error::other("the copy of the file is damaged"));
        }
        let copy = Lasting {
            path: path.to_path_buf(),
            needed: AtomicBool::new(true),
        };
        Ok(Self {
            evidence,
            safety: Safety::Copied,
            copy: Some(Arc::new(copy)),
            ..Self::of(file, origin, identify)?
        })
    }

    pub fn evidence(&self) -> Evidence {
        self.evidence
    }

    fn path(&self) -> PathBuf {
        let path = self.path.read().unwrap_or_else(PoisonError::into_inner);
        path.clone()
    }

    fn with_file<T>(&self, work: impl FnOnce(&File) -> io::Result<T>) -> io::Result<T> {
        match &*self.file.read().unwrap_or_else(PoisonError::into_inner) {
            Some(file) => work(file),
            None => Err(io::Error::other("the file could not be opened again")),
        }
    }

    #[cfg(windows)]
    fn read_once(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        self.with_file(|file| std::os::windows::fs::FileExt::seek_read(file, buf, offset))
    }

    #[cfg(unix)]
    fn read_once(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        self.with_file(|file| std::os::unix::fs::FileExt::read_at(file, buf, offset))
    }

    /// Whether the open file is still as it was.
    fn intact(&self) -> bool {
        let same = |now: fs::Metadata| {
            let modified = now.modified().ok().map(since_1970);
            now.len() == self.evidence.len && modified == self.evidence.modified
        };
        self.with_file(File::metadata).is_ok_and(same)
    }

    fn with(&self, file: File, safety: Safety, copy: Option<Lasting>) -> Arc<dyn Source> {
        Arc::new(Self {
            file: RwLock::new(Some(file)),
            path: self.path.clone(),
            evidence: self.evidence,
            identify: self.identify,
            safety,
            copy: copy.map(Arc::new),
            sample: self.sample.clone(),
        })
    }

    fn copy(
        &self,
        folders: &Folders<'_>,
        progress: &Progress,
    ) -> io::Result<(File, Option<Lasting>)> {
        let (file, lasting) = match folders.recovery {
            Some(folder) => {
                fs::create_dir_all(folder)?;
                let path = folder.join(format!("{:016x}.base", fresh()));
                let mut options = fs::OpenOptions::new();
                options.read(true).write(true).create_new(true);
                let file = options.open(&path)?;
                let needed = AtomicBool::new(false);
                (file, Some(Lasting { path, needed }))
            }
            None => (private_file(folders.private)?, None),
        };
        let mut buf = vec![0; crate::tuning::get().copy_block];
        let mut at = 0;
        while at < self.evidence.len {
            if progress.cancel.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            match self.read_at(at, &mut buf)? {
                0 => return Err(io::ErrorKind::UnexpectedEof.into()),
                n => {
                    write_at(&file, at, &buf[..n])?;
                    at += n as u64;
                    progress.done.store(at, Ordering::Relaxed);
                }
            }
        }
        if lasting.is_some() {
            file.sync_all()?;
        }
        Ok((file, lasting))
    }

    /// Opens the file again so that others can read, but not write it.
    fn lock(&self) -> io::Result<File> {
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const READ_AND_DELETE: u32 = 1 | 4;
            options.share_mode(READ_AND_DELETE);
        }
        options.open(self.path())
    }
}

impl Source for FileSource {
    fn len(&self) -> u64 {
        self.evidence.len
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let mut total = 0;
        while total < buf.len() {
            // At or past the end there is nothing; std reports that as 0.
            match self.read_once(offset + total as u64, &mut buf[total..]) {
                Ok(0) => break,
                Ok(n) => total += n,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
        // Checked after reading: what was read before a change is right.
        if self.safety == Safety::Shared && !self.intact() {
            return Err(io::Error::other("another program changed the file"));
        }
        Ok(total)
    }

    fn exposed(&self) -> bool {
        self.safety == Safety::Shared
    }

    fn secure(
        &self,
        how: How,
        folders: &Folders<'_>,
        progress: &Progress,
    ) -> Result<Option<Arc<dyn Source>>, Refusal> {
        const SHARING_VIOLATION: i32 = 32;
        if !self.exposed() {
            return Ok(None);
        }
        let copy = how == How::Copy || self.evidence.len <= folders.limit;
        let result = if copy {
            self.copy(folders, progress)
        } else {
            self.lock().map(|file| (file, None))
        };
        let (file, lasting) = match result {
            Ok(file) => file,
            Err(_) if !self.intact() => return Err(Refusal::Changed),
            Err(error) if !copy && error.raw_os_error() == Some(SHARING_VIOLATION) => {
                return Err(Refusal::Busy);
            }
            Err(error) => return Err(Refusal::Failed(error.to_string())),
        };
        if copy {
            return Ok(Some(self.with(file, Safety::Copied, lasting)));
        }
        match Evidence::of(&file, self.identify) {
            Ok(now) if now.fits(&self.evidence) => Ok(Some(self.with(file, Safety::Locked, None))),
            Ok(_) => Err(Refusal::Changed),
            Err(error) => Err(Refusal::Failed(error.to_string())),
        }
    }

    fn on_disk(&self) -> OnDisk {
        let found = File::open(self.path()).and_then(|file| Evidence::of(&file, self.identify));
        match found {
            Ok(now) if now.fits(&self.evidence) => OnDisk::Same,
            Ok(_) => OnDisk::Changed,
            Err(error) if error.kind() == io::ErrorKind::NotFound => OnDisk::Gone,
            // Out of reach for now; that says nothing about its content.
            Err(_) => OnDisk::Same,
        }
    }

    fn moved(&self, path: &Path) {
        let mut own = self.path.write().unwrap_or_else(PoisonError::into_inner);
        *own = path.to_path_buf();
    }

    fn origin(&self) -> Option<Origin> {
        Some(Origin {
            path: self.path(),
            evidence: self.evidence,
            copy: self.copy.clone(),
        })
    }

    fn sample(&self) -> io::Result<u64> {
        if let Some(sample) = self.sample.get() {
            return Ok(*sample);
        }
        let sample = digest::sample(self)?;
        Ok(*self.sample.get_or_init(|| sample))
    }

    fn exclusively(&self, work: &mut dyn FnMut()) {
        if self.safety != Safety::Locked {
            return work();
        }
        // Whoever wants to read waits until the file is open again.
        let mut file = self.file.write().unwrap_or_else(PoisonError::into_inner);
        *file = None;
        work();
        *file = self.lock().ok();
    }
}

/// Bytes in memory, for tests and previews.
#[derive(Debug)]
pub struct Memory(pub Vec<u8>);

impl Source for Memory {
    fn sample(&self) -> io::Result<u64> {
        digest::sample(self)
    }

    fn len(&self) -> u64 {
        self.0.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let start = usize::try_from(offset).map_or(self.0.len(), |o| o.min(self.0.len()));
        let n = buf.len().min(self.0.len() - start);
        buf[..n].copy_from_slice(&self.0[start..start + n]);
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_ends(source: &dyn Source) {
        assert_eq!(source.len(), 10);
        let mut buf = [0; 4];
        assert_eq!(source.read_at(0, &mut buf).unwrap(), 4);
        assert_eq!(&buf, b"0123");
        assert_eq!(source.read_at(8, &mut buf).unwrap(), 2);
        assert_eq!(&buf[..2], b"89");
        assert_eq!(source.read_at(10, &mut buf).unwrap(), 0);
        assert_eq!(source.read_at(1 << 40, &mut buf).unwrap(), 0);
    }

    #[test]
    fn memory_reads_stop_at_the_end() {
        check_ends(&Memory(b"0123456789".to_vec()));
    }

    #[test]
    fn file_reads_stop_at_the_end() {
        let path = crate::testing::temp_root().join(format!("source-{}.bin", std::process::id()));
        fs::write(&path, b"0123456789").unwrap();
        check_ends(&FileSource::open(&path).unwrap());
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_folder_is_refused_with_its_reason() {
        let error = FileSource::open(&crate::testing::temp_root()).unwrap_err();
        assert_eq!(error.to_string(), "this is a folder");
    }

    #[test]
    fn a_missing_file_is_not_found() {
        let path = crate::testing::temp_root().join("no-such-file");
        let error = FileSource::open(&path).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    fn folders(folder: &Path) -> Folders<'_> {
        Folders {
            private: folder,
            recovery: None,
            limit: COPY_LIMIT,
        }
    }

    fn folder(name: &str) -> PathBuf {
        let folder = crate::testing::temp_root().join(name);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn a_file_that_another_program_changes_is_not_read_on() {
        let folder = folder("changed");
        let path = folder.join("a.txt");
        fs::write(&path, b"first content").unwrap();
        let source = FileSource::open(&path).unwrap();
        let folders = folders(&folder);
        let safe = source.secure(How::Usual, &folders, &Progress::default());
        let safe = safe.unwrap().unwrap();
        assert_eq!(source.on_disk(), OnDisk::Same);
        fs::write(&path, b"other").unwrap();
        let mut buf = [0; 5];
        assert!(source.read_at(0, &mut buf).is_err());
        let again = source.secure(How::Usual, &folders, &Progress::default());
        assert_eq!(again.err(), Some(Refusal::Changed));
        // The copy still has the old bytes, and knows of the change.
        assert_eq!(safe.read_at(0, &mut buf).unwrap(), 5);
        assert_eq!(&buf, b"first");
        assert_eq!(safe.on_disk(), OnDisk::Changed);
        assert!(!safe.exposed());
        fs::remove_file(&path).unwrap();
        assert_eq!(safe.on_disk(), OnDisk::Gone);
    }

    #[test]
    #[cfg(windows)]
    fn a_large_file_is_closed_to_writing_while_it_is_edited() {
        let folder = folder("locked");
        let path = folder.join("a.bin");
        File::create(&path)
            .unwrap()
            .set_len(COPY_LIMIT + 1)
            .unwrap();
        let source = FileSource::open(&path).unwrap();
        let writer = fs::OpenOptions::new().write(true).open(&path).unwrap();
        let secure = |how| source.secure(how, &folders(&folder), &Progress::default());
        assert_eq!(secure(How::Usual).err(), Some(Refusal::Busy));
        assert!(!secure(How::Copy).unwrap().unwrap().exposed());
        drop(writer);
        let safe = secure(How::Usual).unwrap().unwrap();
        assert!(fs::OpenOptions::new().write(true).open(&path).is_err());
        assert_eq!(safe.on_disk(), OnDisk::Same);
        drop(safe);
        assert!(fs::OpenOptions::new().write(true).open(&path).is_ok());
        fs::remove_file(&path).unwrap();
    }
}
