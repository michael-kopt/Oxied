//! One window has the session. A second start hands its files to it.

use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowExW, GetPropW, GetWindowThreadProcessId, IsIconic,
    SMTO_ABORTIFHUNG, SW_RESTORE, SendMessageTimeoutW, SetForegroundWindow, SetPropW, ShowWindow,
    WM_COPYDATA,
};
use windows::core::{PCWSTR, w};

/// Tells these messages from those of others.
const OPEN_FILES: usize = 0x4F78_6964;
/// On the window that has the session.
const MARK: PCWSTR = w!("OxiedSession");

/// Tells windows with other folders apart, such as that of a portable copy.
fn sign(folder: &Path) -> isize {
    let name = folder.to_string_lossy().to_lowercase();
    oxied_core::digest::hash(0, name.as_bytes()) as isize | 1
}

/// This window has the session in this folder.
pub fn mark(hwnd: HWND, folder: &Path) {
    let sign = HANDLE(sign(folder) as *mut _);
    // SAFETY: our own window; the value is not used as a handle.
    let _ = unsafe { SetPropW(hwnd, MARK, Some(sign)) };
}

fn find(class: PCWSTR, folder: &Path) -> Option<HWND> {
    let mut last = None;
    loop {
        // SAFETY: only looks for windows; both strings are static.
        unsafe {
            let hwnd = FindWindowExW(None, last, class, None).ok()?;
            if GetPropW(hwnd, MARK).0 as isize == sign(folder) {
                return Some(hwnd);
            }
            last = Some(hwnd);
        }
    }
}

/// Has the window with the session open these files and come to the front.
/// `false` when there is none that answers.
pub fn hand_over(class: PCWSTR, folder: &Path, paths: &[PathBuf]) -> bool {
    let Some(hwnd) = find(class, folder) else {
        return false;
    };
    let mut names: Vec<u16> = Vec::new();
    for path in paths {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.clone());
        names.extend(path.as_os_str().encode_wide().chain([0]));
    }
    let data = COPYDATASTRUCT {
        dwData: OPEN_FILES,
        cbData: (names.len() * 2) as u32,
        lpData: names.as_mut_ptr().cast(),
    };
    let mut answer = 0;
    // SAFETY: `data` and the names live until the call returns.
    unsafe {
        let mut process = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut process));
        let _ = AllowSetForegroundWindow(process);
        let data = LPARAM(&raw const data as isize);
        let flags = SMTO_ABORTIFHUNG;
        let sent = SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            WPARAM(0),
            data,
            flags,
            10_000,
            Some(&mut answer),
        );
        sent.0 != 0 && answer == 1
    }
}

/// The files that another start handed over, and shows the window.
pub fn taken_over(hwnd: HWND, lparam: LPARAM) -> Option<Vec<PathBuf>> {
    // SAFETY: Windows made this copy for the time of the message.
    let units = unsafe {
        let data = (lparam.0 as *const COPYDATASTRUCT).as_ref()?;
        if data.dwData != OPEN_FILES {
            return None;
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
        match data.cbData {
            0 => Vec::new(),
            count => {
                std::slice::from_raw_parts(data.lpData.cast::<u16>(), count as usize / 2).to_vec()
            }
        }
    };
    let names = units
        .split(|unit| *unit == 0)
        .filter(|name| !name.is_empty());
    Some(
        names
            .map(|n| std::ffi::OsString::from_wide(n).into())
            .collect(),
    )
}
