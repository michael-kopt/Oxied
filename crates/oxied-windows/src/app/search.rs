//! Find and Replace: the dialog, the list of results, and replacing in
//! several tabs at once.

use std::sync::mpsc;

use oxied_core::document::Snapshot;
use oxied_core::editor::Job;
use oxied_core::find::{Finder, Hit, Mode, Query, Template, Text};
use oxied_core::ops::{Op, Setup as Reading};
use oxied_core::source::Progress;
use windows::Win32::UI::WindowsAndMessaging::{IDCANCEL, IDOK, IsWindow};

use super::*;
use crate::dialog::{self, Kind, MESSAGE, control};
use crate::panel::{Panel, Rows, Which};

const WHAT: u16 = 100;
const WITH: u16 = 101;
const CASE: u16 = 102;
const WORD: u16 = 103;
const PLAIN: u16 = 104;
const ESCAPES: u16 = 105;
const REGEX: u16 = 106;
const SELECTION: u16 = 107;
const DOCUMENT: u16 = 108;
const TABS: u16 = 109;
const BEFORE: u16 = 110;
const COUNT: u16 = 111;
const FIND_ALL: u16 = 112;
const REPLACE_ONE: u16 = 113;
const REPLACE_ALL: u16 = 114;
const BYTES: u16 = 115;

const HOW_BYTES: &str = "48 8B ?? 00, where ? is any digit. A \"text\" stands for its bytes in \
                         UTF-8, LE\"text\" and BE\"text\" for those in UTF-16.";

/// Results that are listed; more are only counted.
const MOST_LISTED: usize = 100_000;
/// Results that are handed over at once.
const BATCH: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scope {
    Selection,
    #[default]
    Document,
    Tabs,
}

/// A result in the list.
struct Listed {
    id: TabId,
    revision: u64,
    range: Range<u64>,
}

/// One tab to search in.
struct Place {
    id: TabId,
    name: String,
    revision: u64,
    snapshot: Snapshot,
    reading: Reading,
    range: Range<u64>,
}

/// What a thread found. The last one says how it ended.
pub struct Found {
    /// Of the search; results of an older one are dropped.
    number: u64,
    hits: Vec<(usize, Hit)>,
    count: u64,
    files: usize,
    end: Option<std::result::Result<(), String>>,
}

#[derive(Default)]
pub struct Search {
    dialog: Cell<HWND>,
    query: RefCell<Query>,
    with: RefCell<String>,
    scope: Cell<Scope>,
    results: Cell<Option<Panel>>,
    listed: RefCell<Vec<Listed>>,
    /// The names and revisions of the tabs that are searched.
    places: RefCell<Vec<(TabId, String, u64)>>,
    number: Cell<u64>,
    progress: RefCell<Option<Arc<Progress>>>,
    /// Whether results are shown, or only counted.
    list: Cell<bool>,
    /// Tabs that were left out, because their content is not there.
    absent: Cell<usize>,
    /// Tabs in which matches are being replaced, and whether the user is
    /// asked now.
    replacing: RefCell<Vec<TabId>>,
    asking: Cell<bool>,
}

fn plural(count: u64, one: &str, many: &str) -> String {
    let word = if count == 1 { one } else { many };
    format!("{} {word}", text::group_digits(count))
}

/// What is selected, as something to look for: bytes in the hex view.
fn selected(editor: &Editor) -> Option<(String, Mode)> {
    const MOST: u64 = 64;
    if editor.focus() == View::Text || editor.in_characters() {
        return Some((editor.selected_text()?, Mode::Plain));
    }
    let range = editor.selection();
    if range.is_empty() || range.end - range.start > MOST {
        return None;
    }
    Some((hex::digits(&editor.selected().ok()?), Mode::Bytes))
}

fn limits(finder: &Finder) -> &'static str {
    if finder.bounded() {
        ". Matches longer than 64 KB are not found"
    } else {
        ""
    }
}

impl App {
    fn dialog(&self) -> Option<HWND> {
        let dialog = self.search.dialog.get();
        // SAFETY: asks about a window that this thread made.
        unsafe { IsWindow(Some(dialog)).as_bool() }.then_some(dialog)
    }

    /// For the message loop: the dialog that takes keys, if it is open.
    pub(super) fn open_dialog(&self) -> Option<HWND> {
        self.dialog()
    }

    /// Opens the dialog, with what is selected in it.
    pub(super) fn find_dialog(&self, replace: bool, inside: bool) {
        let Some(editor) = self.editor() else { return };
        let (chosen, range) = {
            let mut editor = editor.borrow_mut();
            editor.set_scope(None);
            (selected(&editor), editor.selection())
        };
        if let Some((text, mode)) = chosen.filter(|_| !inside) {
            let mut query = self.search.query.borrow_mut();
            // It is looked for as it is.
            (query.text, query.mode) = (text, mode);
        }
        let scope = if inside && !range.is_empty() {
            Scope::Selection
        } else {
            match self.search.scope.get() {
                Scope::Selection => Scope::Document,
                scope => scope,
            }
        };
        self.search.scope.set(scope);
        let dialog = match self.dialog() {
            Some(dialog) => dialog,
            None => {
                let controls = [
                    control(Kind::Label, 0, [8, 10, 44, 10], "&Find:"),
                    control(Kind::Edit, WHAT, [54, 8, 190, 13], ""),
                    control(Kind::Label, 0, [8, 27, 44, 10], "Replace b&y:"),
                    control(Kind::Edit, WITH, [54, 25, 190, 13], ""),
                    control(Kind::Check, CASE, [8, 45, 70, 10], "Match &case"),
                    control(Kind::Check, WORD, [8, 57, 70, 10], "&Whole words"),
                    control(Kind::FirstRadio, PLAIN, [86, 45, 72, 10], "&Text as it is"),
                    control(
                        Kind::Radio,
                        ESCAPES,
                        [86, 57, 72, 10],
                        "&Escapes (\\n, \\t)",
                    ),
                    control(Kind::Radio, REGEX, [86, 69, 72, 10], "Re&gular expression"),
                    control(Kind::Radio, BYTES, [86, 81, 72, 10], "Bytes in he&x"),
                    control(
                        Kind::FirstRadio,
                        SELECTION,
                        [170, 45, 76, 10],
                        "In &selection",
                    ),
                    control(
                        Kind::Radio,
                        DOCUMENT,
                        [170, 57, 76, 10],
                        "In this &document",
                    ),
                    control(Kind::Radio, TABS, [170, 69, 76, 10], "In all open ta&bs"),
                    control(Kind::Label, MESSAGE, [8, 97, 236, 28], ""),
                    control(Kind::Default, IDOK.0 as u16, [252, 7, 66, 14], "Find &Next"),
                    control(Kind::Button, BEFORE, [252, 23, 66, 14], "Find &Previous"),
                    control(Kind::Button, FIND_ALL, [252, 39, 66, 14], "&List All"),
                    control(Kind::Button, COUNT, [252, 55, 66, 14], "C&ount"),
                    control(Kind::Button, REPLACE_ONE, [252, 71, 66, 14], "&Replace"),
                    control(
                        Kind::Button,
                        REPLACE_ALL,
                        [252, 87, 66, 14],
                        "Replace &All…",
                    ),
                    control(Kind::Button, IDCANCEL.0 as u16, [252, 103, 66, 14], "Close"),
                ];
                let title = "Find and Replace";
                match dialog::open(self.hwnd, title, [326, 130], &controls) {
                    Ok(dialog) => dialog,
                    Err(error) => return self.say(&error.message()),
                }
            }
        };
        self.search.dialog.set(dialog);
        let query = self.search.query.borrow().clone();
        dialog::set_text(dialog, WHAT, &query.text);
        dialog::set_text(dialog, WITH, &self.search.with.borrow());
        dialog::check(dialog, CASE, query.case);
        dialog::check(dialog, WORD, query.word);
        let mode = [PLAIN, ESCAPES, REGEX, BYTES][query.mode as usize];
        let area = [SELECTION, DOCUMENT, TABS][scope as usize];
        for id in [PLAIN, ESCAPES, REGEX, BYTES, SELECTION, DOCUMENT, TABS] {
            dialog::check(dialog, id, id == mode || id == area);
        }
        let how = if mode == BYTES { HOW_BYTES } else { "" };
        dialog::set_text(dialog, MESSAGE, how);
        dialog::focus(
            dialog,
            if replace && !query.text.is_empty() {
                WITH
            } else {
                WHAT
            },
        );
    }

    /// Takes what the dialog has.
    fn read_dialog(&self, dialog: HWND) {
        let mode = if dialog::checked(dialog, BYTES) {
            Mode::Bytes
        } else if dialog::checked(dialog, REGEX) {
            Mode::Regex
        } else if dialog::checked(dialog, ESCAPES) {
            Mode::Escapes
        } else {
            Mode::Plain
        };
        self.search.query.replace(Query {
            text: dialog::text(dialog, WHAT),
            case: dialog::checked(dialog, CASE),
            word: dialog::checked(dialog, WORD),
            mode,
        });
        self.search.with.replace(dialog::text(dialog, WITH));
        self.search
            .scope
            .set(if dialog::checked(dialog, SELECTION) {
                Scope::Selection
            } else if dialog::checked(dialog, TABS) {
                Scope::Tabs
            } else {
                Scope::Document
            });
    }

    /// Says how a search went, in the dialog if that is open.
    fn tell_search(&self, message: &str) {
        if let Some(dialog) = self.dialog() {
            dialog::set_text(dialog, MESSAGE, message);
        }
        if let Some(editor) = self.editor() {
            editor.borrow_mut().tell(message);
        }
        self.refresh_status();
    }

    pub(super) fn on_dialog(&self, id: u16, dialog: HWND) {
        if self.search.asking.get() || self.dialog() != Some(dialog) {
            return;
        }
        if id == IDCANCEL.0 as u16 {
            self.stop_search();
            if let Some(editor) = self.editor() {
                editor.borrow_mut().set_scope(None);
            }
            self.search.dialog.set(HWND::default());
            // SAFETY: our own live window.
            let _ = unsafe { DestroyWindow(dialog) };
            return self.focus();
        }
        self.read_dialog(dialog);
        match id {
            _ if id == IDOK.0 as u16 => self.find_next(false),
            BEFORE => self.find_next(true),
            COUNT => self.find_all(false),
            FIND_ALL => self.find_all(true),
            REPLACE_ONE => self.replace_one(),
            REPLACE_ALL => self.replace_all(),
            PLAIN | ESCAPES | REGEX | BYTES => {
                let how = if id == BYTES { HOW_BYTES } else { "" };
                dialog::set_text(dialog, MESSAGE, how);
            }
            // The next search takes what is selected then.
            SELECTION | DOCUMENT | TABS => {
                if let Some(editor) = self.editor() {
                    editor.borrow_mut().set_scope(None);
                }
            }
            _ => {}
        }
    }

    /// What is looked for; `None` after the user was told why not.
    fn finder(&self) -> Option<Arc<Finder>> {
        let finder = Finder::new(&self.search.query.borrow());
        match finder {
            Ok(finder) => Some(Arc::new(finder)),
            Err(why) => {
                self.tell_search(&why);
                None
            }
        }
    }

    /// Lets an editor search only in what was selected, if that is wished.
    fn limit(&self, editor: &Rc<RefCell<Editor>>) -> bool {
        let mut editor = editor.borrow_mut();
        if self.search.scope.get() != Scope::Selection {
            editor.set_scope(None);
        } else if editor.scope().is_none() {
            let range = editor.selection();
            if range.is_empty() {
                drop(editor);
                self.tell_search("Select the text to search in first");
                return false;
            }
            editor.set_scope(Some(range));
            // From its start on.
            editor.drop_selection();
        }
        true
    }

    /// F3 in the dialog.
    pub(super) fn find_from_dialog(&self, dialog: HWND, back: bool) {
        self.on_dialog(if back { BEFORE } else { IDOK.0 as u16 }, dialog);
    }

    pub(super) fn find_next(&self, back: bool) {
        let Some(editor) = self.editor() else { return };
        if self.search.query.borrow().text.is_empty() && self.dialog().is_none() {
            return self.find_dialog(false, false);
        }
        let Some(finder) = self.finder() else { return };
        if !self.limit(&editor) {
            return;
        }
        if let Some(dialog) = self.dialog() {
            dialog::set_text(dialog, MESSAGE, "");
        }
        editor.borrow_mut().set_marked(Some(finder.clone()));
        self.start_job(Job::Find { finder, back });
    }

    pub(super) fn start_job(&self, job: Job) {
        let Some(editor) = self.editor() else { return };
        for view in self.views() {
            view.asked();
        }
        editor.borrow_mut().start(job);
        self.on_changed();
    }

    /// Finds what is selected, or the word at the caret.
    pub(super) fn find_selected(&self, back: bool) {
        let Some(editor) = self.editor() else { return };
        let word = {
            let mut editor = editor.borrow_mut();
            // The word itself is not the next one.
            if editor.selection().is_empty() {
                editor.select_word();
            }
            selected(&editor)
        };
        let Some((text, mode)) = word else {
            return self.tell_search("Select a part of one line first");
        };
        editor.borrow_mut().set_scope(None);
        let query = Query {
            text,
            mode,
            ..Default::default()
        };
        self.search.query.replace(query);
        self.search.scope.set(Scope::Document);
        self.find_next(back);
    }

    /// Adds matches of what is selected to the selection.
    pub(super) fn select_more(&self, case: bool, word: bool, make: fn(Arc<Finder>) -> Job) {
        let Some(editor) = self.editor() else { return };
        let text = {
            let mut editor = editor.borrow_mut();
            if editor.selection().is_empty() && !editor.select_word() {
                editor.tell("Select the text first");
                None
            } else {
                let text = editor.selected_text();
                if text.is_none() {
                    editor.tell("Select a part of one line first");
                }
                text
            }
        };
        let Some(text) = text else {
            return self.on_changed();
        };
        let query = Query {
            text,
            case,
            word,
            mode: Mode::Plain,
        };
        if let Ok(finder) = Finder::new(&query) {
            editor.borrow_mut().set_scope(None);
            self.start_job(make(Arc::new(finder)));
        }
    }

    /// Stops the search that fills the list. `false` when there is none.
    pub(super) fn stop_finding(&self) -> bool {
        let some = self.search.progress.borrow().is_some();
        if some {
            self.stop_search();
            self.search_flow.take();
            if let Some(panel) = self.search.results.get() {
                panel.set_title("Search Results: stopped, not complete");
            }
            self.tell_search("Stopped; the list is not complete");
        }
        some
    }

    fn stop_search(&self) {
        if let Some(progress) = self.search.progress.take() {
            progress.cancel.store(true, Ordering::Relaxed);
        }
        self.search.number.set(self.search.number.get() + 1);
    }

    /// The tabs that a search is for.
    fn searched(&self) -> Vec<TabId> {
        let tabs = self.tabs.borrow();
        if self.search.scope.get() == Scope::Tabs {
            tabs.all().iter().map(|tab| tab.id).collect()
        } else {
            tabs.active().map(|tab| tab.id).into_iter().collect()
        }
    }

    /// Lists all matches, or only counts them.
    fn find_all(&self, list: bool) {
        let Some(editor) = self.editor() else { return };
        let Some(finder) = self.finder() else { return };
        if !self.limit(&editor) {
            return;
        }
        self.stop_search();
        let wanted = self.searched();
        let places: Vec<Place> = {
            let (tabs, editors) = (self.tabs.borrow(), self.editors.borrow());
            let place = |id: &TabId| {
                let editor = editors.get(id)?.borrow();
                let tab = tabs.all().iter().find(|tab| tab.id == *id)?;
                let reading = editor.setup();
                let all = finder.start(reading.start)..editor.len();
                Some(Place {
                    id: *id,
                    name: tab.title(),
                    revision: editor.revision(),
                    snapshot: editor.snapshot(),
                    reading,
                    range: editor.scope().unwrap_or(all),
                })
            };
            wanted.iter().filter_map(place).collect()
        };
        self.search.absent.set(wanted.len() - places.len());
        let name = |place: &Place| (place.id, place.name.clone(), place.revision);
        self.search
            .places
            .replace(places.iter().map(name).collect());
        self.search.listed.borrow_mut().clear();
        self.search.list.set(list);
        if list {
            editor.borrow_mut().set_marked(Some(finder.clone()));
            let Some(panel) = self.results() else { return };
            panel.set(Rows::Some(Vec::new()));
            panel.set_title("Search Results");
            panel.show(false);
        }
        let progress = Arc::new(Progress::default());
        self.search.progress.replace(Some(progress.clone()));
        let (number, main) = (self.search.number.get(), self.hwnd.0 as usize);
        // Not more than a few batches wait for the window.
        let (sent, taken) = mpsc::sync_channel::<()>(4);
        self.search_flow.replace(Some(taken));
        let most = if list { MOST_LISTED } else { 0 };
        let work = move || {
            let (mut count, mut files, mut listed) = (0, 0, 0);
            let mut hits = Vec::new();
            let mut end = Ok(());
            for (index, place) in places.iter().enumerate() {
                let text = Text {
                    source: &place.snapshot,
                    encoding: place.reading.encoding,
                    start: place.reading.start,
                    progress: &progress,
                };
                let before = count;
                let result = finder.list(&text, place.range.clone(), most - listed, |hit| {
                    count += 1;
                    if let Some(hit) = hit {
                        hits.push((index, hit));
                    }
                    if hits.len() < BATCH {
                        return true;
                    }
                    listed += hits.len();
                    let found = Found {
                        number,
                        hits: std::mem::take(&mut hits),
                        count,
                        files,
                        end: None,
                    };
                    post(main, WM_APP_FOUND, found);
                    // The window is gone, or has another search.
                    sent.send(()).is_ok()
                });
                listed += hits.len();
                files += usize::from(count > before);
                if !hits.is_empty() {
                    let found = Found {
                        number,
                        hits: std::mem::take(&mut hits),
                        count,
                        files,
                        end: None,
                    };
                    post(main, WM_APP_FOUND, found);
                    if sent.send(()).is_err() {
                        return;
                    }
                }
                if let Err(error) = result {
                    end = Err(format!("{}: {error}", place.name));
                    break;
                }
            }
            let found = Found {
                number,
                hits,
                count,
                files,
                end: Some(end),
            };
            post(main, WM_APP_FOUND, found);
        };
        if let Err(error) = thread::Builder::new().name("search".into()).spawn(work) {
            return self.tell_search(&format!("Not searched: {error}"));
        }
        self.tell_search("Searching…");
        // The focus stays where the user is.
    }

    pub(super) fn on_found(&self, found: Found) {
        if found.number != self.search.number.get() {
            return;
        }
        if let Some(flow) = &*self.search_flow.borrow() {
            let _ = flow.try_recv();
        }
        let count = found.count;
        if !found.hits.is_empty() {
            let places = self.search.places.borrow();
            let several = places.len() > 1;
            let rows = found.hits.iter().map(|(index, hit)| {
                let (_, name, _) = &places[*index];
                let line = match hit.line {
                    0 => format!("0x{:X}", hit.range.start),
                    line => text::group_digits(line),
                };
                let name = if several { name.clone() } else { String::new() };
                vec![name, line, hit.text.replace('\t', "    ")]
            });
            let rows = rows.collect();
            let listed = found.hits.iter().map(|(index, hit)| Listed {
                id: places[*index].0,
                revision: places[*index].2,
                range: hit.range.clone(),
            });
            self.search.listed.borrow_mut().extend(listed);
            if let Some(panel) = self.search.results.get() {
                panel.add(rows);
            }
        }
        let Some(end) = found.end else {
            let count = plural(count, "match", "matches");
            return self.tell_search(&format!("Searching… {count} so far"));
        };
        self.search.progress.take();
        self.search_flow.take();
        let mut message = match &end {
            _ if count == 0 => "No match".to_string(),
            _ => plural(count, "match", "matches"),
        };
        if self.search.places.borrow().len() > 1 {
            message += &format!(" in {}", plural(found.files as u64, "tab", "tabs"));
        }
        if let Err(why) = end {
            message = format!("Not complete, {message} so far. {why}");
        }
        if self.search.list.get() && count > MOST_LISTED as u64 {
            let most = text::group_digits(MOST_LISTED as u64);
            message += &format!("; the first {most} are listed");
        }
        match self.search.absent.get() {
            0 => {}
            n => {
                message += &format!(
                    "; {} not searched",
                    plural(n as u64, "tab was", "tabs were")
                )
            }
        }
        if let Ok(finder) = Finder::new(&self.search.query.borrow()) {
            message += limits(&finder);
        }
        if self.search.list.get()
            && let Some(panel) = self.search.results.get()
        {
            panel.set_title(&format!("Search Results: {message}"));
            if count > 0 && self.dialog().is_none() {
                panel.show(true);
            }
        }
        self.tell_search(&message);
    }

    fn results(&self) -> Option<Panel> {
        if self.search.results.get().is_none() {
            let columns = [("Tab", 120), ("Line or Offset", 110), ("Text", 400)];
            let panel = self.panel(Which::Results, "Search Results", (640, 260), &columns);
            self.search.results.set(panel);
        }
        self.search.results.get()
    }

    /// Gives the keyboard to the list of results.
    pub(super) fn show_results(&self) {
        if let Some(panel) = self.results() {
            panel.show(true);
        }
    }

    /// Goes to a result.
    pub(super) fn go_to_result(&self, row: usize) {
        let place = {
            let listed = self.search.listed.borrow();
            let Some(hit) = listed.get(row) else { return };
            (hit.id, hit.revision, hit.range.clone())
        };
        let (id, revision, range) = place;
        let index = self.tabs.borrow().all().iter().position(|tab| tab.id == id);
        let Some(index) = index else {
            return self.say("The tab of this result was closed.");
        };
        if self.active_id() != Some(id) {
            self.tabs.borrow_mut().activate(index);
            self.refresh();
        }
        let Some(editor) = self.editor() else { return };
        {
            let mut editor = editor.borrow_mut();
            editor.show_range(range);
            if editor.revision() != revision {
                editor.tell("This was edited after the search; search again for the exact place");
            }
        }
        // SAFETY: our own live window.
        let _ = unsafe { SetForegroundWindow(self.hwnd) };
        self.focus();
        self.on_changed();
    }

    fn replacement(
        &self,
        finder: &Finder,
        editor: &Rc<RefCell<Editor>>,
    ) -> std::result::Result<Template, String> {
        let with = finder.template(&self.search.with.borrow())?;
        let editor = editor.borrow();
        let fixed = editor.focus() == View::Hex && editor.overwrite();
        if let (Some(len), Template::Bytes(new)) = (finder.raw(), &with)
            && fixed
            && new.len() != len
        {
            return Err(format!(
                "{len} bytes would become {}. Press Insert in the file first to change its length",
                new.len()
            ));
        }
        Ok(with)
    }

    /// Replaces the match that is selected, and goes to the next one.
    fn replace_one(&self) {
        let Some(editor) = self.editor() else { return };
        let Some(finder) = self.finder() else { return };
        if !self.limit(&editor) {
            return;
        }
        let with = match self.replacement(&finder, &editor) {
            Ok(with) => with,
            Err(why) => return self.tell_search(&why),
        };
        let op = Op::Replace {
            finder: finder.clone(),
            with,
            selected: false,
            one: true,
        };
        editor.borrow_mut().set_marked(Some(finder.clone()));
        editor.borrow_mut().start(Job::Op(Arc::new(op), false));
        self.start_job(Job::Find {
            finder,
            back: false,
        });
    }

    fn replace_all(&self) {
        let Some(editor) = self.editor() else { return };
        let Some(finder) = self.finder() else { return };
        if !self.search.replacing.borrow().is_empty() || !self.limit(&editor) {
            return;
        }
        let with = match self.replacement(&finder, &editor) {
            Ok(with) => with,
            Err(why) => return self.tell_search(&why),
        };
        let op = Arc::new(Op::Replace {
            finder,
            with,
            selected: self.search.scope.get() == Scope::Selection,
            one: false,
        });
        let wanted = self.searched();
        let mut left_out = Vec::new();
        for id in wanted {
            let editor = self.editors.borrow().get(&id).cloned();
            let Some(editor) = editor.filter(|editor| !editor.borrow().locked()) else {
                left_out.push(id);
                continue;
            };
            editor.borrow_mut().start(Job::Op(op.clone(), true));
            self.search.replacing.borrow_mut().push(id);
        }
        self.search.absent.set(left_out.len());
        self.tell_search("Counting matches…");
        self.go_on_replacing();
    }

    /// Asks once the matches in all tabs are counted.
    pub(super) fn go_on_replacing(&self) {
        // SAFETY: asks about our own window.
        let free = unsafe { IsWindowEnabled(self.hwnd).as_bool() };
        let ids = self.search.replacing.borrow().clone();
        if ids.is_empty() || self.search.asking.get() || !free {
            return;
        }
        let active = self.active_id();
        let mut counts = Vec::new();
        for id in &ids {
            let editor = self.editors.borrow().get(id).cloned();
            let Some(editor) = editor else { continue };
            if active != Some(*id) {
                editor.borrow_mut().wake();
            }
            let editor_now = editor.borrow();
            match editor_now.ready() {
                Some(count) => counts.push((editor.clone(), count)),
                None if editor_now.typing() => return,
                None => {}
            }
        }
        self.search.replacing.borrow_mut().clear();
        let absent = match self.search.absent.get() {
            0 => String::new(),
            n => format!(
                "\n\n{} left out: locked, or not read yet.",
                plural(n as u64, "tab is", "tabs are")
            ),
        };
        if counts.is_empty() {
            // What an editor says itself, such as a character that does not
            // fit, is shown for the active one.
            let why = self
                .editor()
                .and_then(|e| e.borrow().note().map(str::to_string));
            let why = why.filter(|why| why.starts_with("Not done") || why.starts_with("Stopped"));
            let message = why.unwrap_or_else(|| "No match".into());
            return self.tell_search(&format!("{message}{}", absent.replace("\n\n", "; ")));
        }
        let total: u64 = counts.iter().map(|(_, count)| count).sum();
        let bounded = Finder::new(&self.search.query.borrow());
        let bounded = match bounded {
            Ok(finder) if finder.bounded() => "\n\nMatches longer than 64 KB are not found.",
            _ => "",
        };
        let question = format!(
            "Replace {} in {}?{absent}{bounded}",
            plural(total, "match", "matches"),
            if counts.len() == 1 && self.search.scope.get() != Scope::Tabs {
                self.title()
            } else {
                plural(counts.len() as u64, "tab", "tabs")
            },
        );
        self.search.asking.set(true);
        let yes = self.ask(&question);
        self.search.asking.set(false);
        for (editor, _) in &counts {
            editor.borrow_mut().answer(yes);
        }
        self.on_changed();
        self.show_names();
        self.tell_search(&if yes {
            format!("{} replaced", plural(total, "match", "matches"))
        } else {
            "Nothing was replaced".into()
        });
    }
}
