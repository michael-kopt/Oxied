//! Asks for files to open, with the dialog of Windows.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::{
    FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT,
    FileOpenDialog, FileSaveDialog, IFileOpenDialog, IFileSaveDialog, IShellItem,
    SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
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

/// Where to save, starting from this path or name. It asks by itself before
/// a file is replaced. Runs a modal loop: hold no borrows.
pub fn ask_target(owner: HWND, title: &str, start: &Path) -> Option<PathBuf> {
    ask_save(owner, title, start).ok()
}

fn ask_save(owner: HWND, title: &str, start: &Path) -> Result<PathBuf> {
    // SAFETY: COM runs on this thread; the strings outlive the calls, and the
    // path is copied before it is freed.
    unsafe {
        let dialog: IFileSaveDialog =
            CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_OVERWRITEPROMPT)?;
        dialog.SetTitle(&HSTRING::from(title))?;
        if let Some(name) = start.file_name() {
            dialog.SetFileName(&HSTRING::from(name))?;
        }
        if let Some(folder) = start.parent().filter(|f| !f.as_os_str().is_empty()) {
            let folder = HSTRING::from(folder.as_os_str());
            let folder: Result<IShellItem> = SHCreateItemFromParsingName(&folder, None);
            if let Ok(folder) = folder {
                let _ = dialog.SetFolder(&folder);
            }
        }
        dialog.Show(Some(owner))?;
        let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = HSTRING::from_wide(name.as_wide()).to_os_string().into();
        CoTaskMemFree(Some(name.0.cast()));
        Ok(path)
    }
}
