//! A file with the changes made to it. The file itself stays as it is; the
//! changes are pieces in a tree, and every step can be undone.

use std::fmt;
use std::io;
use std::ops::Range;
use std::sync::Arc;

use crate::added::Added;
use crate::encoding::Encoding;
use crate::ops::Sel;
use crate::pages::{Bytes, Miss, Originals, PAGE, Pager};
use crate::pieces::{ADDED, ORIGINAL, Piece, Pieces};
use crate::recovery::Log;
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

/// How the content is read as text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    pub encoding: Encoding,
    /// After the byte-order mark.
    pub start: u64,
    pub line_break: &'static str,
}

/// A range of the content that was replaced by pieces of the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Splice {
    /// Counts all that ever happened to the document.
    pub number: u64,
    pub at: u64,
    pub removed: u64,
    pub parts: Vec<Piece>,
    /// Where the store has the bytes before and after it, if there are any.
    pub around: [Option<u64>; 2],
}

/// Where parts of the store are now: old start, length and new start.
pub type Moved = Vec<(u64, u64, u64)>;

/// The pieces with everything in `moved` replaced; that is in order and does
/// not overlap.
fn relocate(pieces: &[Piece], moved: &Moved) -> Vec<Piece> {
    let mut out = Vec::with_capacity(pieces.len());
    for piece in pieces {
        let (mut at, end) = (piece.start, piece.start + piece.len);
        let first = moved.partition_point(|(start, len, _)| start + len <= at);
        for &(start, len, to) in &moved[first..] {
            if start >= end {
                break;
            }
            if at < start {
                let len = start - at;
                out.push(Piece { start: at, len });
                at = start;
            }
            let until = end.min(start + len);
            out.push(Piece {
                start: to + (at - start),
                len: until - at,
            });
            at = until;
        }
        if at < end {
            out.push(Piece {
                start: at,
                len: end - at,
            });
        }
    }
    out
}

/// What all of these changes, made one after the other to content of this
/// length, have between them: its start, and how much follows it.
fn hull(mut len: u64, changes: &[Change]) -> (u64, u64) {
    let (mut low, mut tail) = (u64::MAX, u64::MAX);
    for change in changes {
        len = len - change.removed + change.inserted;
        low = low.min(change.at);
        tail = tail.min(len - change.at - change.inserted);
    }
    (low, tail)
}

/// Two steps as one, if every change goes on where one of the first stopped.
/// Both are from the end to the start.
fn join_all(first: &[Change], next: &[Change]) -> Option<Vec<Change>> {
    if first.len() != next.len() {
        return None;
    }
    let mut out = Vec::with_capacity(first.len());
    // What the changes before a place moved it by.
    let mut by = 0i64;
    for (old, new) in first.iter().zip(next).rev() {
        let at = new.at.checked_add_signed(-by)?;
        out.push(old.join(Change { at, ..*new })?);
        by += old.inserted as i64 - old.removed as i64;
    }
    out.reverse();
    Some(out)
}

fn length(pieces: &[Piece]) -> u64 {
    pieces.iter().map(|piece| piece.len).sum()
}

/// Notes only what it takes to go back and forth, not whole revisions: after
/// a save those would be all in the old file.
struct Step {
    at: u64,
    removed: Vec<Piece>,
    inserted: Vec<Piece>,
    changes: Vec<Change>,
    kind: Kind,
    marks: (Marks, Marks),
    /// Before and after a conversion.
    readings: Option<(Reading, Reading)>,
    /// All selections before and after it, if there were several.
    sels: Option<[Arc<[Sel]>; 2]>,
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
    /// The content before the last step, while that can grow.
    before: Pieces,
    /// How many splices there were.
    number: u64,
    saving: Option<Saving>,
    log: Option<Arc<Log>>,
}

/// While a revision is written to the disk.
struct Saving {
    /// The same as [`Document::saved`], when it succeeds.
    step: Option<usize>,
    /// What happened since.
    since: Vec<Splice>,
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
            before: Pieces::default(),
            number: 0,
            saving: None,
            log: None,
        }
    }

    /// Content that was edited before, and not saved.
    pub fn restored(pager: Pager, pieces: Pieces) -> Self {
        Self {
            pieces,
            saved: None,
            ..Self::new(pager)
        }
    }

    /// From now on tells this log about every change.
    pub fn set_log(&mut self, log: Arc<Log>) {
        self.log = Some(log);
    }

    /// Has the log start again with what there is now.
    pub fn log_anew(&self) {
        if let Some(log) = &self.log {
            log.restart(self.number, self.snapshot(), self.dirty());
        }
    }

    /// Counts all that ever happened to the document.
    pub fn number(&self) -> u64 {
        self.number
    }

    pub fn pager(&self) -> &Pager {
        &self.pager
    }

    /// This revision, to be read by other threads.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            pieces: self.pieces.clone(),
            originals: self.pager.originals(),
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

    /// This revision is written to the disk now. Returns the parts of older
    /// files that undo needs, in order.
    pub fn start_saving(&mut self) -> Vec<Range<u64>> {
        self.open = false;
        self.saving = Some(Saving {
            step: Some(self.at),
            since: Vec::new(),
        });
        let all = self.steps.iter();
        let all = all.flat_map(|step| step.removed.iter().chain(&step.inserted));
        let old = all.filter(|piece| piece.start < ADDED);
        let mut old: Vec<_> = old.map(|p| p.start..p.start + p.len).collect();
        old.sort_by_key(|range| range.start);
        let mut out: Vec<Range<u64>> = Vec::new();
        for range in old {
            match out.last_mut() {
                Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
                _ => out.push(range),
            }
        }
        out
    }

    /// What in this range was put in since the file was opened or saved.
    pub fn edited(&self, range: Range<u64>) -> Vec<Range<u64>> {
        let mut at = range.start;
        let mut out: Vec<Range<u64>> = Vec::new();
        // In a new tab everything is, which needs no telling.
        if self.pager.source().is_empty() {
            return out;
        }
        for piece in self.pieces.parts(range) {
            let end = at + piece.len;
            // Bytes of an older file are there after undoing past a save.
            let base = self.pager.base();
            if !(base..base + ORIGINAL).contains(&piece.start) {
                match out.last_mut() {
                    Some(last) if last.end == at => last.end = end,
                    _ => out.push(at..end),
                }
            }
            at = end;
        }
        out
    }

    pub fn saving(&self) -> bool {
        self.saving.is_some()
    }

    pub fn saving_failed(&mut self) {
        self.saving = None;
    }

    /// The revision that was being saved is this file now. `moved` says where
    /// undo finds what only the old file had. With `patched` the file is the
    /// old one, and everything else in it is where it was.
    pub fn saved_as(&mut self, source: Arc<dyn Source>, mut moved: Moved, patched: bool) {
        let Some(saving) = self.saving.take() else {
            return;
        };
        let (old, len) = (self.pager.base(), source.len());
        let Some(start) = self.pager.add_source(source) else {
            // After thousands of saves: goes on without undo.
            self.steps.clear();
            (self.at, self.saved, self.open) = (0, None, false);
            return;
        };
        if patched {
            let mut all = Moved::new();
            let mut at = old;
            for part in moved {
                all.push((at, part.0 - at, start + (at - old)));
                at = part.0 + part.1;
                all.push(part);
            }
            all.push((at, old + ORIGINAL - at, start + (at - old)));
            all.retain(|(_, len, _)| *len > 0);
            moved = all;
        }
        for step in &mut self.steps {
            step.removed = relocate(&step.removed, &moved);
            step.inserted = relocate(&step.inserted, &moved);
        }
        self.pieces = Pieces::of(&[Piece { start, len }]);
        for splice in &saving.since {
            let parts = relocate(&splice.parts, &moved);
            let range = splice.at..splice.at + splice.removed;
            self.pieces = self.pieces.replace(range, &parts);
        }
        self.saved = saving.step;
        self.open = false;
        let steps = self.steps.iter();
        let steps = steps.flat_map(|step| step.removed.iter().chain(&step.inserted));
        let now = self.pieces.parts(0..self.pieces.len());
        let used: std::collections::HashSet<u64> = steps
            .chain(&now)
            .filter(|piece| piece.start < ADDED)
            .map(|piece| piece.start / ORIGINAL)
            .collect();
        self.pager.keep_sources(|number| used.contains(&number));
        self.log_anew();
    }

    /// Puts pieces in the place of a range, and tells who wants to know.
    fn splice(&mut self, at: u64, removed: u64, parts: &[Piece]) {
        self.pieces = self.pieces.replace(at..at + removed, parts);
        self.number += 1;
        if self.saving.is_some() || self.log.is_some() {
            let place = |at: u64| {
                let (piece, start) = self.pieces.piece_at(at)?;
                Some(piece.start + (at - start))
            };
            let splice = Splice {
                number: self.number,
                at,
                removed,
                parts: parts.to_vec(),
                around: [at.checked_sub(1).and_then(place), place(at + length(parts))],
            };
            if let Some(saving) = &mut self.saving {
                saving.since.push(splice.clone());
            }
            if let Some(log) = &self.log {
                log.push(splice, self.snapshot(), self.dirty());
            }
        }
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
        // Nothing changes before all of it is in the store.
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
            pieces = pieces.replace(edit.range, piece.as_slice());
        }
        if !changes.is_empty() {
            self.step(pieces, &changes, kind, marks, None);
        }
        Ok(changes)
    }

    /// Puts pieces of the store in the place of ranges, as one step. They are
    /// in order and do not overlap.
    pub fn replace(
        &mut self,
        edits: Vec<(Range<u64>, Vec<Piece>)>,
        kind: Kind,
        marks: (Marks, Marks),
    ) -> Vec<Change> {
        let mut pieces = self.pieces.clone();
        let mut changes = Vec::with_capacity(edits.len());
        for (range, parts) in edits.into_iter().rev() {
            changes.push(Change {
                at: range.start,
                removed: range.end - range.start,
                inserted: length(&parts),
            });
            pieces = pieces.replace(range, &parts);
        }
        if !changes.is_empty() {
            self.step(pieces, &changes, kind, marks, None);
        }
        changes
    }

    /// Puts pieces of the store in the place of a range, which are read in
    /// another way from now on. This is a step of its own.
    pub fn convert(
        &mut self,
        range: Range<u64>,
        parts: &[Piece],
        marks: (Marks, Marks),
        readings: (Reading, Reading),
    ) -> Vec<Change> {
        let change = Change {
            at: range.start,
            removed: range.end - range.start,
            inserted: length(parts),
        };
        let pieces = self.pieces.replace(range, parts);
        self.step(pieces, &[change], Kind::Alone, marks, Some(readings));
        self.open = false;
        vec![change]
    }

    /// How the content is to be read when the last step is taken back, if
    /// that changes with it; and the same for the next one.
    pub fn readings(&self) -> [Option<Reading>; 2] {
        let last = self.at.checked_sub(1).and_then(|at| self.steps.get(at));
        let next = self.steps.get(self.at);
        [
            last.and_then(|step| Some(step.readings?.0)),
            next.and_then(|step| Some(step.readings?.1)),
        ]
    }

    fn step(
        &mut self,
        pieces: Pieces,
        changes: &[Change],
        kind: Kind,
        marks: (Marks, Marks),
        readings: Option<(Reading, Reading)>,
    ) {
        self.steps.truncate(self.at);
        if self.saved.is_some_and(|saved| saved > self.at) {
            self.saved = None;
        }
        if let Some(saving) = &mut self.saving
            && saving.step.is_some_and(|step| step > self.at)
        {
            saving.step = None;
        }
        let (at, tail) = hull(self.len(), changes);
        let removed = self.pieces.parts(at..self.len() - tail);
        let inserted = pieces.parts(at..pieces.len() - tail);
        if self.open
            && kind != Kind::Alone
            && let Some(last) = self.steps.last_mut()
            && last.kind == kind
            && let Some(both) = join_all(&last.changes, changes)
        {
            // Of both steps; what is spliced below is only the new one.
            let (from, tail) = hull(self.before.len(), &both);
            last.changes = both;
            last.at = from;
            last.removed = self.before.parts(from..self.before.len() - tail);
            last.inserted = pieces.parts(from..pieces.len() - tail);
            last.marks.1 = marks.1;
            self.splice(at, length(&removed), &inserted);
            return;
        }
        self.steps.push(Step {
            at,
            removed: removed.clone(),
            inserted: inserted.clone(),
            changes: changes.to_vec(),
            kind,
            marks,
            readings,
            sels: None,
        });
        self.at += 1;
        self.open = true;
        self.before = self.pieces.clone();
        self.splice(at, length(&removed), &inserted);
    }

    /// Notes the selections before and after the last step.
    pub fn keep_sels(&mut self, before: Arc<[Sel]>, after: Arc<[Sel]>) {
        if let Some(step) = self.at.checked_sub(1).and_then(|at| self.steps.get_mut(at)) {
            let before = step.sels.take().map_or(before, |[first, _]| first);
            step.sels = Some([before, after]);
        }
    }

    /// The selections that undoing or redoing brings back.
    pub fn sels(&self) -> [Option<Arc<[Sel]>>; 2] {
        let back = self.at.checked_sub(1).and_then(|at| self.steps.get(at));
        let on = self.steps.get(self.at);
        [
            back.and_then(|step| Some(step.sels.as_ref()?[0].clone())),
            on.and_then(|step| Some(step.sels.as_ref()?[1].clone())),
        ]
    }

    /// Takes the last step back. Returns what changed, and where the caret
    /// and the selection were.
    pub fn undo(&mut self) -> Option<(Vec<Change>, Marks)> {
        let step = self.steps.get(self.at.checked_sub(1)?)?;
        let changes = step.changes.iter().rev().map(|change| change.back());
        let done = (changes.collect(), step.marks.0);
        let (at, removed, parts) = (step.at, length(&step.inserted), step.removed.clone());
        self.at -= 1;
        self.open = false;
        self.splice(at, removed, &parts);
        Some(done)
    }

    pub fn redo(&mut self) -> Option<(Vec<Change>, Marks)> {
        let step = self.steps.get(self.at)?;
        let done = (step.changes.clone(), step.marks.1);
        let (at, removed, parts) = (step.at, length(&step.removed), step.inserted.clone());
        self.at += 1;
        self.open = false;
        self.splice(at, removed, &parts);
        Some(done)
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
    originals: Originals,
    added: Arc<Added>,
}

impl Snapshot {
    /// All pieces, in order.
    pub fn pieces(&self) -> Vec<Piece> {
        self.pieces.parts(0..self.pieces.len())
    }

    pub fn added(&self) -> &Arc<Added> {
        &self.added
    }

    /// The file as it is now, and where the store has it.
    pub fn base(&self) -> (u64, Option<&Arc<dyn Source>>) {
        let number = self.originals.len() - 1;
        let source = self.originals[number].1.as_ref();
        (number as u64 * ORIGINAL, source)
    }

    /// Reads from the store. Fewer bytes come only at an end.
    pub fn read_store(&self, start: u64, buf: &mut [u8]) -> io::Result<usize> {
        if start >= ADDED {
            return self.added.read_at(start - ADDED, buf);
        }
        match self.originals.get((start / ORIGINAL) as usize) {
            Some((_, Some(source))) => source.read_at(start % ORIGINAL, buf),
            _ => Err(io::Error::other("the old file is closed")),
        }
    }
}

impl fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Snapshot")
            .field("len", &self.pieces.len())
            .finish_non_exhaustive()
    }
}

impl Source for Snapshot {
    fn sample(&self) -> io::Result<u64> {
        crate::digest::sample(self)
    }

    fn len(&self) -> u64 {
        self.pieces.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let end = offset.saturating_add(buf.len() as u64).min(self.len());
        let mut done = 0;
        for part in self.pieces.parts(offset..end) {
            let to = &mut buf[done..done + part.len as usize];
            let read = self.read_store(part.start, to)?;
            done += read;
            if read < part.len as usize {
                break;
            }
        }
        Ok(done)
    }
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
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
    fn what_was_put_in_is_known_until_it_is_saved() {
        let mut document = document(b"0123456789".to_vec());
        assert!(document.edited(0..10).is_empty());
        put(&mut document, 2..3, b"ab", Kind::Alone);
        put(&mut document, 4..4, b"c", Kind::Alone);
        put(&mut document, 9..10, b"", Kind::Alone);
        // What comes after them is only somewhere else.
        let all = 0..document.len();
        assert_eq!(document.edited(all), [2..5]);
        assert_eq!(document.edited(3..4), [3..4]);
        for _ in 0..3 {
            document.undo();
        }
        assert!(document.edited(0..10).is_empty());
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
