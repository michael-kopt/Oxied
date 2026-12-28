//! What saving needs from Windows, and where the files of the program are.

use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use oxied_core::APP_NAME;
use oxied_core::recovery::{self, Store};
use oxied_core::save::Files;
use oxied_core::settings::{FILE_NAME, Settings};
use oxied_core::source::FileId;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Globalization::{
    GetLocaleInfoEx, LOCALE_IDEFAULTANSICODEPAGE, LOCALE_NAME_SYSTEM_DEFAULT, LOCALE_RETURN_NUMBER,
};
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ID_INFO, FileIdInfo, GetDiskFreeSpaceExW,
    GetFileInformationByHandle, GetFileInformationByHandleEx, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    REPLACE_FILE_FLAGS, ReplaceFileW,
};
use windows::core::PCWSTR;

pub const FILES: Files = Files {
    identify,
    replace,
    free,
    links,
};

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

/// The volume and the number of a file on it, where there are such.
pub fn identify(file: &File) -> Option<FileId> {
    let mut info = FILE_ID_INFO::default();
    // SAFETY: the handle is open during the call; `info` has the stated size.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileIdInfo,
            (&raw mut info).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
        .ok()?;
    }
    let number = u128::from_le_bytes(info.FileId.Identifier);
    Some((info.VolumeSerialNumber, number))
}

fn links(path: &Path) -> u32 {
    let Ok(file) = File::open(path) else {
        return 1;
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is open during the call; `info` is a live
    // out-parameter.
    let result = unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) };
    result.map_or(1, |()| info.nNumberOfLinks)
}

/// An old file passes on its permissions, attributes, streams and time of
/// creation.
fn replace(new: &Path, target: &Path) -> io::Result<()> {
    let there = target.exists();
    let (new, target) = (wide(new), wide(target));
    let (new, target) = (PCWSTR(new.as_ptr()), PCWSTR(target.as_ptr()));
    // SAFETY: both strings end with a zero and outlive the calls.
    let result = unsafe {
        if there {
            ReplaceFileW(target, new, None, REPLACE_FILE_FLAGS(0), None, None)
        } else {
            MoveFileExW(new, target, MOVEFILE_WRITE_THROUGH)
        }
    };
    result.map_err(in_words)
}

/// An error of Win32, for a message in words.
fn in_words(error: windows::core::Error) -> io::Error {
    match error.code().0 as u32 {
        code if code >> 16 == 0x8007 => io::Error::from_raw_os_error((code & 0xFFFF) as i32),
        _ => io::Error::other(error.message()),
    }
}

/// Gives a file another name in its folder. Never replaces another file.
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (wide(from), wide(to));
    // SAFETY: both strings end with a zero and outlive the call.
    let result = unsafe {
        MoveFileExW(
            PCWSTR(from.as_ptr()),
            PCWSTR(to.as_ptr()),
            MOVEFILE_WRITE_THROUGH,
        )
    };
    result.map_err(in_words)
}

fn free(folder: &Path) -> Option<u64> {
    let folder = wide(folder);
    let mut free = 0;
    // SAFETY: the string ends with a zero; `free` is a live out-parameter.
    unsafe {
        GetDiskFreeSpaceExW(PCWSTR(folder.as_ptr()), Some(&raw mut free), None, None).ok()?;
    }
    Some(free)
}

fn known(variable: &str) -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os(variable)?).join(APP_NAME))
}

/// Where this program keeps its data until it ends.
static DATA: OnceLock<PathBuf> = OnceLock::new();

/// In the settings: a folder for the data, from that of the program.
const FOLDER: &str = "data_folder";
/// In the settings: where the data was, until it is moved.
const FROM: &str = "move_data_from";

fn beside(name: &str) -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.with_file_name(name))
}

/// Whether the settings are beside the program.
pub fn portable() -> bool {
    beside(FILE_NAME).is_some_and(|path| path.exists())
}

pub fn data_folder() -> Option<PathBuf> {
    DATA.get().cloned().or_else(|| known("LOCALAPPDATA"))
}

/// Finds the folder for the data. Moves what is kept there, when the user
/// chose another one. Gives back what has to be told.
pub fn start(settings: &mut Settings, may_move: bool) -> Option<String> {
    let named = settings.find(FOLDER).filter(|name| !name.is_empty());
    let new = match named {
        Some(name) => beside(name)?,
        None if portable() => beside("data")?,
        None => known("LOCALAPPDATA")?,
    };
    let from = settings.find(FROM).filter(|from| !from.is_empty());
    let Some(old) = from.filter(|_| may_move).map(PathBuf::from) else {
        let _ = DATA.set(new);
        return None;
    };
    match move_session(&old, &new) {
        Ok(()) => {
            settings.remove(FROM);
            let _ = DATA.set(new);
            let path = settings_file()?;
            let saved = settings.write(&path);
            saved
                .err()
                .map(|error| format!("{} was not written: {error}", path.display()))
        }
        Err(error) => {
            let note = format!(
                "The changes that are not saved are still in {}: {error}",
                old.display()
            );
            let _ = DATA.set(old);
            Some(note)
        }
    }
}

/// Whether a folder has tabs or changes that were kept.
fn has_data(folder: &Path) -> bool {
    let tabs = recovery::read_session(folder).is_some_and(|text| text.contains("[tab]"));
    let other = |name: &std::ffi::OsStr| {
        let name = name.to_string_lossy();
        name != "in-use" && !name.starts_with("session.")
    };
    tabs || std::fs::read_dir(folder)
        .is_ok_and(|entries| entries.flatten().any(|entry| other(&entry.file_name())))
}

/// Why a folder is not used for what comes from another one.
fn taken(folder: &Path) -> String {
    format!(
        "there are other tabs or changes in {}. Close them first in the Oxied that has them",
        folder.display()
    )
}

fn move_session(old: &Path, new: &Path) -> io::Result<()> {
    use std::fs;
    let (from, to) = (old.join("session"), new.join("session"));
    if from == to || !has_data(&from) {
        return Ok(());
    }
    if has_data(&to) {
        return Err(io::Error::other(taken(&to)));
    }
    // Fails while another window has it.
    drop(Store::open(&from)?);
    fs::create_dir_all(new)?;
    if to.exists() {
        fs::remove_dir_all(&to)?;
    }
    if fs::rename(&from, &to).is_ok() {
        return Ok(());
    }
    // Another drive. The old one stays until the new one is complete.
    let part = new.join("session.part");
    if part.exists() {
        fs::remove_dir_all(&part)?;
    }
    fs::create_dir_all(&part)?;
    for entry in fs::read_dir(&from)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            let target = part.join(entry.file_name());
            fs::copy(entry.path(), &target)?;
            File::options().write(true).open(&target)?.sync_all()?;
        }
    }
    fs::rename(&part, &to)?;
    let _ = fs::remove_dir_all(&from);
    Ok(())
}

/// Puts the settings beside the program or back into the folder of the user.
/// The data follows at the next start.
pub fn set_portable(on: bool, settings: &mut Settings) -> std::result::Result<PathBuf, String> {
    let none = || "there is no folder for them".to_string();
    let own = beside(FILE_NAME).ok_or_else(none)?;
    let now = data_folder().ok_or_else(none)?;
    let (file, data) = if on {
        (own.clone(), beside("data").ok_or_else(none)?)
    } else {
        let file = known("APPDATA").ok_or_else(none)?.join(FILE_NAME);
        (file, known("LOCALAPPDATA").ok_or_else(none)?)
    };
    if data != now && has_data(&data.join("session")) {
        return Err(taken(&data.join("session")));
    }
    let fail = |error: io::Error| error.to_string();
    std::fs::create_dir_all(&data).map_err(fail)?;
    let mut new = settings.clone();
    new.remove(FOLDER);
    new.remove(FROM);
    if data != now {
        new.set(FROM, now.display());
    }
    new.write(&file).map_err(fail)?;
    if !on {
        std::fs::rename(&own, own.with_added_extension("bak")).map_err(fail)?;
    }
    *settings = new;
    Ok(file)
}

/// For files that go when the program ends.
pub fn private_folder() -> Option<PathBuf> {
    Some(data_folder()?.join("edits"))
}

/// The free space for them.
pub fn private_room() -> Option<u64> {
    let folder = private_folder()?;
    // It may not be there yet.
    folder.ancestors().find_map(free)
}

/// The code page of the system for programs without Unicode. `GetACP` would
/// say UTF-8, because the manifest makes that the page of this process.
pub fn ansi_page() -> Option<u32> {
    let mut page = [0_u16; 2];
    let what = LOCALE_IDEFAULTANSICODEPAGE | LOCALE_RETURN_NUMBER;
    // SAFETY: a name of a constant; the number fits into two units.
    let written = unsafe { GetLocaleInfoEx(LOCALE_NAME_SYSTEM_DEFAULT, what, Some(&mut page)) };
    (written == 2).then(|| u32::from(page[0]) | u32::from(page[1]) << 16)
}

/// For what has to be there after a crash.
pub fn session_folder() -> Option<PathBuf> {
    Some(data_folder()?.join("session"))
}

/// Beside the program, if there is one; that is for sticks and the like.
pub fn settings_file() -> Option<PathBuf> {
    let beside = std::env::current_exe().ok()?.with_file_name(FILE_NAME);
    if beside.exists() {
        return Some(beside);
    }
    Some(known("APPDATA")?.join(FILE_NAME))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn kept_changes_move_and_replace_none() {
        let root = oxied_core::testing::temp_root().join("move");
        let _ = fs::remove_dir_all(&root);
        let (old, new) = (root.join("old"), root.join("new"));
        move_session(&old, &new).unwrap();
        assert!(!new.exists());
        fs::create_dir_all(old.join("session")).unwrap();
        fs::write(old.join("session").join("tabs"), "a").unwrap();
        // While a window has it, it stays.
        let open = Store::open(&old.join("session")).unwrap();
        assert!(move_session(&old, &new).is_err());
        drop(open);
        fs::create_dir_all(new.join("session")).unwrap();
        for name in ["in-use", "session.txt"] {
            fs::write(new.join("session").join(name), "version=1\n").unwrap();
        }
        move_session(&old, &new).unwrap();
        assert_eq!(fs::read(new.join("session").join("tabs")).unwrap(), b"a");
        assert!(!old.join("session").exists());
        fs::create_dir_all(old.join("session")).unwrap();
        fs::write(old.join("session").join("tabs"), "b").unwrap();
        assert!(move_session(&old, &new).is_err());
        assert_eq!(fs::read(new.join("session").join("tabs")).unwrap(), b"a");
    }

    #[test]
    fn a_file_is_replaced_while_it_is_open() {
        let folder = oxied_core::testing::temp_root().join("replace");
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let (new, target) = (folder.join("new"), folder.join("target"));
        for there in [false, true] {
            fs::write(&new, b"new").unwrap();
            let id = identify(&File::open(&new).unwrap());
            // As the editor holds a large file: others may read or delete it.
            let mut options = File::options();
            std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 1 | 4);
            let old = options.read(true).open(&target);
            assert_eq!(old.is_ok(), there);
            let long = fs::canonicalize(&folder).unwrap();
            replace(&long.join("new"), &long.join("target")).unwrap();
            assert_eq!(fs::read(&target).unwrap(), b"new");
            assert_eq!(identify(&File::open(&target).unwrap()), id);
            assert!(!new.exists());
        }
        assert_eq!(links(&target), 1);
        assert!(free(&folder).is_some_and(|free| free > 0));
        assert!(private_room().is_some_and(|room| room > 0));
        assert!(ansi_page().is_some_and(|page| page > 0));
    }

    /// The tables against those of Windows, which has no page for some.
    #[test]
    fn the_tables_are_those_of_windows() {
        use oxied_core::encoding::{Encoding, decode};
        use windows::Win32::Globalization::{MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};
        let mut checked = 0;
        for encoding in Encoding::ALL {
            let (label, page) = (encoding.label(), encoding.page());
            let own = label.starts_with("OEM") || label.contains("Windows-125") || page == 874;
            if !own && page != 20866 {
                continue;
            }
            for byte in 0x80..=0xFF_u8 {
                let mut wide = [0; 4];
                // SAFETY: both buffers are live and of the stated lengths.
                let count = unsafe {
                    let flags = MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0);
                    MultiByteToWideChar(page, flags, &[byte], Some(&mut wide))
                };
                assert_eq!(count, 1, "{label} {byte:X}");
                let ours = decode(encoding, &[byte], 0, true).unwrap().0;
                // Where it has nothing, Windows takes characters for private use.
                if ours == '\u{FFFD}' {
                    assert!((0xE000..0xF900).contains(&wide[0]), "{label} {byte:X}");
                } else {
                    assert_eq!(u32::from(ours), u32::from(wide[0]), "{label} {byte:X}");
                }
            }
            checked += 1;
        }
        assert_eq!(checked, 27);
    }
}
