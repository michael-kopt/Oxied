//! The formats that the program knows, and how comments look in them.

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

/// The place in [`LANGUAGES`] for a file with this name.
pub fn of_name(name: &str) -> usize {
    let name = name.to_ascii_lowercase();
    let fits = |language: &Language| language.names.iter().any(|end| name.ends_with(end));
    LANGUAGES.iter().position(fits).unwrap_or(0)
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
}
