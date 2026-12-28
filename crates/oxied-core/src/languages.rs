//! The formats that the program knows, and how comments look in them.

use std::sync::OnceLock;

use crate::ini::Item;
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

const SLASHES: Option<&str> = Some("//");
const STARS: Option<(&str, &str)> = Some(("/*", "*/"));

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
pub static LANGUAGES: [Language; 17] = [
    language("Plain Text", &[], None, None),
    language("Batch", &[".bat", ".cmd"], Some("rem"), None),
    language("EditorConfig", &[".editorconfig"], HASH, None),
    language("Git Ignore", &[".gitignore", ".gitattributes"], HASH, None),
    language("INI", &[".ini", ".cfg", ".inf", ".conf"], Some(";"), None),
    language(
        "JavaScript",
        &[".js", ".mjs", ".cjs", ".jsx"],
        SLASHES,
        STARS,
    ),
    language("JSON", &[".json"], None, None),
    language("Lua", &[".lua"], Some("--"), Some(("--[[", "]]"))),
    language("Markdown", &[".md", ".markdown"], None, XML),
    language(
        "PowerShell",
        &[".ps1", ".psm1", ".psd1"],
        HASH,
        Some(("<#", "#>")),
    ),
    language("Python", &[".py", ".pyw", ".pyi"], HASH, None),
    language("Shell Script", &[".sh", ".bash", ".zsh"], HASH, None),
    language("SQL", &[".sql"], Some("--"), STARS),
    language("TOML", &[".toml"], HASH, None),
    language(
        "TypeScript",
        &[".ts", ".mts", ".cts", ".tsx"],
        SLASHES,
        STARS,
    ),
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

/// The lines for `ox.ini`.
pub fn items() -> Vec<Item> {
    let item = |language: &Language| {
        Item::new("Languages", &key(language), &language.names.join(", "), "")
    };
    LANGUAGES.iter().skip(1).map(item).collect()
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

/// The name of a file by which a program knows a text in this language. It is
/// not that of the file, which could be anything, but may have its ending.
/// `None` when there is no formatter.
pub fn sample_name(language: usize, file: &str) -> Option<String> {
    const NONE: [&str; 4] = ["Plain Text", "Batch", "Git Ignore", "PowerShell"];
    // These have rules of their own.
    const OWN: [&str; 9] = [
        ".tsx", ".mts", ".cts", ".jsx", ".mjs", ".cjs", ".pyi", ".bash", ".zsh",
    ];
    let language = LANGUAGES.get(language)?;
    if NONE.contains(&language.name) {
        return None;
    }
    let file = file.to_ascii_lowercase();
    let own = |name: &&&str| OWN.contains(*name) && file.ends_with(**name);
    let ending = language.names.iter().find(own).or(language.names.first())?;
    Some(format!("text{ending}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_tells_the_language() {
        let name = |file| LANGUAGES[of_name(file)].name;
        assert_eq!(name("Setup.PS1"), "PowerShell");
        assert_eq!(name(".editorconfig"), "EditorConfig");
        assert_eq!(name("a.js"), "JavaScript");
        assert_eq!(name("a.json"), "JSON");
        assert_eq!(name("a.d.ts"), "TypeScript");
        assert_eq!(name("RUN.CMD"), "Batch");
        assert_eq!(name("notes.txt"), "Plain Text");
        assert_eq!(name("new 1"), "Plain Text");
    }

    #[test]
    fn a_formatter_gets_a_name_that_it_knows() {
        let name = |language, file| {
            let place = LANGUAGES.iter().position(|one| one.name == language);
            sample_name(place.unwrap(), file).unwrap_or_default()
        };
        assert_eq!(name("TypeScript", "--A.TSX"), "text.tsx");
        assert_eq!(name("TypeScript", "new 1"), "text.ts");
        assert_eq!(name("INI", "a.conf"), "text.ini");
        assert_eq!(name("Python", "a.pyw"), "text.py");
        assert_eq!(name("EditorConfig", ".editorconfig"), "text.editorconfig");
        assert_eq!(name("PowerShell", "a.ps1"), "");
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
