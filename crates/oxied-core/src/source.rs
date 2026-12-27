//! Random-access bytes. Reads name their offset, so several threads can use
//! one source at once and none of them moves a shared file position.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::SystemTime;

use crate::added::{private_file, write_at};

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
    fn secure(&self, _: How, _: &Path, _: &Progress) -> Result<Option<Arc<dyn Source>>, Refusal> {
        Ok(None)
    }

    /// Whether the file is another one now. This can take long.
    fn on_disk(&self) -> OnDisk {
        OnDisk::Same
    }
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
#[derive(Debug, Clone, Copy)]
struct Evidence {
    len: u64,
    modified: Option<SystemTime>,
    /// Some file systems have none.
    id: Option<FileId>,
}

impl Evidence {
    fn of(file: &File, identify: Identify) -> io::Result<Self> {
        let data = file.metadata()?;
        Ok(Self {
            len: data.len(),
            modified: data.modified().ok(),
            id: identify(file),
        })
    }

    fn fits(&self, other: &Self) -> bool {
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
    file: File,
    /// The file that the user opened.
    path: PathBuf,
    evidence: Evidence,
    identify: Identify,
    safety: Safety,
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
        let file = File::open(path)?;
        Ok(Self {
            evidence: Evidence::of(&file, identify)?,
            file,
            path: path.to_path_buf(),
            identify,
            safety: Safety::Shared,
        })
    }

    #[cfg(windows)]
    fn read_once(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        std::os::windows::fs::FileExt::seek_read(&self.file, buf, offset)
    }

    #[cfg(unix)]
    fn read_once(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        std::os::unix::fs::FileExt::read_at(&self.file, buf, offset)
    }

    /// Whether the open file is still as it was.
    fn intact(&self) -> bool {
        let same = |now: fs::Metadata| {
            now.len() == self.evidence.len && now.modified().ok() == self.evidence.modified
        };
        self.file.metadata().is_ok_and(same)
    }

    fn with(&self, file: File, safety: Safety) -> Arc<dyn Source> {
        Arc::new(Self {
            file,
            path: self.path.clone(),
            evidence: self.evidence,
            identify: self.identify,
            safety,
        })
    }

    fn copy(&self, folder: &Path, progress: &Progress) -> io::Result<File> {
        let file = private_file(folder)?;
        let mut buf = vec![0; 1024 * 1024];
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
        Ok(file)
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
        options.open(&self.path)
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
        folder: &Path,
        progress: &Progress,
    ) -> Result<Option<Arc<dyn Source>>, Refusal> {
        const SHARING_VIOLATION: i32 = 32;
        if !self.exposed() {
            return Ok(None);
        }
        let copy = how == How::Copy || self.evidence.len <= COPY_LIMIT;
        let result = if copy {
            self.copy(folder, progress)
        } else {
            self.lock()
        };
        let file = match result {
            Ok(file) => file,
            Err(_) if !self.intact() => return Err(Refusal::Changed),
            Err(error) if !copy && error.raw_os_error() == Some(SHARING_VIOLATION) => {
                return Err(Refusal::Busy);
            }
            Err(error) => return Err(Refusal::Failed(error.to_string())),
        };
        if copy {
            return Ok(Some(self.with(file, Safety::Copied)));
        }
        match Evidence::of(&file, self.identify) {
            Ok(now) if now.fits(&self.evidence) => Ok(Some(self.with(file, Safety::Locked))),
            Ok(_) => Err(Refusal::Changed),
            Err(error) => Err(Refusal::Failed(error.to_string())),
        }
    }

    fn on_disk(&self) -> OnDisk {
        let found = File::open(&self.path).and_then(|file| Evidence::of(&file, self.identify));
        match found {
            Ok(now) if now.fits(&self.evidence) => OnDisk::Same,
            Ok(_) => OnDisk::Changed,
            Err(error) if error.kind() == io::ErrorKind::NotFound => OnDisk::Gone,
            // Out of reach for now; that says nothing about its content.
            Err(_) => OnDisk::Same,
        }
    }
}

/// Bytes in memory, for tests and previews.
#[derive(Debug)]
pub struct Memory(pub Vec<u8>);

impl Source for Memory {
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
        let safe = source.secure(How::Usual, &folder, &Progress::default());
        let safe = safe.unwrap().unwrap();
        assert_eq!(source.on_disk(), OnDisk::Same);
        fs::write(&path, b"other").unwrap();
        let mut buf = [0; 5];
        assert!(source.read_at(0, &mut buf).is_err());
        let again = source.secure(How::Usual, &folder, &Progress::default());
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
        let secure = |how| source.secure(how, &folder, &Progress::default());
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
