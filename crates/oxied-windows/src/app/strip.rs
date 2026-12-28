//! What can be done with the tabs themselves: their menu, moving, pinning,
//! renaming, and closing several.

use oxied_core::tabs::{TabId, check_name};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::{
    DestroyMenu, IDCANCEL, IDOK, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
};

use super::*;
use crate::dialog::{Kind, MESSAGE, Value, control};

/// Several tabs that are being closed, one after the other.
pub struct Closing {
    /// The next one is the last here.
    rest: Vec<TabId>,
    /// The one that is being saved, and goes after that.
    awaited: Option<TabId>,
    /// Shown again in the end, if it is still there.
    home: Option<TabId>,
}

/// What became of a tab that should close.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Closed {
    Yes,
    /// As soon as it is saved.
    Later,
    No,
}

/// A path in lines that fit on a screen, as a long one has no spaces.
fn lines(path: &str) -> String {
    const MOST: usize = 100;
    let mut out = String::new();
    let mut line = 0;
    for part in path.split_inclusive('\\') {
        let count = part.chars().count();
        if line > 0 && line + count > MOST {
            out.push('\n');
            line = 0;
        }
        out += part;
        line += count;
    }
    out
}

impl App {
    /// The full path of a tab, or the name when it has no file yet.
    pub(super) fn tooltip(&self, index: usize) -> Option<Vec<u16>> {
        let tabs = self.tabs.borrow();
        let label = tabs.all().get(index)?.label();
        Some(lines(&label).encode_utf16().collect())
    }

    /// The menu of the tab at this point of the screen.
    pub(super) fn tab_menu(&self, x: i32, y: i32) {
        let Some(index) = self.strip.at(x, y) else {
            return;
        };
        // Its commands are for the active tab.
        if self.tabs.borrow().active_index() != Some(index) {
            self.tabs.borrow_mut().activate(index);
            self.refresh();
        }
        self.refresh_menu();
        // SAFETY: a menu of our own window; it is destroyed after its use. No
        // borrow is held while it is open.
        let chosen = unsafe {
            let menu = menu::for_tab(GetMenu(self.hwnd), &self.settings.borrow());
            let Ok(menu) = menu else { return };
            let flags = TPM_RETURNCMD | TPM_RIGHTBUTTON;
            let chosen = TrackPopupMenu(menu, flags, x, y, None, self.hwnd, None);
            let _ = DestroyMenu(menu);
            chosen.0
        };
        if let Ok(id @ 1..) = u16::try_from(chosen) {
            self.on_command(id);
        }
    }

    /// Whether the commands of the tabs can be used now, and which are on.
    pub(super) fn refresh_tab_commands(&self, bar: HMENU) {
        let tabs = self.tabs.borrow();
        let tab = tabs.active();
        let some = tab.is_some();
        let ready = tab.is_some_and(|tab| {
            self.editors.borrow().contains_key(&tab.id) && !self.working(tab.id)
        });
        let several = tabs.all().len() > 1;
        let usable = [
            (CLOSE, some),
            (PIN, some),
            (RENAME, ready),
            (RELOAD, tab.is_some_and(|tab| tab.file().is_some())),
            (NEXT, several),
            (PREVIOUS, several),
            (MOVE_LEFT, several),
            (MOVE_RIGHT, several),
        ];
        let many = CLOSE_OTHERS..=CLOSE_UNCHANGED;
        let many = many.map(|id| (id, !self.to_close(id).is_empty()));
        // SAFETY: changes the menu of our own window.
        unsafe {
            for (id, on) in usable.into_iter().chain(many) {
                let state = if on { MF_ENABLED } else { MF_GRAYED };
                let _ = EnableMenuItem(bar, u32::from(id), MF_BYCOMMAND | state);
            }
            let pinned = tab.is_some_and(|tab| tab.pinned);
            let state = if pinned { MF_CHECKED } else { MF_UNCHECKED };
            CheckMenuItem(bar, u32::from(PIN), (MF_BYCOMMAND | state).0);
        }
    }

    /// Shows the tabs in their new order.
    fn reordered(&self) {
        self.names.borrow_mut().0.clear();
        self.show_names();
        self.refresh_menu();
        self.note_session();
    }

    pub(super) fn move_tab(&self, from: usize, to: usize) {
        let moved = self.tabs.borrow_mut().move_tab(from, to);
        if moved {
            self.reordered();
        }
    }

    /// Moves the active tab by one place.
    pub(super) fn move_active(&self, left: bool) {
        let Some(from) = self.tabs.borrow().active_index() else {
            return;
        };
        let to = if left {
            from.saturating_sub(1)
        } else {
            from + 1
        };
        self.move_tab(from, to);
    }

    pub(super) fn toggle_pin(&self) {
        {
            let mut tabs = self.tabs.borrow_mut();
            let Some((id, pinned)) = tabs.active().map(|tab| (tab.id, tab.pinned)) else {
                return;
            };
            tabs.pin(id, !pinned);
        }
        self.reordered();
    }

    /// Asks for another name for the file on the disk, or for a tab without
    /// one.
    pub(super) fn rename(&self) {
        const NAME: u16 = 100;
        let active = {
            let tabs = self.tabs.borrow();
            tabs.active()
                .map(|tab| (tab.id, tab.file().map(Path::to_path_buf), tab.title()))
        };
        let (Some((id, file, title)), Some(editor)) = (active, self.editor()) else {
            return;
        };
        if self.working(id) {
            return;
        }
        let controls = [
            control(Kind::Label, 0, [8, 10, 36, 10], "&Name:"),
            control(Kind::Edit, NAME, [46, 8, 186, 13], ""),
            control(Kind::Label, MESSAGE, [8, 26, 224, 10], ""),
            control(Kind::Default, IDOK.0 as u16, [126, 42, 50, 14], "Rename"),
            control(Kind::Button, IDCANCEL.0 as u16, [182, 42, 50, 14], "Cancel"),
        ];
        let test = |values: &[(u16, Value)]| {
            let name = values[0].1.text();
            check_name(name)?;
            let Some(file) = file.as_ref().filter(|_| name != title) else {
                return Ok(());
            };
            let target = file.with_file_name(name);
            let other = self.tabs.borrow().find(&target);
            if other.is_some_and(|other| other != id) {
                return Err("This file is open in another tab".into());
            }
            files::rename(file, &target).map_err(|error| match error.kind() {
                std::io::ErrorKind::AlreadyExists => "There is a file with this name".into(),
                _ => error.to_string(),
            })
        };
        let mut values = vec![(NAME, Value::Text(title.clone()))];
        let size = [240, 62];
        if !dialog::ask(self.hwnd, "Rename", size, &controls, &mut values, &test) {
            return;
        }
        let name = values[0].1.text();
        if name == title {
            return;
        }
        {
            let mut tabs = self.tabs.borrow_mut();
            match &file {
                Some(file) => {
                    let target = file.with_file_name(name);
                    editor.borrow().source().moved(&target);
                    tabs.rename(id, target);
                }
                None => tabs.call(id, name),
            }
        }
        self.renamed(id);
        self.refresh();
        self.note_session();
    }

    // Closing several.

    /// The tabs that a command would close. Pinned ones always stay.
    fn to_close(&self, command: u16) -> Vec<TabId> {
        let tabs = self.tabs.borrow();
        let Some(active) = tabs.active_index() else {
            return Vec::new();
        };
        let all = tabs.all().iter().enumerate();
        let wanted = all.filter(|(index, tab)| {
            !tab.pinned
                && match command {
                    CLOSE_OTHERS => *index != active,
                    CLOSE_LEFT => *index < active,
                    CLOSE_RIGHT => *index > active,
                    CLOSE_UNCHANGED => !self.unsaved(tab.id),
                    _ => true,
                }
        });
        wanted.map(|(_, tab)| tab.id).collect()
    }

    /// Whether closing this tab would lose something, or stop a save.
    fn unsaved(&self, id: TabId) -> bool {
        let editors = self.editors.borrow();
        editors.get(&id).is_some_and(|e| e.borrow().dirty())
            || self.conflicts.borrow().contains_key(&id)
            || self.working(id)
    }

    pub(super) fn close_many(&self, command: u16) {
        let mut rest = self.to_close(command);
        rest.reverse();
        self.closing.replace(Some(Closing {
            rest,
            awaited: None,
            home: self.active_id(),
        }));
        self.close_more();
    }

    /// Goes on with that, and asks where something is not saved.
    pub(super) fn close_more(&self) {
        loop {
            let next = match &mut *self.closing.borrow_mut() {
                Some(closing) if closing.awaited.is_none() => closing.rest.pop(),
                _ => return,
            };
            let Some(id) = next else { break };
            let place = {
                let tabs = self.tabs.borrow();
                tabs.all().iter().position(|tab| tab.id == id)
            };
            let Some(place) = place else { continue };
            if !self.unsaved(id) {
                self.close(id);
                continue;
            }
            // The user sees what is asked about.
            self.tabs.borrow_mut().activate(place);
            self.refresh();
            match self.ask_close() {
                Closed::Yes => {}
                Closed::Later => {
                    if let Some(closing) = &mut *self.closing.borrow_mut() {
                        closing.awaited = Some(id);
                    }
                    return;
                }
                Closed::No => {
                    self.closing.replace(None);
                    return;
                }
            }
        }
        let home = self.closing.take().and_then(|closing| closing.home);
        let place = {
            let tabs = self.tabs.borrow();
            let place = tabs.all().iter().position(|tab| Some(tab.id) == home);
            place.filter(|place| tabs.active_index() != Some(*place))
        };
        if let Some(place) = place {
            self.tabs.borrow_mut().activate(place);
            self.refresh();
        }
    }

    /// The tab that was waited for is saved and closed, or stays after all.
    pub(super) fn close_goes_on(&self) {
        let awaited = self.closing.borrow().as_ref().and_then(|c| c.awaited);
        let Some(id) = awaited else { return };
        if self.tabs.borrow().get(id).is_none() {
            if let Some(closing) = &mut *self.closing.borrow_mut() {
                closing.awaited = None;
            }
            // SAFETY: posts plain values to our own window.
            let _ = unsafe {
                let command = WPARAM(usize::from(CLOSE_MORE));
                PostMessageW(Some(self.hwnd), WM_APP_LATER, command, LPARAM(0))
            };
        } else if !self.will_close(id) {
            self.closing.replace(None);
        }
    }

    /// Whether this tab is being saved, or will be as soon as what was typed
    /// is in it.
    pub(super) fn will_close(&self, id: TabId) -> bool {
        self.working(id) || self.later.borrow().contains(&SAVE_CLOSE)
    }

    pub(super) fn on_context_menu(&self, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        if wparam.0 != self.strip.0.0 as usize {
            return None;
        }
        let at = POINT {
            x: i32::from(lparam.0 as i16),
            y: i32::from((lparam.0 >> 16) as i16),
        };
        self.tab_menu(at.x, at.y);
        Some(LRESULT(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_path_is_shown_in_lines() {
        assert_eq!(lines(r"C:\a\b.txt"), r"C:\a\b.txt");
        let long = format!(r"C:\{0}\{0}\b.txt", "x".repeat(90));
        let shown = lines(&long);
        assert_eq!(shown.lines().count(), 2);
        assert_eq!(shown.replace('\n', ""), long);
    }
}
