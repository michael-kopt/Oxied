//! The open files, in the order of their tabs.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::recovery::fresh;
use crate::session::Entry;
use crate::source::Source;

/// Names a tab for as long as it is open; never used again after that.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TabId(pub u64);

/// A file that was opened, with its first bytes.
#[derive(Clone)]
pub struct Opened {
    pub source: Arc<dyn Source>,
    pub first: Arc<Vec<u8>>,
}

impl fmt::Debug for Opened {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Opened")
            .field("len", &self.source.len())
            .field("first", &self.first.len())
            .finish()
    }
}

#[derive(Debug, Clone)]
pub enum State {
    Loading,
    Ready(Opened),
    /// Why the file cannot be shown.
    Failed(String),
}

#[derive(Debug)]
pub struct Tab {
    pub id: TabId,
    /// Names its journal, also after a restart.
    pub key: u64,
    /// The number of a tab that has no file yet, else 0.
    pub untitled: u32,
    /// Its file. Without one, the name that the user gave the tab, if any.
    pub path: PathBuf,
    /// Pinned tabs are before the others.
    pub pinned: bool,
    pub state: State,
}

impl Tab {
    /// The file name, or the whole path where there is none.
    pub fn title(&self) -> String {
        let name = self.path.file_name().unwrap_or(self.path.as_os_str());
        if self.untitled > 0 && name.is_empty() {
            return format!("new {}", self.untitled);
        }
        name.to_string_lossy().into_owned()
    }

    /// The file, if the tab has one.
    pub fn file(&self) -> Option<&Path> {
        (self.untitled == 0).then_some(self.path.as_path())
    }

    /// The whole path, or the name of a tab without a file.
    pub fn label(&self) -> String {
        match self.untitled {
            0 => self.path.display().to_string(),
            _ => self.title(),
        }
    }
}

#[derive(Debug, Default)]
pub struct Tabs {
    tabs: Vec<Tab>,
    active: usize,
    next: u64,
}

impl Tabs {
    pub fn all(&self) -> &[Tab] {
        &self.tabs
    }

    pub fn active(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    pub fn active_index(&self) -> Option<usize> {
        self.active().map(|_| self.active)
    }

    /// Shows the tab of this file, or adds one at the end. `Some` when the
    /// file has yet to be read. A file that failed is tried again.
    pub fn open(&mut self, path: &Path) -> Option<TabId> {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        if let Some(index) = self.position(&path) {
            self.active = index;
            let tab = &mut self.tabs[index];
            if !matches!(tab.state, State::Failed(_)) {
                return None;
            }
            tab.state = State::Loading;
            return Some(tab.id);
        }
        Some(self.add(fresh(), 0, path))
    }

    fn position(&self, path: &Path) -> Option<usize> {
        let mut tabs = self.tabs.iter();
        tabs.position(|tab| tab.untitled == 0 && same(&tab.path, path))
    }

    /// The tab of this file, which has an absolute path.
    pub fn find(&self, path: &Path) -> Option<TabId> {
        self.position(path).map(|index| self.tabs[index].id)
    }

    pub fn get(&self, id: TabId) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    fn add(&mut self, key: u64, untitled: u32, path: PathBuf) -> TabId {
        let id = TabId(self.next);
        self.next += 1;
        self.tabs.push(Tab {
            id,
            key,
            untitled,
            path,
            pinned: false,
            state: State::Loading,
        });
        self.active = self.tabs.len() - 1;
        id
    }

    /// How many are pinned; these are the first ones.
    fn pinned(&self) -> usize {
        self.tabs.iter().take_while(|tab| tab.pinned).count()
    }

    /// Moves a tab to where another one is, as far as it may go: pinned tabs
    /// stay before the others. The active tab stays active. `false` when
    /// nothing moved.
    pub fn move_tab(&mut self, from: usize, to: usize) -> bool {
        let (count, pinned) = (self.tabs.len(), self.pinned());
        if from >= count {
            return false;
        }
        let to = if self.tabs[from].pinned {
            to.min(pinned - 1)
        } else {
            to.clamp(pinned, count - 1)
        };
        self.shift(from, to);
        from != to
    }

    fn shift(&mut self, from: usize, to: usize) {
        let active = self.active().map(|tab| tab.id);
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        let place = self.tabs.iter().position(|tab| Some(tab.id) == active);
        self.active = place.unwrap_or(self.active);
    }

    /// Pins a tab after those that are, or puts it before the others again.
    pub fn pin(&mut self, id: TabId, on: bool) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        if self.tabs[index].pinned != on {
            let to = self.pinned() - usize::from(!on);
            self.tabs[index].pinned = on;
            self.shift(index, to);
        }
    }

    /// Adds a tab without a file, with the first number that is free.
    pub fn add_untitled(&mut self) -> TabId {
        let taken = |n: &u32| self.tabs.iter().any(|tab| tab.untitled == *n);
        let number = (1..).find(|n| !taken(n)).unwrap_or(1);
        self.add(fresh(), number, PathBuf::new())
    }

    /// Adds a tab as it was before a restart.
    pub fn restore(&mut self, entry: &Entry) -> TabId {
        let id = self.add(entry.key, entry.untitled, entry.path.clone());
        self.pin(id, entry.pinned);
        id
    }

    /// Gives a tab without a file another name.
    pub fn call(&mut self, id: TabId, name: &str) {
        let mut tabs = self.tabs.iter_mut();
        if let Some(tab) = tabs.find(|tab| tab.id == id && tab.untitled > 0) {
            tab.path = PathBuf::from(name);
        }
    }

    /// The content of the tab is in this file now.
    pub fn rename(&mut self, id: TabId, path: PathBuf) {
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
            (tab.untitled, tab.path) = (0, path);
        }
    }

    /// The tab begins anew, without what was kept for it.
    pub fn renew(&mut self, id: TabId) {
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.key = fresh();
        }
    }

    /// Closes a tab, whether it is active or not.
    pub fn close(&mut self, id: TabId) -> Option<Tab> {
        let index = self.tabs.iter().position(|tab| tab.id == id)?;
        let active = self.active;
        self.active = index;
        let closed = self.close_active();
        if index != active {
            self.active = active - usize::from(index < active);
        }
        closed
    }

    /// Takes the result of reading. `false` when the tab was closed since.
    pub fn loaded(&mut self, id: TabId, result: Result<Opened, String>) -> bool {
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else {
            return false;
        };
        tab.state = match result {
            Ok(opened) => State::Ready(opened),
            Err(reason) => State::Failed(reason),
        };
        true
    }

    pub fn activate(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active = index;
        }
    }

    /// The tab beside the active one, going around at the ends.
    pub fn step(&mut self, backward: bool) {
        let count = self.tabs.len();
        if count > 0 {
            self.active = (self.active + if backward { count - 1 } else { 1 }) % count;
        }
    }

    /// Closes the active tab; the one after it, or else before it, follows.
    pub fn close_active(&mut self) -> Option<Tab> {
        if self.active >= self.tabs.len() {
            return None;
        }
        let closed = self.tabs.remove(self.active);
        self.active = self.active.min(self.tabs.len().saturating_sub(1));
        Some(closed)
    }
}

/// Whether a file can have this name, and why not.
pub fn check_name(name: &str) -> Result<(), &'static str> {
    if name.is_empty() {
        return Err("A name is needed");
    }
    if name.contains(|c: char| c.is_control() || r#"\/:*?"<>|"#.contains(c)) {
        return Err(r#"These are not possible: \ / : * ? " < > |"#);
    }
    if name.ends_with(['.', ' ']) {
        return Err("A dot or space cannot be the last character");
    }
    Ok(())
}

/// Whether two absolute paths are spelled alike. Two names of one file, such
/// as a link and its target, count as two files.
fn same(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Memory;

    fn names(tabs: &Tabs) -> Vec<String> {
        tabs.all().iter().map(Tab::title).collect()
    }

    fn opened(bytes: &[u8]) -> Opened {
        Opened {
            source: Arc::new(Memory(bytes.to_vec())),
            first: Arc::new(bytes.to_vec()),
        }
    }

    #[test]
    fn a_file_opens_once() {
        let mut tabs = Tabs::default();
        assert!(tabs.open(Path::new("a.txt")).is_some());
        assert!(tabs.open(Path::new("b.txt")).is_some());
        assert!(tabs.open(Path::new("a.txt")).is_none());
        assert_eq!(names(&tabs), ["a.txt", "b.txt"]);
        assert_eq!(tabs.active_index(), Some(0));
    }

    #[cfg(windows)]
    #[test]
    fn case_makes_no_second_tab() {
        let mut tabs = Tabs::default();
        tabs.open(Path::new(r"C:\Data\A.txt"));
        assert!(tabs.open(Path::new(r"c:\data\a.TXT")).is_none());
    }

    #[test]
    fn a_tab_without_a_file_gets_a_number_and_then_a_name() {
        let mut tabs = Tabs::default();
        let first = tabs.add_untitled();
        tabs.add_untitled();
        assert_eq!(names(&tabs), ["new 1", "new 2"]);
        let path = std::path::absolute("a.txt").unwrap();
        tabs.rename(first, path.clone());
        assert_eq!(tabs.find(&path), Some(first));
        tabs.add_untitled();
        assert_eq!(names(&tabs), ["a.txt", "new 2", "new 1"]);
        // Closing one that is not active leaves the other.
        tabs.close(first);
        assert_eq!((names(&tabs).len(), tabs.active_index()), (2, Some(1)));
    }

    #[test]
    fn a_failed_file_is_tried_again_in_its_tab() {
        let mut tabs = Tabs::default();
        let id = tabs.open(Path::new("a")).unwrap();
        assert!(tabs.loaded(id, Err("gone".into())));
        assert_eq!(tabs.open(Path::new("a")), Some(id));
        assert!(matches!(tabs.active().unwrap().state, State::Loading));
        assert!(tabs.loaded(id, Ok(opened(b"x"))));
        assert!(tabs.open(Path::new("a")).is_none());
    }

    #[test]
    fn a_result_for_a_closed_tab_is_dropped() {
        let mut tabs = Tabs::default();
        let id = tabs.open(Path::new("a")).unwrap();
        tabs.close_active();
        assert!(!tabs.loaded(id, Ok(opened(b"x"))));
        // The same file again is another tab, so the old result cannot fit.
        assert_ne!(tabs.open(Path::new("a")), Some(id));
    }

    #[test]
    fn closing_moves_to_the_next_tab_then_the_last() {
        let mut tabs = Tabs::default();
        for name in ["a", "b", "c"] {
            tabs.open(Path::new(name));
        }
        tabs.activate(1);
        assert_eq!(tabs.close_active().unwrap().title(), "b");
        assert_eq!(tabs.active().unwrap().title(), "c");
        tabs.close_active();
        assert_eq!(tabs.active().unwrap().title(), "a");
        tabs.close_active();
        assert!(tabs.active().is_none() && tabs.close_active().is_none());
        tabs.step(false);
    }

    #[test]
    fn tabs_move_and_the_active_one_stays_active() {
        let mut tabs = Tabs::default();
        let ids: Vec<TabId> = ["a", "b", "c", "d"]
            .iter()
            .map(|name| tabs.open(Path::new(name)).unwrap())
            .collect();
        tabs.activate(1);
        assert!(tabs.move_tab(1, 3));
        assert_eq!(
            (names(&tabs).concat(), tabs.active_index()),
            ("acdb".into(), Some(3))
        );
        assert!(tabs.move_tab(0, 1) && !tabs.move_tab(2, 2) && !tabs.move_tab(9, 0));
        assert_eq!(
            (names(&tabs).concat(), tabs.active_index()),
            ("cadb".into(), Some(3))
        );
        // Pinned ones come first, and neither kind goes among the other.
        tabs.pin(ids[1], true);
        tabs.pin(ids[3], true);
        assert_eq!(
            (names(&tabs).concat(), tabs.active_index()),
            ("bdca".into(), Some(0))
        );
        assert!(tabs.move_tab(0, 3) && tabs.move_tab(3, 0));
        assert_eq!(names(&tabs).concat(), "dbac");
        tabs.pin(ids[3], false);
        assert_eq!(names(&tabs).concat(), "bdac");
        assert_eq!(tabs.active().unwrap().id, ids[1]);
    }

    #[test]
    fn a_tab_without_a_file_can_have_a_name() {
        let mut tabs = Tabs::default();
        let id = tabs.add_untitled();
        tabs.call(id, "ideas");
        assert_eq!(names(&tabs), ["ideas"]);
        assert!(tabs.get(id).unwrap().file().is_none());
        assert!(tabs.find(Path::new("ideas")).is_none());
        tabs.add_untitled();
        assert_eq!(names(&tabs), ["ideas", "new 2"]);
    }

    #[test]
    fn names_that_no_file_can_have_are_refused() {
        assert!(check_name("a b.txt").is_ok() && check_name(".gitignore").is_ok());
        for name in ["", "a/b", r"a\b", "a:b", "a?", "a.", "a ", "a\nb"] {
            assert!(check_name(name).is_err(), "{name}");
        }
    }

    #[test]
    fn stepping_goes_around() {
        let mut tabs = Tabs::default();
        for name in ["a", "b"] {
            tabs.open(Path::new(name));
        }
        tabs.step(false);
        assert_eq!(tabs.active_index(), Some(0));
        tabs.step(true);
        assert_eq!(tabs.active_index(), Some(1));
    }
}
