//! Random-access bytes. Reads name their offset, so several threads can use
//! one source at once and none of them moves a shared file position.

use std::fs::{self, File};
use std::io;
use std::path::Path;

pub trait Source: Send + Sync {
    fn len(&self) -> u64;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Reads up to `buf.len()` bytes at `offset`; fewer only at the end.
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize>;
}

/// A file opened for reading. Std opens files with full sharing on Windows,
/// so other programs can still change, rename or delete it.
#[derive(Debug)]
pub struct FileSource {
    file: File,
    len: u64,
}

impl FileSource {
    pub fn open(path: &Path) -> io::Result<Self> {
        // Windows refuses to open a folder with a misleading "access denied".
        if fs::metadata(path)?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::IsADirectory,
                "this is a folder",
            ));
        }
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        Ok(Self { file, len })
    }

    #[cfg(windows)]
    fn read_once(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        std::os::windows::fs::FileExt::seek_read(&self.file, buf, offset)
    }

    #[cfg(unix)]
    fn read_once(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        std::os::unix::fs::FileExt::read_at(&self.file, buf, offset)
    }
}

impl Source for FileSource {
    fn len(&self) -> u64 {
        self.len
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
        Ok(total)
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
}
