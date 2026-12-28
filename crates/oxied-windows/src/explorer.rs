//! "Open with" of Explorer, only if the user asks for it. It is added for this
//! user alone, never changes which program opens a file, and is gone without
//! a trace when it is switched off.

use std::path::Path;

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteTreeW, RegGetValueW, RegSetKeyValueW,
};
use windows::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
use windows::core::{HSTRING, PCWSTR, Result, w};

/// The program as Windows lists it, and that it can open any file.
const PROGRAM: PCWSTR = w!(r"Software\Classes\Applications\ox.exe");
const COMMAND: PCWSTR = w!(r"Software\Classes\Applications\ox.exe\shell\open\command");
const LISTED: PCWSTR = w!(r"Software\Classes\*\OpenWithList\ox.exe");

fn check(code: WIN32_ERROR) -> Result<()> {
    if code == ERROR_SUCCESS || code == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        Err(code.to_hresult().into())
    }
}

fn set(key: PCWSTR, name: PCWSTR, value: &str) -> Result<()> {
    let value = HSTRING::from(value);
    let size = (value.len() as u32 + 1) * 2;
    // SAFETY: a text that ends with a zero, which its size counts.
    check(unsafe {
        let data = Some(value.as_ptr().cast());
        RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_SZ.0, data, size)
    })
}

/// The command that is registered now.
pub fn command() -> Option<String> {
    let mut buffer = [0u16; 1024];
    let mut size = size_of_val(&buffer) as u32;
    // SAFETY: writes at most `size` bytes into the buffer.
    let code = unsafe {
        let data = Some(buffer.as_mut_ptr().cast());
        let (key, size) = (HKEY_CURRENT_USER, Some(&raw mut size));
        RegGetValueW(key, COMMAND, None, RRF_RT_REG_SZ, None, data, size)
    };
    let len = (size as usize / 2).saturating_sub(1).min(buffer.len());
    (code == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&buffer[..len]))
}

fn command_for(exe: &Path) -> String {
    format!("\"{}\" \"%1\"", exe.display())
}

/// Whether this copy of the program is the one in the list.
pub fn listed(exe: &Path) -> bool {
    command().is_some_and(|now| now.eq_ignore_ascii_case(&command_for(exe)))
}

pub fn list(exe: &Path, on: bool) -> Result<()> {
    let done = if on {
        set(COMMAND, PCWSTR::null(), &command_for(exe))
            .and_then(|()| set(PROGRAM, w!("FriendlyAppName"), "Oxied"))
            .and_then(|()| set(LISTED, PCWSTR::null(), ""))
    } else {
        // SAFETY: deletes keys that only this program makes.
        unsafe {
            check(RegDeleteTreeW(HKEY_CURRENT_USER, PROGRAM))
                .and_then(|()| check(RegDeleteTreeW(HKEY_CURRENT_USER, LISTED)))
        }
    };
    // SAFETY: tells Explorer to look again; no pointers are passed.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    done
}
