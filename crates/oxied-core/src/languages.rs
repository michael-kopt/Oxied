//! The formats that the program knows, and how comments look in them.

use std::sync::OnceLock;

use crate::settings::Settings;

#[derive(Debug, PartialEq, Eq)]
pub struct Language {
    pub name: &'static str,
    /// Names of files, or endings that start with a dot.
    names: &'static [&'static str],
    pub line: Option<&'static str>,
    pub block: Option<(&'static str, &'static str)>,
}

const HASH: Option<&str> = Some("#");
const XML: Option<(&str, &str)> = Some(("<!--", "-->"));

const fn language(
    name: &'static str,
    names: &'static [&'static str],
    line: Option<&'static str>,
    block: Option<(&'static str, &'static str)>,
) -> Language {
    Language {
        name,
        names,
        line,
        block,
    }
}

/// The first is for files that are none of the others.
pub static LANGUAGES: [Language; 11] = [
    language("Plain Text", &[], None, None),
    language("EditorConfig", &[".editorconfig"], HASH, None),
    language("Git Ignore", &[".gitignore", ".gitattributes"], HASH, None),
    language("INI", &[".ini", ".cfg", ".inf", ".conf"], Some(";"), None),
    language("JSON", &[".json"], None, None),
    language("Markdown", &[".md", ".markdown"], None, XML),
    language(
        "PowerShell",
        &[".ps1", ".psm1", ".psd1"],
        HASH,
        Some(("<#", "#>")),
    ),
    language("Shell Script", &[".sh", ".bash", ".zsh"], HASH, None),
    language("TOML", &[".toml"], HASH, None),
    language(
        "XML",
        &[
            ".xml", ".xsd", ".xsl", ".svg", ".html", ".htm", ".xaml", ".csproj",
        ],
        None,
        XML,
    ),
    language("YAML", &[".yaml", ".yml"], HASH, None),
];

/// The names of files for each language, where the settings change them.
static NAMES: OnceLock<Vec<Vec<String>>> = OnceLock::new();

/// `files.shell_script` for the names of shell scripts.
fn key(language: &Language) -> String {
    let name = language.name.to_ascii_lowercase().replace(' ', "_");
    format!("files.{name}")
}

fn read(settings: &Settings) -> Vec<Vec<String>> {
    let own = |language: &Language| match settings.find(&key(language)) {
        Some(text) => {
            let names = text.split(',').map(|name| name.trim().to_ascii_lowercase());
            names.filter(|name| !name.is_empty()).collect()
        }
        None => language.names.iter().map(|&name| name.into()).collect(),
    };
    LANGUAGES.iter().map(own).collect()
}

/// Before anything else, once.
pub fn set(settings: &Settings) {
    let _ = NAMES.set(read(settings));
}

/// A line for each language, which changes nothing.
pub fn lines(has: impl Fn(&str) -> bool) -> String {
    let mut out = String::new();
    for language in LANGUAGES.iter().filter(|language| !has(&key(language))) {
        out += &format!("#{}={}\n", key(language), language.names.join(", "));
    }
    if !out.is_empty() {
        let what = "\n# Names or endings of files, for the language that a file has at first\n";
        out.insert_str(0, what);
    }
    out
}

/// The place in [`LANGUAGES`] for a file with this name.
pub fn of_name(name: &str) -> usize {
    find(NAMES.get_or_init(|| read(&Settings::parse(""))), name)
}

fn find(names: &[Vec<String>], name: &str) -> usize {
    let name = name.to_ascii_lowercase();
    let fits = |all: &Vec<String>| all.iter().any(|end| name.ends_with(end.as_str()));
    names.iter().position(fits).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_tells_the_language() {
        let name = |file| LANGUAGES[of_name(file)].name;
        assert_eq!(name("Setup.PS1"), "PowerShell");
        assert_eq!(name(".editorconfig"), "EditorConfig");
        assert_eq!(name("notes.txt"), "Plain Text");
        assert_eq!(name("new 1"), "Plain Text");
    }

    #[test]
    fn other_names_can_be_given() {
        let names = read(&Settings::parse(
            "files.toml=.toml, Cargo.lock\nfiles.ini=\n",
        ));
        assert_eq!(LANGUAGES[find(&names, "cargo.LOCK")].name, "TOML");
        assert_eq!(find(&names, "a.ini"), 0);
        assert_eq!(LANGUAGES[find(&names, "a.json")].name, "JSON");
    }
}
