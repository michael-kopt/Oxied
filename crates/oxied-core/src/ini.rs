//! How `ox.ini` is arranged: sections, and in them a line for every value.
//! A line with a `#` before it has the usual value and changes nothing. The
//! sections are only for reading; a key counts wherever it is.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use crate::{icon_kind, languages, theme, tuning};

/// A value with its explanation.
#[derive(Debug, Clone)]
pub struct Item {
    pub section: &'static str,
    pub key: String,
    pub usual: String,
    pub what: String,
    /// Written as a line that counts.
    pub on: bool,
}

impl Item {
    pub fn new(section: &'static str, key: &str, usual: &str, what: &str) -> Self {
        Self {
            section,
            key: key.into(),
            usual: usual.into(),
            what: what.into(),
            on: false,
        }
    }

    fn lines(&self) -> String {
        let sign = if self.on { "" } else { "#" };
        format!("{}{sign}{}={}\n", self.comment(), self.key, self.usual)
    }

    fn comment(&self) -> String {
        match self.what.as_str() {
            "" => String::new(),
            what => format!("# {what}\n"),
        }
    }
}

/// In the order of the file, with what is said about all of a section.
const SECTIONS: [(&str, &str); 15] = [
    ("Display", ""),
    ("Editing", ""),
    ("Files", ""),
    ("Kept changes", ""),
    ("Clipboard and filling", ""),
    ("Search and compare", ""),
    ("Highlighting", ""),
    ("Input", ""),
    ("Light theme", "Red, green and blue in hex"),
    ("Dark theme", "Red, green and blue in hex"),
    (
        "Languages",
        "Names or endings of files, for the language that a file has at first",
    ),
    (
        "Icons",
        "Which icon by type files with these extensions have",
    ),
    (
        "Shortcuts",
        "Several are separated by commas; nothing after the = means none",
    ),
    ("Other", ""),
    ("", ""),
];

const HEADER: &str = "\
# Settings of Oxied. What is changed here counts from the next start.
# A line with # before it has the usual value: remove the # to change it.
";

/// What version 1.0.0 wrote between its lines.
const OLD: [&str; 16] = [
    "Settings of Oxied. Changes count from the next start.",
    "Columns between tab stops (1 to 16)",
    "The font of the views, with characters of one width, and its size in points",
    "Shortcuts. Remove the # before a line to change one; separate several with commas.",
    "Colors of the two themes: red, green and blue in hex",
    "Names or endings of files, for the language that a file has at first",
    "Window",
    "Files",
    "Kept changes",
    "Text",
    "Colors for languages",
    "Search and compare",
    "Copying and filling",
    "Input",
    "The theme: 0 as Windows is set, 1 light, 2 dark",
    // And 1.0.0 with sections.
    "Size of the window at the start, at 96 DPI (200 to 20000)",
];

static SHORTCUTS: OnceLock<Vec<(String, String)>> = OnceLock::new();

/// The keys for commands, which only the frontend knows. Once, before the
/// first settings are read.
pub fn set_shortcuts(all: Vec<(String, String)>) {
    let _ = SHORTCUTS.set(all);
}

/// What is chosen in the window for the settings, or was there from the start.
fn main_items() -> Vec<Item> {
    let on = |section, key, usual, what| Item {
        on: true,
        ..Item::new(section, key, usual, what)
    };
    let (display, editing, files) = ("Display", "Editing", "Files");
    let kept = "Kept changes";
    vec![
        on(
            display,
            "theme",
            "0",
            "The theme: 0 as Windows is set, 1 light, 2 dark",
        ),
        on(
            display,
            "font",
            "Consolas",
            "The font of the views, with characters of one width",
        ),
        on(display, "font_size", "10", "Its size in points (5 to 72)"),
        on(
            display,
            "icons",
            "generic",
            "Icons on tabs: none, generic (by type of file) or system (those of Windows)",
        ),
        on(editing, "tab", "4", "Columns between tab stops (1 to 16)"),
        on(
            editing,
            "tab_spaces",
            "0",
            "Indent with spaces instead of tabs",
        ),
        on(
            editing,
            "final_newline",
            "0",
            "Add a line break at the end when a text without one is saved",
        ),
        Item::new(
            editing,
            "ansi",
            "",
            "The code page that ANSI means, such as 1251; without it that of Windows",
        ),
        Item::new(
            editing,
            "format_command",
            crate::tool::USUAL,
            "The program for Format, except for JSON and XML; {config} is dprint.json beside ox.exe",
        ),
        on(
            files,
            "auto_reload",
            "0",
            "Read files again without asking when another program changes them",
        ),
        on(
            files,
            "copy_limit_mb",
            "64",
            "Files up to this many MB are copied before the first change",
        ),
        Item::new(
            files,
            "data_folder",
            "",
            "Another folder for kept changes and temporary files, from that of ox.exe",
        ),
        on(
            kept,
            "session",
            "1",
            "Open the same tabs again, with changes that are not saved (1 or 0)",
        ),
        on(
            kept,
            "keep_after_ms",
            "1000",
            "Milliseconds after which a change is kept for a crash, at most",
        ),
        on(
            "Clipboard and filling",
            "clipboard_history",
            "1",
            "Remember what was copied until Oxied ends",
        ),
    ]
}

/// Every value there is, in the order of the file.
fn catalog() -> Vec<Item> {
    let mut all = main_items();
    all.extend(tuning::items());
    all.extend(theme::items());
    all.extend(languages::items());
    all.extend(icon_kind::items());
    let shortcuts = SHORTCUTS.get().into_iter().flatten();
    all.extend(shortcuts.map(|(key, keys)| Item::new("Shortcuts", key, keys, "")));
    all.sort_by_key(|item| SECTIONS.iter().position(|(name, _)| *name == item.section));
    all
}

/// The key of a line that counts.
fn active(line: &str) -> Option<&str> {
    let line = line.trim();
    let (key, _) = line.split_once('=').filter(|_| !line.starts_with('#'))?;
    Some(key.trim())
}

/// The key of a line that would count without its `#`.
fn silent(line: &str) -> Option<&str> {
    let line = line.trim().strip_prefix('#')?;
    let (key, _) = line.trim_start_matches('#').split_once('=')?;
    Some(key.trim())
}

fn head(line: &str) -> Option<&str> {
    line.trim().strip_prefix('[')?.strip_suffix(']')
}

/// The file with all of its sections and values. Lines that count, comments
/// of the user and lines that nobody knows are all taken over.
pub fn complete(text: &str) -> String {
    let catalog = catalog();
    match text.lines().any(|line| head(line).is_some()) {
        true => fill(text, &catalog),
        false => arrange(text, &catalog),
    }
}

/// Sorts a file without sections, as version 1.0.0 wrote it.
fn arrange(text: &str, catalog: &[Item]) -> String {
    let known: HashSet<&str> = catalog.iter().map(|item| item.key.as_str()).collect();
    let mut ours: HashSet<&str> = catalog.iter().map(|item| item.what.as_str()).collect();
    ours.extend(OLD);
    let mut own: HashMap<&str, String> = HashMap::new();
    let (mut other, mut comments) = (String::new(), String::new());
    for line in text.lines().map(str::trim) {
        if let Some(key) = active(line) {
            let lines = std::mem::take(&mut comments) + line + "\n";
            match known.get(key) {
                Some(key) if !own.contains_key(key) => {
                    own.insert(key, lines);
                }
                _ => other += &lines,
            }
            continue;
        }
        let said = line.trim_start_matches('#').trim();
        if line.is_empty() || silent(line).is_some_and(|key| known.contains(key)) {
            other += &std::mem::take(&mut comments);
        } else if !ours.contains(said) {
            comments += &format!("{line}\n");
        }
    }
    other += &comments;
    let mut out = HEADER.to_owned();
    for (name, about) in SECTIONS {
        let items = catalog.iter().filter(|item| item.section == name);
        let lines: String = items
            .map(|item| match own.get(item.key.as_str()) {
                Some(lines) => item.comment() + lines,
                None => item.lines(),
            })
            .collect();
        let lines = if name == "Other" { &other } else { &lines };
        if !lines.is_empty() {
            out += &format!("\n[{name}]\n");
            if !about.is_empty() {
                out += &format!("# {about}\n");
            }
            out += lines;
        }
    }
    out
}

/// Adds what is missing to its section.
fn fill(text: &str, catalog: &[Item]) -> String {
    let keys = |line| active(line).or_else(|| silent(line));
    let there: HashSet<&str> = text.lines().filter_map(keys).collect();
    let missing = catalog
        .iter()
        .filter(|item| !there.contains(item.key.as_str()));
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    for item in missing {
        insert(&mut lines, item.section, item.lines().trim_end());
    }
    lines.join("\n") + "\n"
}

/// Puts lines at the end of a section, which is made if there is none.
fn insert(lines: &mut Vec<String>, section: &str, new: &str) {
    let Some(start) = lines.iter().position(|line| head(line) == Some(section)) else {
        lines.extend([String::new(), format!("[{section}]"), new.to_owned()]);
        return;
    };
    let next = lines[start + 1..].iter().position(|l| head(l).is_some());
    let mut end = next.map_or(lines.len(), |next| start + 1 + next);
    while lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    lines.insert(end, new.to_owned());
}

/// Changes one line, which counts then, and leaves the others.
pub fn set(text: &str, key: &str, value: &str) -> String {
    let line = format!("{key}={value}");
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let place = lines.iter().position(|line| active(line) == Some(key));
    let place = place.or_else(|| lines.iter().position(|line| silent(line) == Some(key)));
    match place {
        Some(at) => lines[at] = line,
        None => {
            let catalog = catalog();
            let item = catalog.iter().find(|item| item.key == key);
            insert(&mut lines, item.map_or("Files", |item| item.section), &line);
        }
    }
    lines.join("\n") + "\n"
}

/// Takes a value back to the usual one.
pub fn remove(text: &str, key: &str) -> String {
    let catalog = catalog();
    let item = catalog.iter().find(|item| item.key == key);
    let mut out = String::new();
    for line in text.lines() {
        if active(line) != Some(key) {
            out += &format!("{line}\n");
        } else if let Some(item) = item {
            out += &format!("#{key}={}\n", item.usual);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_value_is_there_once_and_in_a_section() {
        let text = complete("");
        let all = catalog();
        assert!(all.len() > 100);
        for item in &all {
            assert!(SECTIONS.iter().any(|(name, _)| *name == item.section));
            let same = |line: &&str| active(line).or_else(|| silent(line)) == Some(&item.key);
            assert_eq!(text.lines().filter(same).count(), 1, "{}", item.key);
        }
        assert!(text.contains("\n[Display]\n# The theme:"));
        assert!(!text.contains("[Other]"));
        // It is complete.
        assert_eq!(complete(&text), text);
    }

    #[test]
    fn a_file_without_sections_is_sorted() {
        let old = "# Settings of Oxied. Changes count from the next start.\n\
                   # Open the same tabs again, with changes that are not saved (1 or 0)\n\
                   session=0\n# I like it small\ntab = 2\n\n# Window\n\
                   # Size of the window at the start, at 96 DPI (200 to 20000)\n\
                   #window_width=1200\ncache_mb=512\n# about nothing\n\nfuture=x\ntab=3\n\
                   # Colors of the two themes: red, green and blue in hex\n#light.ground=#ECECEC\n";
        let new = complete(old);
        assert!(new.contains("(1 to 16)\n# I like it small\ntab = 2\n"));
        assert!(new.contains("\nsession=0\n") && new.contains("\ncache_mb=512\n"));
        assert!(new.contains("\n#window_width=1200\n"));
        assert!(new.ends_with("\n[Other]\n# about nothing\nfuture=x\ntab=3\n"));
        assert_eq!(complete(&new), new);
    }

    #[test]
    fn lines_are_changed_where_they_are() {
        let text = complete("");
        let new = set(&text, "cache_mb", "9");
        assert_eq!(new, text.replace("#cache_mb=128", "cache_mb=9"));
        assert_eq!(remove(&new, "cache_mb"), text);
        let new = set(&text, "move_data_from", "C:\\x");
        assert!(new.contains("\nmove_data_from=C:\\x\n\n[Kept changes]\n"));
        assert_eq!(remove(&new, "move_data_from"), text);
        // What a user takes out comes back to its section.
        let less = text.replace("#cache_mb=128\n", "");
        assert!(complete(&less).contains("#cache_mb=128\n\n[Kept changes]\n"));
    }
}
