//! A file with the changes made to it. The file itself stays as it is; the
//! changes are pieces in a tree, and every step can be undone.

use std::fmt;
use std::io;
use std::ops::Range;
use std::sync::Arc;

use crate::added::Added;
use crate::pages::{Bytes, Miss, PAGE, Pager};
use crate::pieces::{ADDED, Piece, Pieces};
use crate::source::Source;

/// Bytes that take the place of a range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<u64>,
    pub bytes: Arc<[u8]>,
}

/// Where the content became another. Several are made one after the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    pub at: u64,
    pub removed: u64,
    pub inserted: u64,
}

impl Change {
    fn back(self) -> Self {
        Self {
            removed: self.inserted,
            inserted: self.removed,
            ..self
        }
    }

    /// Where an offset is afterwards. One in the removed range goes to its
    /// start.
    pub fn moved(self, offset: u64) -> u64 {
        if offset <= self.at {
            offset
        } else if offset < self.at + self.removed {
            self.at
        } else {
            offset - self.removed + self.inserted
        }
    }

    /// Both as one, if the second goes on where the first stopped.
    fn join(self, next: Self) -> Option<Self> {
        if next.at == self.at + self.inserted {
            Some(Self {
                at: self.at,
                removed: self.removed + next.removed,
                inserted: self.inserted + next.inserted,
            })
        } else if next.inserted == 0 && self.inserted == 0 && next.at + next.removed == self.at {
            Some(Self {
                at: next.at,
                removed: self.removed + next.removed,
                inserted: 0,
            })
        } else {
            None
        }
    }
}

/// Steps of one kind that follow each other are undone together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Typed,
    Erased,
    /// Always a step of its own.
    Alone,
}

/// The caret, and where the selection started.
pub type Marks = (u64, u64);

struct Step {
    before: Pieces,
    after: Pieces,
    changes: Vec<Change>,
    kind: Kind,
    marks: (Marks, Marks),
}

pub struct Document {
    pager: Pager,
    added: Arc<Added>,
    pieces: Pieces,
    steps: Vec<Step>,
    /// How many of them are done and not undone.
    at: usize,
    /// How many were done in what is on the disk; `None` when it can not be
    /// reached any more.
    saved: Option<usize>,
    /// The last step can still grow.
    open: bool,
}

impl fmt::Debug for Document {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Document")
            .field("len", &self.pieces.len())
            .field("steps", &(self.at, self.steps.len()))
            .finish_non_exhaustive()
    }
}

impl Document {
    pub fn new(pager: Pager) -> Self {
        Self {
            added: pager.added().clone(),
            pieces: Pieces::whole(pager.len()),
            pager,
            steps: Vec::new(),
            at: 0,
            saved: Some(0),
            open: false,
        }
    }

    pub fn pager(&self) -> &Pager {
        &self.pager
    }

    /// This revision, to be read by other threads.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            pieces: self.pieces.clone(),
            original: self.pager.source(),
            added: self.added.clone(),
        }
    }

    /// Whether it differs from what is on the disk.
    pub fn dirty(&self) -> bool {
        self.saved != Some(self.at)
    }

    /// Marks this revision as the one on the disk.
    pub fn set_saved(&mut self) {
        self.saved = Some(self.at);
        self.open = false;
    }

    /// The next edit is a step of its own.
    pub fn close_step(&mut self) {
        self.open = false;
    }

    pub fn can_undo(&self) -> bool {
        self.at > 0
    }

    pub fn can_redo(&self) -> bool {
        self.at < self.steps.len()
    }

    /// Makes all of these edits, or none, as one step. Their ranges are those
    /// of the content as it is now. They must not overlap; two insertions at
    /// one place come in the order they are given.
    pub fn edit(
        &mut self,
        mut edits: Vec<Edit>,
        kind: Kind,
        marks: (Marks, Marks),
    ) -> io::Result<Vec<Change>> {
        edits.sort_by_key(|edit| (edit.range.start, edit.range.end));
        let mut end = 0;
        for edit in &edits {
            if edit.range.start < end || edit.range.end < edit.range.start {
                return Err(io::Error::other("the edits overlap"));
            }
            end = edit.range.end;
        }
        if end > self.len() {
            return Err(io::Error::other("the edit is past the end"));
        }
        let mut pieces = self.pieces.clone();
        let mut changes = Vec::with_capacity(edits.len());
        // From the end, so that the offsets of those before stay right.
        for edit in edits.into_iter().rev() {
            let len = edit.bytes.len() as u64;
            if len == 0 && edit.range.is_empty() {
                continue;
            }
            let piece = if len == 0 {
                None
            } else {
                let start = ADDED + self.added.append(&edit.bytes)?;
                Some(Piece { start, len })
            };
            changes.push(Change {
                at: edit.range.start,
                removed: edit.range.end - edit.range.start,
                inserted: len,
            });
            pieces = pieces.replace(edit.range, piece);
        }
        if changes.is_empty() {
            return Ok(changes);
        }
        self.steps.truncate(self.at);
        if self.saved.is_some_and(|saved| saved > self.at) {
            self.saved = None;
        }
        let before = std::mem::replace(&mut self.pieces, pieces.clone());
        if self.open
            && kind != Kind::Alone
            && let (Some(last), [change]) = (self.steps.last_mut(), &changes[..])
            && last.kind == kind
            && let [old] = &mut last.changes[..]
            && let Some(both) = old.join(*change)
        {
            *old = both;
            last.after = pieces;
            last.marks.1 = marks.1;
            return Ok(changes);
        }
        self.steps.push(Step {
            before,
            after: pieces,
            changes: changes.clone(),
            kind,
            marks,
        });
        self.at += 1;
        self.open = true;
        Ok(changes)
    }

    /// Takes the last step back. Returns what changed, and where the caret
    /// and the selection were.
    pub fn undo(&mut self) -> Option<(Vec<Change>, Marks)> {
        let step = self.steps.get(self.at.checked_sub(1)?)?;
        self.at -= 1;
        self.open = false;
        self.pieces = step.before.clone();
        let changes = step.changes.iter().rev().map(|change| change.back());
        Some((changes.collect(), step.marks.0))
    }

    pub fn redo(&mut self) -> Option<(Vec<Change>, Marks)> {
        let step = self.steps.get(self.at)?;
        self.at += 1;
        self.open = false;
        self.pieces = step.after.clone();
        Some((step.changes.clone(), step.marks.1))
    }

    /// The page of the store that has an offset of the content.
    fn store_page(&self, at: u64) -> Option<u64> {
        let (piece, start) = self.pieces.piece_at(at)?;
        Some((piece.start + (at - start)) / PAGE as u64)
    }

    /// The pages after `last` and before `first`, which may be needed next.
    pub fn around(&self, first: u64, last: u64) -> Vec<u64> {
        let page = PAGE as u64;
        let ahead = [last.saturating_add(page), last.saturating_add(2 * page)];
        let places = ahead.into_iter().chain(first.checked_sub(page));
        let mut pages: Vec<u64> = places.filter_map(|at| self.store_page(at)).collect();
        pages.dedup();
        pages
    }

    /// The stretch around an offset that is read, or fails, as one.
    fn stretch(&self, at: u64) -> Range<u64> {
        let page = PAGE as u64;
        let Some((piece, start)) = self.pieces.piece_at(at) else {
            return at..at;
        };
        let in_store = piece.start + (at - start);
        let from = in_store - in_store % page;
        let left = in_store - from.max(piece.start);
        let right = (from + page).min(piece.start + piece.len) - in_store;
        at - left..at + right
    }
}

impl Bytes for Document {
    fn len(&self) -> u64 {
        self.pieces.len()
    }

    fn read(&self, start: u64, count: usize) -> Result<Vec<u8>, Miss> {
        let end = start.saturating_add(count as u64).min(self.len());
        let mut out = Vec::with_capacity(end.saturating_sub(start) as usize);
        for part in self.pieces.parts(start..end) {
            let count = part.len as usize;
            let at_hand = (part.start >= ADDED)
                .then(|| self.added.at_hand(part.start - ADDED, count))
                .flatten();
            match at_hand {
                Some(bytes) => out.extend_from_slice(&bytes),
                None => out.extend_from_slice(&self.pager.read(part.start, count)?),
            }
        }
        Ok(out)
    }

    fn edge_after(&self, at: u64) -> u64 {
        self.stretch(at).end
    }

    fn edge_before(&self, at: u64) -> u64 {
        self.stretch(at).start
    }
}

/// One revision of a document. Reading it may wait for the disk.
#[derive(Clone)]
pub struct Snapshot {
    pieces: Pieces,
    original: Arc<dyn Source>,
    added: Arc<Added>,
}

impl fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Snapshot")
            .field("len", &self.pieces.len())
            .finish_non_exhaustive()
    }
}

impl Source for Snapshot {
    fn len(&self) -> u64 {
        self.pieces.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let end = offset.saturating_add(buf.len() as u64).min(self.len());
        let mut done = 0;
        for part in self.pieces.parts(offset..end) {
            let to = &mut buf[done..done + part.len as usize];
            let read = if part.start >= ADDED {
                self.added.read_at(part.start - ADDED, to)?
            } else {
                self.original.read_at(part.start, to)?
            };
            done += read;
            if read < part.len as usize {
                break;
            }
        }
        Ok(done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::{Cache, Host};
    use crate::source::Memory;

    fn document(bytes: Vec<u8>) -> Document {
        let pager = Pager::new(Arc::new(Memory(bytes)), Cache::new(1 << 20), Host::silent());
        Document::new(pager.unwrap())
    }

    fn all(document: &Document) -> Vec<u8> {
        let mut out = vec![0; document.len() as usize];
        let read = document.snapshot().read_at(0, &mut out).unwrap();
        assert_eq!(read, out.len());
        out
    }

    fn put(document: &mut Document, range: Range<u64>, bytes: &[u8], kind: Kind) {
        let edit = Edit {
            range,
            bytes: bytes.into(),
        };
        document.edit(vec![edit], kind, ((0, 0), (0, 0))).unwrap();
    }

    /// Always the same numbers.
    struct Random(u64);

    impl Random {
        fn below(&mut self, limit: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % limit.max(1)
        }
    }

    #[test]
    fn random_edits_do_what_they_do_to_plain_bytes() {
        for seed in 1..=60 {
            let mut random = Random(seed * 0x1234_5677 + 1);
            let first: Vec<u8> = (0..random.below(300)).map(|i| i as u8).collect();
            let mut document = document(first.clone());
            let mut past = vec![first];
            let mut at = 0;
            for _ in 0..200 {
                match random.below(10) {
                    0 | 1 if at > 0 => {
                        assert!(document.undo().is_some());
                        at -= 1;
                    }
                    2 if at + 1 < past.len() => {
                        assert!(document.redo().is_some());
                        at += 1;
                    }
                    _ => {
                        let mut plain = past[at].clone();
                        let mut edits = Vec::new();
                        let mut from = 0;
                        for _ in 0..=random.below(3) {
                            let start = from + random.below(plain.len() as u64 - from + 1);
                            let end =
                                start + random.below((plain.len() as u64 - start).min(20) + 1);
                            let bytes: Vec<u8> = (0..random.below(12))
                                .map(|_| random.below(256) as u8)
                                .collect();
                            edits.push(Edit {
                                range: start..end,
                                bytes: bytes.into(),
                            });
                            from = end;
                        }
                        for edit in edits.iter().rev() {
                            let range = edit.range.start as usize..edit.range.end as usize;
                            plain.splice(range, edit.bytes.iter().copied());
                        }
                        let none = edits
                            .iter()
                            .all(|e| e.bytes.is_empty() && e.range.is_empty());
                        document.edit(edits, Kind::Alone, ((0, 0), (0, 0))).unwrap();
                        if !none {
                            past.truncate(at + 1);
                            past.push(plain);
                            at += 1;
                        }
                    }
                }
                assert!(all(&document) == past[at], "seed {seed}");
                assert!(document.dirty() == (at != 0), "seed {seed}");
            }
            while document.undo().is_some() {}
            assert_eq!(all(&document), past[0]);
        }
    }

    #[test]
    fn a_run_of_keys_is_one_step() {
        let mut document = document(b"ab".to_vec());
        put(&mut document, 1..2, b"x", Kind::Typed);
        put(&mut document, 2..2, b"y", Kind::Typed);
        put(&mut document, 3..3, b"z", Kind::Typed);
        put(&mut document, 3..4, b"", Kind::Erased);
        put(&mut document, 2..3, b"", Kind::Erased);
        assert_eq!(all(&document), b"ax");
        document.undo();
        assert_eq!(all(&document), b"axyz");
        document.redo();
        document.undo();
        document.undo();
        assert_eq!(all(&document), b"ab");
        assert!(!document.can_undo() && !document.dirty());
        // Somewhere else, or after a pause, is another step.
        put(&mut document, 0..0, b"1", Kind::Typed);
        put(&mut document, 3..3, b"2", Kind::Typed);
        document.close_step();
        put(&mut document, 4..4, b"3", Kind::Typed);
        document.undo();
        assert_eq!(all(&document), b"1ab2");
        document.undo();
        assert_eq!(all(&document), b"1ab");
    }

    #[test]
    fn the_saved_revision_is_known_again_or_lost() {
        let mut document = document(b"ab".to_vec());
        put(&mut document, 0..0, b"1", Kind::Typed);
        document.set_saved();
        put(&mut document, 1..1, b"2", Kind::Typed);
        assert!(document.dirty());
        document.undo();
        assert!(!document.dirty());
        document.undo();
        assert!(document.dirty());
        put(&mut document, 0..0, b"3", Kind::Typed);
        document.undo();
        document.redo();
        assert!(document.dirty());
    }

    #[test]
    fn edits_that_overlap_or_are_past_the_end_change_nothing() {
        let mut document = document(b"abcdef".to_vec());
        let edit = |range| Edit {
            range,
            bytes: b"x"[..].into(),
        };
        let marks = ((0, 0), (0, 0));
        let over = vec![edit(0..3), edit(2..4)];
        assert!(document.edit(over, Kind::Alone, marks).is_err());
        assert!(document.edit(vec![edit(5..7)], Kind::Alone, marks).is_err());
        assert_eq!(all(&document), b"abcdef");
        assert!(!document.can_undo());
    }
}
