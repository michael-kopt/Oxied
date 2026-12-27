//! One open file as it is looked at: the caret and selection that both views
//! share, and what each of them shows.
//!
//! Commands never wait for the disk. One that needs bytes that are not there
//! yet stays in a queue, with everything after it, until they are.

use std::collections::VecDeque;
use std::io;
use std::ops::Range;
use std::sync::Arc;

use crate::encoding::{self, Encoding};
use crate::hex::Format;
use crate::jump::Jump;
use crate::lines::{Found, LineIndex};
use crate::pages::{Bytes, Cache, Host, Miss, PAGE, Pager};
use crate::rows::{Layout, Row};
use crate::source::Source;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Hex,
    Text,
}

impl View {
    pub const BOTH: [View; 2] = [View::Hex, View::Text];

    pub fn other(self) -> View {
        match self {
            View::Hex => View::Text,
            View::Text => View::Hex,
        }
    }
}

/// Which views are on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Show {
    One(View),
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    RowStart,
    RowEnd,
    Start,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// Moves the caret; with `true` the selection grows or shrinks.
    Move(Move, bool),
    /// Puts the caret at an offset, as a click does.
    Place(u64, bool),
    /// The same for a place that may be far away; shown with some rows above.
    Go(u64),
    /// Moves the view by rows, down when positive, but not the caret.
    Scroll(i64),
    /// Shows this offset at the top, as the scroll bar does.
    ScrollTo(u64),
    /// Scrolls to the caret.
    Reveal,
}

/// How much of a view can be seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Size {
    /// Rows that are visible in full; none when the view is hidden.
    pub rows: usize,
    pub columns: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HexRow {
    pub offset: u64,
    pub bytes: Result<Vec<u8>, Miss>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rows {
    Hex(Vec<HexRow>),
    Text(Vec<Row>),
}

/// What a view shows now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub rows: Rows,
    /// Columns that are scrolled out at the left.
    pub left: usize,
    pub caret: u64,
    pub selection: Range<u64>,
    pub len: u64,
    /// `false` when some of it is still being read.
    pub complete: bool,
}

/// What commands change, so that one that cannot finish leaves no trace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place {
    caret: u64,
    anchor: u64,
    /// The column that moving up and down keeps to.
    goal: Option<usize>,
    top: [u64; 2],
    left: [usize; 2],
}

const QUEUE: usize = 64;

pub struct Editor {
    pager: Pager,
    host: Host,
    index: Option<LineIndex>,
    encoding: Encoding,
    start: u64,
    binary: bool,
    wrap: bool,
    linked: bool,
    format: Format,
    show: Show,
    focus: View,
    sizes: [Size; 2],
    place: Place,
    queue: VecDeque<(View, Command)>,
    line: Option<u64>,
    note: Option<String>,
    /// The caret was visible, and is to stay so when rows change.
    keep: bool,
}

impl std::fmt::Debug for Editor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Editor")
            .field("place", &self.place)
            .field("queue", &self.queue)
            .finish_non_exhaustive()
    }
}

impl Editor {
    /// `first` is the start of the file, which was read already.
    pub fn new(
        source: Arc<dyn Source>,
        first: &[u8],
        cache: Arc<Cache>,
        host: Host,
    ) -> io::Result<Self> {
        let pager = Pager::new(source, cache, host.clone())?;
        pager.put(0, first.to_vec());
        let sample = &first[..first.len().min(encoding::SAMPLE)];
        let (encoding, binary) = encoding::detect(sample);
        let start = mark(encoding, first);
        let view = if binary { View::Hex } else { View::Text };
        let mut editor = Self {
            pager,
            host,
            index: None,
            encoding,
            start,
            binary,
            wrap: false,
            linked: true,
            format: Format::default(),
            show: Show::One(view),
            focus: view,
            sizes: [Size::default(); 2],
            place: Place {
                caret: 0,
                anchor: 0,
                goal: None,
                top: [0, start],
                left: [0; 2],
            },
            queue: VecDeque::new(),
            line: None,
            note: None,
            keep: false,
        };
        if !binary {
            (editor.place.caret, editor.place.anchor) = (start, start);
        }
        editor.count_lines();
        Ok(editor)
    }

    pub fn len(&self) -> u64 {
        self.pager.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn binary(&self) -> bool {
        self.binary
    }

    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    pub fn wrap(&self) -> bool {
        self.wrap
    }

    /// Whether the two views scroll together.
    pub fn linked(&self) -> bool {
        self.linked
    }

    pub fn format(&self) -> Format {
        self.format
    }

    pub fn shown(&self) -> Show {
        self.show
    }

    pub fn shows(&self, view: View) -> bool {
        self.show == Show::Both || self.show == Show::One(view)
    }

    /// The view that has the keyboard.
    pub fn focus(&self) -> View {
        self.focus
    }

    pub fn caret(&self) -> u64 {
        self.place.caret
    }

    pub fn selection(&self) -> Range<u64> {
        let (a, b) = (self.place.caret, self.place.anchor);
        a.min(b)..a.max(b)
    }

    /// Something that went wrong or is waited for, for the status bar.
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// The number of the caret's line, once it is known.
    pub fn line(&self) -> Option<u64> {
        self.index.as_ref()?.line_at(self.place.caret)
    }

    /// Bytes whose lines are counted. `None` when that is done or not needed.
    pub fn counted(&self) -> Option<u64> {
        let index = self.index.as_ref()?;
        (!index.done() && index.error().is_none()).then(|| index.scanned())
    }

    /// Lines are counted once the text is looked at.
    fn count_lines(&mut self) {
        if self.index.is_none() && self.shows(View::Text) {
            let source = self.pager.source().clone();
            match LineIndex::start(source, self.encoding, self.host.clone()) {
                Ok(index) => self.index = Some(index),
                Err(error) => self.note = Some(format!("Lines are not counted: {error}")),
            }
        }
    }

    pub fn set_show(&mut self, show: Show) {
        self.show = show;
        if let Show::One(view) = show {
            self.focus = view;
        }
        self.count_lines();
        self.reveal_soon();
    }

    pub fn set_focus(&mut self, view: View) {
        if self.shows(view) && self.focus != view {
            self.focus = view;
            self.place.goal = None;
        }
    }

    pub fn set_wrap(&mut self, wrap: bool) {
        self.keep = self.keep || self.caret_shown();
        self.wrap = wrap;
        self.place.left[View::Text as usize] = 0;
        self.realign();
    }

    pub fn set_linked(&mut self, linked: bool) {
        self.linked = linked;
    }

    pub fn set_format(&mut self, format: Format) {
        self.keep = self.keep || self.caret_shown();
        self.format = format;
        self.place.goal = None;
        self.realign();
    }

    pub fn set_encoding(&mut self, encoding: Encoding) {
        if encoding == self.encoding {
            return;
        }
        self.keep = self.keep || self.caret_shown();
        self.encoding = encoding;
        let head = self.pager.read(0, encoding.bom().len());
        self.start = head.map_or(0, |head| mark(encoding, &head));
        self.index = None;
        self.line = None;
        self.count_lines();
        self.realign();
    }

    /// Takes the size of a view, of which `rows` is 0 when it is hidden.
    pub fn set_size(&mut self, view: View, size: Size) {
        let old = std::mem::replace(&mut self.sizes[view as usize], size);
        if old.rows == 0 && size.rows > 0 {
            self.reveal_soon();
        } else if old.rows > 0 && size.rows > 0 && old != size {
            let sizes = std::mem::replace(&mut self.sizes[view as usize], old);
            self.keep = self.keep || self.caret_shown();
            self.sizes[view as usize] = sizes;
            self.realign();
        }
    }

    /// Whether the caret can be seen, as far as is known without waiting.
    fn caret_shown(&self) -> bool {
        let view = self.focus;
        let top = self.place.top[view as usize];
        let rows = self.sizes[view as usize].rows;
        let last = self.step(view, top, rows as i64 - 1);
        match (rows, self.caret_row(view), last) {
            (0, _, _) => false,
            (_, Ok(row), Ok(last)) => (top..=last).contains(&row),
            _ => false,
        }
    }

    /// Rows start elsewhere now, so the tops have to be found again.
    fn realign(&mut self) {
        for view in View::BOTH {
            if self.shows(view) {
                let top = self.place.top[view as usize];
                self.enqueue(view, Command::ScrollTo(top));
            }
        }
        if std::mem::take(&mut self.keep) {
            self.enqueue(self.focus, Command::Reveal);
        }
        self.run();
    }

    /// Shows the caret where it is.
    fn reveal_soon(&mut self) {
        self.enqueue(self.focus, Command::Reveal);
        self.run();
    }

    fn enqueue(&mut self, view: View, command: Command) {
        if let (Some((other, Command::Scroll(sum))), Command::Scroll(more)) =
            (self.queue.back_mut(), command)
            && *other == view
        {
            *sum += more;
            return;
        }
        if self.queue.len() < QUEUE {
            self.queue.push_back((view, command));
        }
    }

    pub fn command(&mut self, view: View, command: Command) {
        self.note = None;
        self.line = None;
        self.enqueue(view, command);
        self.run();
    }

    pub fn jump(&mut self, jump: Jump) {
        match jump {
            Jump::Offset(offset) => self.command(self.focus, Command::Go(offset)),
            Jump::Line(line) => {
                self.line = Some(line);
                self.show_line();
            }
        }
    }

    fn show_line(&mut self) {
        let Some(line) = self.line else { return };
        if self.index.is_none() {
            let source = self.pager.source().clone();
            self.index = LineIndex::start(source, self.encoding, self.host.clone()).ok();
        }
        let Some(index) = &self.index else { return };
        match index.offset_of(line) {
            Found::At(offset) => {
                self.command(self.focus, Command::Go(offset.max(self.start)));
            }
            Found::Waiting => self.note = Some(format!("Looking for line {line}…")),
            Found::TooFar(last) => {
                self.line = None;
                self.note = Some(match index.error() {
                    Some(why) => format!("Lines after {last} are not known: {why}"),
                    None => format!("The last line is {last}"),
                });
            }
        }
    }

    /// Goes on with what was waited for. Call it when the host was woken.
    /// `true` when something changed that the views show.
    pub fn wake(&mut self) -> bool {
        let before = (self.place, self.queue.len());
        self.show_line();
        self.run();
        before != (self.place, self.queue.len())
    }

    /// Whether commands wait for bytes.
    pub fn waiting(&self) -> bool {
        !self.queue.is_empty()
    }

    fn run(&mut self) {
        while let Some(&(view, command)) = self.queue.front() {
            let before = self.place;
            match self.apply(view, command) {
                Ok(()) => {}
                Err(Miss::Pending(page)) => {
                    self.place = before;
                    self.pager.want(0, vec![page]);
                    return;
                }
                Err(Miss::Failed(reason)) => {
                    self.place = before;
                    self.note = Some(reason);
                }
            }
            self.queue.pop_front();
        }
    }

    fn layout(&self) -> Layout {
        Layout {
            encoding: self.encoding,
            start: self.start,
            wrap: self.wrap.then_some(self.sizes[View::Text as usize].columns),
        }
    }

    fn apply(&mut self, view: View, command: Command) -> Result<(), Miss> {
        let rows = self.sizes[view as usize].rows;
        match command {
            Command::Move(to, extend) => {
                let page = rows.saturating_sub(1).max(1) as i64;
                match to {
                    Move::Up => self.vertical(view, -1)?,
                    Move::Down => self.vertical(view, 1)?,
                    Move::PageUp | Move::PageDown => {
                        let by = if to == Move::PageUp { -page } else { page };
                        self.vertical(view, by)?;
                        self.scroll(view, by)?;
                    }
                    _ => {
                        self.place.caret = self.horizontal(view, to)?;
                        self.place.goal = None;
                    }
                }
                if !extend {
                    self.place.anchor = self.place.caret;
                }
                self.reveal_all(false)
            }
            Command::Place(offset, extend) => {
                self.place.caret = offset.min(self.len());
                self.place.goal = None;
                if !extend {
                    self.place.anchor = self.place.caret;
                }
                self.reveal_all(false)
            }
            Command::Go(offset) => {
                let caret = offset.min(self.len());
                (self.place.caret, self.place.anchor) = (caret, caret);
                self.place.goal = None;
                self.reveal_all(true)
            }
            Command::Reveal => self.reveal_all(false),
            Command::Scroll(by) => {
                self.scroll(view, by)?;
                self.follow(view)
            }
            Command::ScrollTo(offset) => {
                self.place.top[view as usize] = self.row_at(view, offset)?;
                self.settle(view)?;
                self.follow(view)
            }
        }
    }

    // Rows of either view, by the offset they start at.

    fn row_at(&self, view: View, offset: u64) -> Result<u64, Miss> {
        match view {
            View::Hex => {
                let row = self.format.row as u64;
                Ok(offset.min(self.len().saturating_sub(1)) / row * row)
            }
            View::Text => self.layout().row_at(&self.pager, offset),
        }
    }

    /// As many rows on from `at` as there are, up to `count`.
    fn step(&self, view: View, mut at: u64, count: i64) -> Result<u64, Miss> {
        match view {
            View::Hex => {
                let by = count.unsigned_abs().saturating_mul(self.format.row as u64);
                Ok(if count < 0 {
                    at.saturating_sub(by)
                } else {
                    at.saturating_add(by).min(self.row_at(view, u64::MAX)?)
                })
            }
            View::Text => {
                let layout = self.layout();
                if count < 0 {
                    return layout.back(&self.pager, at, count.unsigned_abs());
                }
                for _ in 0..count {
                    match layout.next_row(&self.pager, at)? {
                        Some(next) => at = next,
                        None => break,
                    }
                }
                Ok(at)
            }
        }
    }

    /// The row on screen that has the caret, or else the one it would be in.
    /// They differ in a line so long that its rows start anywhere.
    fn caret_row(&self, view: View) -> Result<u64, Miss> {
        let caret = self.place.caret;
        if view == View::Text {
            let layout = self.layout();
            let mut at = self.place.top[view as usize];
            for _ in 0..=self.sizes[view as usize].rows {
                if caret < at {
                    break;
                }
                let row = layout.row(&self.pager, at)?;
                if row.has(caret, self.len()) {
                    return Ok(at);
                }
                if row.next == at || (row.next == self.len() && !row.broke) {
                    break;
                }
                at = row.next;
            }
        }
        self.row_at(view, caret)
    }

    /// The caret's column: a byte of the row, or a column of the text.
    fn column(&self, view: View, row: u64) -> Result<usize, Miss> {
        match view {
            View::Hex => Ok((self.place.caret - row) as usize),
            View::Text => {
                let row = self.layout().row(&self.pager, row)?;
                Ok(row.column(row.cell(self.place.caret)))
            }
        }
    }

    fn vertical(&mut self, view: View, by: i64) -> Result<(), Miss> {
        let row = self.caret_row(view)?;
        let goal = match self.place.goal {
            Some(goal) => goal,
            None => self.column(view, row)?,
        };
        let to = self.step(view, row, by)?;
        if to != row {
            self.place.caret = match view {
                View::Hex => (to + goal as u64).min(self.len()),
                View::Text => {
                    let row = self.layout().row(&self.pager, to)?;
                    row.offset(row.cell_at(goal), self.len())
                }
            };
        }
        self.place.goal = Some(goal);
        Ok(())
    }

    fn horizontal(&self, view: View, to: Move) -> Result<u64, Miss> {
        let (caret, len) = (self.place.caret, self.len());
        let first = if view == View::Text { self.start } else { 0 };
        Ok(match (to, view) {
            (Move::Start, _) => first,
            (Move::End, _) => len,
            (Move::Left, View::Hex) => caret.saturating_sub(1),
            (Move::Right, View::Hex) => (caret + 1).min(len),
            (Move::Left, View::Text) => self.layout().before(&self.pager, caret)?,
            (Move::Right, View::Text) => self.layout().after(&self.pager, caret)?,
            (Move::RowStart, _) => self.caret_row(view)?,
            (_, View::Hex) => {
                let row = self.row_at(view, caret)?;
                (row + self.format.row as u64).min(len).saturating_sub(1)
            }
            (_, View::Text) => {
                let row = self.caret_row(view)?;
                let row = self.layout().row(&self.pager, row)?;
                row.offset(row.cells.len(), len)
            }
        })
    }

    fn scroll(&mut self, view: View, by: i64) -> Result<(), Miss> {
        let top = self.place.top[view as usize];
        self.place.top[view as usize] = self.step(view, top, by)?;
        self.settle(view)
    }

    /// No empty space below the last row, unless everything fits.
    fn settle(&mut self, view: View) -> Result<(), Miss> {
        let more = self.sizes[view as usize].rows.saturating_sub(1);
        let top = self.place.top[view as usize];
        let mut at = top;
        for seen in 0..more {
            let next = self.step(view, at, 1)?;
            if next == at {
                let missing = (more - seen) as i64;
                self.place.top[view as usize] = self.step(view, top, -missing)?;
                break;
            }
            at = next;
        }
        Ok(())
    }

    /// Scrolls the other view to the same bytes.
    fn follow(&mut self, view: View) -> Result<(), Miss> {
        let other = view.other();
        if self.linked && self.show == Show::Both && self.sizes[other as usize].rows > 0 {
            let top = self.place.top[view as usize];
            self.place.top[other as usize] = self.row_at(other, top)?;
            self.settle(other)?;
        }
        Ok(())
    }

    fn reveal_all(&mut self, far: bool) -> Result<(), Miss> {
        for view in View::BOTH {
            if self.shows(view) && self.sizes[view as usize].rows > 0 {
                self.reveal(view, far)?;
            }
        }
        Ok(())
    }

    /// Scrolls no more than needed to show the caret, or, when it is `far`
    /// off, to a third below the top.
    fn reveal(&mut self, view: View, far: bool) -> Result<(), Miss> {
        let rows = self.sizes[view as usize].rows;
        let top = self.place.top[view as usize];
        let row = self.caret_row(view)?;
        let last = self.step(view, top, rows as i64 - 1)?;
        if !(top..=last).contains(&row) {
            let near = if row < top {
                row >= self.step(view, top, -(rows as i64))?
            } else {
                row <= self.step(view, last, rows as i64)?
            };
            let above = match (near && !far, row < top) {
                (true, true) => 0,
                (true, false) => rows as i64 - 1,
                (false, _) => rows as i64 / 3,
            };
            self.place.top[view as usize] = self.step(view, row, -above)?;
            self.settle(view)?;
        }
        if view == View::Text && !self.wrap {
            let columns = self.sizes[view as usize].columns.max(1);
            let column = self.column(view, row)?;
            let left = &mut self.place.left[view as usize];
            if column < *left {
                *left = column.saturating_sub(columns / 4);
            } else if column + 1 > *left + columns {
                *left = column + 1 + columns / 4 - columns;
            }
        }
        Ok(())
    }

    /// Moves a view sideways.
    pub fn set_left(&mut self, view: View, left: usize) {
        let most = match view {
            View::Text if self.wrap => 0,
            View::Text => crate::rows::MAX_ROW,
            View::Hex => 256,
        };
        self.place.left[view as usize] = left.min(most);
    }

    pub fn left(&self, view: View) -> usize {
        self.place.left[view as usize]
    }

    /// The first offset shown.
    pub fn top(&self, view: View) -> u64 {
        self.place.top[view as usize]
    }

    /// What to paint: the rows that are visible in full, and one more. Asks
    /// for the pages that are missing, and then for those around.
    pub fn frame(&self, view: View) -> Frame {
        let count = self.sizes[view as usize].rows + 1;
        let top = self.place.top[view as usize];
        let len = self.len();
        let mut missing = Vec::new();
        let mut bottom = top;
        let rows = match view {
            View::Hex => {
                let size = self.format.row as u64;
                let offsets = (0..count as u64).map(|i| top.saturating_add(i * size));
                let offsets = offsets.take_while(|&at| at < len || at == 0);
                let rows = offsets.map(|offset| {
                    let bytes = self.pager.read(offset, size as usize);
                    if let Err(Miss::Pending(page)) = bytes
                        && !missing.contains(&page)
                    {
                        missing.push(page);
                    }
                    bottom = offset;
                    HexRow { offset, bytes }
                });
                Rows::Hex(rows.collect())
            }
            View::Text => {
                let layout = self.layout();
                let mut rows: Vec<Row> = Vec::with_capacity(count);
                while rows.len() < count {
                    match layout.row(&self.pager, bottom) {
                        Ok(row) => {
                            let more = row.next > bottom && (row.next < len || row.broke);
                            bottom = row.next;
                            rows.push(row);
                            if !more {
                                break;
                            }
                        }
                        Err(Miss::Pending(page)) => {
                            missing.push(page);
                            break;
                        }
                        Err(Miss::Failed(_)) => break,
                    }
                }
                Rows::Text(rows)
            }
        };
        let complete = missing.is_empty();
        if complete {
            let (first, last) = (top / PAGE as u64, bottom / PAGE as u64);
            let pages = len.div_ceil(PAGE as u64);
            missing.extend([last + 1, last + 2].iter().filter(|&&page| page < pages));
            missing.extend(first.checked_sub(1));
        }
        self.pager.want(1 + view as usize, missing);
        Frame {
            rows,
            left: self.place.left[view as usize],
            caret: self.place.caret,
            selection: self.selection(),
            len,
            complete,
        }
    }

    /// Reads nothing more for this file until it is shown again.
    pub fn hide(&self) {
        for view in View::BOTH {
            self.pager.want(1 + view as usize, Vec::new());
        }
    }
}

/// Bytes of the byte-order mark, if there is one.
fn mark(encoding: Encoding, head: &[u8]) -> u64 {
    let mark = encoding.bom();
    if head.starts_with(mark) {
        mark.len() as u64
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Memory;
    use std::sync::mpsc;
    use std::sync::{Mutex, PoisonError};
    use std::time::Duration;

    struct Rig {
        editor: Editor,
        woken: mpsc::Receiver<()>,
    }

    fn open(bytes: Vec<u8>, first: usize) -> Rig {
        open_source(Arc::new(Memory(bytes)), first)
    }

    fn open_source(source: Arc<dyn Source>, first: usize) -> Rig {
        let (tell, woken) = mpsc::channel();
        let tell = Mutex::new(tell);
        let host = Host {
            wake: Arc::new(move || {
                let tell = tell.lock().unwrap_or_else(PoisonError::into_inner);
                let _ = tell.send(());
            }),
            background: || {},
        };
        let mut start = vec![0; first];
        let read = source.read_at(0, &mut start).unwrap();
        start.truncate(read);
        // Room for few pages, so that most of the file is never there.
        let cache = Cache::new(8 * PAGE);
        let mut editor = Editor::new(source, &start, cache, host).unwrap();
        for view in View::BOTH {
            let (rows, columns) = (10, 40);
            editor.set_size(view, Size { rows, columns });
        }
        Rig { editor, woken }
    }

    impl Rig {
        fn until(&mut self, done: impl Fn(&Editor) -> bool) {
            while !done(&self.editor) {
                self.woken.recv_timeout(Duration::from_secs(10)).unwrap();
                self.editor.wake();
            }
        }

        fn go(&mut self, view: View, command: Command) -> u64 {
            self.editor.command(view, command);
            self.until(|editor| !editor.waiting());
            self.editor.caret()
        }

        fn key(&mut self, to: Move) -> u64 {
            self.go(self.editor.focus(), Command::Move(to, false))
        }

        fn frame(&mut self, view: View) -> Frame {
            self.until(|editor| !editor.waiting() && editor.frame(view).complete);
            self.editor.frame(view)
        }

        fn texts(&mut self) -> Vec<String> {
            match self.frame(View::Text).rows {
                Rows::Text(rows) => rows.into_iter().map(|row| row.text).collect(),
                Rows::Hex(_) => unreachable!(),
            }
        }
    }

    fn numbered(lines: usize) -> Vec<u8> {
        let lines = (1..=lines).map(|i| format!("line {i}\n"));
        lines.collect::<String>().into_bytes()
    }

    #[test]
    fn text_opens_as_text_and_binary_as_hex() {
        assert_eq!(open(numbered(3), 99).editor.focus(), View::Text);
        assert_eq!(open(vec![0; 99], 99).editor.focus(), View::Hex);
        assert_eq!(open(Vec::new(), 0).editor.focus(), View::Text);
    }

    #[test]
    fn the_last_row_of_a_large_file_shows_without_reading_it_all() {
        /// Counts what is read.
        struct Huge(Mutex<u64>);
        impl Source for Huge {
            fn len(&self) -> u64 {
                2 << 40
            }
            fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
                *self.0.lock().unwrap() += buf.len() as u64;
                for (i, byte) in buf.iter_mut().enumerate() {
                    *byte = if offset + i as u64 == (2 << 40) - 1 {
                        0xEE
                    } else {
                        0
                    };
                }
                Ok(buf.len())
            }
        }
        let source = Arc::new(Huge(Mutex::new(0)));
        let mut rig = open_source(source.clone(), PAGE);
        assert_eq!(rig.key(Move::End), 2 << 40);
        let Rows::Hex(rows) = rig.frame(View::Hex).rows else {
            unreachable!()
        };
        let last = rows.last().unwrap();
        assert_eq!((rows.len(), last.offset), (10, (2 << 40) - 16));
        assert_eq!(last.bytes.as_ref().unwrap()[15], 0xEE);
        assert!(*source.0.lock().unwrap() < 10 * PAGE as u64);
    }

    #[test]
    fn keys_move_through_text() {
        let mut rig = open(numbered(100), PAGE);
        assert_eq!(rig.key(Move::RowEnd), 6);
        assert_eq!(rig.key(Move::Down), 13);
        assert_eq!(rig.key(Move::Right), 14);
        assert_eq!(rig.key(Move::Up), 7);
        assert_eq!(rig.key(Move::Left), 6);
        rig.key(Move::Start);
        rig.key(Move::PageDown);
        assert_eq!(rig.texts()[0], "line 10");
        rig.key(Move::End);
        let texts = rig.texts();
        assert_eq!((texts[0].as_str(), texts[9].as_str()), ("line 92", ""));
        rig.key(Move::PageUp);
        assert_eq!(rig.texts()[0], "line 83");
        assert_eq!(rig.key(Move::Start), 0);
        assert_eq!(rig.texts()[0], "line 1");
    }

    #[test]
    fn the_column_is_kept_across_short_rows() {
        let mut rig = open(b"long line\nab\nlong line\n".to_vec(), 99);
        rig.go(View::Text, Command::Place(7, false));
        assert_eq!(rig.key(Move::Down), 12);
        assert_eq!(rig.key(Move::Down), 20);
    }

    #[test]
    fn keys_move_through_hex() {
        let mut rig = open((0..=255).cycle().take(1000).collect(), PAGE);
        rig.editor.set_show(Show::One(View::Hex));
        rig.go(View::Hex, Command::Place(5, false));
        assert_eq!(rig.key(Move::Down), 21);
        assert_eq!(rig.key(Move::RowEnd), 31);
        assert_eq!(rig.key(Move::RowStart), 16);
        assert_eq!(rig.key(Move::PageDown), 160);
        assert_eq!(rig.editor.top(View::Hex), 144);
        rig.go(View::Hex, Command::Move(Move::Down, true));
        assert_eq!(rig.editor.selection(), 160..176);
        // 1000 bytes: the last row starts at 992 and has 8.
        rig.go(View::Hex, Command::Place(990, false));
        assert_eq!(rig.key(Move::Down), 1000);
        assert_eq!(rig.key(Move::Down), 1000);
        assert_eq!(rig.editor.top(View::Hex), 992 - 9 * 16);
    }

    #[test]
    fn both_views_show_the_same_place() {
        let mut rig = open(numbered(20_000), PAGE);
        rig.editor.set_show(Show::Both);
        rig.go(View::Text, Command::Go(150_000));
        let shown = |rig: &Rig, view| {
            let top = rig.editor.top(view);
            top <= 150_000 && top + 400 > 150_000
        };
        assert!(shown(&rig, View::Hex) && shown(&rig, View::Text));
        rig.go(View::Hex, Command::Scroll(500));
        let (hex, text) = (rig.editor.top(View::Hex), rig.editor.top(View::Text));
        assert!(text <= hex && hex - text < 16 && rig.editor.caret() == 150_000);
        rig.editor.set_linked(false);
        rig.go(View::Hex, Command::Scroll(500));
        assert_eq!(rig.editor.top(View::Text), text);
    }

    #[test]
    fn scrolling_stops_at_both_ends() {
        let mut rig = open(numbered(30), PAGE);
        rig.go(View::Text, Command::Scroll(1_000));
        assert_eq!(rig.texts().len(), 10);
        rig.go(View::Text, Command::ScrollTo(u64::MAX));
        assert_eq!(rig.texts().last().unwrap(), "");
        rig.go(View::Text, Command::Scroll(-1_000));
        assert_eq!(rig.editor.top(View::Text), 0);
    }

    #[test]
    fn a_line_is_found_once_it_was_counted() {
        let mut rig = open(numbered(500_000), PAGE);
        rig.editor.jump(Jump::Line(400_000));
        rig.until(|editor| editor.caret() > 0 && !editor.waiting());
        assert!(rig.texts().contains(&"line 400000".to_string()));
        rig.until(|editor| editor.line() == Some(400_000));
        rig.editor.jump(Jump::Line(900_000));
        rig.until(|editor| editor.note() == Some("The last line is 500001"));
    }

    #[test]
    fn one_line_larger_than_the_cache_can_be_walked() {
        let mut rig = open(vec![b'x'; 20 * PAGE], PAGE);
        rig.editor.set_wrap(true);
        let far = 15 * PAGE as u64 + 7;
        assert_eq!(rig.go(View::Text, Command::Go(far)), far);
        assert!(rig.texts().iter().all(|row| row.len() == 40));
        assert_eq!(rig.key(Move::Down), far + 40);
        assert_eq!(rig.key(Move::Up), far);
        assert_eq!(rig.key(Move::End), 20 * PAGE as u64);
        assert_eq!(rig.texts().len(), 10);
    }

    #[test]
    fn a_visible_caret_stays_visible_when_rows_change() {
        let mut rig = open([b"word ".repeat(9_000), b"\n".repeat(50)].concat(), PAGE);
        let far = rig.go(View::Text, Command::Go(40_000));
        let shown = |rig: &mut Rig| match rig.frame(View::Text).rows {
            Rows::Text(rows) => rows[..10].iter().any(|row| row.has(far, 45_050)),
            Rows::Hex(_) => unreachable!(),
        };
        assert!(shown(&mut rig));
        rig.editor.set_wrap(true);
        assert!(shown(&mut rig));
        rig.editor.set_size(
            View::Text,
            Size {
                rows: 10,
                columns: 17,
            },
        );
        assert!(shown(&mut rig));
        rig.go(View::Text, Command::ScrollTo(0));
        rig.editor.set_wrap(false);
        assert_eq!(rig.editor.top(View::Text), 0);
    }

    #[test]
    fn long_rows_scroll_sideways_with_the_caret() {
        let mut rig = open([b"x".repeat(500), b"\nshort".to_vec()].concat(), PAGE);
        rig.key(Move::RowEnd);
        let left = rig.editor.left(View::Text);
        assert!(left <= 500 && 500 < left + 40);
        rig.key(Move::RowStart);
        assert_eq!(rig.editor.left(View::Text), 0);
    }

    #[test]
    fn another_encoding_starts_over_at_the_same_place() {
        let mut rig = open("naïve\nline\n".into(), PAGE);
        rig.go(View::Text, Command::Place(7, false));
        rig.editor.set_encoding(Encoding::Windows1252);
        rig.until(|editor| !editor.waiting());
        assert_eq!(rig.texts()[0], "naÃ¯ve");
        assert_eq!(rig.editor.caret(), 7);
        rig.until(|editor| editor.line() == Some(2));
    }
}
