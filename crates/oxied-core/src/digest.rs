//! Checksums, to notice damage and changes. They are XXH64: fast, and the
//! same in every version, but no protection against somebody who wants to
//! deceive.

use std::io;

use crate::source::{COPY_LIMIT, Source};

/// Large files are looked at in blocks of this size.
pub const BLOCK: u64 = 64 * 1024;
/// So many of them, besides the first and the last.
const BLOCKS: u64 = 64;

const P: [u64; 5] = [
    0x9E37_79B1_85EB_CA87,
    0xC2B2_AE3D_27D4_EB4F,
    0x1656_67B1_9E37_79F9,
    0x85EB_CA77_C2B2_AE63,
    0x27D4_EB2F_1656_67C5,
];

/// Takes bytes in any portions.
#[derive(Debug, Clone)]
pub struct Hasher {
    seed: u64,
    lanes: [u64; 4],
    held: Vec<u8>,
    len: u64,
}

fn round(lane: u64, input: u64) -> u64 {
    let sum = lane.wrapping_add(input.wrapping_mul(P[1]));
    sum.rotate_left(31).wrapping_mul(P[0])
}

fn word(bytes: &[u8]) -> u64 {
    let mut word = [0; 8];
    word[..bytes.len()].copy_from_slice(bytes);
    u64::from_le_bytes(word)
}

impl Hasher {
    pub fn new(seed: u64) -> Self {
        Self {
            seed,
            lanes: [
                seed.wrapping_add(P[0]).wrapping_add(P[1]),
                seed.wrapping_add(P[1]),
                seed,
                seed.wrapping_sub(P[0]),
            ],
            held: Vec::with_capacity(32),
            len: 0,
        }
    }

    fn stripe(&mut self, stripe: &[u8]) {
        for (lane, bytes) in self.lanes.iter_mut().zip(stripe.as_chunks::<8>().0) {
            *lane = round(*lane, word(bytes));
        }
    }

    pub fn write(&mut self, mut bytes: &[u8]) {
        self.len += bytes.len() as u64;
        if !self.held.is_empty() {
            let more = bytes.len().min(32 - self.held.len());
            self.held.extend_from_slice(&bytes[..more]);
            bytes = &bytes[more..];
            if self.held.len() < 32 {
                return;
            }
            let held = std::mem::take(&mut self.held);
            self.stripe(&held);
        }
        let (stripes, rest) = bytes.as_chunks::<32>();
        self.held.extend_from_slice(rest);
        for stripe in stripes {
            self.stripe(stripe);
        }
    }

    pub fn finish(&self) -> u64 {
        let [a, b, c, d] = self.lanes;
        let mut hash = if self.len >= 32 {
            let sum = a.rotate_left(1).wrapping_add(b.rotate_left(7));
            let sum = sum.wrapping_add(c.rotate_left(12));
            let sum = sum.wrapping_add(d.rotate_left(18));
            self.lanes.iter().fold(sum, |hash, lane| {
                let mixed = hash ^ round(0, *lane);
                mixed.wrapping_mul(P[0]).wrapping_add(P[3])
            })
        } else {
            self.seed.wrapping_add(P[4])
        };
        hash = hash.wrapping_add(self.len);
        let (words, mut rest) = self.held.as_chunks::<8>();
        for bytes in words {
            hash ^= round(0, word(bytes));
            hash = hash.rotate_left(27).wrapping_mul(P[0]).wrapping_add(P[3]);
        }
        if let Some((four, left)) = rest.split_at_checked(4) {
            hash ^= word(four).wrapping_mul(P[0]);
            hash = hash.rotate_left(23).wrapping_mul(P[1]).wrapping_add(P[2]);
            rest = left;
        }
        for byte in rest {
            hash ^= u64::from(*byte).wrapping_mul(P[4]);
            hash = hash.rotate_left(11).wrapping_mul(P[0]);
        }
        hash = (hash ^ (hash >> 33)).wrapping_mul(P[1]);
        hash = (hash ^ (hash >> 29)).wrapping_mul(P[2]);
        hash ^ (hash >> 32)
    }
}

pub fn hash(seed: u64, bytes: &[u8]) -> u64 {
    let mut hasher = Hasher::new(seed);
    hasher.write(bytes);
    hasher.finish()
}

/// Of one block of a file.
pub fn block(source: &dyn Source, index: u64) -> io::Result<u64> {
    let mut bytes = vec![0; BLOCK as usize];
    let read = source.read_at(index * BLOCK, &mut bytes)?;
    Ok(hash(index, &bytes[..read]))
}

/// Of a whole file when it is small, else of blocks all over it. Then the
/// same number means that no change was found, not that there is none.
pub fn sample(source: &dyn Source) -> io::Result<u64> {
    let len = source.len();
    let mut hasher = Hasher::new(len);
    if len <= COPY_LIMIT {
        let mut bytes = vec![0; 1024 * 1024];
        let mut at = 0;
        while at < len {
            match source.read_at(at, &mut bytes)? {
                0 => return Err(io::ErrorKind::UnexpectedEof.into()),
                read => {
                    hasher.write(&bytes[..read]);
                    at += read as u64;
                }
            }
        }
        return Ok(hasher.finish());
    }
    let last = (len - 1) / BLOCK;
    for number in 0..BLOCKS + 2 {
        let index = u128::from(last) * u128::from(number) / u128::from(BLOCKS + 1);
        hasher.write(&block(source, index as u64)?.to_le_bytes());
    }
    Ok(hasher.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_numbers_are_those_of_xxh64() {
        assert_eq!(hash(0, b""), 0xEF46_DB37_51D8_E999);
        assert_eq!(hash(0, b"a"), 0xD24E_C4F1_A98C_6E5B);
        assert_eq!(hash(0, b"abc"), 0x44BC_2CF5_AD77_0999);
        let long = b"Nobody inspects the spammish repetition";
        assert_eq!(hash(0, long), 0xFBCE_A83C_8A37_8BF1);
    }

    #[test]
    fn portions_do_not_matter() {
        let bytes: Vec<u8> = (0..500_u32).map(|i| (i * 7) as u8).collect();
        for size in [1, 3, 31, 32, 33, 100] {
            let mut hasher = Hasher::new(9);
            for part in bytes.chunks(size) {
                hasher.write(part);
            }
            assert_eq!(hasher.finish(), hash(9, &bytes));
        }
    }
}
