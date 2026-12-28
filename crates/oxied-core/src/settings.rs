//! What the user chooses: `ox.ini`, plain `key=value` lines that can be
//! changed by hand. Lines that are not understood stay as they are.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const FILE_NAME: &str = "ox.ini";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    /// As Windows is set.
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// Tabs and changes are there again after the next start.
    pub session: bool,
    /// Changes are kept for a crash at the latest after this time.
    pub keep_after: Duration,
    /// Files up to this size are copied before they are edited.
    pub copy_limit: u64,
    pub auto_reload: bool,
    /// Text gets a line break at the end when it is saved.
    pub final_newline: bool,
    /// The code page that ANSI means, if that was chosen.
    pub ansi: Option<u32>,
    /// Columns between tab stops.
    pub tab: usize,
    /// Lines are indented with spaces.
    pub tab_spaces: bool,
    /// What is copied is remembered until the program ends.
    pub history: bool,
    pub theme: Theme,
    text: String,
}

const START: &str = "\
# Settings of Oxied. Changes count from the next start.
# Open the same tabs again, with changes that are not saved (1 or 0)
session=1
# Milliseconds after which a change is kept for a crash, at most
keep_after_ms=1000
# Files up to this many MB are copied before the first change
copy_limit_mb=64
# Read files again without asking when another program changes them
auto_reload=0
# Add a line break at the end when a text without one is saved
final_newline=0
# Columns between tab stops (2, 4 or 8)
tab=4
# Indent with spaces instead of tabs
tab_spaces=0
# Remember what was copied until Oxied ends
clipboard_history=1
# The theme: 0 as Windows is set, 1 light, 2 dark
theme=0
";

impl Default for Settings {
    fn default() -> Self {
        Self::parse(START)
    }
}

impl Settings {
    pub fn parse(text: &str) -> Self {
        let find = |key: &str| {
            let mut lines = text.lines().filter_map(|line| line.split_once('='));
            let found = lines.find(|(k, _)| k.trim() == key);
            found.and_then(|(_, value)| value.trim().parse::<u64>().ok())
        };
        let after = find("keep_after_ms").unwrap_or(1000).clamp(50, 60_000);
        Self {
            session: find("session") != Some(0),
            keep_after: Duration::from_millis(after),
            copy_limit: find("copy_limit_mb").unwrap_or(64).min(1 << 20) << 20,
            auto_reload: find("auto_reload") == Some(1),
            final_newline: find("final_newline") == Some(1),
            ansi: find("ansi").and_then(|page| page.try_into().ok()),
            tab: find("tab")
                .and_then(|tab| usize::try_from(tab).ok())
                .filter(|tab| crate::rows::TABS.contains(tab))
                .unwrap_or(crate::rows::TAB),
            tab_spaces: find("tab_spaces") == Some(1),
            history: find("clipboard_history") != Some(0),
            theme: match find("theme") {
                Some(1) => Theme::Light,
                Some(2) => Theme::Dark,
                _ => Theme::System,
            },
            text: text.to_owned(),
        }
    }

    /// The settings in a file, or the usual ones when there is none.
    pub fn load(path: &Path) -> Self {
        match fs::read_to_string(path) {
            Ok(text) => Self::parse(&text),
            Err(_) => Self::default(),
        }
    }

    /// What a line says that has this key.
    pub fn find(&self, key: &str) -> Option<&str> {
        let mut lines = self.text.lines().filter_map(|line| line.split_once('='));
        let found = lines.find(|(k, _)| k.trim() == key);
        found.map(|(_, value)| value.trim())
    }

    /// Adds lines at the end, unless one is there that has this in it.
    pub fn append_once(&mut self, sign: &str, lines: &str) {
        if !self.text.contains(sign) {
            self.text += lines;
        }
    }

    /// Changes one line and leaves the others.
    fn set(&mut self, key: &str, value: u64) {
        let line = format!("{key}={value}");
        let mut lines: Vec<&str> = self.text.lines().collect();
        let is = |line: &&str| line.split_once('=').is_some_and(|(k, _)| k.trim() == key);
        match lines.iter().position(is) {
            Some(at) => lines[at] = &line,
            None => lines.push(&line),
        }
        self.text = lines.join("\n") + "\n";
    }

    /// The file is complete at any time, and the last one stays as `.bak`.
    pub fn save(&mut self, path: &Path) -> io::Result<()> {
        self.set("session", u64::from(self.session));
        self.set("auto_reload", u64::from(self.auto_reload));
        self.set("final_newline", u64::from(self.final_newline));
        self.set("tab", self.tab as u64);
        self.set("tab_spaces", u64::from(self.tab_spaces));
        self.set("clipboard_history", u64::from(self.history));
        self.set("theme", self.theme as u64);
        if let Some(page) = self.ansi {
            self.set("ansi", page.into());
        }
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        let beside = |ending: &str| PathBuf::from(format!("{}.{ending}", path.display()));
        let new = beside("new");
        let mut file = File::create(&new)?;
        file.write_all(self.text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        if path.exists() {
            fs::copy(path, beside("bak"))?;
        }
        fs::rename(new, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_leaves_what_the_user_wrote() {
        let folder = crate::testing::temp_root().join("settings");
        let _ = fs::remove_dir_all(&folder);
        let path = folder.join(FILE_NAME);
        assert_eq!(Settings::load(&path), Settings::default());
        let mine = "# mine\nsession = 0\ncopy_limit_mb=1\nfuture=x\n";
        let mut settings = Settings::parse(mine);
        assert!(!settings.session && settings.copy_limit == 1 << 20);
        settings.auto_reload = true;
        settings.save(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(
            text,
            "# mine\nsession=0\ncopy_limit_mb=1\nfuture=x\nauto_reload=1\nfinal_newline=0\n\
             tab=4\ntab_spaces=0\nclipboard_history=1\ntheme=0\n"
        );
        assert!(Settings::load(&path).auto_reload);
        settings.append_once("#key.", "#key.a=b\nkey.c = d, e\n");
        settings.append_once("#key.", "twice\n");
        assert_eq!(
            (settings.find("key.a"), settings.find("key.c")),
            (None, Some("d, e"))
        );
        settings.session = true;
        settings.save(&path).unwrap();
        assert!(Settings::load(&path).session);
    }
}
