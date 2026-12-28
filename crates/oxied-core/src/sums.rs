//! Checksums and hashes of a file, or of a part of it.

use std::io;
use std::ops::Range;
use std::sync::atomic::Ordering;

use sha2::Digest;

use crate::source::{Progress, Source};
use crate::tuning;

/// The names and the values, in lowercase digits as most programs show them.
pub type Sums = Vec<(&'static str, String)>;

fn digits(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn read(source: &dyn Source, at: u64, end: u64, bytes: &mut Vec<u8>) -> io::Result<()> {
    bytes.resize((tuning::get().sums_block as u64).min(end - at) as usize, 0);
    if source.read_at(at, bytes)? < bytes.len() {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(())
}

/// Works out all of them at once, each on a thread of its own, while the next
/// part is read.
pub fn sums(source: &dyn Source, range: Range<u64>, progress: &Progress) -> io::Result<Sums> {
    let mut crc = crc32fast::Hasher::new();
    let mut md5 = md5::Md5::new();
    let mut sha1 = sha1::Sha1::new();
    let mut sha2 = sha2::Sha256::new();
    let (mut now, mut next) = (Vec::new(), Vec::new());
    let mut at = range.start;
    if at < range.end {
        read(source, at, range.end, &mut now)?;
    }
    while at < range.end {
        if progress.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "it was stopped"));
        }
        let after = at + now.len() as u64;
        std::thread::scope(|scope| {
            scope.spawn(|| md5.update(&now));
            scope.spawn(|| sha1.update(&now));
            scope.spawn(|| {
                sha2.update(&now);
                crc.update(&now);
            });
            if after < range.end {
                return read(source, after, range.end, &mut next);
            }
            Ok(())
        })?;
        std::mem::swap(&mut now, &mut next);
        at = after;
        progress.done.store(at - range.start, Ordering::Relaxed);
    }
    Ok(vec![
        ("CRC-32", format!("{:08x}", crc.finalize())),
        ("MD5", digits(&md5.finalize())),
        ("SHA-1", digits(&sha1.finalize())),
        ("SHA-256", digits(&sha2.finalize())),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Memory;

    fn of(bytes: Vec<u8>, range: Range<u64>) -> Vec<String> {
        let all = sums(&Memory(bytes), range, &Progress::default()).unwrap();
        all.into_iter().map(|(_, value)| value).collect()
    }

    #[test]
    fn the_values_are_the_known_ones() {
        let abc = [
            "352441c2",
            "900150983cd24fb0d6963f7d28e17f72",
            "a9993e364706816aba3e25717850c26c9cd0d89d",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        ];
        assert_eq!(of(b"abc".to_vec(), 0..3), abc);
        assert_eq!(of(b"--abc-".to_vec(), 2..5), abc);
        assert_eq!(of(Vec::new(), 0..0)[1], "d41d8cd98f00b204e9800998ecf8427e");
        // A million times the same letter, and then over several parts.
        let many = of(vec![b'a'; 1_000_000], 0..1_000_000);
        assert_eq!(many[2], "34aa973cd4c4daa4f61eeb2bdbad27316534016f");
        let bytes: Vec<u8> = (0..tuning::get().sums_block * 2 + 5)
            .map(|i| (i / 7) as u8)
            .collect();
        let mut whole = sha2::Sha256::new();
        whole.update(&bytes);
        let len = bytes.len() as u64;
        assert_eq!(of(bytes, 0..len)[3], digits(&whole.finalize()));
    }

    #[test]
    fn they_can_be_stopped() {
        let progress = Progress::default();
        progress.cancel.store(true, Ordering::Relaxed);
        assert!(sums(&Memory(vec![0; 9]), 0..9, &progress).is_err());
    }
}
