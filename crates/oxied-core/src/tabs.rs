//! The open files, in the order of their tabs.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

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
    pub path: PathBuf,
    pub state: State,
}

impl Tab {
    /// The file name, or the whole path where there is none.
    pub fn title(&self) -> String {
        let name = self.path.file_name().unwrap_or(self.path.as_os_str());
        name.to_string_lossy().into_owned()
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
        if let Some(index) = self.tabs.iter().position(|tab| same(&tab.path, &path)) {
            self.active = index;
            let tab = &mut self.tabs[index];
            if !matches!(tab.state, State::Failed(_)) {
                return None;
            }
            tab.state = State::Loading;
            return Some(tab.id);
        }
        let id = TabId(self.next);
        self.next += 1;
        self.tabs.push(Tab {
            id,
            path,
            state: State::Loading,
        });
        self.active = self.tabs.len() - 1;
        Some(id)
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
