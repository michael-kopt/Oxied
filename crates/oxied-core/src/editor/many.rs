//! More than one selection at a time, and rectangles, which are a selection
//! in each of their rows.

use super::*;
use crate::ops::Sel;

/// More carets than anybody can follow; every key moves all of them.
pub const MOST: usize = 20_000;

/// Steps to the next word at most; a longer one takes several key presses.
const FAR: usize = 4096;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Break,
    Space,
    Word,
    Sign,
}

/// Two corners: the start of a row and a column, which may be past its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub from: (u64, usize),
    pub to: (u64, usize),
}

impl Rect {
    pub fn columns(self) -> Range<usize> {
        let (a, b) = (self.from.1, self.to.1);
        a.min(b)..a.max(b)
    }
}

impl Editor {
    /// All selections; the last is the one that the views follow.
    pub fn sels(&self) -> Vec<Sel> {
        let mut all = self.place.more.to_vec();
        all.push(Sel {
            anchor: self.place.anchor,
            caret: self.place.caret,
            pad: self.place.pad,
        });
        all
    }

    pub fn many(&self) -> bool {
        !self.place.more.is_empty()
    }

    pub fn rect(&self) -> Option<Rect> {
        self.place.rect
    }

    /// The caret goes to the start of what is selected.
    pub fn drop_selection(&mut self) {
        let start = self.selection().start;
        self.drop_many();
        (self.place.caret, self.place.anchor) = (start, start);
    }

    /// Whether the only selection has a line break in it.
    pub fn spans_lines(&self) -> bool {
        const NEAR: u64 = 64 * 1024;
        let range = self.selection();
        let count = (range.end - range.start).min(NEAR);
        !self.many()
            && !range.is_empty()
            && self
                .doc
                .read(range.start, count as usize)
                .map_or(true, |bytes| {
                    count == NEAR || encoding::text(self.encoding, &bytes).contains(['\n', '\r'])
                })
    }

    /// What the Tab key types: a tab, or spaces up to the next stop.
    pub fn tab_text(&self) -> String {
        if !self.spaces {
            return "\t".into();
        }
        let row = self.caret_row(View::Text);
        let column = row
            .and_then(|row| self.column(View::Text, row))
            .unwrap_or(0);
        let column = column + self.place.pad;
        " ".repeat(self.tab - column % self.tab)
    }

    /// How much is selected in all.
    pub fn selected_len(&self) -> u64 {
        let ranges = self.sels().into_iter().map(Sel::range);
        ranges.map(|range| range.end - range.start).sum()
    }

    /// Back to one selection. `false` when it is the only one.
    pub fn drop_many(&mut self) -> bool {
        let some = self.many() || self.place.rect.is_some();
        self.place.more = Arc::default();
        self.place.rect = None;
        self.place.pad = 0;
        self.past.clear();
        some
    }

    /// Takes these selections, of which those that overlap become one. The
    /// last is the one that the views follow.
    pub(super) fn set_sels(&mut self, mut all: Vec<Sel>) {
        let Some(&main) = all.last() else { return };
        if all.len() > 1 {
            all.sort_by_key(|sel| (sel.range().start, sel.range().end, sel.pad));
            let mut kept: Vec<Sel> = Vec::with_capacity(all.len());
            let (mut at, mut found) = (0, false);
            for sel in all {
                let is_main = !found && sel == main;
                found |= is_main;
                let range = sel.range();
                if let Some(last) = kept.last_mut() {
                    let before = last.range();
                    let touch =
                        range.start == before.end && (range.is_empty() || before.is_empty());
                    if range.start < before.end || touch {
                        let end = range.end.max(before.end);
                        *last = if last.anchor <= last.caret {
                            Sel {
                                anchor: before.start,
                                caret: end,
                                pad: 0,
                            }
                        } else {
                            Sel {
                                anchor: end,
                                caret: before.start,
                                pad: 0,
                            }
                        };
                        if is_main {
                            at = kept.len() - 1;
                        }
                        continue;
                    }
                }
                if is_main {
                    at = kept.len();
                }
                kept.push(sel);
            }
            let main = kept.remove(at);
            self.set_main(main);
            self.place.more = kept.into();
        } else {
            self.set_main(main);
            self.place.more = Arc::default();
        }
        self.place.rect = None;
    }

    fn set_main(&mut self, sel: Sel) {
        (self.place.caret, self.place.anchor, self.place.pad) = (sel.caret, sel.anchor, sel.pad);
    }

    /// Moves every caret.
    pub(super) fn move_all(&mut self, view: View, to: Move, extend: bool) -> Result<(), Miss> {
        let all = self.sels();
        let place = self.place.clone();
        self.place.more = Arc::default();
        let mut moved = Vec::with_capacity(all.len());
        for sel in all {
            self.set_main(Sel { pad: 0, ..sel });
            self.place.goal = None;
            match to {
                Move::Up => self.vertical(view, -1)?,
                Move::Down => self.vertical(view, 1)?,
                _ => self.place.caret = self.horizontal(view, to)?,
            }
            let caret = self.place.caret;
            moved.push(Sel {
                anchor: if extend { sel.anchor } else { caret },
                caret,
                pad: 0,
            });
        }
        self.place = place;
        self.place.goal = None;
        self.set_sels(moved);
        Ok(())
    }

    /// Makes the rectangle larger or smaller, or starts one at the caret.
    pub(super) fn move_rect(&mut self, to: Move) -> Result<(), Miss> {
        let view = View::Text;
        let mut rect = match self.place.rect {
            Some(rect) => rect,
            None => {
                let here = |editor: &Self| -> Result<(u64, usize), Miss> {
                    let row = editor.caret_row(view)?;
                    Ok((row, editor.column(view, row)?))
                };
                let to = here(self)?;
                let caret = std::mem::replace(&mut self.place.caret, self.place.anchor);
                let from = here(self);
                self.place.caret = caret;
                Rect { from: from?, to }
            }
        };
        let page = self.sizes[view as usize].rows.saturating_sub(1).max(1) as i64;
        let (row, column) = &mut rect.to;
        match to {
            Move::Left | Move::WordLeft => *column = column.saturating_sub(1),
            Move::Right | Move::WordRight => *column = (*column + 1).min(crate::rows::MAX_ROW),
            Move::Up => *row = self.step(view, *row, -1)?,
            Move::Down => *row = self.step(view, *row, 1)?,
            Move::PageUp => *row = self.step(view, *row, -page)?,
            Move::PageDown => *row = self.step(view, *row, page)?,
            Move::RowStart => *column = 0,
            Move::RowEnd => {
                let shown = self.layout().row(&self.doc, *row)?;
                *column = shown.column(shown.cells.len());
            }
            Move::Start | Move::End => return Ok(()),
        }
        self.set_rect(rect)
    }

    pub(super) fn set_rect(&mut self, rect: Rect) -> Result<(), Miss> {
        let layout = self.layout();
        let down = rect.from.0 <= rect.to.0;
        let (first, last) = if down {
            (rect.from.0, rect.to.0)
        } else {
            (rect.to.0, rect.from.0)
        };
        let (mut all, mut at) = (Vec::new(), first);
        loop {
            if all.len() == MOST {
                self.note = Some(format!("A rectangle has at most {MOST} rows"));
                return Ok(());
            }
            let row = layout.row(&self.doc, at)?;
            let end = row.column(row.cells.len());
            let place = |column| row.offset(row.cell_at(column), self.len());
            all.push(Sel {
                anchor: place(rect.from.1),
                caret: place(rect.to.1),
                pad: rect.columns().start.saturating_sub(end),
            });
            if at >= last || row.next <= at {
                break;
            }
            at = row.next;
        }
        // The caret is in the corner that moves.
        let main = if down { all.pop() } else { Some(all.remove(0)) };
        let Some(main) = main else { return Ok(()) };
        self.set_main(main);
        self.place.more = all.into();
        self.place.rect = Some(rect);
        self.place.goal = None;
        Ok(())
    }

    /// Changes the content at every selection.
    pub(super) fn input_many(&mut self, input: &Input) -> Result<bool, Miss> {
        let mut all = self.sels();
        all.sort_by_key(|sel| (sel.range().start, sel.range().end));
        let layout = self.layout();
        let over = self.overwrite[View::Text as usize];
        let texts: Vec<Vec<u8>> = {
            let one = match input {
                Input::Type(text, _) => self.encoded(text),
                Input::Enter => self.encoded(self.line_break),
                Input::Paste(clip) => match self.each_line(clip, all.len()) {
                    Some(lines) => match lines {
                        Ok(lines) => return self.put_each(&all, lines, Kind::Alone),
                        Err(why) => Err(why),
                    },
                    None => self.pasted(View::Text, clip),
                },
                _ => Ok(Vec::new()),
            };
            match one {
                Ok(bytes) => vec![bytes; all.len()],
                Err(why) => {
                    self.note = Some(why);
                    return Ok(false);
                }
            }
        };
        match input {
            Input::Type(..) | Input::Enter | Input::Paste(_) => {
                if let (Input::Type(text, _), true) = (input, over) {
                    for sel in &mut all {
                        if sel.range().is_empty() {
                            for _ in text.chars() {
                                sel.caret = self.next_in_line(sel.caret)?;
                            }
                        }
                    }
                }
                let kind = match input {
                    Input::Type(_, false) => Kind::Typed,
                    _ => Kind::Alone,
                };
                self.put_each(&all, texts, kind)
            }
            Input::Backspace | Input::Delete | Input::Erase => {
                let mut end = 0;
                for sel in &mut all {
                    if sel.range().is_empty() {
                        match input {
                            // Only the room before the caret gets smaller.
                            Input::Backspace if sel.pad > 0 => sel.pad -= 1,
                            Input::Backspace => {
                                sel.anchor = layout.before(&self.doc, sel.caret)?.max(self.start);
                            }
                            Input::Delete => {
                                sel.anchor = layout.after(&self.doc, sel.caret)?.max(sel.caret);
                            }
                            _ => {}
                        }
                    }
                    // Two carets may mean the same line break.
                    let range = sel.range();
                    (sel.anchor, sel.caret) = (range.start.max(end), range.end.max(end));
                    end = sel.caret;
                }
                self.put_each(&all, texts, Kind::Erased)
            }
            _ => Ok(false),
        }
    }

    /// A clip with as many lines as there are selections has one for each.
    fn each_line(&self, clip: &Clip, count: usize) -> Option<Result<Vec<Vec<u8>>, String>> {
        let text = clip.text.as_deref()?;
        let lines: Vec<&str> = text.lines().collect();
        if lines.len() != count || count < 2 {
            return None;
        }
        Some(lines.into_iter().map(|line| self.encoded(line)).collect())
    }

    /// Puts bytes in the place of every selection; these are in order.
    fn put_each(&mut self, all: &[Sel], texts: Vec<Vec<u8>>, kind: Kind) -> Result<bool, Miss> {
        let before: Arc<[Sel]> = self.sels().into();
        let space = self.encoded(" ").unwrap_or_default();
        let (mut edits, mut after, mut by) = (Vec::new(), Vec::new(), 0i64);
        for (sel, text) in all.iter().zip(texts) {
            let range = sel.range();
            let mut bytes = Vec::new();
            let mut pad = sel.pad;
            if !text.is_empty() {
                bytes = space.repeat(pad);
                bytes.extend(text);
                pad = 0;
            }
            let caret = range.start.saturating_add_signed(by) + bytes.len() as u64;
            by += bytes.len() as i64 - (range.end - range.start) as i64;
            after.push(Sel {
                pad,
                ..Sel::at(caret)
            });
            if !bytes.is_empty() || !range.is_empty() {
                edits.push(Edit {
                    range,
                    bytes: bytes.into(),
                });
            }
        }
        if edits.is_empty() {
            self.set_sels(after);
            return Ok(true);
        }
        let Some(last) = after.last().copied() else {
            return Ok(false);
        };
        let marks = (
            (self.place.caret, self.place.anchor),
            (last.caret, last.anchor),
        );
        match self.doc.edit(edits, kind, marks) {
            Ok(changes) => {
                self.changed(&changes);
                self.set_sels(after);
                self.doc.keep_sels(before, self.sels().into());
            }
            Err(error) => self.note = Some(format!("Nothing was changed: {error}")),
        }
        Ok(true)
    }

    /// Sets where a selection starts, or completes it at the caret.
    pub fn begin_end(&mut self, rect: bool) {
        match self.begun.take() {
            None => {
                self.begun = Some((self.caret(), rect));
                self.note = Some("The selection begins here; choose this again at its end".into());
            }
            Some((begin, _)) if rect => self.command(View::Text, Command::RectFrom(begin)),
            Some((begin, _)) => {
                let caret = self.caret();
                self.drop_many();
                self.place.anchor = begin.min(self.len());
                self.place.caret = caret;
                self.note = None;
            }
        }
    }

    /// Whether a selection was begun and not completed; `true` is a rectangle.
    pub fn begun(&self) -> Option<bool> {
        self.begun.map(|(_, rect)| rect)
    }

    pub(super) fn rect_from(&mut self, begin: u64) -> Result<(), Miss> {
        let caret = self.place.caret;
        self.place.rect = None;
        self.place.more = Arc::default();
        let view = View::Text;
        let mut corner = |at: u64| -> Result<(u64, usize), Miss> {
            self.place.caret = at;
            let row = self.caret_row(view)?;
            Ok((row, self.column(view, row)?))
        };
        let (from, to) = (corner(begin), corner(caret));
        self.place.caret = caret;
        self.set_rect(Rect {
            from: from?,
            to: to?,
        })
    }

    /// Takes back the selection that was added last.
    pub fn undo_sel(&mut self) -> bool {
        let Some(sels) = self.past.pop() else {
            return false;
        };
        let past = std::mem::take(&mut self.past);
        self.set_sels(sels);
        self.past = past;
        self.command(self.focus, Command::Reveal);
        true
    }

    pub fn can_undo_sel(&self) -> bool {
        !self.past.is_empty()
    }

    /// Every selection as a line, for the clipboard: the text and the bytes.
    pub fn copied_many(&self, most: u64) -> Result<(String, Vec<u8>), String> {
        if self.selected_len() > most {
            let most = crate::text::length(most);
            return Err(format!("several selections of more than {most}"));
        }
        let (snapshot, line_break) = (self.doc.snapshot(), self.encoded(self.line_break)?);
        let mut all = self.sels();
        all.sort_by_key(|sel| sel.range().start);
        let mut out = Vec::new();
        for (i, sel) in all.iter().enumerate() {
            if i > 0 {
                out.extend(&line_break);
            }
            let (range, from) = (sel.range(), out.len());
            out.resize(from + (range.end - range.start) as usize, 0);
            let read = snapshot.read_at(range.start, &mut out[from..]);
            if read.map_err(|error| error.to_string())? < out.len() - from {
                return Err("the file is shorter than it was".into());
            }
        }
        Ok((encoding::text(self.encoding, &out), out))
    }

    // Bookmarks, and ranges with names.

    pub fn marks(&self) -> &[Mark] {
        &self.marks
    }

    /// The start of the caret's line; in the hex view the caret itself.
    fn mark_place(&self) -> u64 {
        let caret = self.place.caret;
        let at = match self.focus {
            View::Hex => Ok((caret, true)),
            View::Text => self.layout().line_start(&self.doc, caret),
        };
        // A line longer than that is looked back in has its mark at the caret.
        at.map_or(caret, |(at, known)| if known { at } else { caret })
    }

    fn find_mark(&self, place: (u64, u64)) -> Result<usize, usize> {
        self.marks.binary_search_by_key(&place, Mark::place)
    }

    /// Sets a bookmark in the caret's line, or takes it away.
    pub fn toggle_mark(&mut self) {
        let place = (self.mark_place(), 0);
        match self.find_mark(place) {
            Ok(index) => self.remove_mark(index),
            Err(_) => self.set_mark(place, ""),
        }
    }

    pub fn remove_mark(&mut self, index: usize) {
        if index < self.marks.len() {
            self.marks.remove(index);
        }
    }

    /// What gets a name now, as offset and length: the selection, or the
    /// bookmark of the caret's line.
    pub fn mark_target(&self) -> (u64, u64) {
        let range = self.selection();
        if range.is_empty() || self.many() {
            (self.mark_place(), 0)
        } else {
            (range.start, range.end - range.start)
        }
    }

    /// The name of what is at exactly this place.
    pub fn mark_name(&self, place: (u64, u64)) -> &str {
        let found = self.find_mark(place).ok();
        found.map_or("", |index| &self.marks[index].name)
    }

    /// Sets a bookmark or names a range. A range without a name is dropped.
    pub fn set_mark(&mut self, place: (u64, u64), name: &str) {
        let name: String = name
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .take(200)
            .collect();
        let name: Arc<str> = name.trim().into();
        match self.find_mark(place) {
            Ok(index) if place.1 > 0 && name.is_empty() => self.remove_mark(index),
            Ok(index) => self.marks[index].name = name,
            Err(_) if place.1 > 0 && name.is_empty() => {}
            Err(_) if self.marks.len() >= 10_000 => {
                self.note = Some("There are 10,000 bookmarks already".into());
            }
            Err(index) => {
                let (at, len) = place;
                self.marks.insert(index, Mark { at, len, name });
            }
        }
    }

    /// The shortest range with a name that has this byte, or the bookmark
    /// there.
    pub fn mark_at(&self, offset: u64) -> Option<&Mark> {
        let there = |mark: &&Mark| {
            !mark.name.is_empty()
                && (mark.at..mark.at.saturating_add(mark.len.max(1))).contains(&offset)
        };
        self.marks.iter().filter(there).min_by_key(|mark| mark.len)
    }

    pub fn clear_marks(&mut self) {
        self.marks.clear();
    }

    /// Goes to the next bookmark or the one before, around the end.
    pub fn next_mark(&mut self, back: bool) {
        let caret = self.place.caret;
        let found = if back {
            // That of the caret's own line is the one before, unless the
            // caret is on it.
            self.marks
                .iter()
                .rev()
                .find(|mark| mark.at < caret)
                .or(self.marks.last())
        } else {
            self.marks
                .iter()
                .find(|mark| mark.at > caret)
                .or(self.marks.first())
        };
        match found {
            Some(mark) => {
                let at = mark.at;
                self.command(self.focus, Command::Go(at));
            }
            None => self.note = Some("There are no bookmarks".into()),
        }
    }

    pub fn locked(&self) -> bool {
        self.locked
    }

    /// Lets nobody edit this tab. The file itself stays as it is.
    pub fn set_locked(&mut self, locked: bool) {
        self.locked = locked;
        self.note = None;
    }

    pub fn tab(&self) -> usize {
        self.tab
    }

    /// Columns between tab stops, and whether indenting uses spaces.
    pub fn set_tab(&mut self, tab: usize, spaces: bool) {
        self.spaces = spaces;
        if self.tab != tab {
            self.keep = self.keep || self.caret_shown();
            self.tab = tab;
            self.place.goal = None;
            self.place.rect = None;
            self.realign();
        }
    }

    /// The place in [`crate::languages::LANGUAGES`].
    pub fn language(&self) -> usize {
        self.language
    }

    pub fn set_language(&mut self, language: usize) {
        self.language = language;
        self.colors = RefCell::default();
    }

    /// What the character in these bytes is, for moving by words.
    fn class(&self, range: Range<u64>) -> Result<Class, Miss> {
        let bytes = self
            .doc
            .read(range.start, (range.end - range.start) as usize)?;
        let text = encoding::text(self.encoding, &bytes);
        Ok(match text.chars().next() {
            None | Some('\r' | '\n') => Class::Break,
            Some(c) if c.is_whitespace() => Class::Space,
            Some(c) if crate::find::is_word(c) => Class::Word,
            Some(_) => Class::Sign,
        })
    }

    /// Where the next word starts; the end of a line is a stop, too.
    pub(super) fn word_right(&self) -> Result<u64, Miss> {
        let (layout, len) = (self.layout(), self.len());
        let (mut at, mut last) = (self.place.caret, None);
        for _ in 0..FAR {
            if at >= len {
                break;
            }
            let next = layout.after(&self.doc, at)?;
            let class = self.class(at..next)?;
            match (last, class) {
                (None, Class::Break) => return Ok(next),
                (Some(_), Class::Break) => break,
                (Some(last), class) if class != last && class != Class::Space => break,
                _ => {}
            }
            (at, last) = (next, Some(class));
        }
        Ok(at)
    }

    /// Where this word starts, or the one before it.
    pub(super) fn word_left(&self) -> Result<u64, Miss> {
        let layout = self.layout();
        let (mut at, mut last) = (self.place.caret, None);
        for _ in 0..FAR {
            if at <= self.start {
                break;
            }
            let next = layout.before(&self.doc, at)?;
            let class = self.class(next..at)?;
            match (last, class) {
                (None, Class::Break) => return Ok(next),
                (Some(_), Class::Break) => break,
                (Some(last), class) if class != last && last != Class::Space => break,
                _ => {}
            }
            (at, last) = (next, Some(class));
        }
        Ok(at)
    }

    /// The word that has the caret or ends at it, and where it is.
    pub fn word(&self) -> Option<(Range<u64>, String)> {
        let (caret, layout) = (self.place.caret, self.layout());
        let read = |from: u64, to: u64| {
            let bytes = self.doc.read(from, (to - from) as usize).ok()?;
            Some(encoding::text(self.encoding, &bytes))
        };
        let low = caret.saturating_sub(1024).max(self.start);
        let low = layout.character(&self.doc, low).ok()?.min(caret);
        let high = layout
            .character(&self.doc, (caret + 1024).min(self.len()))
            .ok()?;
        let (before, after) = (read(low, caret)?, read(caret, high.max(caret))?);
        let word = |c: char| crate::find::is_word(c);
        let head = &before[before.trim_end_matches(word).len()..];
        let tail = &after[..after.len() - after.trim_start_matches(word).len()];
        let size = |text: &str| Some(encoding::encode(self.encoding, text).ok()?.len() as u64);
        let range = caret - size(head)?..caret + size(tail)?;
        (!range.is_empty()).then(|| (range, format!("{head}{tail}")))
    }

    /// Selects that word. `false` when there is none.
    pub fn select_word(&mut self) -> bool {
        let Some((range, _)) = self.word() else {
            return false;
        };
        self.drop_many();
        (self.place.anchor, self.place.caret) = (range.start, range.end);
        self.place.goal = None;
        true
    }

    /// What is selected as text, if it is not long and is one line.
    pub fn selected_text(&self) -> Option<String> {
        let range = self.selection();
        if range.is_empty() || range.end - range.start > 4096 {
            return None;
        }
        let text = encoding::text(self.encoding, &self.selected().ok()?);
        (!text.contains(['\n', '\r', '\u{FFFD}'])).then_some(text)
    }

    /// Selects these bytes, after a click on a result.
    pub fn show_range(&mut self, range: Range<u64>) {
        let len = self.len();
        self.command(self.focus, Command::Go(range.end));
        self.queue
            .push_back(Task::View(self.focus, Command::From(range.start.min(len))));
        self.run();
    }

    /// The words near the caret that start as the one before it does, the
    /// nearest first, and that start.
    pub fn completions(&self) -> (String, Vec<String>) {
        const NEAR: u64 = 256 * 1024;
        const MOST_WORDS: usize = 24;
        let caret = self.place.caret;
        let low = caret.saturating_sub(NEAR).max(self.start);
        let low = self.layout().character(&self.doc, low).unwrap_or(low);
        // Only what is in memory; nobody waits for a word.
        let read = |mut from: u64, to: u64| {
            while from < to {
                match self.doc.read(from, (to - from) as usize) {
                    Ok(bytes) => return encoding::text(self.encoding, &bytes),
                    Err(_) => from += (to - from).div_ceil(2) / 4 * 4 + 4,
                }
            }
            String::new()
        };
        let before = read(low, caret);
        let mut after = String::new();
        let mut size = NEAR;
        while after.is_empty() && size > 256 {
            let end = (caret + size).min(self.len());
            if let Ok(bytes) = self.doc.read(caret, (end - caret) as usize) {
                after = encoding::text(self.encoding, &bytes);
            }
            size /= 4;
        }
        let word = |c: char| crate::find::is_word(c);
        let start = before.trim_end_matches(word).len();
        let prefix = before[start..].to_string();
        let mut found: Vec<String> = Vec::new();
        if prefix.is_empty() {
            return (prefix, found);
        }
        let earlier = before[..start].rsplit(|c| !word(c));
        // What follows the caret directly is the rest of the word itself.
        let later = after.trim_start_matches(word).split(|c| !word(c));
        for candidate in earlier.chain(later) {
            if candidate.len() > prefix.len()
                && candidate.starts_with(&prefix)
                && !found.iter().any(|other| other == candidate)
            {
                found.push(candidate.to_string());
                if found.len() == MOST_WORDS {
                    break;
                }
            }
        }
        (prefix, found)
    }
}
