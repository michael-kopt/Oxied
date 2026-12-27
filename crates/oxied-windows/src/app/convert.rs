//! The Encoding menu: reading the bytes in another way, and writing them in
//! another encoding or with other line breaks after the user saw what that
//! does.

use std::io;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::thread;

use oxied_core::convert::{self, Plan, Preview, Rewrite};
use oxied_core::editor::{Editor, Input, View};
use oxied_core::encoding::{self, Encoding, GROUPS};
use oxied_core::source::Progress;
use oxied_core::tabs::{Tab, TabId};
use oxied_core::{metrics, text};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CheckMenuItem, CheckMenuRadioItem, CreatePopupMenu, EnableMenuItem, GetMenu,
    HMENU, MF_BYCOMMAND, MF_CHECKED, MF_ENABLED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING,
    MF_UNCHECKED, ModifyMenuW,
};
use windows::core::{HSTRING, PCWSTR, Result};

use super::{App, WM_APP_CONVERTED, post};
use crate::files;

const COUNT: u16 = Encoding::ALL.len() as u16;
/// Reading as one of the encodings, with a number for each.
const READ: u16 = 200;
/// The same for those with a byte-order mark, and for ANSI.
const READ_ANSI: u16 = 190;
const READ_MARKED: u16 = 191;
/// The set that is chosen now is what ANSI means.
const SET_ANSI: u16 = 199;
const WRITE: u16 = 300;
const WRITE_ANSI: u16 = 290;
const WRITE_MARKED: u16 = 291;
const BREAKS: u16 = 380;
const FINAL_LINE: u16 = 390;

/// Those with a byte-order mark, in the order of the menu.
const MARKED: [Encoding; 3] = [Encoding::Utf8, Encoding::Utf16Be, Encoding::Utf16Le];
const LINE_BREAKS: [(&str, &str, &str); 3] = [
    ("\r\n", "CR LF", "&Windows (CR LF)"),
    ("\n", "LF", "&Unix, macOS (LF)"),
    ("\r", "CR", "Old &Macintosh (CR)"),
];

/// What the menu depends on, so that it is only touched when that changes.
#[derive(PartialEq)]
pub struct Shown {
    ansi: Encoding,
    final_newline: bool,
    text: Option<(Encoding, bool, Option<&'static str>)>,
}

/// A conversion that a thread works on.
pub struct Converting {
    id: TabId,
    progress: Arc<Progress>,
    /// Bytes to read.
    total: u64,
}

/// What that thread found out or did.
pub struct Converted {
    id: TabId,
    plan: Plan,
    revision: u64,
    /// Tells it from others for the same tab.
    progress: Arc<Progress>,
    step: Step,
}

enum Step {
    Seen(io::Result<Preview>),
    Done(io::Result<Rewrite>),
}

fn ansi_label(convert: bool) -> String {
    let label = encoding::ansi().label();
    match convert {
        true => format!("Convert to &ANSI ({label})"),
        false => format!("&ANSI ({label})"),
    }
}

/// The page that settings name, or that of the system.
pub fn choose_ansi(page: Option<u32>) {
    let known = |page| Encoding::of_page(page).filter(|e| !e.is_unicode());
    let chosen = page.and_then(known);
    if let Some(encoding) = chosen.or_else(|| files::ansi_page().and_then(known)) {
        encoding::set_ansi(encoding);
    }
}

pub fn menu() -> Result<HMENU> {
    let add = |menu: HMENU, id: u16, label: &str| -> Result<()> {
        let label = HSTRING::from(label);
        // SAFETY: a live menu; the text is copied.
        unsafe { AppendMenuW(menu, MF_STRING, usize::from(id), PCWSTR(label.as_ptr())) }
    };
    // SAFETY: a submenu belongs to its parent after this.
    let sub = |menu: HMENU, child: HMENU, label: &str| unsafe {
        let label = HSTRING::from(label);
        AppendMenuW(menu, MF_POPUP, child.0 as usize, PCWSTR(label.as_ptr()))
    };
    // SAFETY: plain creation.
    let new = || unsafe { CreatePopupMenu() };
    // SAFETY: a live menu.
    let line = |menu| unsafe { AppendMenuW(menu, MF_SEPARATOR, 0, None) };
    let sets = |menu: HMENU, first: u16| -> Result<()> {
        for (name, all) in &GROUPS {
            let group = new()?;
            for encoding in *all {
                add(group, first + *encoding as u16, encoding.label())?;
            }
            sub(menu, group, name)?;
        }
        Ok(())
    };
    let menu = new()?;
    add(menu, READ_ANSI, &ansi_label(false))?;
    add(menu, READ + Encoding::Utf8 as u16, "&UTF-8")?;
    for (id, encoding) in (READ_MARKED..).zip(MARKED) {
        add(menu, id, &encoding.name(true))?;
    }
    for encoding in [Encoding::Utf16Be, Encoding::Utf16Le] {
        add(menu, READ + encoding as u16, encoding.label())?;
    }
    let all = new()?;
    sets(all, READ)?;
    line(all)?;
    add(all, SET_ANSI, "&Use the Current One as ANSI")?;
    sub(menu, all, "&Character Sets")?;
    line(menu)?;
    add(menu, WRITE_ANSI, &ansi_label(true))?;
    add(menu, WRITE + Encoding::Utf8 as u16, "Convert to UTF-&8")?;
    for (id, encoding) in (WRITE_MARKED..).zip(MARKED) {
        add(menu, id, &format!("Convert to {}", encoding.name(true)))?;
    }
    let other = new()?;
    for encoding in [Encoding::Utf16Be, Encoding::Utf16Le] {
        add(other, WRITE + encoding as u16, encoding.label())?;
    }
    line(other)?;
    sets(other, WRITE)?;
    sub(menu, other, "Convert to &Other")?;
    line(menu)?;
    let breaks = new()?;
    for (id, (_, _, label)) in (BREAKS..).zip(LINE_BREAKS) {
        add(breaks, id, label)?;
    }
    sub(menu, breaks, "Convert &Line Endings")?;
    add(menu, FINAL_LINE, "&End with a Line Break When Saving")?;
    Ok(menu)
}

/// The name for the status bar.
pub fn name(editor: &Editor) -> String {
    let name = editor.encoding().name(editor.marked());
    let guess = if editor.unsure() { " (guess)" } else { "" };
    name + guess
}

/// Whether a command of this menu changes the content.
pub fn edits(command: u16) -> bool {
    (WRITE_ANSI..BREAKS + 3).contains(&command)
}

impl App {
    /// Whether the command was one of this menu.
    pub(super) fn on_encoding(&self, id: u16) -> bool {
        let plain = |first: u16| Some((Encoding::ALL[usize::from(id - first)], false));
        let marked = |first: u16| Some((MARKED[usize::from(id - first)], true));
        let read = match id {
            READ_ANSI => Some((encoding::ansi(), false)),
            _ if (READ_MARKED..READ_MARKED + 3).contains(&id) => marked(READ_MARKED),
            _ if (READ..READ + COUNT).contains(&id) => plain(READ),
            _ => None,
        };
        if let Some((encoding, mark)) = read {
            self.reopen(encoding, mark);
            return true;
        }
        let write = match id {
            WRITE_ANSI => Some((encoding::ansi(), false)),
            _ if (WRITE_MARKED..WRITE_MARKED + 3).contains(&id) => marked(WRITE_MARKED),
            _ if (WRITE..WRITE + COUNT).contains(&id) => plain(WRITE),
            _ => None,
        };
        if let Some((to, mark)) = write {
            self.convert(|editor| Plan {
                from: editor.encoding(),
                to,
                mark,
                breaks: None,
            });
            return true;
        }
        match id {
            SET_ANSI => {
                if let Some(editor) = self.editor() {
                    self.use_as_ansi(editor.borrow().encoding());
                }
                self.refresh_menu();
            }
            FINAL_LINE => {
                let on = !self.settings.borrow().final_newline;
                self.settings.borrow_mut().final_newline = on;
                self.save_settings();
                self.refresh_menu();
            }
            _ if (BREAKS..BREAKS + 3).contains(&id) => {
                let breaks = Some(LINE_BREAKS[usize::from(id - BREAKS)].0);
                self.convert(|editor| Plan {
                    from: editor.encoding(),
                    to: editor.encoding(),
                    mark: editor.marked(),
                    breaks,
                });
            }
            _ => return false,
        }
        true
    }

    fn reopen(&self, encoding: Encoding, mark: bool) {
        self.change(|editor| {
            editor.set_encoding(encoding);
            // The bytes say whether there is a mark, not the menu.
            let name = encoding.label();
            if mark && !editor.marked() {
                editor.tell(&format!("There is no byte-order mark. Read as {name}"));
            } else if !mark && editor.marked() {
                editor.tell("There is a byte-order mark. Converting can remove it");
            }
        });
        self.refresh_status();
    }

    fn use_as_ansi(&self, encoding: Encoding) {
        if encoding.is_unicode() {
            return;
        }
        encoding::set_ansi(encoding);
        self.settings.borrow_mut().ansi = Some(encoding.page());
        self.save_settings();
        // SAFETY: the menu of our own window; the texts are copied.
        unsafe {
            let bar = GetMenu(self.hwnd);
            for (id, convert) in [(READ_ANSI, false), (WRITE_ANSI, true)] {
                let label = HSTRING::from(ansi_label(convert));
                let (flags, new) = (MF_BYCOMMAND | MF_STRING, usize::from(id));
                let _ = ModifyMenuW(bar, u32::from(id), flags, new, &label);
            }
        }
    }

    pub(super) fn refresh_encodings(&self, editor: Option<&Editor>) {
        let shown = Shown {
            ansi: encoding::ansi(),
            final_newline: self.settings.borrow().final_newline,
            text: editor.map(|e| (e.encoding(), e.marked(), e.line_ends())),
        };
        if self.encodings.borrow().as_ref() == Some(&shown) {
            return;
        }
        self.encodings.replace(Some(shown));
        let reads = (READ_ANSI..READ_MARKED + 3).chain(READ..READ + COUNT);
        let writes = (WRITE_ANSI..WRITE_MARKED + 3).chain(WRITE..WRITE + COUNT);
        let state = |on: bool| if on { MF_CHECKED } else { MF_UNCHECKED };
        // SAFETY: changes the menu of our own window.
        unsafe {
            let bar = GetMenu(self.hwnd);
            let enable = |id: u16, on: bool| {
                let on = if on { MF_ENABLED } else { MF_GRAYED };
                let _ = EnableMenuItem(bar, u32::from(id), MF_BYCOMMAND | on);
            };
            let uncheck = |id: u16| {
                CheckMenuItem(bar, u32::from(id), (MF_BYCOMMAND | state(false)).0);
            };
            let radio = |id: u16| {
                let id = u32::from(id);
                let _ = CheckMenuRadioItem(bar, id, id, id, MF_BYCOMMAND.0);
            };
            for id in reads.clone().chain(writes).chain(BREAKS..BREAKS + 3) {
                enable(id, editor.is_some());
            }
            for id in reads.chain(BREAKS..BREAKS + 3) {
                uncheck(id);
            }
            let last = self.settings.borrow().final_newline;
            CheckMenuItem(bar, u32::from(FINAL_LINE), (MF_BYCOMMAND | state(last)).0);
            enable(
                SET_ANSI,
                editor.is_some_and(|e| {
                    !e.encoding().is_unicode() && e.encoding() != encoding::ansi()
                }),
            );
            let Some(editor) = editor else { return };
            let encoding = editor.encoding();
            let place = MARKED.iter().position(|&e| e == encoding);
            match place.filter(|_| editor.marked()) {
                Some(place) => radio(READ_MARKED + place as u16),
                None => radio(READ + encoding as u16),
            }
            if encoding == encoding::ansi() {
                radio(READ_ANSI);
            }
            let ends = editor.line_ends();
            if let Some(at) = LINE_BREAKS.iter().position(|b| Some(b.1) == ends) {
                radio(BREAKS + at as u16);
            }
        }
    }

    /// The state of a conversion, for the status bar.
    pub(super) fn conversion(&self, id: TabId) -> Option<String> {
        let now = self.converting.borrow();
        let now = now.as_ref().filter(|now| now.id == id)?;
        let done = u128::from(now.progress.done.load(Ordering::Relaxed));
        let percent = done * 100 / u128::from(now.total.max(1));
        Some(format!("Converting {} %", percent.min(100)))
    }

    /// Stops what is done for a tab that goes.
    pub(super) fn stop_converting(&self, id: TabId) {
        let mut now = self.converting.borrow_mut();
        if let Some(now) = now.take_if(|now| now.id == id) {
            now.progress.cancel.store(true, Ordering::Relaxed);
        }
    }

    fn convert(&self, plan: impl FnOnce(&Editor) -> Plan) {
        let (Some(id), Some(editor)) = (self.active_id(), self.editor()) else {
            return;
        };
        let busy = self.converting.borrow().as_ref().map(|now| now.id);
        if let Some(busy) = busy {
            // Nothing was changed yet, so this needs no question.
            self.stop_converting(busy);
            editor.borrow_mut().tell("The conversion was stopped");
            self.refresh_status();
            return;
        }
        let plan = plan(&editor.borrow());
        self.work_on(id, plan, None);
    }

    /// Looks at everything first, and converts it when that is `seen`.
    fn work_on(&self, id: TabId, plan: Plan, seen: Option<Preview>) {
        let Some(editor) = self.editors.borrow().get(&id).cloned() else {
            return;
        };
        let progress = Arc::new(Progress::default());
        let (snapshot, revision, places, total) = {
            let editor = editor.borrow();
            let snapshot = editor.snapshot();
            (snapshot, editor.revision(), editor.places(), editor.len())
        };
        let (main, theirs) = (self.hwnd.0 as usize, progress.clone());
        let work = move || {
            let step = match seen {
                None => Step::Seen(convert::preview(&snapshot, &plan, &theirs)),
                Some(seen) => Step::Done(convert::rewrite(
                    &snapshot, revision, plan, &seen, &places, &theirs,
                )),
            };
            let converted = Converted {
                id,
                plan,
                revision,
                progress: theirs,
                step,
            };
            post(main, WM_APP_CONVERTED, converted);
        };
        match thread::Builder::new().name("convert".into()).spawn(work) {
            Ok(_) => {
                *self.converting.borrow_mut() = Some(Converting {
                    id,
                    progress,
                    total,
                });
            }
            Err(error) => self.say(&format!("Not converted: {error}")),
        }
        self.refresh_status();
    }

    /// Whether it is to be converted, after what was seen.
    fn agreed(&self, id: TabId, plan: &Plan, seen: &Preview) -> bool {
        let name = self.tabs.borrow().get(id).map(Tab::title);
        let name = name.unwrap_or_default();
        let to = plan.to.name(plan.mark);
        let count = seen.invalid + seen.lacking;
        if count > 0 {
            let lines = seen.first.iter().map(|problem| {
                let at = text::group_digits(problem.offset);
                let bytes = problem.bytes.iter().map(|b| format!("{b:02X}"));
                let bytes = bytes.collect::<Vec<_>>().join(" ");
                let offset = problem.offset;
                match problem.lacks {
                    Some(c) => {
                        let code = u32::from(c);
                        format!("Offset {at} (0x{offset:X}): {c}  U+{code:04X}, not in {to}\n")
                    }
                    None => format!("Offset {at} (0x{offset:X}): {bytes}, no character\n"),
                }
            });
            let mut list: String = lines.collect();
            if count > seen.first.len() as u64 {
                list += "…\n";
            }
            self.say(&format!(
                "{name} was not converted to {to}, because nothing is replaced without your \
                 knowledge.\n\n{} characters are not in {to}, and {} bytes are no characters of \
                 {}:\n\n{list}\nSearch > Go to finds an offset.",
                text::group_digits(seen.lacking),
                text::group_digits(seen.invalid),
                plan.from.label()
            ));
            return false;
        }
        if !seen.changed && !seen.marked {
            if let Some(editor) = self.editors.borrow().get(&id) {
                let mut editor = editor.borrow_mut();
                if plan.breaks.is_some() {
                    editor.tell("All line endings are like this already");
                } else if plan.from == plan.to {
                    editor.tell(&format!("It is {to} already"));
                } else {
                    editor.set_encoding(plan.to);
                    editor.tell(&format!("All bytes stay the same in {to}"));
                }
            }
            return false;
        }
        // The new content, and once more in what is kept for a crash.
        let copies = if self.recorder.is_some() { 2 } else { 1 };
        let needed = if seen.changed { seen.len * copies } else { 0 };
        let room = files::private_room();
        if let Some(room) = room.filter(|room| needed > *room) {
            self.say(&format!(
                "{name} was not converted: that needs {} for the time until it is closed, and \
                 {} are free.",
                text::length(needed),
                text::length(room)
            ));
            return false;
        }
        plan.breaks.is_some()
            || self.ask(&format!(
                "Convert {name} from {} to {to}?\n\nEvery character can be converted. It will \
                 have {}. Undo brings the old bytes back, and the file stays as it is until you \
                 save.",
                plan.from.label(),
                text::length(seen.len)
            ))
    }

    /// Goes on with a conversion that had to wait for a question.
    pub(super) fn resume_converting(&self) {
        let waiting = self.converted.borrow_mut().take();
        if let Some(converted) = waiting {
            self.on_converted(converted);
        }
    }

    pub(super) fn on_converted(&self, converted: Converted) {
        // Another question or dialog is open: one after the other.
        // SAFETY: only asks for the state of our own window.
        if !unsafe { IsWindowEnabled(self.hwnd) }.as_bool() {
            self.converted.replace(Some(converted));
            return;
        }
        let Converted {
            id,
            plan,
            revision,
            progress,
            step,
        } = converted;
        // Without this it was stopped, or its tab is gone.
        let ours = self
            .converting
            .borrow_mut()
            .take_if(|now| Arc::ptr_eq(&now.progress, &progress));
        let editor = self.editors.borrow().get(&id).cloned();
        let (Some(_), Some(editor)) = (ours, editor) else {
            return self.refresh_status();
        };
        self.refresh_status();
        let failed = |error: io::Error| self.say(&format!("Nothing was converted: {error}."));
        match step {
            Step::Seen(Ok(seen)) => {
                if self.agreed(id, &plan, &seen) {
                    if editor.borrow().revision() == revision {
                        return self.work_on(id, plan, Some(seen));
                    }
                    let why = "Not converted: the content changed meanwhile";
                    editor.borrow_mut().tell(why);
                }
            }
            Step::Done(Ok(rewrite)) => {
                metrics::log(format_args!("converted len={}", rewrite.range.end));
                let input = Input::Convert(Arc::new(rewrite));
                editor.borrow_mut().input(View::Text, input);
                self.note_session();
            }
            Step::Seen(Err(error)) | Step::Done(Err(error)) => failed(error),
        }
        self.on_changed();
        self.refresh_menu();
    }
}
