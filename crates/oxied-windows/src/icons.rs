//! The icons on tabs: none, by the type of a file, or those of Windows.
//!
//! Icons of Windows are looked up by a thread of their own, as the shell may
//! load handlers of other programs or wait for a network. Until one is there,
//! and where there is none, the tab has the icon by type.

use std::collections::HashMap;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use oxied_core::icon_kind::IconKind;
use oxied_core::settings::Icons;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_NORMAL, FILE_FLAGS_AND_ATTRIBUTES};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Controls::{HIMAGELIST, ImageList_Destroy, ImageList_ReplaceIcon};
use windows::Win32::UI::Shell::{
    SHFILEINFOW, SHGFI_FLAGS, SHGFI_ICON, SHGFI_SMALLICON, SHGFI_SYSICONINDEX,
    SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON, PostMessageW, WM_APP};
use windows::core::PCWSTR;

use crate::glyphs;
use crate::palette::Palette;

/// lParam is a boxed [`Found`].
pub const WM_APP_ICON: u32 = WM_APP + 17;

/// An icon of Windows for a file.
pub struct Found {
    path: PathBuf,
    /// Its number in the list of Windows and a handle, which the receiver
    /// destroys. As a number, since handles do not go to other threads.
    icon: Option<(i32, isize)>,
}

impl Drop for Found {
    fn drop(&mut self) {
        if let Some((_, icon)) = self.icon.take() {
            destroy(icon);
        }
    }
}

fn destroy(icon: isize) {
    // SAFETY: the shell made this icon for us, and nobody else has it.
    let _ = unsafe { DestroyIcon(HICON(icon as *mut _)) };
}

/// Belongs to the thread of the window.
pub struct TabIcons {
    mode: Icons,
    window: HWND,
    list: Option<HIMAGELIST>,
    ask: Option<Sender<PathBuf>>,
    /// The number of the icon in Windows, once that is known.
    known: HashMap<PathBuf, Option<i32>>,
    /// By that number: the icon, and its place in the list.
    copied: HashMap<i32, (isize, i32)>,
}

impl TabIcons {
    pub fn new(window: HWND) -> Self {
        glyphs::register_font();
        Self {
            mode: Icons::None,
            window,
            list: None,
            ask: None,
            known: HashMap::new(),
            copied: HashMap::new(),
        }
    }

    /// Makes the list anew. Returns it, and the old one for [`destroy_list`]
    /// when nothing shows it any more.
    pub fn build(
        &mut self,
        mode: Icons,
        size: i32,
        palette: &Palette,
    ) -> (Option<HIMAGELIST>, Option<HIMAGELIST>) {
        self.mode = mode;
        let new = match mode {
            Icons::None => None,
            _ => glyphs::build_image_list(size, palette),
        };
        let old = std::mem::replace(&mut self.list, new);
        if mode != Icons::System {
            self.forget();
        }
        if let Some(list) = new {
            for (icon, place) in self.copied.values_mut() {
                *place = add(list, *icon);
            }
        }
        (new, old)
    }

    fn forget(&mut self) {
        self.ask = None;
        self.known.clear();
        for (icon, _) in self.copied.drain().map(|(_, value)| value) {
            destroy(icon);
        }
    }

    /// The place of the icon for a file in the list; -1 for none.
    pub fn place(&mut self, path: &Path) -> i32 {
        if self.list.is_none() {
            return -1;
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        // One without a file has a name like "new 1".
        let own = match path.is_absolute() {
            true => IconKind::of_name(&name),
            false => IconKind::Text,
        };
        let own = own.index() as i32;
        if self.mode != Icons::System {
            return own;
        }
        match self.known.get(path) {
            Some(number) => {
                let copied = number.and_then(|number| self.copied.get(&number));
                copied.map_or(own, |(_, place)| if *place < 0 { own } else { *place })
            }
            None => {
                self.known.insert(path.to_owned(), None);
                self.request(path);
                own
            }
        }
    }

    fn request(&mut self, path: &Path) {
        if self.ask.is_none() {
            let (ask, asked) = channel();
            let window = self.window.0 as usize;
            let run = move || run(window, &asked);
            // Without the thread the icons by type stay.
            if thread::Builder::new()
                .name("icons".into())
                .spawn(run)
                .is_ok()
            {
                self.ask = Some(ask);
            }
        }
        if let Some(ask) = &self.ask {
            let _ = ask.send(path.to_owned());
        }
    }

    /// Takes an icon that was found. Whether tabs may look different now.
    pub fn on_found(&mut self, mut found: Found) -> bool {
        let (Some(list), Some(known)) = (self.list, self.known.get_mut(&found.path)) else {
            return false;
        };
        let Some((number, icon)) = found.icon.take() else {
            return false;
        };
        *known = Some(number);
        match self.copied.get(&number) {
            Some(_) => destroy(icon),
            None => {
                self.copied.insert(number, (icon, add(list, icon)));
            }
        }
        true
    }
}

impl Drop for TabIcons {
    fn drop(&mut self) {
        self.forget();
        if let Some(list) = self.list.take() {
            destroy_list(list);
        }
    }
}

fn add(list: HIMAGELIST, icon: isize) -> i32 {
    // SAFETY: both live; the list copies the icon.
    unsafe { ImageList_ReplaceIcon(list, -1, HICON(icon as *mut _)) }
}

pub fn destroy_list(list: HIMAGELIST) {
    // SAFETY: the caller has taken it from the control before.
    let _ = unsafe { ImageList_Destroy(Some(list)) };
}

fn run(window: usize, asked: &Receiver<PathBuf>) {
    // SAFETY: for this thread only; undone at its end.
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    while let Ok(path) = asked.recv() {
        let icon = find(&path);
        let found = Box::into_raw(Box::new(Found { path, icon }));
        let to = Some(HWND(window as *mut _));
        // SAFETY: the window takes the box; without it, it is freed here.
        unsafe {
            if PostMessageW(to, WM_APP_ICON, WPARAM(0), LPARAM(found as isize)).is_err() {
                drop(Box::from_raw(found));
            }
        }
    }
    if com.is_ok() {
        // SAFETY: matches the call above.
        unsafe { CoUninitialize() };
    }
}

/// The icon of a file, or else that of files with such a name.
fn find(path: &Path) -> Option<(i32, isize)> {
    if !path.is_absolute() {
        return look_up(Path::new("new.txt"), SHGFI_USEFILEATTRIBUTES);
    }
    let whole = look_up(path, SHGFI_FLAGS(0));
    whole.or_else(|| look_up(Path::new(path.file_name()?), SHGFI_USEFILEATTRIBUTES))
}

fn look_up(path: &Path, how: SHGFI_FLAGS) -> Option<(i32, isize)> {
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // The shell takes no longer ones here.
    if name.len() > 260 {
        return None;
    }
    let attributes = match how.0 {
        0 => FILE_FLAGS_AND_ATTRIBUTES(0),
        _ => FILE_ATTRIBUTE_NORMAL,
    };
    let mut info = SHFILEINFOW::default();
    // SAFETY: the name ends with a zero; `info` has the stated size.
    let found = unsafe {
        SHGetFileInfoW(
            PCWSTR(name.as_ptr()),
            attributes,
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_SMALLICON | SHGFI_SYSICONINDEX | how,
        )
    };
    (found != 0 && !info.hIcon.is_invalid()).then_some((info.iIcon, info.hIcon.0 as isize))
}
