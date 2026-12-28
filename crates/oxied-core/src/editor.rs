//! One open file as it is looked at: the caret and selection that both views
//! share, and what each of them shows.
//!
//! Commands never wait for the disk. One that needs bytes that are not there
//! yet stays in a queue, with everything after it, until they are.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io;
use std::ops::Range;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use crate::added::Added;
use crate::convert::Rewrite;
use crate::document::Moved;
use crate::document::{Change, Document, Edit, Kind, Reading, Snapshot};
use crate::encoding::{self, Encoding};
use crate::hex::Format;
use crate::highlight::{Color, Highlighter};
use crate::jump::Jump;
use crate::languages::LANGUAGES;
use crate::lines::{Found, LineIndex};
use crate::pages::{Bytes, Cache, Host, Miss, Pager};
use crate::pieces::Pieces;
use crate::recovery::Log;
use crate::rows::{Layout, Row};
use crate::source::Folders;
use crate::source::{How, Progress, Refusal, Source};
use crate::{find::Finder, ops::Sel};

mod many;
mod work;

pub use many::{MOST as MOST_SELS, Rect};
pub use work::Job;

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
    /// To the start of a word, in the text view; elsewhere one step.
    WordLeft,
    WordRight,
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
    /// The same, with some rows above when it was not on screen.
    Show,
    /// Finds the rows again in all views, and scrolls to the caret.
    Renew,
    /// Moves a corner of the rectangle; the text view only.
    Rect(Move),
    /// Puts a corner of it at a row and a column; with `true` the other
    /// corner stays.
    Corner(u64, usize, bool),
    /// A rectangle from this offset to the caret.
    RectFrom(u64),
    /// Selects from this offset to the caret.
    From(u64),
    /// Adds a caret at an offset, or takes away the one there.
    AddCaret(u64),
}

/// What changes the file.
#[derive(Clone, PartialEq, Eq)]
pub enum Input {
    /// Text from the keyboard. With `true` it is undone by itself, as what
    /// an input method composed.
    Type(Arc<str>, bool),
    /// Half a byte, in the hex view.
    Digit(u8),
    Enter,
    Backspace,
    Delete,
    /// Takes out what is selected, and nothing else.
    Erase,
    Paste(Clip),
    Undo,
    Redo,
    /// The whole content in another encoding or with other line breaks.
    Convert(Arc<Rewrite>),
    /// A line break at the end, if there is none.
    EndLine,
}

/// What a clipboard holds.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Clip {
    pub text: Option<Arc<str>>,
    /// Bytes as they were in a file, and the encoding if they are text.
    pub bytes: Option<(Arc<[u8]>, Option<Encoding>)>,
}

/// Does not show what it holds.
impl std::fmt::Debug for Clip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Clip")
    }
}

/// Does not show what the user wrote.
impl std::fmt::Debug for Input {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Input::Type(..) => "Type",
            Input::Digit(_) => "Digit",
            Input::Enter => "Enter",
            Input::Backspace => "Backspace",
            Input::Delete => "Delete",
            Input::Erase => "Erase",
            Input::Paste(_) => "Paste",
            Input::Undo => "Undo",
            Input::Redo => "Redo",
            Input::Convert(_) => "Convert",
            Input::EndLine => "EndLine",
        })
    }
}

#[derive(Debug, Clone)]
enum Task {
    View(View, Command),
    Input(View, Input),
    Job(Job),
}

/// How a file is looked at: what comes back with it after a restart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look {
    pub show: Show,
    pub focus: View,
    pub caret: u64,
    pub anchor: u64,
    pub top: [u64; 2],
    pub left: [usize; 2],
    pub encoding: Encoding,
    /// Nobody chose the encoding, and it may be another.
    pub unsure: bool,
    pub wrap: bool,
    pub linked: bool,
    pub format: Format,
    pub overwrite: [bool; 2],
    /// Nobody edits it here.
    pub locked: bool,
    /// The place in the list of languages.
    pub language: usize,
    pub marks: Vec<Mark>,
}

/// A bookmark, or with a length a range that has a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub at: u64,
    pub len: u64,
    /// Empty for a bookmark that was only set.
    pub name: Arc<str>,
}

impl Mark {
    fn place(&self) -> (u64, u64) {
        (self.at, self.len)
    }
}

/// What the user has to decide before the file can be edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Question {
    /// Another program writes to it: copy it, or only look at it?
    Busy,
    /// It is not what is shown any more: read it again?
    Changed,
}

type Secured = Result<Option<Arc<dyn Source>>, Refusal>;

/// Whether other programs can still change the bytes under the edits.
enum Guard {
    Open,
    /// A thread takes care of it. With `true` that takes long, and nobody
    /// waits for it.
    Working(Arc<Progress>, bool),
    Safe,
    /// The user wants to look at it only.
    Refused,
    /// It is written to now.
    Patched,
}

/// Why nothing can be typed while the file is patched.
const PATCHED: &str = "The changes are being written into the file";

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
    /// Columns that the caret is past the end of its line.
    pub pad: usize,
    pub selection: Range<u64>,
    /// The first digit of a byte that has only that yet.
    pub half: Option<u8>,
    pub len: u64,
    /// The other selections that reach into these rows.
    pub more: Vec<Sel>,
    /// The columns of a rectangle.
    pub rect: Option<Range<usize>>,
    /// The caret is at its right side.
    pub rect_right: bool,
    /// Matches of what is searched for.
    pub hits: Vec<Range<u64>>,
    /// Parts of the text that have a color in its language.
    pub colors: Vec<Color>,
    /// What is not as it was saved.
    pub edited: Vec<Range<u64>>,
    /// Lines with a bookmark.
    pub marks: Vec<u64>,
    /// The keyboard is in the character column.
    pub chars: bool,
    /// `false` when some of it is still being read.
    pub complete: bool,
}

/// What commands change, so that one that cannot finish leaves no trace.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Place {
    caret: u64,
    anchor: u64,
    /// The column that moving up and down keeps to.
    goal: Option<usize>,
    top: [u64; 2],
    left: [usize; 2],
    half: Option<u8>,
    /// Columns that the caret is past the end of its line.
    pad: usize,
    /// The other selections, in order.
    more: Arc<[Sel]>,
    rect: Option<Rect>,
}

const QUEUE: usize = 64;
/// Of what the user typed while bytes are waited for; that is not dropped
/// lightly.
const INPUTS: usize = 4096;
/// Why a key that changes the length does nothing in the hex view.
const FIXED: &str = "Press Insert first to change the length";

pub struct Editor {
    doc: Document,
    guard: Guard,
    secured: Arc<Mutex<Option<Secured>>>,
    question: Option<Question>,
    /// By view: typing replaces what is there.
    overwrite: [bool; 2],
    line_break: &'static str,
    /// Goes up with every change of the content.
    revision: u64,
    host: Host,
    index: Option<LineIndex>,
    /// Made when a text in a language is first shown.
    colors: RefCell<Option<Highlighter>>,
    encoding: Encoding,
    unsure: bool,
    start: u64,
    binary: bool,
    wrap: bool,
    linked: bool,
    format: Format,
    show: Show,
    focus: View,
    sizes: [Size; 2],
    tab: usize,
    spaces: bool,
    language: usize,
    locked: bool,
    /// In order. A bookmark is at the start of its line.
    marks: Vec<Mark>,
    /// What is typed into the hex view are characters, not digits.
    chars: bool,
    /// Where a selection was begun, and whether as a rectangle.
    begun: Option<(u64, bool)>,
    /// The selections before each that was added.
    past: Vec<Vec<Sel>>,
    scope: Option<Range<u64>>,
    marked: Option<Arc<Finder>>,
    work: Option<work::Work>,
    changes: u64,
    place: Place,
    queue: VecDeque<Task>,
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
        Self::with(Document::new(pager), first, host)
    }

    /// Content that was edited before the program ended. `source` is safe
    /// from other programs already.
    pub fn restored(
        source: Arc<dyn Source>,
        added: Arc<Added>,
        pieces: Pieces,
        cache: Arc<Cache>,
        host: Host,
    ) -> io::Result<Self> {
        let pager = Pager::with_added(source, added, cache, host.clone())?;
        let doc = Document::restored(pager, pieces);
        let mut first = vec![0; encoding::SAMPLE.min(doc.len() as usize)];
        let read = doc.snapshot().read_at(0, &mut first)?;
        first.truncate(read);
        Self::with(doc, &first, host)
    }

    fn with(doc: Document, first: &[u8], host: Host) -> io::Result<Self> {
        let sample = &first[..first.len().min(encoding::SAMPLE)];
        let guess = encoding::detect(sample);
        let (encoding, binary) = (guess.encoding, guess.binary);
        let start = mark(encoding, first);
        let view = if binary { View::Hex } else { View::Text };
        let line_break = encoding::line_break(encoding, first);
        let mut editor = Self {
            doc,
            guard: Guard::Open,
            secured: Arc::default(),
            question: None,
            overwrite: [true, false],
            line_break,
            revision: 0,
            host,
            index: None,
            encoding,
            unsure: guess.unsure,
            start,
            binary,
            wrap: false,
            linked: true,
            format: Format::default(),
            show: Show::One(view),
            focus: view,
            tab: crate::rows::TAB,
            spaces: false,
            language: 0,
            colors: RefCell::default(),
            locked: false,
            marks: Vec::new(),
            chars: false,
            begun: None,
            past: Vec::new(),
            scope: None,
            marked: None,
            work: None,
            changes: 0,
            sizes: [Size::default(); 2],
            place: Place {
                caret: 0,
                anchor: 0,
                goal: None,
                top: [0, start],
                left: [0; 2],
                half: None,
                pad: 0,
                more: Arc::default(),
                rect: None,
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
        self.doc.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn binary(&self) -> bool {
        self.binary
    }

    /// Whether there are changes that are not on the disk.
    pub fn dirty(&self) -> bool {
        self.doc.dirty()
    }

    pub fn can_undo(&self) -> bool {
        self.doc.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.doc.can_redo()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Where the bytes come from that were not edited.
    pub fn source(&self) -> Arc<dyn Source> {
        self.doc.pager().source()
    }

    /// This revision, for threads.
    pub fn snapshot(&self) -> Snapshot {
        self.doc.snapshot()
    }

    pub fn overwrite(&self) -> bool {
        self.overwrite[self.focus as usize]
    }

    pub fn toggle_overwrite(&mut self) {
        self.overwrite[self.focus as usize] = !self.overwrite();
        self.place.half = None;
        self.note = None;
    }

    pub fn half(&self) -> Option<u8> {
        self.place.half
    }

    /// Forgets the first digit of a byte. `false` when there is none.
    pub fn drop_half(&mut self) -> bool {
        self.place.half.take().is_some()
    }

    pub fn select_all(&mut self) {
        let first = match self.focus {
            View::Hex => 0,
            View::Text => self.start,
        };
        self.doc.close_step();
        self.drop_many();
        self.place.half = None;
        self.place.goal = None;
        (self.place.anchor, self.place.caret) = (first, self.len());
    }

    /// The selected bytes, if they are there already.
    pub fn selected(&self) -> Result<Vec<u8>, Miss> {
        let range = self.selection();
        self.doc
            .read(range.start, (range.end - range.start) as usize)
    }

    pub fn set_log(&mut self, log: Arc<Log>) {
        self.doc.set_log(log);
    }

    pub fn doc(&self) -> &Document {
        &self.doc
    }

    /// See [`Document::start_saving`].
    pub fn start_saving(&mut self) -> Vec<Range<u64>> {
        self.doc.start_saving()
    }

    /// Nothing can be edited until this is over.
    pub fn start_patching(&mut self) {
        self.doc.start_saving();
        self.guard = Guard::Patched;
    }

    /// With `None` it failed. `source` is then the file as it is open now,
    /// if that is another one.
    pub fn saving_failed(&mut self, source: Option<Arc<dyn Source>>) {
        self.doc.saving_failed();
        if matches!(self.guard, Guard::Patched) {
            self.guard = Guard::Open;
        }
        if let Some(source) = source {
            self.doc.pager().replace_source(source);
            self.doc.log_anew();
            self.recount();
        }
    }

    /// See [`Document::saved_as`].
    pub fn saved_as(&mut self, source: Arc<dyn Source>, moved: Moved, patched: bool) {
        self.doc.saved_as(source, moved, patched);
        self.guard = Guard::Open;
        if self.doc.dirty() && self.source().exposed() {
            // Edited meanwhile: the new file needs care at once.
            self.secure(How::Usual);
        }
        self.recount();
    }

    /// The same bytes come from somewhere else now.
    fn recount(&mut self) {
        if let Some(index) = &self.index {
            index.edit(Arc::new(self.doc.snapshot()), &[]);
        }
        if let Some(colors) = self.colors.get_mut() {
            colors.edit(Arc::new(self.doc.snapshot()), &[]);
        }
    }

    /// What the user has to be asked, once.
    pub fn take_question(&mut self) -> Option<Question> {
        self.question.take()
    }

    /// Does not let this file be edited.
    pub fn refuse_edits(&mut self) {
        self.guard = Guard::Refused;
    }

    /// Has the file copied, so that it can be edited after that.
    pub fn work_on_copy(&mut self) {
        self.secure(How::Copy);
    }

    /// How many bytes are copied, while a copy is made that takes long.
    pub fn copied(&self) -> Option<u64> {
        match &self.guard {
            Guard::Working(progress, true) => Some(progress.done.load(Ordering::Relaxed)),
            _ => None,
        }
    }

    pub fn look(&self) -> Look {
        Look {
            show: self.show,
            focus: self.focus,
            caret: self.place.caret,
            anchor: self.place.anchor,
            top: self.place.top,
            left: self.place.left,
            encoding: self.encoding,
            unsure: self.unsure,
            wrap: self.wrap,
            linked: self.linked,
            format: self.format,
            overwrite: self.overwrite,
            locked: self.locked,
            language: self.language,
            marks: self.marks.clone(),
        }
    }

    /// Shows this file as another was shown, of which it is a newer state.
    pub fn show_like(&mut self, other: &Editor) {
        self.sizes = other.sizes;
        (self.tab, self.spaces) = (other.tab, other.spaces);
        self.marked = other.marked.clone();
        self.set_look(&other.look());
    }

    pub fn set_look(&mut self, other: &Look) {
        (self.wrap, self.linked) = (other.wrap, other.linked);
        (self.format, self.show) = (other.format, other.show);
        self.focus = other.focus;
        self.overwrite = other.overwrite;
        (self.locked, self.language) = (other.locked, other.language);
        self.set_encoding(other.encoding);
        self.unsure = other.unsure;
        let len = self.len();
        self.place = Place {
            caret: other.caret.min(len),
            anchor: other.anchor.min(len),
            top: other.top.map(|top| top.min(len)),
            left: other.left,
            goal: None,
            half: None,
            pad: 0,
            more: Arc::default(),
            rect: None,
        };
        self.marks = other.marks.clone();
        self.marks
            .retain(|mark| mark.at.saturating_add(mark.len) <= len);
        self.past.clear();
        (self.begun, self.scope) = (None, None);
        self.count_lines();
        self.reveal_soon();
    }

    pub fn encoding(&self) -> Encoding {
        self.encoding
    }

    /// Whether the text starts with a byte-order mark.
    pub fn marked(&self) -> bool {
        self.start > 0
    }

    /// Whether the encoding is only a guess.
    pub fn unsure(&self) -> bool {
        self.unsure
    }

    /// The line breaks of the text, as far as they are counted. Where there
    /// are none, that which Enter makes.
    pub fn line_ends(&self) -> Option<&'static str> {
        const NAMES: [(&str, &str); 3] = [("\r\n", "CR LF"), ("\n", "LF"), ("\r", "CR")];
        let kinds = self.index.as_ref()?.kinds();
        let mut found = NAMES.iter().zip(kinds).filter(|(_, there)| *there);
        match (found.next(), found.next()) {
            (Some(_), Some(_)) => Some("Mixed"),
            (Some(((_, name), _)), None) => Some(name),
            _ => {
                let usual = NAMES.iter().find(|(text, _)| *text == self.line_break);
                usual.map(|(_, name)| *name)
            }
        }
    }

    /// Offsets that are to stay in place when the content is converted.
    pub fn places(&self) -> [u64; 4] {
        let place = &self.place;
        [place.caret, place.anchor, place.top[0], place.top[1]]
    }

    fn reading(&self) -> Reading {
        Reading {
            encoding: self.encoding,
            start: self.start,
            line_break: self.line_break,
        }
    }

    /// Reads the content like this from now on.
    fn read_as(&mut self, reading: Reading) {
        self.encoding = reading.encoding;
        self.unsure = false;
        self.start = reading.start;
        self.line_break = reading.line_break;
        self.index = None;
        self.colors = RefCell::default();
        self.line = None;
        self.count_lines();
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

    pub fn tell(&mut self, note: &str) {
        self.note = Some(note.into());
    }

    /// Something that went wrong or is waited for, for the status bar.
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// The number of the caret's line, once it is known.
    pub fn line(&self) -> Option<u64> {
        self.index.as_ref()?.line_at(self.place.caret)
    }

    /// The column of the caret in its line, from 1. `None` when the text is
    /// not shown, not read yet, or the line is very long.
    pub fn caret_column(&self) -> Option<usize> {
        if !self.shows(View::Text) {
            return None;
        }
        let layout = Layout {
            wrap: None,
            ..self.layout()
        };
        let caret = self.place.caret;
        let (start, _) = layout.line_start(&self.doc, caret).ok()?;
        let row = layout.row(&self.doc, start).ok()?;
        let here = row.has(caret, self.len());
        here.then(|| row.column(row.cell(caret)) + self.place.pad + 1)
    }

    /// Bytes whose lines are counted. `None` when that is done or not needed.
    pub fn counted(&self) -> Option<u64> {
        let index = self.index.as_ref()?;
        (!index.done() && index.error().is_none()).then(|| index.scanned())
    }

    /// Lines are counted once the text is looked at.
    fn count_lines(&mut self) {
        if self.index.is_none() && self.shows(View::Text) {
            let source = Arc::new(self.doc.snapshot());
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
            self.place.half = None;
            self.chars = false;
        }
    }

    /// Whether the keyboard is in the character column of the hex view.
    pub fn in_characters(&self) -> bool {
        self.chars && self.focus == View::Hex
    }

    pub fn set_in_characters(&mut self, on: bool) {
        if on {
            self.set_focus(View::Hex);
        }
        if self.chars != on {
            self.chars = on;
            self.place.half = None;
        }
    }

    /// The bytes from the caret on, no more than so many.
    pub fn at_caret(&self, count: usize) -> Result<Vec<u8>, Miss> {
        self.doc.read(self.place.caret, count)
    }

    pub fn set_wrap(&mut self, wrap: bool) {
        self.keep = self.keep || self.caret_shown();
        self.place.rect = None;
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
        self.unsure = false;
        if encoding == self.encoding {
            return;
        }
        self.keep = self.keep || self.caret_shown();
        self.encoding = encoding;
        let head = self.doc.read(0, 4096).unwrap_or_default();
        self.start = mark(encoding, &head);
        self.line_break = encoding::line_break(encoding, &head);
        self.index = None;
        self.colors = RefCell::default();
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
        self.enqueue(self.focus, Command::Renew);
        self.run();
    }

    fn enqueue(&mut self, view: View, command: Command) {
        if let (Some(Task::View(other, Command::Scroll(sum))), Command::Scroll(more)) =
            (self.queue.back_mut(), command)
            && *other == view
        {
            *sum += more;
            return;
        }
        if self.queue.len() < QUEUE {
            self.queue.push_back(Task::View(view, command));
        }
    }

    pub fn command(&mut self, view: View, command: Command) {
        self.note = None;
        self.line = None;
        if self.work.is_some() && matches!(command, Command::Scroll(_) | Command::ScrollTo(_)) {
            // Looking around goes on while a thread works.
            self.queue.push_front(Task::View(view, command));
        } else {
            self.enqueue(view, command);
        }
        self.run();
    }

    /// Why nothing can be changed now.
    fn refusal(&self) -> Option<&'static str> {
        match self.guard {
            _ if self.locked => Some("This tab is locked; Edit > Read-Only unlocks it"),
            Guard::Refused => Some("This file is open for reading only"),
            Guard::Patched => Some(PATCHED),
            Guard::Working(_, true) => Some("The file can be edited when it is copied"),
            _ if self.queue.len() >= INPUTS => Some("Not typed: the file does not answer"),
            _ => None,
        }
    }

    /// Changes the file, as soon as what that needs is there.
    pub fn input(&mut self, view: View, input: Input) {
        self.line = None;
        // A locked tab is saved as it is.
        if self.locked && input == Input::EndLine {
            return;
        }
        self.note = match self.refusal() {
            Some(why) => Some(why.into()),
            None => {
                self.note = None;
                self.queue.push_back(Task::Input(view, input));
                self.run();
                return;
            }
        };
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
            let source = Arc::new(self.doc.snapshot());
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
        let before = (self.place.clone(), self.queue.len(), self.revision);
        let ready = self.ready();
        let secured = self.take_secured();
        self.show_line();
        self.run();
        let after = (self.place.clone(), self.queue.len(), self.revision);
        secured || before != after || ready != self.ready()
    }

    /// Whether something was typed that is not in the content yet.
    pub fn typing(&self) -> bool {
        let mut tasks = self.queue.iter();
        let edits = |task: &Task| match task {
            Task::Input(..) => true,
            Task::Job(job) => matches!(job, Job::Op(..)),
            Task::View(..) => false,
        };
        tasks.any(edits) && !matches!(self.guard, Guard::Patched)
    }

    /// Whether commands wait for bytes.
    pub fn waiting(&self) -> bool {
        !self.queue.is_empty()
    }

    fn run(&mut self) {
        while let Some(task) = self.queue.front().cloned() {
            let before = self.place.clone();
            let result = match task {
                Task::Job(job) => {
                    if matches!(job, Job::Op(..)) && !self.guarded() || !self.work_on(&job) {
                        return;
                    }
                    continue;
                }
                Task::View(view, command) => self.apply(view, command).map(|()| false),
                Task::Input(_, Input::Undo) if !self.can_undo() => Ok(false),
                Task::Input(_, Input::Redo) if !self.can_redo() => Ok(false),
                Task::Input(view, input) => {
                    if !self.guarded() {
                        return;
                    }
                    self.apply_input(view, &input)
                }
            };
            match result {
                Ok(false) => {}
                Ok(true) => {
                    // The views follow before anything else is done.
                    self.queue.pop_front();
                    let renew = Task::View(self.focus, Command::Renew);
                    self.queue.push_front(renew);
                    continue;
                }
                Err(Miss::Pending(page)) => {
                    self.place = before;
                    self.doc.pager().want(0, vec![page]);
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

    /// Whether nobody else can change the bytes any more. If not, that is
    /// seen to, and the host is woken after it.
    fn guarded(&mut self) -> bool {
        match self.guard {
            Guard::Safe => true,
            Guard::Working(..) | Guard::Patched => false,
            Guard::Refused => {
                self.drop_inputs();
                false
            }
            Guard::Open if self.host.private.is_none() || !self.source().exposed() => {
                self.guard = Guard::Safe;
                true
            }
            Guard::Open => {
                self.secure(How::Usual);
                false
            }
        }
    }

    fn drop_inputs(&mut self) {
        self.queue.retain(|task| match task {
            Task::View(..) => true,
            Task::Input(..) => false,
            Task::Job(job) => !matches!(job, Job::Op(..)),
        });
    }

    fn secure(&mut self, how: How) {
        let Some(folder) = self.host.private.clone() else {
            return;
        };
        let (recovery, limit) = (self.host.recovery.clone(), self.host.copy_limit);
        let progress = Arc::new(Progress::default());
        let (source, wake) = (self.source(), self.host.wake.clone());
        let (theirs, result) = (progress.clone(), self.secured.clone());
        let work = move || {
            let folders = Folders {
                private: &folder,
                recovery: recovery.as_deref(),
                limit,
            };
            let secured = source.secure(how, &folders, &theirs);
            *result.lock().unwrap_or_else(PoisonError::into_inner) = Some(secured);
            wake();
        };
        match thread::Builder::new().name("secure".into()).spawn(work) {
            Ok(_) => self.guard = Guard::Working(progress, how == How::Copy),
            Err(error) => {
                self.drop_inputs();
                self.note = Some(format!("Cannot be edited: {error}"));
            }
        }
    }

    /// Takes over what the thread did. `false` when it is not ready.
    fn take_secured(&mut self) -> bool {
        let secured = self
            .secured
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some(secured) = secured else { return false };
        self.guard = Guard::Open;
        let refusal = match secured {
            Ok(source) => {
                if let Some(source) = source {
                    self.doc.pager().replace_source(source);
                    if self.doc.dirty() {
                        self.doc.log_anew();
                    }
                }
                self.recount();
                self.guard = Guard::Safe;
                return true;
            }
            Err(refusal) => refusal,
        };
        self.drop_inputs();
        match refusal {
            Refusal::Busy => self.question = Some(Question::Busy),
            Refusal::Changed => self.question = Some(Question::Changed),
            Refusal::Failed(why) => self.note = Some(format!("Cannot be edited: {why}")),
        }
        true
    }

    /// `true` when the content or the caret changed.
    fn apply_input(&mut self, view: View, input: &Input) -> Result<bool, Miss> {
        let hex = view == View::Hex;
        let over = self.overwrite[view as usize];
        // In the hex view, overwriting never changes the length.
        let fixed = hex && over;
        let selected = self.selection();
        let caret = self.place.caret;
        let layout = self.layout();
        if (self.many() || self.place.pad > 0)
            && matches!(
                input,
                Input::Type(..)
                    | Input::Digit(_)
                    | Input::Enter
                    | Input::Backspace
                    | Input::Delete
                    | Input::Erase
                    | Input::Paste(_)
            )
        {
            if hex {
                self.note = Some("Several selections are edited in the text view".into());
                return Ok(false);
            }
            return self.input_many(input);
        }
        let refuse = |editor: &mut Self, why: &str| {
            editor.note = Some(why.into());
            Ok(false)
        };
        match input {
            Input::Enter if hex => Ok(false),
            Input::Type(text, alone) if hex => {
                let bytes = match self.one_by_one(text, *alone) {
                    Ok(bytes) => bytes,
                    Err(why) => return refuse(self, &why),
                };
                let mut range = selected;
                if fixed {
                    range.end = range.start + bytes.len() as u64;
                    if range.end > self.len() {
                        return refuse(self, FIXED);
                    }
                }
                let kind = if *alone { Kind::Alone } else { Kind::Typed };
                self.commit(range, bytes, kind);
                Ok(true)
            }
            Input::Type(..) | Input::Enter => {
                let (text, alone) = match input {
                    Input::Type(text, alone) => (&**text, *alone),
                    _ => (self.line_break, false),
                };
                let bytes = match self.encoded(text) {
                    Ok(bytes) => bytes,
                    Err(why) => return refuse(self, &why),
                };
                let mut range = selected;
                if range.is_empty() {
                    let at = layout.character(&self.doc, caret)?.max(self.start);
                    range = at..at;
                    if over && *input != Input::Enter {
                        for _ in text.chars() {
                            range.end = self.next_in_line(range.end)?;
                        }
                    }
                }
                let kind = if alone { Kind::Alone } else { Kind::Typed };
                self.commit(range, bytes, kind);
                if alone || *input == Input::Enter {
                    self.doc.close_step();
                }
                Ok(true)
            }
            Input::Digit(_) if !hex => Ok(false),
            Input::Digit(digit) => {
                if fixed && selected.start >= self.len() {
                    return refuse(self, FIXED);
                }
                let Some(high) = self.place.half else {
                    self.place.half = Some(digit & 15);
                    if fixed {
                        let at = selected.start;
                        (self.place.caret, self.place.anchor) = (at, at);
                    }
                    return Ok(true);
                };
                let range = if fixed { caret..caret + 1 } else { selected };
                self.commit(range, vec![high << 4 | digit & 15], Kind::Typed);
                Ok(true)
            }
            Input::Backspace if self.place.half.is_some() => {
                self.place.half = None;
                Ok(true)
            }
            Input::Backspace | Input::Delete | Input::Erase => {
                let range = match input {
                    _ if !selected.is_empty() => selected,
                    Input::Backspace if hex => caret.saturating_sub(1)..caret,
                    Input::Backspace if caret <= self.start => return Ok(false),
                    Input::Backspace => layout.before(&self.doc, caret)?..caret,
                    Input::Delete if hex => caret..(caret + 1).min(self.len()),
                    Input::Delete => caret..layout.after(&self.doc, caret)?.max(caret),
                    _ => return Ok(false),
                };
                if fixed {
                    return refuse(self, FIXED);
                }
                if range.is_empty() {
                    return Ok(false);
                }
                self.commit(range, Vec::new(), Kind::Erased);
                Ok(true)
            }
            Input::Paste(clip) => {
                let bytes = match self.pasted(view, clip) {
                    Ok(bytes) => bytes,
                    Err(why) => return refuse(self, &why),
                };
                let mut range = selected;
                if fixed {
                    range.end = range.start.saturating_add(bytes.len() as u64);
                    if range.end > self.len() {
                        return refuse(self, "Too long to overwrite what follows");
                    }
                } else if range.is_empty() && !hex {
                    let at = layout.character(&self.doc, caret)?.max(self.start);
                    range = at..at;
                }
                if bytes.is_empty() {
                    return Ok(false);
                }
                self.commit(range, bytes, Kind::Alone);
                Ok(true)
            }
            Input::Convert(rewrite) => Ok(self.convert(rewrite)),
            Input::EndLine => {
                let (len, unit) = (self.len(), self.encoding.unit() as u64);
                if self.binary || len <= self.start || !(len - self.start).is_multiple_of(unit) {
                    return Ok(false);
                }
                let last = self.doc.read(len - unit, unit as usize)?;
                if matches!(self.encoding.unit_at(&last, 0), Some(0x0A | 0x0D)) {
                    return Ok(false);
                }
                let bytes = match self.encoded(self.line_break) {
                    Ok(bytes) => bytes,
                    Err(why) => return refuse(self, &why),
                };
                let place = (caret, self.place.anchor);
                self.commit(len..len, bytes, Kind::Alone);
                (self.place.caret, self.place.anchor) = place;
                Ok(true)
            }
            Input::Undo | Input::Redo => {
                let [back, on] = self.doc.readings();
                let reading = if *input == Input::Undo { back } else { on };
                let [back, on] = self.doc.sels();
                let sels = if *input == Input::Undo { back } else { on };
                let done = match input {
                    Input::Undo => self.doc.undo(),
                    _ => self.doc.redo(),
                };
                let Some((changes, (caret, anchor))) = done else {
                    return Ok(false);
                };
                self.changed(&changes);
                if let Some(reading) = reading {
                    self.read_as(reading);
                }
                self.drop_many();
                (self.place.caret, self.place.anchor) = (caret, anchor);
                if let Some(sels) = sels {
                    self.set_sels(sels.to_vec());
                }
                Ok(true)
            }
        }
    }

    fn convert(&mut self, rewrite: &Rewrite) -> bool {
        if rewrite.revision != self.revision {
            self.note = Some("Not converted: the content changed meanwhile".into());
            return false;
        }
        let plan = rewrite.plan;
        let reading = Reading {
            encoding: plan.to,
            start: if plan.mark { plan.to.bom().len() } else { 0 } as u64,
            line_break: plan.breaks.unwrap_or(self.line_break),
        };
        // What moved since is somewhere near.
        let moved = |old: u64| {
            let after = rewrite.places.partition_point(|place| place.0 <= old);
            after.checked_sub(1).map_or(0, |at| rewrite.places[at].1)
        };
        let [caret, anchor, _, top] = self.places();
        let marks = ((caret, anchor), (moved(caret), moved(anchor)));
        let (range, readings) = (rewrite.range.clone(), (self.reading(), reading));
        let top = moved(top);
        let changes = self.doc.convert(range, &rewrite.parts, marks, readings);
        self.index = None;
        self.colors = RefCell::default();
        self.changed(&changes);
        self.read_as(reading);
        self.drop_many();
        (self.place.caret, self.place.anchor) = marks.1;
        self.place.top[View::Text as usize] = top;
        true
    }

    /// The end of the character at `at`, or `at` where the line ends.
    fn next_in_line(&self, at: u64) -> Result<u64, Miss> {
        let unit = self.doc.read(at, self.encoding.unit())?;
        match self.encoding.unit_at(&unit, 0) {
            None | Some(0x0A | 0x0D) => Ok(at),
            _ => self.layout().after(&self.doc, at),
        }
    }

    fn encoded(&self, text: &str) -> Result<Vec<u8>, String> {
        encoding::encode(self.encoding, text).map_err(|c| {
            let (code, name) = (u32::from(c), self.encoding.label());
            format!("{name} has no character {c} (U+{code:04X}); nothing was changed")
        })
    }

    /// What is typed into the character column: a byte for each, as it shows
    /// them. What comes as a whole is as it would be in a text.
    fn one_by_one(&self, text: &str, whole: bool) -> Result<Vec<u8>, String> {
        if whole {
            return self.encoded(text);
        }
        let byte = |c: char| match c {
            _ if c.is_ascii() => Ok(c as u8),
            _ => match self.encoded(c.encode_utf8(&mut [0; 4]))?[..] {
                [byte] => Ok(byte),
                _ => Err(format!(
                    "{c} is more than one byte; type it in the text view"
                )),
            },
        };
        text.chars().map(byte).collect()
    }

    /// The bytes that pasting puts into a view.
    fn pasted(&self, view: View, clip: &Clip) -> Result<Vec<u8>, String> {
        let text = clip.text.as_deref().unwrap_or_default();
        match (&clip.bytes, view) {
            (Some((bytes, from)), _)
                if view == View::Hex || from.is_none_or(|from| from == self.encoding) =>
            {
                Ok(bytes.to_vec())
            }
            (_, View::Hex) if self.chars => self.encoded(text),
            (_, View::Hex) => crate::hex::parse(text)
                .ok_or_else(|| "This is no hex; paste it in the text view".into()),
            // Lines end as they do in the rest of the file.
            (_, View::Text) => {
                let lines = text.replace("\r\n", "\n").replace('\r', "\n");
                self.encoded(&lines.replace('\n', self.line_break))
            }
        }
    }

    fn commit(&mut self, range: Range<u64>, bytes: Vec<u8>, kind: Kind) {
        let caret = range.start + bytes.len() as u64;
        let edit = Edit {
            range,
            bytes: bytes.into(),
        };
        let marks = ((self.place.caret, self.place.anchor), (caret, caret));
        match self.doc.edit(vec![edit], kind, marks) {
            Ok(changes) => {
                self.changed(&changes);
                (self.place.caret, self.place.anchor) = (caret, caret);
            }
            Err(error) => self.note = Some(format!("Nothing was changed: {error}")),
        }
    }

    fn changed(&mut self, changes: &[Change]) {
        self.revision += 1;
        self.place.goal = None;
        self.place.half = None;
        self.past.clear();
        // Rows of the hex view stay where they are; lines move.
        let top = &mut self.place.top[View::Text as usize];
        *top = changes.iter().fold(*top, |top, change| change.moved(top));
        let moved = |at: u64| changes.iter().fold(at, |at, change| change.moved(at));
        self.marks.retain_mut(|mark| {
            let range = mark.len > 0;
            let end = moved(mark.at.saturating_add(mark.len));
            mark.at = moved(mark.at);
            mark.len = if range { end - mark.at } else { 0 };
            // A range goes with its last byte.
            !range || mark.len > 0
        });
        self.marks.sort_by_key(Mark::place);
        self.marks.dedup_by(|later, first| {
            let same = later.place() == first.place();
            if same && first.name.is_empty() {
                first.name = later.name.clone();
            }
            same
        });
        self.begun = self.begun.map(|(at, rect)| (moved(at), rect));
        // What is put in at its end belongs to it.
        let inside = |scope: Range<u64>| {
            let end = changes.iter().fold(scope.end, |end, change| {
                if change.at + change.removed == end {
                    change.at + change.inserted
                } else {
                    change.moved(end)
                }
            });
            moved(scope.start)..end
        };
        self.scope = self.scope.take().map(inside);
        if let Some(colors) = self.colors.get_mut() {
            colors.edit(Arc::new(self.doc.snapshot()), changes);
        }
        if let Some(index) = &self.index {
            let source = Arc::new(self.doc.snapshot());
            match changes {
                // So many are rather counted anew than looked up.
                [.., first] if changes.len() > 1000 => {
                    let old = changes.iter().map(|c| c.inserted as i64 - c.removed as i64);
                    let by: i64 = old.sum();
                    let end = changes.iter().map(|c| c.at + c.removed).max();
                    let removed = end.unwrap_or(0).max(first.at) - first.at;
                    index.edit(
                        source,
                        &[Change {
                            at: first.at,
                            removed,
                            inserted: removed.saturating_add_signed(by),
                        }],
                    );
                }
                _ => index.edit(source, changes),
            }
        }
        let first = changes.iter().map(|change| change.at).min();
        let bom = self.encoding.bom();
        if first.is_some_and(|first| first < bom.len() as u64)
            && let Ok(head) = self.doc.read(0, bom.len())
        {
            self.start = mark(self.encoding, &head);
        }
    }

    fn layout(&self) -> Layout {
        Layout {
            encoding: self.encoding,
            start: self.start,
            wrap: self.wrap.then_some(self.sizes[View::Text as usize].columns),
            tab: self.tab,
        }
    }

    fn apply(&mut self, view: View, command: Command) -> Result<(), Miss> {
        let rows = self.sizes[view as usize].rows;
        if matches!(
            command,
            Command::Move(..) | Command::Place(..) | Command::Go(_)
        ) {
            self.doc.close_step();
            self.place.half = None;
            self.past.clear();
            let all = matches!(
                command,
                Command::Move(
                    Move::Left
                        | Move::Right
                        | Move::WordLeft
                        | Move::WordRight
                        | Move::Up
                        | Move::Down
                        | Move::RowStart
                        | Move::RowEnd,
                    _
                )
            );
            if view == View::Text && self.many() && all {
                let Command::Move(to, extend) = command else {
                    return Ok(());
                };
                self.move_all(view, to, extend)?;
                return self.reveal_all(false);
            }
            self.drop_many();
        }
        match command {
            Command::Rect(to) => {
                self.doc.close_step();
                self.past.clear();
                self.move_rect(to)?;
                self.reveal_all(false)
            }
            Command::RectFrom(begin) => {
                self.past.clear();
                self.rect_from(begin)?;
                self.reveal_all(false)
            }
            Command::Corner(row, column, stays) => {
                self.doc.close_step();
                self.past.clear();
                let to = (
                    self.row_at(View::Text, row)?,
                    column.min(crate::rows::MAX_ROW),
                );
                let from = match self.place.rect {
                    Some(rect) if stays => rect.from,
                    _ => to,
                };
                self.set_rect(Rect { from, to })?;
                self.reveal_all(false)
            }
            Command::AddCaret(offset) => {
                self.doc.close_step();
                let mut sels = self.sels();
                let on = |sel: &Sel| {
                    let range = sel.range();
                    range.contains(&offset) || range.start == offset
                };
                if sels.len() > 1 && sels.iter().any(on) {
                    sels.retain(|sel| !on(sel));
                } else if sels.len() < MOST_SELS {
                    sels.push(Sel::at(offset.min(self.len())));
                }
                self.set_sels(sels);
                self.reveal_all(false)
            }
            Command::Show => self.reveal_all(true),
            Command::From(offset) => {
                self.place.anchor = offset;
                Ok(())
            }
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
            Command::Renew => {
                for view in View::BOTH {
                    if self.shows(view) && self.sizes[view as usize].rows > 0 {
                        let top = self.place.top[view as usize];
                        self.place.top[view as usize] = self.row_at(view, top)?;
                        self.settle(view)?;
                    }
                }
                self.reveal_all(false)
            }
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
            View::Text => self.layout().row_at(&self.doc, offset),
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
                    return layout.back(&self.doc, at, count.unsigned_abs());
                }
                for _ in 0..count {
                    match layout.next_row(&self.doc, at)? {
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
        if view == View::Text && self.place.more.is_empty() {
            let layout = self.layout();
            let mut at = self.place.top[view as usize];
            for _ in 0..=self.sizes[view as usize].rows {
                if caret < at {
                    break;
                }
                let row = layout.row(&self.doc, at)?;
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
                let row = self.layout().row(&self.doc, row)?;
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
                    let row = self.layout().row(&self.doc, to)?;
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
            (Move::Left | Move::WordLeft, View::Hex) => caret.saturating_sub(1),
            (Move::Right | Move::WordRight, View::Hex) => (caret + 1).min(len),
            (Move::Left, View::Text) => self.layout().before(&self.doc, caret)?,
            (Move::Right, View::Text) => self.layout().after(&self.doc, caret)?,
            (Move::WordLeft, View::Text) => self.word_left()?,
            (Move::WordRight, View::Text) => self.word_right()?,
            (Move::RowStart, _) => self.caret_row(view)?,
            (_, View::Hex) => {
                let row = self.row_at(view, caret)?;
                (row + self.format.row as u64).min(len).saturating_sub(1)
            }
            (_, View::Text) => {
                let row = self.caret_row(view)?;
                let row = self.layout().row(&self.doc, row)?;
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
                    let bytes = self.doc.read(offset, size as usize);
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
                    match layout.row(&self.doc, bottom) {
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
            missing = self.doc.around(top, bottom);
        }
        self.doc.pager().want(1 + view as usize, missing);
        let seen = |range: &Range<u64>| range.end >= top && range.start <= bottom;
        let more = self.place.more.iter().filter(|sel| seen(&sel.range()));
        let text = view == View::Text;
        let row = if text { 0 } else { self.format.row as u64 - 1 };
        let bottom = bottom.saturating_add(row);
        let marks = self.marks.iter().map(|mark| mark.at);
        let marks = marks.filter(|&at| at >= top && at <= bottom);
        Frame {
            rows,
            more: more.copied().collect(),
            rect_right: self.place.rect.is_some_and(|rect| rect.to.1 >= rect.from.1),
            rect: self.place.rect.filter(|_| text).map(Rect::columns),
            hits: self.hits(top, bottom.saturating_add(1)),
            colors: if text {
                self.colors(top..bottom)
            } else {
                Vec::new()
            },
            edited: self.doc.edited(top..bottom.saturating_add(1).min(len)),
            marks: marks.collect(),
            chars: view == View::Hex && self.chars,
            left: self.place.left[view as usize],
            caret: self.place.caret,
            pad: if text { self.place.pad } else { 0 },
            selection: self.selection(),
            half: self.place.half,
            len,
            complete,
        }
    }

    fn colors(&self, range: Range<u64>) -> Vec<Color> {
        let language = LANGUAGES.get(self.language);
        let Some(language) = language.filter(|_| self.language > 0) else {
            return Vec::new();
        };
        let mut colors = self.colors.borrow_mut();
        if colors.is_none() {
            let source = Arc::new(self.doc.snapshot());
            let host = self.host.clone();
            *colors =
                Highlighter::start(source, self.encoding, self.start, language.name, host).ok();
        }
        colors
            .as_ref()
            .map(|one| one.colors(range))
            .unwrap_or_default()
    }

    /// Reads nothing more for this file until it is shown again.
    pub fn hide(&self) {
        for view in View::BOTH {
            self.doc.pager().want(1 + view as usize, Vec::new());
        }
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        if let Guard::Working(progress, _) = &self.guard {
            progress.cancel.store(true, Ordering::Relaxed);
        }
        if let Some(work) = &self.work {
            work.cancel();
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
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;
    use crate::ops::Op;
    use crate::pages::PAGE;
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
            private: Some(crate::testing::temp_root().join("private")),
            ..Host::silent()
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

    impl Rig {
        fn put(&mut self, input: Input) {
            self.editor.input(self.editor.focus(), input);
            self.until(|editor| !editor.waiting());
        }

        fn write(&mut self, text: &str) {
            for c in text.chars() {
                self.put(Input::Type(c.to_string().into(), false));
            }
        }

        fn digits(&mut self, digits: &[u8]) {
            for &digit in digits {
                self.put(Input::Digit(digit));
            }
        }

        fn bytes(&self) -> Vec<u8> {
            let mut out = vec![0; self.editor.len() as usize];
            self.editor.snapshot().read_at(0, &mut out).unwrap();
            out
        }

        fn select(&mut self, from: u64, to: u64) {
            let view = self.editor.focus();
            self.go(view, Command::Place(from, false));
            self.go(view, Command::Place(to, true));
        }
    }

    #[test]
    fn typing_shows_in_both_views_and_is_undone_at_once() {
        let mut rig = open(b"one\ntwo\n".to_vec(), 99);
        rig.editor.set_show(Show::Both);
        rig.editor.set_focus(View::Text);
        rig.go(View::Text, Command::Place(3, false));
        rig.write(" é");
        assert_eq!(rig.bytes(), "one é\ntwo\n".as_bytes());
        assert_eq!(rig.texts(), ["one é", "two", ""]);
        match rig.frame(View::Hex).rows {
            Rows::Hex(rows) => assert_eq!(rows[0].bytes.as_deref(), Ok(&rig.bytes()[..])),
            Rows::Text(_) => unreachable!(),
        }
        rig.put(Input::Enter);
        assert_eq!(rig.bytes(), "one é\n\ntwo\n".as_bytes());
        rig.until(|editor| editor.line() == Some(2));
        rig.put(Input::Undo);
        assert_eq!(rig.bytes(), b"one\ntwo\n");
        assert_eq!((rig.editor.caret(), rig.editor.dirty()), (3, false));
        rig.put(Input::Redo);
        assert_eq!((rig.editor.caret(), rig.editor.dirty()), (7, true));
    }

    #[test]
    fn text_edits_leave_every_other_byte_alone() {
        let mut rig = open(b"a\xFFb\xC3\r\nc".to_vec(), 99);
        rig.editor.set_encoding(Encoding::Utf8);
        rig.go(View::Text, Command::Place(2, false));
        rig.editor.set_show(Show::One(View::Text));
        rig.put(Input::Delete);
        rig.write("x");
        assert_eq!(rig.bytes(), b"a\xFFx\xC3\r\nc");
        rig.put(Input::Backspace);
        rig.put(Input::Backspace);
        assert_eq!(rig.bytes(), b"a\xC3\r\nc");
        rig.key(Move::Right);
        // A CRLF is one character for the user.
        rig.put(Input::Delete);
        assert_eq!(rig.bytes(), b"a\xC3c");
    }

    #[test]
    fn a_character_that_the_encoding_lacks_changes_nothing() {
        let mut rig = open(b"abc".to_vec(), 99);
        rig.editor.set_encoding(Encoding::Windows1252);
        rig.select(0, 2);
        rig.write("あ");
        assert_eq!(rig.bytes(), b"abc");
        assert!(rig.editor.note().unwrap().contains("U+3042"));
        assert!(!rig.editor.dirty());
        rig.write("€");
        assert_eq!(rig.bytes(), b"\x80c");
    }

    #[test]
    fn overwriting_text_stops_at_the_end_of_the_line() {
        let mut rig = open("aé\nb".as_bytes().to_vec(), 99);
        rig.editor.toggle_overwrite();
        rig.write("12345");
        assert_eq!(rig.bytes(), b"12345\nb");
    }

    #[test]
    fn hex_overwrites_whole_bytes_and_keeps_the_length() {
        let mut rig = open(vec![0; 4], 99);
        rig.digits(&[0xA]);
        assert_eq!((rig.bytes(), rig.editor.half()), (vec![0; 4], Some(0xA)));
        assert!(!rig.editor.dirty());
        rig.digits(&[0xB, 0xC]);
        rig.key(Move::Right);
        assert_eq!(
            (rig.bytes(), rig.editor.half()),
            (vec![0xAB, 0, 0, 0], None)
        );
        for input in [Input::Delete, Input::Backspace] {
            rig.put(input);
            assert_eq!(rig.editor.note(), Some(FIXED));
        }
        rig.go(View::Hex, Command::Place(4, false));
        rig.digits(&[1]);
        assert_eq!(rig.editor.note(), Some(FIXED));
        assert_eq!(rig.editor.len(), 4);
        rig.editor.toggle_overwrite();
        rig.digits(&[1, 2]);
        rig.put(Input::Backspace);
        rig.digits(&[3, 4]);
        assert_eq!(rig.bytes(), [0xAB, 0, 0, 0, 0x34]);
    }

    #[test]
    fn pasting_fits_the_view_and_the_file() {
        let mut rig = open(b"a\nb\n".to_vec(), 99);
        let clip = |text: &str| Clip {
            text: Some(text.into()),
            bytes: None,
        };
        rig.put(Input::Paste(clip("1\r\n2\r")));
        assert_eq!(rig.bytes(), b"1\n2\na\nb\n");
        rig.editor.set_show(Show::One(View::Hex));
        rig.go(View::Hex, Command::Place(0, false));
        rig.put(Input::Paste(clip("41 42")));
        assert_eq!(rig.bytes(), b"AB2\na\nb\n");
        rig.put(Input::Paste(clip("4142zz")));
        assert!(rig.editor.note().is_some());
        let raw = Clip {
            text: None,
            bytes: Some((vec![7; 9].into(), None)),
        };
        rig.put(Input::Paste(raw));
        assert_eq!(rig.editor.len(), 8);
        assert!(rig.editor.note().is_some());
    }

    #[test]
    fn edits_at_every_edge_of_a_page_are_undone_exactly() {
        let bytes: Vec<u8> = (0..20 * PAGE).map(|i| (i % 251) as u8).collect();
        let mut rig = open(bytes.clone(), 10);
        rig.editor.set_show(Show::One(View::Hex));
        for page in [1, 7, 12] {
            for near in [-1, 0, 1] {
                let at = (page * PAGE as i64 + near) as u64;
                rig.go(View::Hex, Command::Go(at));
                rig.digits(&[15, 14]);
                rig.editor.toggle_overwrite();
                rig.digits(&[13, 12]);
                let shown = match rig.frame(View::Hex).rows {
                    Rows::Hex(rows) => rows,
                    Rows::Text(_) => unreachable!(),
                };
                let now = rig.bytes();
                assert_eq!(now[at as usize..][..2], [0xFE, 0xDC]);
                for row in shown {
                    let start = row.offset as usize;
                    assert_eq!(row.bytes.unwrap(), now[start..start + 16]);
                }
                rig.editor.toggle_overwrite();
            }
        }
        while rig.editor.can_undo() {
            rig.put(Input::Undo);
        }
        assert!(rig.bytes() == bytes);
        assert!(!rig.editor.dirty());
    }

    #[test]
    fn a_huge_file_is_edited_at_both_ends_without_reading_it() {
        struct Huge(Mutex<u64>);
        impl Source for Huge {
            fn len(&self) -> u64 {
                2 << 40
            }
            fn read_at(&self, _: u64, buf: &mut [u8]) -> io::Result<usize> {
                *self.0.lock().unwrap() += buf.len() as u64;
                buf.fill(0);
                Ok(buf.len())
            }
        }
        let huge = Arc::new(Huge(Mutex::new(0)));
        let mut rig = open_source(huge.clone(), 64);
        rig.editor.toggle_overwrite();
        rig.digits(&[1, 1]);
        rig.editor.toggle_overwrite();
        rig.go(View::Hex, Command::Go((2 << 40) - 5));
        rig.digits(&[2, 2]);
        assert_eq!(rig.editor.len(), (2 << 40) + 1);
        rig.put(Input::Undo);
        rig.put(Input::Undo);
        assert_eq!((rig.editor.len(), rig.editor.dirty()), (2 << 40, false));
        assert!(*huge.0.lock().unwrap() < 40 * PAGE as u64);
    }

    #[test]
    fn the_original_is_protected_before_the_first_edit() {
        let folder = crate::testing::temp_root().join("protected");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("a.txt");
        let old = numbered(30_000);
        std::fs::write(&path, &old).unwrap();
        let source = |path| Arc::new(crate::source::FileSource::open(path).unwrap());
        // Changed after the first edit: what is shown stays the old file.
        let mut rig = open_source(source(&path), 100);
        rig.write("x");
        std::fs::write(&path, vec![b'-'; old.len()]).unwrap();
        rig.go(View::Text, Command::Move(Move::End, false));
        assert_eq!(rig.texts().last().map(String::as_str), Some(""));
        assert_eq!(rig.bytes()[1..], old);
        rig.put(Input::Undo);
        assert!(rig.bytes() == old);
        // Changed before it: the edit is not made, and the user is asked.
        let mut rig = open_source(source(&path), 100);
        std::fs::write(&path, &old[..old.len() / 2]).unwrap();
        rig.write("x");
        assert_eq!(rig.editor.take_question(), Some(Question::Changed));
        assert!(!rig.editor.dirty());
        std::fs::remove_file(&path).unwrap();
    }

    fn all(source: &dyn Source) -> Vec<u8> {
        let mut bytes = vec![0; source.len() as usize];
        assert_eq!(source.read_at(0, &mut bytes).unwrap(), bytes.len());
        bytes
    }

    impl Rig {
        fn convert(&mut self, plan: crate::convert::Plan) {
            let (snapshot, revision) = (self.editor.snapshot(), self.editor.revision());
            let (places, progress) = (self.editor.places(), Default::default());
            let seen = crate::convert::preview(&snapshot, &plan, &progress).unwrap();
            assert_eq!((seen.invalid, seen.lacking), (0, 0), "{plan:?}");
            let done =
                crate::convert::rewrite(&snapshot, revision, plan, &seen, &places, &progress);
            let input = Input::Convert(Arc::new(done.unwrap()));
            self.editor.input(View::Text, input);
            self.until(|editor| !editor.typing());
        }

        fn undo_all(&mut self) {
            while self.editor.can_undo() {
                self.editor.input(View::Text, Input::Undo);
                self.until(|editor| !editor.typing());
            }
        }
    }

    /// The exit check of milestone 4.
    #[test]
    fn every_encoding_keeps_what_is_not_edited() {
        for encoding in Encoding::ALL {
            let unit = encoding.unit();
            let text = |text: &str| encoding::encode(encoding, text).unwrap();
            // Every byte there is, in odd order, mixed line endings, and a word
            // on the edge of two pages.
            let mut bytes = encoding.bom().to_vec();
            bytes.extend(text("one\r\ntwo\nthree\r"));
            bytes.extend((0..=255_u8).flat_map(|b| [b, b.wrapping_mul(37), 0x80 | b]));
            bytes.extend(text("\n"));
            let fill = PAGE - 2 * unit - bytes.len() % unit;
            while bytes.len() < fill {
                bytes.extend(text("x"));
            }
            bytes.truncate(fill);
            bytes.extend(text("\nword\r\n"));
            bytes.extend([0xFF, 0x81, 0xC3, 0x28]);
            let mut rig = open(bytes.clone(), 99);
            rig.editor.set_show(Show::Both);
            rig.editor.set_encoding(encoding);
            assert_eq!(all(&rig.editor.snapshot()), bytes, "{encoding:?}");
            let at = (fill + unit) as u64;
            rig.go(View::Text, Command::Place(at, false));
            assert_eq!(rig.editor.caret(), at, "{encoding:?}");
            rig.editor.input(View::Text, Input::Type("s".into(), false));
            rig.until(|editor| !editor.typing());
            let mut want = bytes.clone();
            want.splice(at as usize..at as usize, text("s"));
            assert_eq!(all(&rig.editor.snapshot()), want, "{encoding:?}");
            rig.undo_all();
            assert_eq!(all(&rig.editor.snapshot()), bytes, "{encoding:?}");
            rig.until(|editor| editor.line_ends() == Some("Mixed"));
        }
    }

    #[test]
    fn a_conversion_can_be_undone_in_every_encoding() {
        use crate::convert::Plan;
        for encoding in Encoding::ALL {
            // All that it has, as far as there are pairs, and all line endings.
            let mut bytes = encoding::encode(encoding, "a\r\nb\nc\r").unwrap();
            for first in 0..=255_u8 {
                for second in [0x40, 0x41, 0x7E, 0xA1, 0xB0, 0xFE] {
                    let n = if encoding.is_double() { 2 } else { 1 };
                    let pair = &[first, second][..n];
                    let whole = encoding::decode(encoding, pair, 0, true);
                    if whole.is_some_and(|(c, k)| c != '\u{FFFD}' && k == n)
                        && unit_is_one(encoding)
                    {
                        bytes.extend(pair);
                    }
                }
            }
            let mut rig = open(bytes.clone(), 99);
            rig.editor.set_show(Show::One(View::Text));
            rig.editor.set_encoding(encoding);
            rig.go(View::Text, Command::Place(encoding.unit() as u64, false));
            let old = encoding::text(encoding, &bytes);
            for (to, mark) in [
                (Encoding::Utf16Le, true),
                (Encoding::Utf8, true),
                (encoding, false),
            ] {
                let from = rig.editor.encoding();
                rig.convert(Plan {
                    from,
                    to,
                    mark,
                    breaks: None,
                });
                assert_eq!((rig.editor.encoding(), rig.editor.marked()), (to, mark));
                let now = all(&rig.editor.snapshot());
                let now = encoding::text(to, &now[if mark { to.bom().len() } else { 0 }..]);
                assert!(now == old, "{encoding:?} {to:?}");
                // Still after the first character.
                let mark = if mark { to.bom().len() } else { 0 };
                assert_eq!(rig.editor.caret(), (mark + to.unit()) as u64);
            }
            rig.convert(Plan {
                from: encoding,
                to: encoding,
                mark: false,
                breaks: Some("\n"),
            });
            assert!(all(&rig.editor.snapshot()).len() < bytes.len());
            rig.undo_all();
            assert_eq!(
                (rig.editor.encoding(), rig.editor.marked()),
                (encoding, false)
            );
            assert!(all(&rig.editor.snapshot()) == bytes, "{encoding:?}");
            rig.editor.input(View::Text, Input::Redo);
            assert_eq!(
                (rig.editor.encoding(), rig.editor.marked()),
                (Encoding::Utf16Le, true)
            );
        }
    }

    fn unit_is_one(encoding: Encoding) -> bool {
        encoding.unit() == 1 && encoding != Encoding::Utf8
    }

    #[test]
    fn a_late_conversion_and_a_missing_line_break() {
        let mut rig = open("é\nb".as_bytes().to_vec(), 99);
        let plan = crate::convert::Plan {
            from: Encoding::Utf8,
            to: Encoding::Windows1252,
            mark: false,
            breaks: None,
        };
        let (snapshot, revision) = (rig.editor.snapshot(), rig.editor.revision());
        let progress = Default::default();
        let seen = crate::convert::preview(&snapshot, &plan, &progress).unwrap();
        let late =
            crate::convert::rewrite(&snapshot, revision, plan, &seen, &[], &progress).unwrap();
        for _ in 0..2 {
            rig.editor.input(View::Text, Input::EndLine);
            rig.until(|editor| !editor.typing());
        }
        rig.editor.input(View::Text, Input::Convert(Arc::new(late)));
        assert!(rig.editor.note().is_some());
        assert_eq!(all(&rig.editor.snapshot()), "é\nb\n".as_bytes());
        assert_eq!(rig.editor.encoding(), Encoding::Utf8);
    }

    #[test]
    fn pairs_of_bytes_are_never_split() {
        // Every byte could be the first or the second one of a pair.
        let text = "ア".repeat(3 * PAGE);
        let bytes = encoding::encode(Encoding::ShiftJis, &format!("a{text}\nz")).unwrap();
        let mut rig = open(bytes, 99);
        rig.editor.set_encoding(Encoding::ShiftJis);
        for at in [1, 2, 3, 4, 40_000, 40_001, 200_000, 200_003] {
            // As the caret of a click is, before something is typed there.
            rig.go(View::Text, Command::Place(at, false));
            let found = |editor: &Editor| editor.layout().character(&editor.doc, at);
            rig.until(|editor| match found(editor) {
                Err(Miss::Pending(page)) => {
                    editor.doc.pager().want(0, vec![page]);
                    false
                }
                _ => true,
            });
            let caret = found(&rig.editor).unwrap();
            assert_eq!(caret % 2, 1, "{at}");
            assert!(caret.abs_diff(at) <= 1, "{at}");
        }
    }

    fn op(rig: &mut Rig, op: Op) {
        rig.editor.start(Job::Op(Arc::new(op), false));
        rig.until(|editor| !editor.waiting());
    }

    fn job(rig: &mut Rig, job: Job) {
        rig.editor.start(job);
        rig.until(|editor| !editor.waiting());
    }

    fn finder(text: &str) -> Arc<Finder> {
        let query = crate::find::Query {
            text: text.into(),
            case: true,
            ..Default::default()
        };
        Arc::new(Finder::new(&query).unwrap())
    }

    #[test]
    fn a_rectangle_takes_numbers_and_gives_them_back() {
        let bytes = b"one two\na\n\nfour five\nx".to_vec();
        let mut rig = open(bytes.clone(), 99);
        rig.go(View::Text, Command::Place(4, false));
        for _ in 0..3 {
            rig.go(View::Text, Command::Rect(Move::Down));
        }
        assert_eq!(rig.editor.sels().len(), 4);
        assert_eq!(rig.editor.rect().unwrap().columns(), 4..4);
        let fill = crate::ops::Fill::Number {
            start: 9,
            step: 1,
            base: 10,
            digits: 2,
            zeros: true,
        };
        op(&mut rig, Op::Fill(fill));
        assert_eq!(rig.bytes(), b"one 09two\na   10\n    11\nfour12 five\nx");
        rig.put(Input::Undo);
        assert_eq!(rig.bytes(), bytes);
        assert_eq!(rig.editor.sels().len(), 4);
        rig.put(Input::Redo);
        assert_eq!(rig.editor.sels().len(), 4);
    }

    #[test]
    fn a_rectangle_is_replaced_by_what_is_typed() {
        let mut rig = open(b"abcd\na\nabcd\n".to_vec(), 99);
        rig.go(View::Text, Command::Corner(0, 1, false));
        rig.go(View::Text, Command::Corner(7, 3, true));
        let ranges: Vec<_> = rig.editor.sels().into_iter().map(Sel::range).collect();
        assert_eq!(ranges, [1..3, 6..6, 8..10]);
        rig.put(Input::Type("-".into(), false));
        rig.put(Input::Type("+".into(), false));
        assert_eq!(rig.bytes(), b"a-+d\na-+\na-+d\n");
        rig.put(Input::Backspace);
        assert_eq!(rig.bytes(), b"a-d\na-\na-d\n");
        rig.put(Input::Undo);
        // Both keys are one step.
        rig.put(Input::Undo);
        assert_eq!(rig.bytes(), b"abcd\na\nabcd\n");
        assert_eq!(rig.editor.sels().len(), 3);
        // A line for each.
        let clip = Clip {
            text: Some("1\r\n2\r\n3\r\n".into()),
            bytes: None,
        };
        rig.put(Input::Paste(clip));
        assert_eq!(rig.bytes(), b"a1d\na2\na3d\n");
        rig.go(View::Text, Command::Move(Move::RowEnd, false));
        rig.put(Input::Enter);
        assert_eq!(rig.bytes(), b"a1d\n\na2\n\na3d\n\n");
    }

    #[test]
    fn matches_are_added_one_by_one_and_edited_together() {
        let mut rig = open(b"ab x ab y ab z ab".to_vec(), 99);
        rig.go(View::Text, Command::Place(0, false));
        rig.go(View::Text, Command::Place(2, true));
        let ab = finder("ab");
        let add = |skip| Job::Add {
            finder: ab.clone(),
            skip,
        };
        let starts = |rig: &Rig| -> Vec<u64> {
            let sels = rig.editor.sels().into_iter();
            sels.map(|sel| sel.range().start).collect()
        };
        job(&mut rig, add(false));
        job(&mut rig, add(false));
        assert_eq!(starts(&rig), [0, 5, 10]);
        // Not that one, but the next.
        job(&mut rig, add(true));
        assert_eq!(starts(&rig), [0, 5, 15]);
        assert!(rig.editor.undo_sel());
        assert!(rig.editor.undo_sel());
        assert_eq!(starts(&rig), [0, 5]);
        rig.put(Input::Type("Q".into(), false));
        assert_eq!(rig.bytes(), b"Q x Q y ab z ab");
        rig.put(Input::Undo);
        assert_eq!(rig.bytes(), b"ab x ab y ab z ab");
        assert!(!rig.editor.undo_sel());
        job(&mut rig, Job::Every(ab.clone()));
        assert_eq!(rig.editor.sels().len(), 4);
        job(&mut rig, add(false));
        assert_eq!(rig.editor.note(), Some("There is no other match"));
    }

    #[test]
    fn a_match_across_two_pages_is_found_in_both_directions() {
        let mut bytes = vec![b'.'; 3 * PAGE];
        bytes[PAGE - 3..PAGE + 3].copy_from_slice(b"needle");
        let mut rig = open(bytes, PAGE);
        rig.editor.set_show(Show::One(View::Text));
        let needle = finder("needle");
        let hit = PAGE as u64 - 3..PAGE as u64 + 3;
        for back in [false, true, true, false] {
            let finder = needle.clone();
            job(&mut rig, Job::Find { finder, back });
            assert_eq!(rig.editor.selection(), hit);
        }
        assert_eq!(rig.editor.note(), Some("Went on at the start"));
        rig.editor.set_marked(Some(needle.clone()));
        assert_eq!(rig.frame(View::Text).hits, [hit]);
        rig.editor.set_scope(Some(0..9));
        let finder = finder("needle");
        job(
            &mut rig,
            Job::Find {
                finder,
                back: false,
            },
        );
        assert_eq!(rig.editor.note(), Some("In the selection: no match"));
    }

    #[test]
    fn typing_waits_for_a_job_and_a_question() {
        let mut rig = open(b"a a a".to_vec(), 99);
        let replace = Op::Replace {
            finder: finder("a"),
            with: crate::find::Template::Plain("bc".into()),
            selected: false,
            one: false,
        };
        rig.go(View::Text, Command::Move(Move::End, false));
        rig.editor.start(Job::Op(Arc::new(replace), true));
        rig.editor.input(View::Text, Input::Type("!".into(), false));
        rig.until(|editor| editor.ready().is_some());
        assert_eq!((rig.editor.ready(), rig.editor.typing()), (Some(3), true));
        assert_eq!(rig.bytes(), b"a a a");
        rig.editor.answer(true);
        rig.until(|editor| !editor.waiting());
        assert_eq!(rig.bytes(), b"bc bc bc!");
        assert_eq!(rig.editor.take_changes(), 3);
    }

    #[test]
    fn a_locked_tab_is_not_edited_and_bookmarks_move_with_the_text() {
        let mut rig = open(numbered(9), 99);
        rig.go(View::Text, Command::Place(9, false));
        rig.editor.toggle_mark();
        let starts =
            |rig: &Rig| -> Vec<u64> { rig.editor.marks().iter().map(|mark| mark.at).collect() };
        assert_eq!(starts(&rig), [7]);
        rig.go(View::Text, Command::Place(0, false));
        rig.put(Input::Type("ab".into(), false));
        assert_eq!(starts(&rig), [9]);
        rig.editor.next_mark(false);
        rig.until(|editor| !editor.waiting());
        assert_eq!(rig.editor.caret(), 9);
        rig.editor.set_locked(true);
        let before = rig.bytes();
        for input in [Input::Enter, Input::Undo, Input::Erase] {
            rig.editor.input(View::Text, input);
        }
        op(&mut rig, Op::DeleteLines);
        assert_eq!(rig.bytes(), before);
        assert!(rig.editor.note().unwrap().contains("locked"));
    }

    #[test]
    fn ranges_have_names_and_move_with_their_bytes() {
        let mut rig = open((0..100).collect(), 99);
        rig.editor.set_focus(View::Hex);
        rig.editor.toggle_overwrite();
        rig.editor.show_range(10..20);
        assert_eq!(rig.editor.mark_target(), (10, 10));
        rig.editor.set_mark((10, 10), "head");
        rig.editor.set_mark((10, 0), "");
        let all = |rig: &Rig| -> Vec<(u64, u64, String)> {
            let marks = rig.editor.marks().iter();
            marks.map(|m| (m.at, m.len, m.name.to_string())).collect()
        };
        let edit = |rig: &mut Rig, range: Range<u64>, input| {
            rig.editor.show_range(range);
            rig.until(|editor| !editor.waiting());
            rig.editor.input(View::Hex, input);
            rig.until(|editor| !editor.waiting());
        };
        let two = || {
            Input::Paste(Clip {
                text: None,
                bytes: Some(([1, 2][..].into(), None)),
            })
        };
        edit(&mut rig, 0..0, two());
        assert_eq!(all(&rig), [(12, 0, "".into()), (12, 10, "head".into())]);
        // Inside it grows, at its end it does not.
        edit(&mut rig, 15..15, two());
        edit(&mut rig, 24..24, two());
        assert_eq!(all(&rig)[1], (12, 12, "head".into()));
        assert_eq!(rig.editor.mark_at(20).unwrap().name.as_ref(), "head");
        assert!(rig.editor.mark_at(24).is_none());
        edit(&mut rig, 11..30, Input::Erase);
        assert_eq!(all(&rig), [(11, 0, "".into())]);
        rig.editor.set_mark((11, 0), " a\nname ");
        assert_eq!(all(&rig), [(11, 0, "a name".into())]);
        rig.editor.remove_mark(0);
        assert!(rig.editor.marks().is_empty());
    }

    #[test]
    fn characters_are_typed_into_the_hex_view() {
        let mut rig = open(b"\0abcdef".to_vec(), 99);
        rig.editor.set_focus(View::Hex);
        rig.editor.set_in_characters(true);
        rig.go(View::Hex, Command::Place(5, false));
        rig.editor.input(View::Hex, Input::Type("X".into(), false));
        rig.editor.input(View::Hex, Input::Type("€".into(), false));
        rig.until(|editor| !editor.waiting());
        assert!(rig.editor.note().unwrap().contains("more than one byte"));
        rig.editor.input(View::Hex, Input::Type("Y".into(), false));
        // Nothing gets longer while it overwrites.
        rig.editor.input(View::Hex, Input::Type("Z".into(), false));
        rig.until(|editor| !editor.waiting());
        assert_eq!(rig.bytes(), b"\0abcdXY");
        rig.editor.set_focus(View::Text);
        assert!(!rig.editor.in_characters());
    }

    #[test]
    fn bytes_are_found_in_both_views() {
        let mut bytes = vec![0; 300];
        bytes[100..104].copy_from_slice(&[0xD8, 0xFF, 0xE0, 0x10]);
        let mut rig = open(bytes, 99);
        let query = crate::find::Query {
            text: "FF ?? 10".into(),
            mode: crate::find::Mode::Bytes,
            ..Default::default()
        };
        let finder = Arc::new(Finder::new(&query).unwrap());
        rig.editor.set_marked(Some(finder.clone()));
        for back in [false, true] {
            let finder = finder.clone();
            job(&mut rig, Job::Find { finder, back });
            assert_eq!(rig.editor.selection(), 101..104);
        }
        for view in View::BOTH {
            if rig.editor.shows(view) {
                rig.until(|editor| editor.frame(view).hits == [101..104]);
            }
        }
    }

    #[test]
    fn the_caret_goes_from_word_to_word() {
        let mut rig = open("  one two_2, (é)\r\n\tx".into(), 99);
        let stops = [2, 6, 11, 13, 14, 16, 17, 19, 20, 21, 21];
        for at in stops {
            assert_eq!(rig.key(Move::WordRight), at);
        }
        for at in [20, 19, 17, 16, 14, 13, 11, 6, 2, 0, 0] {
            assert_eq!(rig.key(Move::WordLeft), at);
        }
    }

    #[test]
    fn words_near_the_caret_complete_what_is_typed() {
        let mut rig = open("wort wörtlich Wort w worker wor".into(), 99);
        rig.go(View::Text, Command::Move(Move::End, false));
        let (prefix, words) = rig.editor.completions();
        assert_eq!(
            (prefix.as_str(), words),
            ("wor", vec!["worker".into(), "wort".into()])
        );
    }
}
