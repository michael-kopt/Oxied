//! The content of an edited file as a sequence of pieces, each a range of the
//! original or of what was added to it.
//!
//! The tree never changes: an edit makes a new one that shares all but a few
//! nodes with the old. So a revision can be kept for undo, or read by another
//! thread, at almost no cost.

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Offsets in the store from here on are in what was added.
pub const ADDED: u64 = 1 << 62;

/// Every original has this much of the store for itself. There is a second one
/// once the file was saved: the first may still be needed for undo.
pub const ORIGINAL: u64 = 1 << 46;

/// A range of the store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Piece {
    pub start: u64,
    pub len: u64,
}

#[derive(Debug)]
struct Node {
    piece: Piece,
    /// Bytes of the whole subtree.
    len: u64,
    /// No child has a higher one, which keeps the tree shallow.
    rank: u64,
    left: Pieces,
    right: Pieces,
}

/// One revision.
#[derive(Debug, Clone, Default)]
pub struct Pieces(Option<Arc<Node>>);

/// Well mixed numbers, all different.
fn rank() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let step = 0x9E37_79B9_7F4A_7C15_u64;
    let mut z = NEXT.fetch_add(step, Ordering::Relaxed).wrapping_add(step);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

impl Pieces {
    /// All of an original with this length.
    pub fn whole(len: u64) -> Self {
        Self::one(Piece { start: 0, len })
    }

    /// These, one after the other.
    pub fn of(pieces: &[Piece]) -> Self {
        let one = |tree, piece: &Piece| Self::merge(tree, Self::one(*piece));
        pieces.iter().fold(Self::default(), one)
    }

    fn one(piece: Piece) -> Self {
        if piece.len == 0 {
            return Self::default();
        }
        Self::node(piece, rank(), Self::default(), Self::default())
    }

    fn node(piece: Piece, rank: u64, left: Self, right: Self) -> Self {
        Self(Some(Arc::new(Node {
            len: left.len() + piece.len + right.len(),
            piece,
            rank,
            left,
            right,
        })))
    }

    pub fn len(&self) -> u64 {
        self.0.as_ref().map_or(0, |node| node.len)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    /// Whether both are the same revision, not only the same content.
    pub fn same(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }

    fn merge(left: Self, right: Self) -> Self {
        match (&left.0, &right.0) {
            (None, _) => right,
            (_, None) => left,
            (Some(a), Some(b)) if a.rank >= b.rank => {
                let rest = Self::merge(a.right.clone(), right.clone());
                Self::node(a.piece, a.rank, a.left.clone(), rest)
            }
            (_, Some(b)) => {
                let rest = Self::merge(left.clone(), b.left.clone());
                Self::node(b.piece, b.rank, rest, b.right.clone())
            }
        }
    }

    /// What is before `at`, and the rest.
    fn split(&self, at: u64) -> (Self, Self) {
        let Some(node) = &self.0 else {
            return (Self::default(), Self::default());
        };
        let before = node.left.len();
        if at <= before {
            let (left, rest) = node.left.split(at);
            let right = Self::node(node.piece, node.rank, rest, node.right.clone());
            (left, right)
        } else if at >= before + node.piece.len {
            let (rest, right) = node.right.split(at - before - node.piece.len);
            let left = Self::node(node.piece, node.rank, node.left.clone(), rest);
            (left, right)
        } else {
            let cut = at - before;
            let first = Piece {
                len: cut,
                ..node.piece
            };
            let second = Piece {
                start: node.piece.start + cut,
                len: node.piece.len - cut,
            };
            (
                Self::merge(node.left.clone(), Self::one(first)),
                Self::merge(Self::one(second), node.right.clone()),
            )
        }
    }

    /// Replaces a range, which has to be inside.
    pub fn replace(&self, range: Range<u64>, pieces: &[Piece]) -> Self {
        let (mut left, rest) = self.split(range.start);
        let (_, mut right) = rest.split(range.end - range.start);
        // Pieces that follow each other in the store become one, or typing
        // would leave a piece for each key.
        let mut parts: Vec<Piece> = Vec::with_capacity(pieces.len() + 2);
        let last = left.piece_at(left.len().wrapping_sub(1));
        if let Some((piece, _)) = last {
            left = left.split(left.len() - piece.len).0;
        }
        let first = right.piece_at(0);
        if let Some((piece, _)) = first {
            right = right.split(piece.len).1;
        }
        let (last, first) = (last.map(|(p, _)| p), first.map(|(p, _)| p));
        let all = last.iter().chain(pieces).chain(&first).copied();
        for piece in all.filter(|piece| piece.len > 0) {
            match parts.last_mut() {
                Some(last) if last.start + last.len == piece.start => last.len += piece.len,
                _ => parts.push(piece),
            }
        }
        for piece in parts {
            left = Self::merge(left, Self::one(piece));
        }
        Self::merge(left, right)
    }

    /// The piece that has an offset, and where it starts.
    pub fn piece_at(&self, at: u64) -> Option<(Piece, u64)> {
        let (mut tree, mut start) = (self, 0);
        while let Some(node) = &tree.0 {
            let own = start + node.left.len();
            if at < own {
                tree = &node.left;
            } else if at < own + node.piece.len {
                return Some((node.piece, own));
            } else {
                start = own + node.piece.len;
                tree = &node.right;
            }
        }
        None
    }

    /// The ranges of the store that make up a range, in order.
    pub fn parts(&self, range: Range<u64>) -> Vec<Piece> {
        let mut out = Vec::new();
        self.collect(range, &mut out);
        out
    }

    fn collect(&self, range: Range<u64>, out: &mut Vec<Piece>) {
        let Some(node) = &self.0 else { return };
        if range.start >= range.end {
            return;
        }
        let own = node.left.len();
        let after = own + node.piece.len;
        if range.start < own {
            node.left.collect(range.start..range.end.min(own), out);
        }
        let (from, to) = (range.start.max(own), range.end.min(after));
        if from < to {
            out.push(Piece {
                start: node.piece.start + (from - own),
                len: to - from,
            });
        }
        if range.end > after {
            let from = range.start.max(after) - after;
            node.right.collect(from..range.end - after, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn depth(pieces: &Pieces) -> usize {
        pieces
            .0
            .as_ref()
            .map_or(0, |n| 1 + depth(&n.left).max(depth(&n.right)))
    }

    #[test]
    fn what_is_typed_in_a_row_is_one_piece() {
        let mut pieces = Pieces::whole(100);
        for i in 0..50 {
            let start = ADDED + i;
            pieces = pieces.replace(10 + i..10 + i, &[Piece { start, len: 1 }]);
        }
        let parts = pieces.parts(0..150);
        assert_eq!(parts.len(), 3);
        assert_eq!((parts[1].start, parts[1].len), (ADDED, 50));
        // And taking it out again leaves one.
        let back = pieces.replace(10..60, &[]);
        assert_eq!(back.parts(0..100), [Piece { start: 0, len: 100 }]);
        assert_eq!(pieces.len(), 150);
    }

    #[test]
    fn the_tree_stays_shallow() {
        let mut pieces = Pieces::whole(1 << 40);
        for i in 0..20_000 {
            let start = ADDED + i * 2;
            pieces = pieces.replace(i * 9..i * 9 + 1, &[Piece { start, len: 1 }]);
        }
        assert_eq!(pieces.parts(0..pieces.len()).len(), 40_000);
        assert!(depth(&pieces) < 60, "{}", depth(&pieces));
        assert_eq!(
            pieces.piece_at(9),
            Some((
                Piece {
                    start: ADDED + 2,
                    len: 1
                },
                9
            ))
        );
        assert_eq!(pieces.piece_at(1 << 40), None);
    }
}
