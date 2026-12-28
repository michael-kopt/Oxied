//! The commands of the Edit menu that need more than the editor.

use std::collections::VecDeque;

use oxied_core::editor::{Clip, Job};
use oxied_core::find::Finder;
use oxied_core::languages::{LANGUAGES, sample_name};
use oxied_core::ops::{Case, Comment, Fill, Op, Sort, Style, Trim};
use oxied_core::tool::{self, Tool};
use oxied_core::tuning;
use windows::Win32::Foundation::{POINT, SYSTEMTIME};
use windows::Win32::Globalization::{
    DATE_LONGDATE, DATE_SHORTDATE, ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx, GetTimeFormatEx,
    TIME_FORMAT_FLAGS, TIME_NOSECONDS,
};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyMenu, GetCaretPos, IDCANCEL, IDOK, TPM_RETURNCMD, TrackPopupMenu,
};

use super::menu::*;
use super::*;
use crate::dialog::{self, Kind, MESSAGE, Value, control};
use crate::panel::{Panel, Rows, Which};

/// What was copied, the latest first.
#[derive(Default)]
pub struct History {
    clips: VecDeque<(Clip, usize)>,
}

impl History {
    fn add(&mut self, clip: Clip) {
        let size = |clip: &Clip| {
            let bytes = clip.bytes.as_ref().map_or(0, |(bytes, _)| bytes.len());
            bytes + clip.text.as_ref().map_or(0, |text| text.len())
        };
        let new = size(&clip);
        if new > tuning::get().history / 4 {
            return;
        }
        self.clips.retain(|(old, _)| *old != clip);
        self.clips.push_front((clip, new));
        let total =
            |clips: &VecDeque<(Clip, usize)>| clips.iter().map(|clip| clip.1).sum::<usize>();
        while self.clips.len() > tuning::get().history_items
            || total(&self.clips) > tuning::get().history
        {
            self.clips.pop_back();
        }
    }

    fn rows(&self) -> Vec<Vec<String>> {
        let line = |clip: &Clip| {
            let text = clip.text.as_deref().unwrap_or_default();
            let line: String = text.chars().take(200).collect();
            line.replace(['\r', '\n', '\t'], " ")
        };
        self.clips
            .iter()
            .map(|(clip, _)| vec![line(clip)])
            .collect()
    }
}

/// The characters of the panel: all of the first plane but the surrogates
/// and those that control something.
fn character(row: usize) -> char {
    let code = row as u32 + 0x20;
    let code = if code >= 0x7F { code + 0x21 } else { code };
    let code = if code >= 0xD800 { code + 0x800 } else { code };
    char::from_u32(code).unwrap_or(' ')
}

const CHARACTER_ROWS: usize = 0x10000 - 0x20 - 0x21 - 0x800;

fn character_row(row: usize) -> Vec<String> {
    let c = character(row);
    let code = u32::from(c);
    vec![c.to_string(), format!("{code:04X}"), code.to_string()]
}

/// The usual kind and the one for addresses, with or without `=`.
fn base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut bits, mut count) = (0u32, 0);
    let digits: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    let ends = digits.iter().rev().take_while(|c| **c == '=').count();
    if ends > 2 || (ends > 0 && !digits.len().is_multiple_of(4)) {
        return None;
    }
    let digits = &digits[..digits.len() - ends];
    if digits.is_empty() || digits.len() % 4 == 1 {
        return None;
    }
    for c in digits {
        let value = match c {
            'A'..='Z' => *c as u32 - 65,
            'a'..='z' => *c as u32 - 71,
            '0'..='9' => *c as u32 + 4,
            '+' | '-' => 62,
            '/' | '_' => 63,
            _ => return None,
        };
        bits = bits << 6 | value;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    Some(out)
}

/// The time now, in the way of the user's region or as in ISO 8601.
fn now(id: u16) -> String {
    // SAFETY: no preconditions; the buffers have the stated lengths.
    unsafe {
        let time: SYSTEMTIME = GetLocalTime();
        if id == DATE_ISO {
            return format!(
                "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
                time.wYear, time.wMonth, time.wDay, time.wHour, time.wMinute, time.wSecond
            );
        }
        let form = if id == DATE_LONG {
            DATE_LONGDATE
        } else {
            DATE_SHORTDATE
        };
        let flags: ENUM_DATE_FORMATS_FLAGS = form;
        let (mut date, mut clock) = ([0; 128], [0; 128]);
        let date_len = GetDateFormatEx(None, flags, Some(&time), None, Some(&mut date), None);
        let clock_len = GetTimeFormatEx(
            None,
            TIME_FORMAT_FLAGS(TIME_NOSECONDS.0),
            Some(&time),
            None,
            Some(&mut clock),
        );
        let text = |buffer: &[u16], len: i32| {
            String::from_utf16_lossy(&buffer[..(len.max(1) - 1) as usize])
        };
        format!("{} {}", text(&clock, clock_len), text(&date, date_len))
    }
}

/// The command as an operation of the core.
fn operation(id: u16, language: usize) -> std::result::Result<Option<Op>, String> {
    let language = &LANGUAGES[language.min(LANGUAGES.len() - 1)];
    let line = || {
        language.line.ok_or_else(|| {
            format!(
                "{} has no line comments; see the Language menu",
                language.name
            )
        })
    };
    let block = || {
        language.block.ok_or_else(|| {
            format!(
                "{} has no block comments; see the Language menu",
                language.name
            )
        })
    };
    let cases = [
        Case::Upper,
        Case::Lower,
        Case::Title,
        Case::Sentence,
        Case::Invert,
    ];
    let sorts = [
        Sort::Text,
        Sort::Letters,
        Sort::Integers,
        Sort::Decimals,
        Sort::Length,
    ];
    Ok(Some(match id {
        INDENT => Op::Indent,
        OUTDENT => Op::Outdent,
        _ if (CASES..CASES + 5).contains(&id) => Op::Case(cases[usize::from(id - CASES)]),
        _ if (SORTS..SORTS + 10).contains(&id) => {
            let place = usize::from(id - SORTS);
            Op::Sort(sorts[place / 2], place % 2 == 1)
        }
        DUPLICATE => Op::Duplicate,
        DELETE_LINES => Op::DeleteLines,
        MOVE_UP => Op::MoveUp,
        MOVE_DOWN => Op::MoveDown,
        JOIN => Op::Join,
        REVERSE => Op::Reverse,
        UNIQUE | UNIQUE_NEAR => Op::Unique(id == UNIQUE_NEAR),
        REMOVE_EMPTY | REMOVE_BLANK => Op::RemoveEmpty(id == REMOVE_BLANK),
        LINE_ABOVE | LINE_BELOW => Op::AddLine(id == LINE_BELOW),
        // Where there is only one kind, that is the one that toggles.
        COMMENT => Op::Comment(Comment::Toggle, line()?),
        COMMENT_ADD => Op::Comment(Comment::Add, line()?),
        COMMENT_REMOVE => Op::Comment(Comment::Remove, line()?),
        BLOCK_ADD | BLOCK_REMOVE => {
            let (open, close) = block()?;
            Op::Block(id == BLOCK_ADD, open, close)
        }
        TRIM_END => Op::Trim(Trim::End),
        TRIM_START => Op::Trim(Trim::Start),
        TRIM_BOTH => Op::Trim(Trim::Both),
        BREAKS => Op::BreaksToSpaces,
        TO_SPACES => Op::TabsToSpaces,
        TO_TABS | TO_TABS_LEADING => Op::SpacesToTabs(id == TO_TABS_LEADING),
        _ => return Ok(None),
    }))
}

impl App {
    /// How a text in this language is laid out anew.
    fn style(&self, id: u16, language: usize) -> std::result::Result<Style, String> {
        let name = LANGUAGES[language.min(LANGUAGES.len() - 1)].name;
        let title = self
            .tabs
            .borrow()
            .active()
            .map_or(String::new(), |tab| tab.title());
        let ending = title.to_ascii_lowercase();
        if id == MINIFY {
            return match name {
                "JSON" => Ok(Style::Small),
                _ => Err("This is not JSON; see the Language menu".into()),
            };
        }
        match name {
            "JSON" => return Ok(Style::Json),
            "XML" if ending.ends_with(".html") || ending.ends_with(".htm") => {
                return Err("There is no formatter for HTML".into());
            }
            "XML" => return Ok(Style::Xml),
            "Plain Text" => return Err("Choose a language in the Language menu first".into()),
            _ => {}
        }
        let sample = sample_name(language, &title);
        let sample = sample.ok_or_else(|| format!("There is no formatter for {name}"))?;
        let settings = self.settings.borrow();
        let line = settings.find("format_command").unwrap_or(tool::USUAL);
        let config = std::env::current_exe().map_err(|error| error.to_string())?;
        let config = config.with_file_name("dprint.json");
        if line.contains("{config}") && !config.exists() {
            return Err(format!("{} is missing", config.display()));
        }
        let tool = Tool::parse(line, &sample, &config);
        tool.map(Style::Tool)
            .ok_or_else(|| "format_command in ox.ini is empty".into())
    }

    pub(super) fn note(&self, text: &str) {
        if let Some(editor) = self.editor() {
            editor.borrow_mut().tell(text);
        }
        self.refresh_status();
    }

    /// A command of the Edit or Search menu. `false` when it is none.
    pub(super) fn on_edit(&self, id: u16) -> bool {
        let Some(editor) = self.editor() else {
            match id {
                DIFFERENCES => self.show_differences(),
                CHARACTERS => self.show_characters(),
                HISTORY => self.show_history(),
                COLUMN_MODE => self.about_columns(),
                CLEAR_HISTORY => self.clear_history(),
                RESULTS => self.show_results(),
                _ => return self.on_settings(id),
            }
            return true;
        };
        let language = editor.borrow().language();
        if id == FORMAT || id == MINIFY {
            match self.style(id, language) {
                Ok(style) => self.start_job(Job::Op(Arc::new(Op::Format(style)), false)),
                Err(why) => self.note(&why),
            }
            return true;
        }
        match operation(id, language) {
            Ok(Some(op)) => {
                self.start_job(Job::Op(Arc::new(op), false));
                return true;
            }
            Err(why) => {
                self.note(&why);
                return true;
            }
            Ok(None) => {}
        }
        // Whether case and whole words count.
        let matching = [(false, false), (true, false), (false, true), (true, true)];
        match id {
            BEGIN_SELECT | BEGIN_RECT => {
                editor.borrow_mut().begin_end(id == BEGIN_RECT);
                self.on_changed();
            }
            DATE_SHORT | DATE_LONG | DATE_ISO => self.input(Input::Type(now(id).into(), true)),
            CHARACTERS => self.show_characters(),
            COPY_PATH | COPY_NAME | COPY_FOLDER | COPY_NAMES | COPY_PATHS => self.copy_names(id),
            SPLIT => self.split_lines(),
            COMPLETE => self.complete(&editor),
            PASTE_TEXT | PASTE_COLUMN | PASTE_HEX | PASTE_BASE64 => self.paste_special(id),
            OPEN_SELECTED | OPEN_LINK | OPEN_FOLDER => self.open_selected(id),
            FIND_INSIDE => self.find_dialog(false, true),
            _ if (SELECT_EVERY..SELECT_EVERY + 4).contains(&id) => {
                let (case, word) = matching[usize::from(id - SELECT_EVERY)];
                self.select_more(case, word, |finder: Arc<Finder>| Job::Every(finder));
            }
            _ if (SELECT_NEXT..SELECT_NEXT + 4).contains(&id) => {
                let (case, word) = matching[usize::from(id - SELECT_NEXT)];
                self.how_selected.set((case, word));
                self.select_more(case, word, |finder| Job::Add {
                    finder,
                    skip: false,
                });
            }
            SKIP_SELECT => {
                let (case, word) = self.how_selected.get();
                self.select_more(case, word, |finder| Job::Add { finder, skip: true });
            }
            UNDO_SELECT => {
                if !editor.borrow_mut().undo_sel() {
                    self.note("No selection was added");
                }
                self.on_changed();
            }
            COLUMN_MODE => self.about_columns(),
            COLUMN_EDITOR => self.fill_column(),
            HISTORY => self.show_history(),
            CLEAR_HISTORY => self.clear_history(),
            LOCK => {
                let locked = editor.borrow().locked();
                editor.borrow_mut().set_locked(!locked);
                self.refresh_menu();
                self.refresh_status();
            }
            FIND | REPLACE => self.find_dialog(id == REPLACE, false),
            FIND_NEXT | FIND_PREVIOUS => self.find_next(id == FIND_PREVIOUS),
            FIND_SELECTED | FIND_SELECTED_BACK => self.find_selected(id == FIND_SELECTED_BACK),
            RESULTS => self.show_results(),
            MARK | MARKS_CLEAR | MARK_NEXT | MARK_PREVIOUS => {
                {
                    let mut editor = editor.borrow_mut();
                    match id {
                        MARK => editor.toggle_mark(),
                        MARKS_CLEAR => editor.clear_marks(),
                        _ => editor.next_mark(id == MARK_PREVIOUS),
                    }
                }
                self.on_changed();
            }
            _ if (LANGUAGE..LANGUAGE + LANGUAGES.len() as u16).contains(&id) => {
                editor.borrow_mut().set_language(usize::from(id - LANGUAGE));
                self.refresh_menu();
                self.on_changed();
            }
            _ if self.on_tools(id, &editor) => {}
            _ => return self.on_settings(id),
        }
        true
    }

    fn on_settings(&self, id: u16) -> bool {
        match id {
            OPTIONS => self.options(),
            EDIT_SETTINGS => self.edit_settings(),
            _ => return false,
        }
        true
    }

    /// Opens `ox.ini`, with a line for every shortcut.
    fn edit_settings(&self) {
        let Some(path) = files::settings_file() else {
            return self.say("There is no folder for the settings.");
        };
        {
            let mut settings = self.settings.borrow_mut();
            settings.adopt(&path);
            if let Err(error) = settings.write(&path) {
                drop(settings);
                return self.say(&format!("{} was not written: {error}", path.display()));
            }
        }
        self.open(&[path]);
        self.note("Save this file, and start Oxied again to use what you changed");
    }

    /// Copies the names of the open files.
    pub(super) fn copy_names(&self, id: u16) {
        let text = {
            let tabs = self.tabs.borrow();
            let folder = |tab: &Tab| {
                let folder = tab.path.parent().filter(|_| tab.untitled == 0);
                folder.map_or_else(String::new, |folder| folder.display().to_string())
            };
            let all = |name: fn(&Tab) -> String| {
                let names: Vec<String> = tabs.all().iter().map(name).collect();
                names.join("\r\n")
            };
            let Some(tab) = tabs.active() else { return };
            match id {
                COPY_NAME => tab.title(),
                COPY_FOLDER => folder(tab),
                COPY_NAMES => all(Tab::title),
                COPY_PATHS => all(Tab::label),
                _ => tab.label(),
            }
        };
        if text.is_empty() {
            return self.note("This tab has no file yet");
        }
        match clipboard::set_text(self.hwnd, &text) {
            Ok(()) => self.remember(&Clip {
                text: Some(text.into()),
                bytes: None,
            }),
            Err(error) => self.note(&format!("Not copied: {}", error.message())),
        }
    }

    /// Notes what was copied, for the history.
    pub(super) fn remember(&self, clip: &Clip) {
        if !self.settings.borrow().history {
            return;
        }
        self.history.borrow_mut().add(clip.clone());
        self.refresh_history();
    }

    fn refresh_history(&self) {
        if let Some(panel) = self.history_panel.get() {
            panel.set(Rows::Some(self.history.borrow().rows()));
        }
    }

    pub(super) fn clear_history(&self) {
        self.history.borrow_mut().clips.clear();
        self.refresh_history();
        self.note("The clipboard history is empty");
    }

    pub(super) fn panel(
        &self,
        which: Which,
        title: &str,
        size: (i32, i32),
        columns: &[(&str, i32)],
    ) -> Option<Panel> {
        // SAFETY: a null module name returns this program's handle.
        let instance = unsafe { GetModuleHandleW(None).ok()? }.into();
        let panel = Panel::create(self.hwnd, instance, which, title, size, columns);
        match panel {
            Ok(panel) => Some(panel),
            Err(error) => {
                self.say(&error.message());
                None
            }
        }
    }

    fn show_history(&self) {
        if !self.settings.borrow().history {
            return self.say("The clipboard history is off. Settings > Settings… turns it on.");
        }
        if self.history_panel.get().is_none() {
            let title = "Clipboard History";
            let panel = self.panel(Which::History, title, (360, 320), &[("Text", 340)]);
            self.history_panel.set(panel);
            self.refresh_history();
        }
        if let Some(panel) = self.history_panel.get() {
            panel.show(true);
        }
    }

    fn show_characters(&self) {
        if self.characters.get().is_none() {
            let columns = [("Character", 90), ("Hex", 80), ("Decimal", 90)];
            let panel = self.panel(Which::Characters, "Characters", (320, 420), &columns);
            if let Some(panel) = panel {
                panel.set(Rows::Made(CHARACTER_ROWS, character_row));
            }
            self.characters.set(panel);
        }
        if let Some(panel) = self.characters.get() {
            panel.show(true);
        }
    }

    /// A row of a panel was chosen.
    pub(super) fn on_chosen(&self, which: usize, row: usize) {
        if which == Which::Results as usize {
            return self.go_to_result(row);
        }
        if self.tool_chosen(which, row) || self.editor().is_none() {
            return;
        }
        if which == Which::Characters as usize {
            // The panel stays, for the next one.
            self.input(Input::Type(character(row).to_string().into(), true));
        } else {
            let clip = self
                .history
                .borrow()
                .clips
                .get(row)
                .map(|clip| clip.0.clone());
            if let Some(clip) = clip {
                self.input(Input::Paste(clip));
                self.focus();
            }
        }
    }

    fn paste_special(&self, id: u16) {
        let clip = match clipboard::get(self.hwnd) {
            Ok(clip) => clip,
            Err(error) => return self.note(&format!("Not pasted: {}", error.message())),
        };
        let Some(text) = clip.text.clone() else {
            return self.note("There is no text on the clipboard");
        };
        let bytes = match id {
            PASTE_COLUMN => {
                let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
                if lines.is_empty() {
                    lines.push(String::new());
                }
                return self.start_job(Job::Op(Arc::new(Op::Column(lines)), false));
            }
            PASTE_TEXT => {
                // Not the bytes that Oxied put there, too.
                return self.input(Input::Paste(Clip {
                    text: Some(text),
                    bytes: None,
                }));
            }
            PASTE_HEX => hex::parse(&text).filter(|bytes| !bytes.is_empty()),
            _ => base64(&text),
        };
        let Some(bytes) = bytes else {
            let kind = if id == PASTE_HEX { "hex" } else { "Base64" };
            return self.note(&format!(
                "Not pasted: the text on the clipboard is no {kind}"
            ));
        };
        self.input(Input::Paste(Clip {
            text: None,
            bytes: Some((bytes.into(), None)),
        }));
    }

    /// Opens what the selected text names. Only when it is chosen in the
    /// menu, and never a program.
    fn open_selected(&self, id: u16) {
        let selected = self.editor().and_then(|e| e.borrow().selected_text());
        let folder = {
            let tabs = self.tabs.borrow();
            let tab = tabs.active().filter(|tab| tab.untitled == 0);
            tab.and_then(|tab| tab.path.parent().map(Path::to_path_buf))
        };
        let named = selected
            .as_deref()
            .map(|text| text.trim().trim_matches('"'));
        if id == OPEN_LINK {
            let link = named.unwrap_or_default();
            let lower = link.to_ascii_lowercase();
            let web = lower.starts_with("https://") || lower.starts_with("http://");
            if !web || link.contains(|c: char| c.is_whitespace() || c.is_control()) {
                return self.note("Select a link that starts with http:// or https://");
            }
            return self.shell(link);
        }
        let path = named
            .filter(|name| !name.is_empty())
            .map(|name| match &folder {
                Some(folder) => folder.join(name),
                None => PathBuf::from(name),
            });
        if id == OPEN_FOLDER {
            // That of the selected file, or of this one.
            let of = path.filter(|path| path.exists());
            let shown = match of {
                Some(path) if path.is_dir() => Some(path),
                Some(path) => path.parent().map(Path::to_path_buf),
                None => folder,
            };
            return match shown.filter(|folder| folder.is_dir()) {
                Some(folder) => self.shell(&folder.display().to_string()),
                None => self.note("There is no such folder"),
            };
        }
        match path {
            Some(path) if path.is_file() => self.open(&[path]),
            Some(path) => self.note(&format!("There is no file {}", path.display())),
            None => self.note("Select the name of a file first"),
        }
    }

    /// Hands a link or a folder to Windows.
    fn shell(&self, target: &str) {
        // SAFETY: the strings outlive the call.
        let result = unsafe {
            let target = HSTRING::from(target);
            ShellExecuteW(
                Some(self.hwnd),
                w!("open"),
                &target,
                None,
                None,
                SW_SHOWNORMAL,
            )
        };
        if result.0 as usize <= 32 {
            self.note(&format!("Windows cannot open {target}"));
        }
    }

    /// Offers the words of the file that start like the one at the caret.
    fn complete(&self, editor: &Rc<RefCell<Editor>>) {
        let (prefix, words) = editor.borrow().completions();
        if words.is_empty() {
            return self.note("No other word near here starts like this");
        }
        let chosen = if words.len() == 1 {
            1
        } else {
            // SAFETY: a menu of its own that is destroyed again; the texts
            // are copied. The caret is that of the view with the keyboard.
            unsafe {
                let Ok(list) = CreatePopupMenu() else { return };
                for (id, word) in (1..).zip(&words) {
                    let word = HSTRING::from(word.replace('&', "&&"));
                    let _ = AppendMenuW(list, MF_STRING, id, &word);
                }
                let view = self.views()[editor.borrow().focus() as usize];
                let mut at = POINT::default();
                let _ = GetCaretPos(&mut at);
                at.y += 20 * self.dpi() / 96;
                let _ = ClientToScreen(view.0, &mut at);
                let id = TrackPopupMenu(list, TPM_RETURNCMD, at.x, at.y, None, self.hwnd, None);
                let _ = DestroyMenu(list);
                id.0 as usize
            }
        };
        if let Some(word) = chosen.checked_sub(1).and_then(|at| words.get(at)) {
            let rest = word[prefix.len()..].to_string();
            self.input(Input::Type(rest.into(), true));
        }
    }

    fn about_columns(&self) {
        self.say(
            "To select a rectangle:\n\n\
             •  Hold Alt and drag with the mouse.\n\
             •  Hold Alt+Shift and press the arrow keys.\n\
             •  Choose Begin/End Select in Column Mode (Alt+Shift+B) at two corners.\n\n\
             What you type then goes into every row. Alt+C puts in a text or numbers that count \
             up. Esc ends it.\n\n\
             Ctrl+click adds a caret anywhere else.",
        );
    }

    fn split_lines(&self) {
        const COLUMNS: u16 = 100;
        let controls = [
            control(
                Kind::Label,
                0,
                [8, 10, 90, 10],
                "Longest line, in &columns:",
            ),
            control(Kind::Edit, COLUMNS, [100, 8, 50, 13], ""),
            control(Kind::Label, MESSAGE, [8, 26, 150, 10], ""),
            control(Kind::Default, IDOK.0 as u16, [44, 40, 50, 14], "Split"),
            control(Kind::Button, IDCANCEL.0 as u16, [100, 40, 50, 14], "Cancel"),
        ];
        let parse = |values: &[(u16, Value)]| match values[0].1.text().parse::<usize>() {
            Ok(n @ 1..=4096) => Ok(n),
            _ => Err("A number from 1 to 4096".to_string()),
        };
        let start = self.split_at.get();
        let mut values = vec![(COLUMNS, Value::Text(start.to_string()))];
        let test = |values: &[(u16, Value)]| parse(values).map(|_| ());
        if dialog::ask(
            self.hwnd,
            "Split Lines",
            [160, 60],
            &controls,
            &mut values,
            &test,
        ) && let Ok(columns) = parse(&values)
        {
            self.split_at.set(columns);
            self.start_job(Job::Op(Arc::new(Op::Split(columns)), false));
        }
    }

    /// The column editor.
    fn fill_column(&self) {
        const AS_TEXT: u16 = 100;
        const TEXT: u16 = 101;
        const AS_NUMBER: u16 = 102;
        const START: u16 = 103;
        const STEP: u16 = 104;
        const DIGITS: u16 = 105;
        const ZEROS: u16 = 106;
        const BASES: [(u16, u32, &str); 4] = [
            (110, 10, "&Dec"),
            (111, 16, "&Hex"),
            (112, 8, "&Oct"),
            (113, 2, "&Bin"),
        ];
        let mut controls = vec![
            control(Kind::FirstRadio, AS_TEXT, [8, 9, 60, 10], "&Text:"),
            control(Kind::Edit, TEXT, [72, 8, 150, 13], ""),
            control(Kind::Radio, AS_NUMBER, [8, 29, 60, 10], "&Numbers:"),
            control(Kind::Label, 0, [72, 30, 50, 10], "&From:"),
            control(Kind::Edit, START, [122, 28, 100, 13], ""),
            control(Kind::Label, 0, [72, 47, 50, 10], "&Step:"),
            control(Kind::Edit, STEP, [122, 45, 100, 13], ""),
            control(Kind::Label, 0, [72, 64, 50, 10], "&Width:"),
            control(Kind::Edit, DIGITS, [122, 62, 30, 13], ""),
            control(Kind::Check, ZEROS, [158, 64, 70, 10], "Leading &zeros"),
        ];
        for (at, (id, _, label)) in BASES.into_iter().enumerate() {
            let kind = if at == 0 {
                Kind::FirstRadio
            } else {
                Kind::Radio
            };
            controls.push(control(kind, id, [72 + 38 * at as u16, 82, 36, 10], label));
        }
        controls.extend([
            control(Kind::Label, MESSAGE, [8, 97, 214, 10], ""),
            control(Kind::Default, IDOK.0 as u16, [116, 110, 50, 14], "Insert"),
            control(
                Kind::Button,
                IDCANCEL.0 as u16,
                [172, 110, 50, 14],
                "Cancel",
            ),
        ]);
        let mut values = self.column.borrow().clone();
        if values.is_empty() {
            let text = |id, text: &str| (id, Value::Text(text.into()));
            values = vec![
                (AS_TEXT, Value::On(true)),
                text(TEXT, ""),
                (AS_NUMBER, Value::On(false)),
                text(START, "1"),
                text(STEP, "1"),
                text(DIGITS, "0"),
                (ZEROS, Value::On(false)),
            ];
            values.extend(BASES.map(|(id, base, _)| (id, Value::On(base == 10))));
        }
        let parse = |values: &[(u16, Value)]| -> std::result::Result<Fill, String> {
            let find = |id| {
                let mut values = values.iter();
                values.find(|value| value.0 == id).map(|value| &value.1)
            };
            let on = |id| find(id).is_some_and(Value::on);
            if on(AS_TEXT) {
                // Spaces at its ends belong to it.
                return match find(TEXT) {
                    Some(Value::Text(text)) if !text.is_empty() => Ok(Fill::Text(text.clone())),
                    _ => Err("The text is empty".into()),
                };
            }
            let number = |id, name: &str| {
                let text = find(id).map_or("", Value::text);
                text.parse::<i64>()
                    .map_err(|_| format!("{name} is no whole number"))
            };
            let digits = usize::try_from(number(DIGITS, "The width")?).ok();
            let base = BASES.iter().find(|base| on(base.0));
            Ok(Fill::Number {
                start: number(START, "The first number")?,
                step: number(STEP, "The step")?,
                base: base.map_or(10, |base| base.1),
                digits: digits
                    .filter(|&digits| digits <= 100)
                    .ok_or("The width is at most 100")?,
                zeros: on(ZEROS),
            })
        };
        let test = |values: &[(u16, Value)]| parse(values).map(|_| ());
        if dialog::ask(
            self.hwnd,
            "Column Editor",
            [230, 130],
            &controls,
            &mut values,
            &test,
        ) {
            if let Ok(fill) = parse(&values) {
                self.start_job(Job::Op(Arc::new(Op::Fill(fill)), false));
            }
            self.column.replace(values);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_is_read_in_both_alphabets() {
        assert_eq!(base64("aGk="), Some(b"hi".to_vec()));
        assert_eq!(base64("aG\r\nk"), Some(b"hi".to_vec()));
        assert_eq!(base64("-_-_"), base64("+/+/"));
        for wrong in ["", "a", "a===", "a=b=", "aGk=x", "äöü"] {
            assert_eq!(base64(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn the_character_panel_has_every_character_once() {
        let all: Vec<char> = (0..CHARACTER_ROWS).map(character).collect();
        assert!(all.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!((all[0], all[CHARACTER_ROWS - 1]), (' ', '\u{FFFF}'));
        assert!(all.iter().all(|c| !c.is_control()));
        assert_eq!(character_row(0x21), ["A", "0041", "65"]);
    }

    #[test]
    fn the_history_is_bounded() {
        let clip = |text: String| Clip {
            text: Some(text.into()),
            bytes: None,
        };
        let mut history = History::default();
        for i in 0..100 {
            history.add(clip(i.to_string()));
        }
        history.add(clip("80".into()));
        let rows = history.rows();
        assert_eq!(
            (rows.len(), rows[0][0].as_str()),
            (tuning::get().history_items, "80")
        );
        history.add(clip("x".repeat(tuning::get().history)));
        assert_eq!(history.rows()[0][0], "80");
        for i in 0..5 {
            history.add(clip(format!("{i}").repeat(tuning::get().history / 4)));
        }
        assert_eq!(history.clips.len(), 4);
    }
}
