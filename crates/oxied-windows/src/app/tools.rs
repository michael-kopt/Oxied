//! What is for bytes rather than for text: values at the caret, filling,
//! inserting files, bookmarks with names, comparing, and checksums. What
//! takes long runs on a thread, one at a time.

use std::thread::JoinHandle;
use std::time::Duration;

use oxied_core::compare::{self, Differences};
use oxied_core::document::Snapshot;
use oxied_core::editor::{Job, Mark};
use oxied_core::ops::{Op, Supply};
use oxied_core::save::{self, Failure};
use oxied_core::source::Progress;
use oxied_core::sums::{self, Sums};
use oxied_core::tuning;
use oxied_core::{inspect, jump};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyMenu, GetCursorPos, IDCANCEL, IDOK, TPM_RETURNCMD, TrackPopupMenu,
};

use super::menu::*;
use super::*;
use crate::dialog::{Kind, MESSAGE, Value, control};
use crate::panel::{DELETED, Rows, Which};

/// What a thread does now.
struct Running {
    /// `Comparing`, for the status bar.
    what: &'static str,
    progress: Arc<Progress>,
    total: u64,
    thread: JoinHandle<()>,
}

/// Two contents that were compared.
struct Compared {
    tabs: [Option<TabId>; 2],
    names: [String; 2],
    /// Of the tabs, when they were compared.
    revisions: [u64; 2],
    lens: [u64; 2],
}

pub enum Done {
    Sums(String, std::result::Result<Sums, String>),
    Compared(std::result::Result<Differences, String>),
    Exported(PathBuf, std::result::Result<(), String>),
}

pub struct Finished {
    number: u64,
    done: Done,
}

#[derive(Default)]
pub struct Tools {
    running: RefCell<Option<Running>>,
    /// Of the last thing that was started. What an older one found is not
    /// wanted any more.
    number: Cell<u64>,
    values: Cell<Option<Panel>>,
    /// What the panel shows.
    shown: RefCell<Vec<Vec<String>>>,
    sums: Cell<Option<Panel>>,
    listed: RefCell<Sums>,
    marks: Cell<Option<Panel>>,
    marked: RefCell<Option<(TabId, Vec<Mark>)>>,
    differences: Cell<Option<Panel>>,
    /// What is being compared, and then what was.
    comparing: RefCell<Option<Compared>>,
    compared: RefCell<Option<(Compared, Differences)>>,
    /// The pattern of the last time.
    pattern: RefCell<String>,
}

fn many(count: u64, one: &str) -> String {
    let more = if count == 1 { "" } else { "s" };
    format!("{} {one}{more}", text::group_digits(count))
}

fn why(error: std::io::Error) -> String {
    error.to_string()
}

impl App {
    /// A command for bytes. `false` when it is none.
    pub(super) fn on_tools(&self, id: u16, editor: &Rc<RefCell<Editor>>) -> bool {
        match id {
            _ if (COPY_AS..COPY_AS + 5).contains(&id) => {
                let forms = [
                    Form::Pairs,
                    Form::Plain,
                    Form::Array,
                    Form::Dump,
                    Form::Base64,
                ];
                self.copy_as(false, Some(forms[usize::from(id - COPY_AS)]));
            }
            VALUES => self.show_values(),
            TYPE_CHARS => {
                {
                    let mut editor = editor.borrow_mut();
                    if editor.shows(View::Hex) {
                        let on = !editor.in_characters();
                        editor.set_focus(View::Hex);
                        editor.set_in_characters(on);
                    } else {
                        editor.tell("This is for the hex view; F8 shows it");
                    }
                }
                self.focus();
                self.on_changed();
            }
            FILL => self.fill(editor),
            INSERT_FILE => self.insert_file(),
            NAME_MARK => self.name_mark(editor),
            MARK_LIST => self.show_marks(),
            SUMS => self.sums(editor),
            COMPARE => self.compare(editor),
            NEXT_DIFFERENCE | PREVIOUS_DIFFERENCE => {
                self.next_difference(editor, id == PREVIOUS_DIFFERENCE);
            }
            DIFFERENCES => self.show_differences(),
            _ => return false,
        }
        true
    }

    // What takes long.

    /// Starts something on a thread; `total` is how many bytes it has to look
    /// at. Only one at a time.
    fn start_tool(
        &self,
        what: &'static str,
        total: u64,
        work: impl FnOnce(&Progress) -> Done + Send + 'static,
    ) -> bool {
        if let Some(running) = &*self.tools.running.borrow() {
            self.note(&format!("{} is not done yet; Esc stops it", running.what));
            return false;
        }
        let progress = Arc::new(Progress::default());
        let number = self.tools.number.get() + 1;
        self.tools.number.set(number);
        let (theirs, main) = (progress.clone(), self.hwnd.0 as usize);
        let run = move || {
            let done = work(&theirs);
            post(main, WM_APP_TOOL, Finished { number, done });
        };
        match thread::Builder::new().name("tool".into()).spawn(run) {
            Ok(thread) => {
                self.tools.running.replace(Some(Running {
                    what,
                    progress,
                    total,
                    thread,
                }));
                self.refresh_status();
                true
            }
            Err(error) => {
                self.note(&format!("Not done: {error}"));
                false
            }
        }
    }

    /// For the status bar.
    pub(super) fn tool_progress(&self) -> Option<String> {
        let running = self.tools.running.borrow();
        let running = running.as_ref()?;
        let done = u128::from(running.progress.done.load(Ordering::Relaxed));
        let percent = (done * 100 / u128::from(running.total.max(1))).min(100);
        Some(format!("{} {percent} %, Esc stops", running.what))
    }

    /// Stops what runs. `false` when there is nothing.
    pub(super) fn stop_tool(&self) -> bool {
        let running = self.tools.running.borrow();
        let Some(running) = &*running else {
            return false;
        };
        running.progress.cancel.store(true, Ordering::Relaxed);
        true
    }

    /// The same at the end of the program. An unfinished file is taken away
    /// by its thread, which gets a moment for that.
    pub(super) fn end_tool(&self) {
        self.stop_tool();
        if let Some(running) = self.tools.running.take() {
            let started = Instant::now();
            while !running.thread.is_finished() && started.elapsed().as_secs() < 2 {
                thread::sleep(Duration::from_millis(5));
            }
        }
    }

    pub(super) fn on_tool(&self, finished: Finished) {
        if finished.number != self.tools.number.get() {
            return;
        }
        let stopped = self
            .tools
            .running
            .take()
            .is_some_and(|running| running.progress.cancel.load(Ordering::Relaxed));
        match finished.done {
            Done::Exported(path, Ok(())) => self.note(&format!("Written to {}", path.display())),
            Done::Sums(name, Ok(sums)) => self.show_sums(&name, sums),
            Done::Compared(Ok(found)) => self.on_compared(found),
            _ if stopped => self.note("Stopped; nothing was changed"),
            Done::Exported(path, Err(why)) => {
                self.say(&format!("{} was not written: {why}", path.display()));
            }
            Done::Sums(name, Err(why)) => self.say(&format!("{name} cannot be read: {why}")),
            Done::Compared(Err(why)) => self.say(&format!("Not compared: {why}")),
        }
        self.refresh_status();
    }

    /// Writes a part of a revision to a file.
    pub(super) fn export_range(&self, snapshot: Snapshot, range: Range<u64>, target: PathBuf) {
        let len = range.end - range.start;
        self.start_tool("Writing", len, move |progress| {
            let done = save::export(&snapshot, range, &target, &FILES, progress);
            let done = done.map_err(|failure| match failure {
                Failure::Failed(why) => why,
                other => format!("{other:?}"),
            });
            Done::Exported(target, done)
        });
    }

    // Values at the caret.

    fn show_values(&self) {
        if self.tools.values.get().is_none() {
            let columns = [
                ("At the caret", 120),
                ("Little-endian", 180),
                ("Big-endian", 180),
            ];
            let panel = self.panel(Which::Values, "Values", (500, 440), &columns);
            self.tools.values.set(panel);
        }
        if let Some(panel) = self.tools.values.get() {
            if panel.visible() {
                return panel.hide();
            }
            // The keyboard stays in the file.
            panel.show(false);
            self.refresh_tools();
        }
    }

    fn values(&self) -> Vec<Vec<String>> {
        let Some(editor) = self.editor() else {
            return Vec::new();
        };
        let editor = editor.borrow();
        let row = |name: &str, one: String, two: String| vec![name.to_string(), one, two];
        let number =
            |name, value: u64| row(name, text::group_digits(value), format!("0x{value:X}"));
        // Where it is in the file; there are no addresses of a memory here.
        let mut rows = vec![number("File offset", editor.caret())];
        let selected = editor.selection();
        rows.push(number("Selected bytes", selected.end - selected.start));
        let name = editor.mark_at(editor.caret());
        let name = name.map_or(String::new(), |mark| mark.name.to_string());
        rows.push(row("Name", name, String::new()));
        match editor.at_caret(inspect::NEEDED) {
            Ok(bytes) => {
                let values = inspect::values(&bytes, editor.encoding());
                rows.extend(values.into_iter().map(|v| vec![v.name, v.little, v.big]));
            }
            // They come with the rows of the view.
            Err(_) => rows.push(row("Bytes", "…".into(), String::new())),
        }
        rows
    }

    /// Shows in the open panels what is there now.
    pub(super) fn refresh_tools(&self) {
        if let Some(panel) = self.tools.values.get().filter(|panel| panel.visible()) {
            let rows = self.values();
            if *self.tools.shown.borrow() != rows {
                self.tools.shown.replace(rows.clone());
                panel.update(rows);
            }
        }
        if let Some(panel) = self.tools.marks.get().filter(|panel| panel.visible()) {
            self.refresh_marks(panel);
        }
    }

    // Changes.

    fn fill(&self, editor: &Rc<RefCell<Editor>>) {
        const PATTERN: u16 = 100;
        const LENGTH: u16 = 101;
        let (selected, over) = {
            let editor = editor.borrow();
            if editor.many() {
                drop(editor);
                return self.note("Select one part of the file first");
            }
            let range = editor.selection();
            let over = editor.focus() == View::Hex && editor.overwrite();
            (range.end - range.start, over)
        };
        let help = if over {
            "They overwrite what is there, from the selection or caret on."
        } else {
            "They replace what is selected, or go in at the caret."
        };
        let controls = [
            control(Kind::Label, 0, [8, 10, 50, 10], "&Bytes:"),
            control(Kind::Edit, PATTERN, [60, 8, 172, 13], ""),
            control(
                Kind::Label,
                0,
                [60, 24, 172, 10],
                "Such as 00, DE AD or \"text\"",
            ),
            control(Kind::Label, 0, [8, 41, 50, 10], "&How many:"),
            control(Kind::Edit, LENGTH, [60, 39, 80, 13], ""),
            control(Kind::Label, 0, [8, 57, 224, 10], help),
            control(Kind::Label, MESSAGE, [8, 69, 224, 10], ""),
            control(Kind::Default, IDOK.0 as u16, [126, 84, 50, 14], "Fill"),
            control(Kind::Button, IDCANCEL.0 as u16, [182, 84, 50, 14], "Cancel"),
        ];
        let parse = |values: &[(u16, Value)]| -> std::result::Result<Supply, String> {
            let pattern = hex::exact(values[0].1.text())?;
            if pattern.is_empty() {
                return Err("Write at least one byte".into());
            }
            let length = match values[1].1.text() {
                "" => pattern.len() as u64,
                typed => jump::number(&typed.to_ascii_lowercase())
                    .map_err(|_| "How many bytes? 1234 or 0x4D2")?,
            };
            if length == 0 || length > tuning::get().most_filled {
                return Err(format!(
                    "From 1 byte to {}",
                    text::length(tuning::get().most_filled)
                ));
            }
            Ok(Supply::Fill(pattern, length))
        };
        let pattern = self.tools.pattern.borrow().clone();
        let pattern = if pattern.is_empty() {
            "00".into()
        } else {
            pattern
        };
        let length = if selected > 0 {
            selected.to_string()
        } else {
            String::new()
        };
        let mut values = vec![
            (PATTERN, Value::Text(pattern)),
            (LENGTH, Value::Text(length)),
        ];
        let test = |values: &[(u16, Value)]| parse(values).map(|_| ());
        let title = "Fill with Bytes";
        if dialog::ask(self.hwnd, title, [240, 104], &controls, &mut values, &test) {
            self.tools.pattern.replace(values[0].1.text().into());
            if let Ok(supply) = parse(&values) {
                self.start_job(Job::Op(Arc::new(Op::Put(supply, over)), false));
            }
        }
    }

    fn insert_file(&self) {
        let Some(path) = file_dialog::ask_files(self.hwnd).into_iter().next() else {
            return;
        };
        let Some(editor) = self.editor() else { return };
        let over = {
            let editor = editor.borrow();
            if editor.many() {
                drop(editor);
                return self.note("Select one part of the file first");
            }
            editor.focus() == View::Hex && editor.overwrite()
        };
        self.start_job(Job::Op(Arc::new(Op::Put(Supply::File(path), over)), false));
    }

    // Bookmarks and ranges.

    fn name_mark(&self, editor: &Rc<RefCell<Editor>>) {
        const NAME: u16 = 100;
        let (place, name) = {
            let editor = editor.borrow();
            let place = editor.mark_target();
            (place, editor.mark_name(place).to_string())
        };
        let (at, len) = place;
        let offset = text::group_digits(at);
        let what = if len > 0 {
            format!("{} from offset {offset} (0x{at:X})", many(len, "byte"))
        } else {
            format!("Bookmark at offset {offset} (0x{at:X})")
        };
        let controls = [
            control(Kind::Label, 0, [8, 8, 224, 10], &what),
            control(Kind::Label, 0, [8, 24, 30, 10], "&Name:"),
            control(Kind::Edit, NAME, [40, 22, 192, 13], ""),
            control(Kind::Default, IDOK.0 as u16, [126, 44, 50, 14], "OK"),
            control(Kind::Button, IDCANCEL.0 as u16, [182, 44, 50, 14], "Cancel"),
        ];
        let mut values = vec![(NAME, Value::Text(name))];
        let title = if len > 0 {
            "Name Selection"
        } else {
            "Name Bookmark"
        };
        let test = |_: &[(u16, Value)]| Ok(());
        if dialog::ask(self.hwnd, title, [240, 64], &controls, &mut values, &test) {
            editor.borrow_mut().set_mark(place, values[0].1.text());
            self.on_changed();
        }
    }

    fn show_marks(&self) {
        if self.tools.marks.get().is_none() {
            let columns = [("Name", 160), ("File offset", 200), ("Length", 100)];
            let title = "Bookmarks and Ranges (Del removes one)";
            let panel = self.panel(Which::Marks, title, (480, 300), &columns);
            self.tools.marks.set(panel);
        }
        if let Some(panel) = self.tools.marks.get() {
            self.refresh_marks(panel);
            panel.show(true);
        }
    }

    fn refresh_marks(&self, panel: Panel) {
        let now = self.active_id().zip(self.editor());
        let now = now.map(|(id, editor)| (id, editor.borrow().marks().to_vec()));
        if *self.tools.marked.borrow() == now {
            return;
        }
        let rows = now.iter().flat_map(|(_, marks)| marks).map(|mark| {
            let place = format!("{} (0x{:X})", text::group_digits(mark.at), mark.at);
            let len = if mark.len > 0 {
                text::group_digits(mark.len)
            } else {
                String::new()
            };
            vec![mark.name.to_string(), place, len]
        });
        panel.update(rows.collect());
        self.tools.marked.replace(now);
    }

    /// A row of one of these panels was chosen. `false` when it is another.
    pub(super) fn tool_chosen(&self, which: usize, row: usize) -> bool {
        let is = |panel: Which| which & !DELETED == panel as usize;
        let delete = which & DELETED != 0;
        if is(Which::Marks) {
            // The list may be of another tab by now.
            let listed = self.tools.marked.borrow().as_ref().map(|(id, _)| *id);
            let (Some(editor), true) = (self.editor(), listed == self.active_id()) else {
                return true;
            };
            if delete {
                editor.borrow_mut().remove_mark(row);
            } else {
                let mark = editor.borrow().marks().get(row).cloned();
                let Some(mark) = mark else { return true };
                editor.borrow_mut().show_range(mark.at..mark.at + mark.len);
                self.bring_up();
            }
            self.on_changed();
        } else if is(Which::Differences) && !delete {
            self.show_difference(row);
        } else if is(Which::Sums) && !delete {
            let value = self.tools.listed.borrow().get(row).cloned();
            if let Some((name, value)) = value {
                match clipboard::set_text(self.hwnd, &value) {
                    Ok(()) => self.note(&format!("{name} copied")),
                    Err(error) => self.note(&format!("Not copied: {}", error.message())),
                }
            }
        }
        delete || is(Which::Marks) || is(Which::Differences) || is(Which::Sums) || is(Which::Values)
    }

    fn bring_up(&self) {
        // SAFETY: our own live window.
        let _ = unsafe { SetForegroundWindow(self.hwnd) };
        self.focus();
    }

    // Checksums.

    fn sums(&self, editor: &Rc<RefCell<Editor>>) {
        let (snapshot, range, part) = {
            let editor = editor.borrow();
            let (range, all) = (editor.selection(), 0..editor.len());
            if editor.many() {
                drop(editor);
                return self.note("Select one part of the file first");
            }
            let part = !range.is_empty() && range != all;
            (editor.snapshot(), if part { range } else { all }, part)
        };
        let mut name = self.title();
        if part {
            let last = range.end - 1;
            name += &format!(", offsets 0x{:X} to 0x{last:X}", range.start);
        }
        self.start_tool("Summing", range.end - range.start, move |progress| {
            Done::Sums(name, sums::sums(&snapshot, range, progress).map_err(why))
        });
    }

    fn show_sums(&self, name: &str, sums: Sums) {
        if self.tools.sums.get().is_none() {
            let columns = [("Kind", 80), ("Value (Enter copies it)", 460)];
            let panel = self.panel(Which::Sums, "Checksums", (570, 170), &columns);
            self.tools.sums.set(panel);
        }
        let Some(panel) = self.tools.sums.get() else {
            return;
        };
        panel.set_title(&format!("Checksums of {name}"));
        let rows = sums
            .iter()
            .map(|(name, value)| vec![name.to_string(), value.clone()]);
        panel.set(Rows::Some(rows.collect()));
        self.tools.listed.replace(sums);
        panel.show(true);
    }

    // Comparing.

    /// Asks with what to compare: another tab, or a file.
    fn compare(&self, editor: &Rc<RefCell<Editor>>) {
        let Some(id) = self.active_id() else { return };
        let others: Vec<(TabId, String)> = {
            let (tabs, editors) = (self.tabs.borrow(), self.editors.borrow());
            let others = tabs
                .all()
                .iter()
                .filter(|tab| tab.id != id && editors.contains_key(&tab.id));
            others
                .map(|tab| (tab.id, tab.title()))
                .take(tuning::get().compare_tabs)
                .collect()
        };
        let chosen = if others.is_empty() {
            1
        } else {
            // SAFETY: a menu of its own that is destroyed again; the texts are
            // copied. No borrow is held while it is open.
            unsafe {
                let Ok(list) = CreatePopupMenu() else { return };
                for (id, (_, name)) in (2..).zip(&others) {
                    let name = HSTRING::from(name.replace('&', "&&"));
                    let _ = AppendMenuW(list, MF_STRING, id, &name);
                }
                let _ = AppendMenuW(list, MF_SEPARATOR, 0, None);
                let _ = AppendMenuW(list, MF_STRING, 1, w!("Another &File…"));
                let mut at = POINT::default();
                let _ = GetCursorPos(&mut at);
                let id = TrackPopupMenu(list, TPM_RETURNCMD, at.x, at.y, None, self.hwnd, None);
                let _ = DestroyMenu(list);
                id.0 as usize
            }
        };
        let (names, lens) = {
            let editor = editor.borrow();
            (self.title(), editor.len())
        };
        let one = editor.borrow().snapshot();
        let revision = editor.borrow().revision();
        let mut compared = Compared {
            tabs: [Some(id), None],
            names: [names, String::new()],
            revisions: [revision, 0],
            lens: [lens, 0],
        };
        let two: Arc<dyn Source> = match chosen {
            0 => return,
            1 => {
                let Some(path) = file_dialog::ask_files(self.hwnd).into_iter().next() else {
                    return;
                };
                let name = path.file_name().unwrap_or_default();
                compared.names[1] = name.to_string_lossy().into_owned();
                match FileSource::open_with(&path, FILES.identify) {
                    Ok(source) => Arc::new(source),
                    Err(error) => {
                        return self.say(&format!("{} cannot be read: {error}", path.display()));
                    }
                }
            }
            chosen => {
                let Some((other, name)) = others.get(chosen - 2).cloned() else {
                    return;
                };
                let editor = self.editors.borrow().get(&other).cloned();
                let Some(editor) = editor else { return };
                let editor = editor.borrow();
                (compared.tabs[1], compared.names[1]) = (Some(other), name);
                compared.revisions[1] = editor.revision();
                Arc::new(editor.snapshot())
            }
        };
        compared.lens[1] = two.len();
        let total = lens.min(compared.lens[1]);
        let started = self.start_tool("Comparing", total, move |progress| {
            let found = compare::compare(&one, &*two, tuning::get().most_listed, progress);
            Done::Compared(found.map_err(why))
        });
        if started {
            self.tools.comparing.replace(Some(compared));
        }
    }

    fn on_compared(&self, found: Differences) {
        let Some(compared) = self.tools.comparing.take() else {
            return;
        };
        let [one, two] = &compared.names;
        let result = if found.count == 0 {
            format!("the same {}", many(found.common, "byte"))
        } else {
            let (count, bytes) = (many(found.count, "difference"), many(found.bytes, "byte"));
            let listed = if found.count > found.ranges.len() as u64 {
                format!(
                    ", the first {} are listed",
                    text::group_digits(tuning::get().most_listed as u64)
                )
            } else {
                String::new()
            };
            format!("{count}, {bytes}{listed}")
        };
        let title = format!("{one} and {two}: {result}");
        let [here, there] = compared.lens;
        let longer = if here > there { one } else { two };
        let rows = found.ranges.iter().map(|range| {
            let place = format!("{} (0x{:X})", text::group_digits(range.start), range.start);
            let more = if range.start >= found.common {
                format!(", only in {longer}")
            } else {
                String::new()
            };
            vec![
                place,
                format!("{}{more}", many(range.end - range.start, "byte")),
            ]
        });
        if let Some(panel) = self.differences() {
            panel.set(Rows::Some(rows.collect()));
            panel.set_title(&title);
            panel.show(false);
        }
        self.tools.compared.replace(Some((compared, found)));
        self.note(&title);
    }

    fn differences(&self) -> Option<Panel> {
        if self.tools.differences.get().is_none() {
            let columns = [("File offset", 220), ("Length", 220)];
            let panel = self.panel(Which::Differences, "Differences", (470, 300), &columns);
            self.tools.differences.set(panel);
        }
        self.tools.differences.get()
    }

    pub(super) fn show_differences(&self) {
        if let Some(panel) = self.differences() {
            panel.show(true);
        }
    }

    fn next_difference(&self, editor: &Rc<RefCell<Editor>>, back: bool) {
        let at = editor.borrow().selection();
        let found = {
            let compared = self.tools.compared.borrow();
            let ranges = compared.as_ref().map(|(_, found)| &found.ranges[..]);
            let ranges = ranges.unwrap_or_default();
            // A caret right before a range is not in it yet.
            let on = |range: &Range<u64>| match at.is_empty() {
                true => range.start < at.start,
                false => range.start <= at.start,
            };
            let place = if back {
                let before = ranges.partition_point(|range| range.start < at.start);
                before.checked_sub(1).or(ranges.len().checked_sub(1))
            } else {
                let next = ranges.partition_point(on);
                Some(if next < ranges.len() { next } else { 0 })
            };
            let wrapped = place.is_some_and(|place| match back {
                true => ranges
                    .get(place)
                    .is_some_and(|range| range.start >= at.start),
                false => ranges.get(place).is_some_and(on),
            });
            place
                .filter(|&place| place < ranges.len())
                .map(|place| (place, wrapped))
        };
        let Some((place, wrapped)) = found else {
            return self.note("There are no differences; Tools > Compare with looks for them");
        };
        self.show_difference(place);
        if wrapped {
            self.note(if back {
                "Went on at the end"
            } else {
                "Went on at the start"
            });
        }
        if let Some(panel) = self.tools.differences.get() {
            panel.choose(place);
        }
    }

    /// Selects a difference in both tabs, and shows one of them.
    fn show_difference(&self, row: usize) {
        let (tabs, revisions, range) = {
            let compared = self.tools.compared.borrow();
            let Some((compared, found)) = &*compared else {
                return;
            };
            let Some(range) = found.ranges.get(row) else {
                return;
            };
            (compared.tabs, compared.revisions, range.clone())
        };
        let active = self.active_id();
        let there = |id: &TabId| self.editors.borrow().contains_key(id);
        let open: Vec<TabId> = tabs.into_iter().flatten().filter(there).collect();
        let Some(&first) = open.first() else {
            return self.note("The files that were compared are closed");
        };
        if !active.is_some_and(|id| open.contains(&id)) {
            let index = self
                .tabs
                .borrow()
                .all()
                .iter()
                .position(|tab| tab.id == first);
            let Some(index) = index else { return };
            self.tabs.borrow_mut().activate(index);
            self.refresh();
        }
        for (id, revision) in tabs.into_iter().zip(revisions) {
            let editor = id.and_then(|id| self.editors.borrow().get(&id).cloned());
            let Some(editor) = editor else { continue };
            let mut editor = editor.borrow_mut();
            editor.show_range(range.clone());
            if editor.revision() != revision {
                editor.tell("This was edited after it was compared; compare again");
            }
        }
        self.bring_up();
        self.on_changed();
    }
}
