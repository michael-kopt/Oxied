//! Asks for files to open, with the dialog of Windows.

use std::path::PathBuf;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::{
    FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FileOpenDialog, IFileOpenDialog,
    SIGDN_FILESYSPATH,
};
use windows::core::{HSTRING, Result};

/// The chosen files; none when the user cancels. Runs a modal loop: hold no
/// borrows.
pub fn ask_files(owner: HWND) -> Vec<PathBuf> {
    ask(owner).unwrap_or_default()
}

fn ask(owner: HWND) -> Result<Vec<PathBuf>> {
    // SAFETY: COM runs on this thread; each path is copied before it is freed.
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        let options = FOS_FORCEFILESYSTEM | FOS_ALLOWMULTISELECT | FOS_FILEMUSTEXIST;
        dialog.SetOptions(dialog.GetOptions()? | options)?;
        dialog.Show(Some(owner))?;
        let items = dialog.GetResults()?;
        let mut paths = Vec::new();
        for index in 0..items.GetCount()? {
            let name = items.GetItemAt(index)?.GetDisplayName(SIGDN_FILESYSPATH)?;
            paths.push(HSTRING::from_wide(name.as_wide()).to_os_string().into());
            CoTaskMemFree(Some(name.0.cast()));
        }
        Ok(paths)
    }
}
