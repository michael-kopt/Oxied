//! What saving needs from Windows, and where the files of the program are.

use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};

use oxied_core::APP_NAME;
use oxied_core::save::Files;
use oxied_core::settings::FILE_NAME;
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

/// For files that go when the program ends.
pub fn private_folder() -> Option<PathBuf> {
    Some(known("LOCALAPPDATA")?.join("edits"))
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
    Some(known("LOCALAPPDATA")?.join("session"))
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
