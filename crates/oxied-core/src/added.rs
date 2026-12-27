//! Everything that was typed or pasted into a file, one after the other.
//! Nothing is ever taken out, so undo finds it again. The end of it is in
//! memory; when that is too much, whole pages go to a private file.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::pages::PAGE;

/// Kept in memory, at most.
const KEEP: usize = 8 * 1024 * 1024;

#[derive(Debug, Default)]
struct Held {
    /// How much is in the file: whole pages.
    base: u64,
    memory: Vec<u8>,
    file: Option<Arc<File>>,
}

#[derive(Debug, Default)]
pub struct Added {
    folder: Option<PathBuf>,
    held: Mutex<Held>,
}

/// A new file that nobody else can open, and that is gone when it is closed,
/// even if the program is ended.
pub fn private_file(folder: &Path) -> io::Result<File> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    std::fs::create_dir_all(folder)?;
    loop {
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = folder.join(format!("{}-{number}.tmp", std::process::id()));
        let mut options = OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const DELETE_ON_CLOSE: u32 = 0x0400_0000;
            const TEMPORARY: u32 = 0x100;
            options.share_mode(0).custom_flags(DELETE_ON_CLOSE);
            options.attributes(TEMPORARY);
        }
        match options.open(&path) {
            Ok(file) => {
                #[cfg(unix)]
                std::fs::remove_file(&path)?;
                return Ok(file);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
}

/// Writes all of `bytes` at an offset.
pub fn write_at(file: &File, mut offset: u64, mut bytes: &[u8]) -> io::Result<()> {
    while !bytes.is_empty() {
        #[cfg(windows)]
        let written = std::os::windows::fs::FileExt::seek_write(file, bytes, offset);
        #[cfg(unix)]
        let written = std::os::unix::fs::FileExt::write_at(file, bytes, offset);
        match written {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => {
                offset += n as u64;
                bytes = &bytes[n..];
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

impl Added {
    /// Without a folder everything stays in memory.
    pub fn new(folder: Option<PathBuf>) -> Self {
        Self {
            folder,
            held: Mutex::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns where the bytes start. After an error nothing was added.
    pub fn append(&self, bytes: &[u8]) -> io::Result<u64> {
        let mut held = self.lock();
        let start = held.base + held.memory.len() as u64;
        let total = held.memory.len() + bytes.len();
        let (true, Some(folder)) = (total > KEEP, &self.folder) else {
            held.memory.extend_from_slice(bytes);
            return Ok(start);
        };
        let file = match &held.file {
            Some(file) => file.clone(),
            None => Arc::new(private_file(folder)?),
        };
        let whole = total / PAGE * PAGE;
        let old = held.memory.len().min(whole);
        write_at(&file, held.base, &held.memory[..old])?;
        write_at(&file, held.base + old as u64, &bytes[..whole - old])?;
        let mut rest = held.memory.split_off(old);
        rest.extend_from_slice(&bytes[whole - old..]);
        held.memory = rest;
        held.base += whole as u64;
        held.file = Some(file);
        Ok(start)
    }

    /// The bytes of a range, if they are in memory.
    pub fn at_hand(&self, start: u64, count: usize) -> Option<Vec<u8>> {
        let held = self.lock();
        let from = usize::try_from(start.checked_sub(held.base)?).ok()?;
        Some(held.memory.get(from..from + count)?.to_vec())
    }

    /// Reads up to `buf.len()` bytes; fewer only at the end.
    pub fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        // Not locked while the disk works: the window may want to add more.
        let (base, file) = {
            let held = self.lock();
            (held.base, held.file.clone())
        };
        let mut done = 0;
        if let Some(file) = file {
            while done < buf.len() && offset + (done as u64) < base {
                let at = offset + done as u64;
                let most = (buf.len() - done).min(usize::try_from(base - at).unwrap_or(usize::MAX));
                let part = &mut buf[done..done + most];
                #[cfg(windows)]
                let read = std::os::windows::fs::FileExt::seek_read(&*file, part, at);
                #[cfg(unix)]
                let read = std::os::unix::fs::FileExt::read_at(&*file, part, at);
                match read? {
                    0 => return Err(io::ErrorKind::UnexpectedEof.into()),
                    n => done += n,
                }
            }
        }
        if done < buf.len() {
            let held = self.lock();
            let at = offset + done as u64;
            if at < held.base {
                // More went to the file meanwhile.
                drop(held);
                return Ok(done + self.read_at(at, &mut buf[done..])?);
            }
            let from = usize::try_from(at - held.base).unwrap_or(usize::MAX);
            let left = held.memory.get(from..).unwrap_or_default();
            let n = left.len().min(buf.len() - done);
            buf[done..done + n].copy_from_slice(&left[..n]);
            done += n;
        }
        Ok(done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn much_goes_to_a_file_and_is_found_again() {
        let folder = crate::testing::temp_root().join("added");
        let added = Added::new(Some(folder.clone()));
        let part = |i: usize| vec![i as u8; 3_000_001];
        let starts: Vec<u64> = (0..5).map(|i| added.append(&part(i)).unwrap()).collect();
        assert!(added.lock().memory.len() <= KEEP);
        assert_eq!(added.lock().base % PAGE as u64, 0);
        assert!(added.at_hand(0, 1).is_none());
        for (i, start) in starts.into_iter().enumerate() {
            let mut buf = vec![9; 3_000_001];
            assert_eq!(added.read_at(start, &mut buf).unwrap(), buf.len());
            assert!(buf == part(i));
        }
        let end = 5 * 3_000_001;
        assert_eq!(added.at_hand(end - 2, 2), Some(vec![4, 4]));
        assert_eq!(added.read_at(end - 2, &mut [0; 8]).unwrap(), 2);
        drop(added);
        let ours = format!("{}-", std::process::id());
        let left = std::fs::read_dir(folder).unwrap().flatten();
        assert!(
            !left
                .map(|e| e.file_name())
                .any(|n| n.to_string_lossy().starts_with(&ours))
        );
    }
}
