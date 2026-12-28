//! Platform-independent core of Oxied.
//!
//! This crate owns the document side (sources of bytes) and the editor side
//! (tabs, rows, theme roles). It must never depend on window handles, UI
//! callbacks or toolkit types.

#![forbid(unsafe_code)]

pub mod added;
mod codepages;
pub mod compare;
pub mod convert;
pub mod digest;
pub mod document;
pub mod editor;
pub mod encoding;
pub mod find;
pub mod format;
pub mod hex;
pub mod highlight;
pub mod icon_kind;
pub mod ini;
pub mod inspect;
pub mod jump;
pub mod languages;
pub mod lines;
pub mod metrics;
pub mod ops;
pub mod pages;
pub mod patch;
pub mod pieces;
pub mod recovery;
pub mod rows;
pub mod save;
pub mod session;
pub mod settings;
pub mod source;
pub mod sums;
pub mod syntax;
pub mod tabs;
pub mod text;
pub mod theme;
pub mod tool;
pub mod tuning;

/// Product name shown in window titles and dialogs.
pub const APP_NAME: &str = "Oxied";

/// Version of the core, taken from the workspace manifest.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Support for tests that create files.
#[doc(hidden)]
pub mod testing {
    use std::path::PathBuf;

    /// Where tests create files: `OXIED_TEST_DIR` when set (`.cargo/config.toml`
    /// points it at a test folder), else the system temporary folder.
    /// How the program handles files, as far as std can do that.
    pub fn files() -> crate::save::Files {
        crate::save::Files {
            identify: |_| None,
            replace: |new, target| std::fs::rename(new, target),
            free: |_| None,
            links: |_| 1,
        }
    }

    pub fn temp_root() -> PathBuf {
        let root = std::env::var_os("OXIED_TEST_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        std::fs::create_dir_all(&root).expect("the test folder");
        root
    }
}
