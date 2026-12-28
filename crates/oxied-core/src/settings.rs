//! What the user chooses: `ox.ini`, plain `key=value` lines that can be
//! changed by hand. Lines that are not understood stay as they are.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::ini;

pub const FILE_NAME: &str = "ox.ini";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Theme {
    /// As Windows is set.
    System,
    Light,
    Dark,
}

/// What is in front of the name of a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icons {
    None,
    /// By the type of the file.
    Generic,
    /// Those of Windows.
    System,
}

impl Icons {
    pub const ALL: [(Icons, &str); 3] = [
        (Icons::None, "none"),
        (Icons::Generic, "generic"),
        (Icons::System, "system"),
    ];

    fn name(self) -> &'static str {
        Self::ALL[self as usize].1
    }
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
    pub icons: Icons,
    /// A font whose characters are all of one width, and its points.
    pub font: String,
    pub font_size: u32,
    text: String,
    /// The values as they were read or written the last time.
    known: Vec<(&'static str, String)>,
}

/// Columns between tab stops.
pub const TABS: std::ops::RangeInclusive<usize> = 1..=16;

impl Default for Settings {
    fn default() -> Self {
        Self::parse(&ini::complete(""))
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
                .filter(|tab| TABS.contains(tab))
                .unwrap_or(crate::rows::TAB),
            tab_spaces: find("tab_spaces") == Some(1),
            history: find("clipboard_history") != Some(0),
            theme: match find("theme") {
                Some(1) => Theme::Light,
                Some(2) => Theme::Dark,
                _ => Theme::System,
            },
            icons: Icons::Generic,
            font: String::new(),
            font_size: find("font_size").map_or(10, |size| size.clamp(5, 72) as u32),
            text: text.to_owned(),
            known: Vec::new(),
        }
        .with_texts()
    }

    fn with_texts(mut self) -> Self {
        let font = self.find("font").filter(|font| !font.is_empty());
        self.font = font.unwrap_or("Consolas").to_owned();
        let icons = self.find("icons").unwrap_or_default().to_lowercase();
        let icons = Icons::ALL.iter().find(|(_, name)| *name == icons);
        self.icons = icons.map_or(Icons::Generic, |(icons, _)| *icons);
        self.known = self.values();
        self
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

    /// Changes one line and leaves the others.
    pub fn set(&mut self, key: &str, value: impl std::fmt::Display) {
        self.text = ini::set(&self.text, key, &value.to_string());
    }

    /// Takes a value back to the usual one.
    pub fn remove(&mut self, key: &str) {
        self.text = ini::remove(&self.text, key);
    }

    /// What is in the file now, as the user may have changed it since.
    pub fn adopt(&mut self, path: &Path) {
        if let Ok(text) = fs::read_to_string(path) {
            self.text = text;
        }
    }

    fn values(&self) -> Vec<(&'static str, String)> {
        let on = |on: bool| u8::from(on).to_string();
        vec![
            ("session", on(self.session)),
            ("auto_reload", on(self.auto_reload)),
            ("final_newline", on(self.final_newline)),
            ("tab", self.tab.to_string()),
            ("tab_spaces", on(self.tab_spaces)),
            ("clipboard_history", on(self.history)),
            ("theme", (self.theme as u8).to_string()),
            ("icons", self.icons.name().into()),
            ("keep_after_ms", self.keep_after.as_millis().to_string()),
            ("copy_limit_mb", (self.copy_limit >> 20).to_string()),
            ("font", self.font.clone()),
            ("font_size", self.font_size.to_string()),
            (
                "ansi",
                self.ansi.map(|page| page.to_string()).unwrap_or_default(),
            ),
        ]
    }

    /// The file is complete at any time, and the last one stays as `.bak`.
    pub fn save(&mut self, path: &Path) -> io::Result<()> {
        self.adopt(path);
        self.write(path)
    }

    /// The same, but what is in the file is lost, except for its `.bak`.
    pub fn write(&mut self, path: &Path) -> io::Result<()> {
        self.text = ini::complete(&self.text);
        let values = self.values();
        for (at, (key, value)) in values.iter().enumerate() {
            let same = self.known.get(at).is_some_and(|(_, old)| old == value);
            if value.is_empty() {
                if !same {
                    self.remove(key);
                }
            } else if !same || self.find(key).is_none() {
                self.set(key, value);
            }
        }
        self.known = values;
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
        settings.icons = Icons::System;
        settings.save(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\n# mine\nsession = 0\n") && text.contains("\nfuture=x\n"));
        assert!(text.contains("\nauto_reload=1\n") && text.contains("\nicons=system\n"));
        assert!(text.contains("\n#dark.text=#FFFFFF\n") && text.contains("\n#files.toml=.toml\n"));
        let again = Settings::load(&path);
        assert!(again.auto_reload && again.icons == Icons::System);
        // What was changed by hand meanwhile stays.
        let own = text.replace("theme=0", "theme=2");
        fs::write(&path, own.replace("#cache_mb=128", "cache_mb=9")).unwrap();
        settings.tab = 8;
        settings.save(&path).unwrap();
        settings.save(&path).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("\ntheme=2\n") && text.contains("\ntab=8\n"));
        assert_eq!(text.matches("cache_mb=9\n").count(), 1);
        assert_eq!(text.matches("font=Consolas\n").count(), 1);
        settings.session = true;
        settings.ansi = Some(1251);
        settings.save(&path).unwrap();
        assert!(Settings::load(&path).session);
        assert_eq!(Settings::load(&path).ansi, Some(1251));
        settings.ansi = None;
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path).ansi, None);
        assert_eq!(settings.find("future"), Some("x"));
    }
}
