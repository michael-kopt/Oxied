//! Finds where two files differ, byte by byte at the same offsets.

use std::io;
use std::ops::Range;
use std::sync::atomic::Ordering;

use crate::source::{Progress, Source};
use crate::tuning;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Differences {
    /// The first ones, in order. Bytes that only the longer file has are a
    /// range of their own at the end.
    pub ranges: Vec<Range<u64>>,
    /// How many there are.
    pub count: u64,
    /// Bytes in all of them.
    pub bytes: u64,
    /// The length of the shorter file.
    pub common: u64,
}

fn fill(source: &dyn Source, at: u64, bytes: &mut [u8]) -> io::Result<()> {
    if source.read_at(at, bytes)? < bytes.len() {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(())
}

/// Compares all of two sources; only the first `most` ranges are kept.
pub fn compare(
    one: &dyn Source,
    two: &dyn Source,
    most: usize,
    progress: &Progress,
) -> io::Result<Differences> {
    let common = one.len().min(two.len());
    let mut out = Differences {
        common,
        ..Default::default()
    };
    let mut end = |range: Range<u64>| {
        out.count += 1;
        out.bytes += range.end - range.start;
        if out.ranges.len() < most {
            out.ranges.push(range);
        }
    };
    let (mut a, mut b) = (
        vec![0; tuning::get().compare_block],
        vec![0; tuning::get().compare_block],
    );
    // Where the range starts that is not over yet.
    let mut open: Option<u64> = None;
    let mut at = 0;
    while at < common {
        if progress.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "it was stopped"));
        }
        let count = (tuning::get().compare_block as u64).min(common - at) as usize;
        let (a, b) = (&mut a[..count], &mut b[..count]);
        fill(one, at, a)?;
        fill(two, at, b)?;
        // Most blocks are the same, and that is seen quickly.
        for (index, (a, b)) in a.chunks(64).zip(b.chunks(64)).enumerate() {
            let start = at + index as u64 * 64;
            if a == b {
                if let Some(from) = open.take() {
                    end(from..start);
                }
                continue;
            }
            for (place, (a, b)) in (start..).zip(a.iter().zip(b)) {
                if a != b {
                    open.get_or_insert(place);
                } else if let Some(from) = open.take() {
                    end(from..place);
                }
            }
        }
        at += count as u64;
        progress.done.store(at, Ordering::Relaxed);
    }
    if let Some(from) = open {
        end(from..common);
    }
    let longer = one.len().max(two.len());
    if longer > common {
        end(common..longer);
    }
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;
    use crate::source::Memory;

    fn both(a: &[u8], b: &[u8]) -> Differences {
        let (a, b) = (Memory(a.to_vec()), Memory(b.to_vec()));
        compare(&a, &b, 1000, &Progress::default()).unwrap()
    }

    #[test]
    fn ranges_go_over_the_edges_of_parts() {
        let one: Vec<u8> = (0..1000u32).map(|i| i as u8).collect();
        assert_eq!(both(&one, &one).count, 0);
        for range in [0..1, 255..257, 200..700, 63..64, 64..128, 999..1000] {
            let mut two = one.clone();
            for byte in &mut two[range.clone()] {
                *byte ^= 1;
            }
            let found = both(&one, &two);
            assert_eq!(found.ranges, [range.start as u64..range.end as u64]);
            assert_eq!(found.bytes, range.len() as u64);
        }
        let mut two = one.clone();
        (two[10], two[12]) = (0, 0);
        assert_eq!(both(&one, &two).ranges, [10..11, 12..13]);
        let few = compare(&Memory(one), &Memory(two), 1, &Progress::default()).unwrap();
        assert_eq!((few.ranges.len(), few.count), (1, 2));
    }

    #[test]
    fn the_rest_of_the_longer_file_differs() {
        assert_eq!(both(b"abc", b"abcde").ranges, vec![3..5]);
        assert_eq!(both(b"abX", b"abc--").ranges, [2..3, 3..5]);
        assert_eq!(both(b"", b"").count, 0);
        assert_eq!(both(b"x", b"").ranges, vec![0..1]);
    }

    #[test]
    fn it_can_be_stopped() {
        let progress = Progress::default();
        progress.cancel.store(true, Ordering::Relaxed);
        let one = Memory(vec![0; 10]);
        assert!(compare(&one, &one, 1, &progress).is_err());
    }
}
