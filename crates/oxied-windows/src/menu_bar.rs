//! The menu bar in the dark theme.
//!
//! Windows has dark menus, but only its own programs are told how to get
//! them. The two functions for the menus that drop down have no names, only
//! numbers, and the bar asks the window to paint it with messages that are
//! not documented. Many programs rely on both. Where a version of Windows
//! lacks them the menus stay light and work as before.

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DT_CENTER, DT_HIDEPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawTextW,
    FillRect, GetWindowDC, HDC, MapWindowPoints, ReleaseDC, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::UI::Controls::{
    DRAWITEMSTRUCT, ODS_DISABLED, ODS_GRAYED, ODS_HOTLIGHT, ODS_INACTIVE, ODS_NOACCEL, ODS_SELECTED,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DrawMenuBar, GetClientRect, GetMenuBarInfo, GetMenuItemInfoW, GetWindowRect,
    HMENU, MENUBARINFO, MENUITEMINFOW, MIIM_STRING, OBJID_MENU, WM_NCACTIVATE, WM_NCPAINT,
};
use windows::core::{PCSTR, PWSTR, w};

use crate::palette::Palette;

/// Asks for the ground of the bar to be painted.
const WM_UAHDRAWMENU: u32 = 0x0091;
/// The same for one item of it.
const WM_UAHDRAWMENUITEM: u32 = 0x0092;

/// What the first message carries.
#[repr(C)]
struct BarPaint {
    menu: HMENU,
    hdc: HDC,
    flags: u32,
}

/// What the second one carries; more follows that is not needed.
#[repr(C)]
struct ItemPaint {
    draw: DRAWITEMSTRUCT,
    bar: BarPaint,
    position: i32,
}

/// Makes the menus that drop down dark or light, for the whole program.
/// `None` leaves them to Windows, as with a contrast theme.
pub fn set_popups(dark: Option<bool>) {
    let mode = match dark {
        None => 0,
        Some(true) => 2,
        Some(false) => 3,
    };
    // SAFETY: the numbers stand for SetPreferredAppMode, which takes and
    // returns an int, and FlushMenuThemes, which takes and returns nothing,
    // in every Windows 11. The library stays loaded.
    unsafe {
        let Ok(library) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
        else {
            return;
        };
        if let Some(set) = GetProcAddress(library, PCSTR(135 as *const u8)) {
            let set: extern "system" fn(i32) -> i32 = std::mem::transmute(set);
            set(mode);
        }
        if let Some(flush) = GetProcAddress(library, PCSTR(136 as *const u8)) {
            let flush: extern "system" fn() = std::mem::transmute(flush);
            flush();
        }
    }
}

/// Paints the bar again, after the colors changed.
pub fn repaint(hwnd: HWND) {
    // SAFETY: a live window of this thread.
    let _ = unsafe { DrawMenuBar(hwnd) };
}

/// Paints the bar in the colors of the dark theme. `None`: Windows does it.
pub fn handle(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    palette: &Palette,
) -> Option<LRESULT> {
    if !palette.is_dark() {
        return None;
    }
    match msg {
        WM_UAHDRAWMENU => {
            // SAFETY: this message carries such a structure.
            let paint = unsafe { (lparam.0 as *const BarPaint).as_ref() }?;
            let bar = area(hwnd)?;
            fill(paint.hdc, &bar, palette.bar);
            Some(LRESULT(0))
        }
        WM_UAHDRAWMENUITEM => {
            // SAFETY: as above.
            let paint = unsafe { (lparam.0 as *const ItemPaint).as_ref() }?;
            draw_item(paint, palette);
            Some(LRESULT(0))
        }
        WM_NCPAINT | WM_NCACTIVATE => {
            // SAFETY: Windows paints the frame first.
            let result = unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            cover_line(hwnd, palette.bar);
            Some(result)
        }
        _ => None,
    }
}

/// The bar, counted from the corner of the window.
fn area(hwnd: HWND) -> Option<RECT> {
    let mut info = MENUBARINFO {
        cbSize: size_of::<MENUBARINFO>() as u32,
        ..Default::default()
    };
    let mut window = RECT::default();
    // SAFETY: out-parameters of the right size, for a live window.
    unsafe {
        GetMenuBarInfo(hwnd, OBJID_MENU, 0, &mut info).ok()?;
        GetWindowRect(hwnd, &mut window).ok()?;
    }
    let bar = info.rcBar;
    Some(RECT {
        left: bar.left - window.left,
        top: bar.top - window.top,
        right: bar.right - window.left,
        bottom: bar.bottom - window.top,
    })
}

fn fill(hdc: HDC, area: &RECT, color: COLORREF) {
    // SAFETY: the DC of a message, or of the window; the brush is deleted.
    unsafe {
        let brush = CreateSolidBrush(color);
        FillRect(hdc, area, brush);
        let _ = DeleteObject(brush.into());
    }
}

fn draw_item(paint: &ItemPaint, palette: &Palette) {
    let mut buffer = [0u16; 256];
    let mut info = MENUITEMINFOW {
        cbSize: size_of::<MENUITEMINFOW>() as u32,
        fMask: MIIM_STRING,
        dwTypeData: PWSTR(buffer.as_mut_ptr()),
        // Room for the closing zero.
        cch: buffer.len() as u32 - 1,
        ..Default::default()
    };
    let Ok(position) = u32::try_from(paint.position) else {
        return;
    };
    // SAFETY: the buffer is as long as stated.
    if unsafe { GetMenuItemInfoW(paint.bar.menu, position, true, &mut info) }.is_err() {
        return;
    }
    let length = (info.cch as usize).min(buffer.len());
    let state = paint.draw.itemState.0;
    let has = |flags: u32| state & flags != 0;
    let ground = if has(ODS_SELECTED.0) {
        mix(palette.bar, palette.bar_text, 25)
    } else if has(ODS_HOTLIGHT.0) {
        mix(palette.bar, palette.bar_text, 12)
    } else {
        palette.bar
    };
    let text = if has(ODS_GRAYED.0 | ODS_DISABLED.0 | ODS_INACTIVE.0) {
        palette.dim
    } else {
        palette.bar_text
    };
    let mut flags = DT_CENTER | DT_SINGLELINE | DT_VCENTER;
    if has(ODS_NOACCEL.0) {
        flags |= DT_HIDEPREFIX;
    }
    let mut place = paint.draw.rcItem;
    fill(paint.bar.hdc, &place, ground);
    // SAFETY: the DC of this message, which has the font of menus.
    unsafe {
        SetBkMode(paint.bar.hdc, TRANSPARENT);
        SetTextColor(paint.bar.hdc, text);
        DrawTextW(paint.bar.hdc, &mut buffer[..length], &mut place, flags);
    }
}

/// Windows leaves a light line between the bar and the window.
fn cover_line(hwnd: HWND, color: COLORREF) {
    let (mut window, mut client) = (RECT::default(), RECT::default());
    // SAFETY: measures and paints a live window through its own DC, which is
    // given back.
    unsafe {
        if GetWindowRect(hwnd, &mut window).is_err() || GetClientRect(hwnd, &mut client).is_err() {
            return;
        }
        let mut corner = [POINT::default()];
        MapWindowPoints(Some(hwnd), None, &mut corner);
        let (left, top) = (corner[0].x - window.left, corner[0].y - window.top);
        let line = RECT {
            left,
            top: top - 1,
            right: left + client.right,
            bottom: top,
        };
        let hdc = GetWindowDC(Some(hwnd));
        fill(hdc, &line, color);
        ReleaseDC(Some(hwnd), hdc);
    }
}

/// `percent` of the way from one color to another.
fn mix(from: COLORREF, to: COLORREF, percent: u32) -> COLORREF {
    let part = |shift: u32| {
        let (a, b) = ((from.0 >> shift) & 0xFF, (to.0 >> shift) & 0xFF);
        ((a * (100 - percent) + b * percent) / 100) << shift
    };
    COLORREF(part(0) | part(8) | part(16))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_mix_by_channel() {
        let (black, some) = (COLORREF(0), COLORREF(0x0064_00C8));
        assert_eq!(mix(black, some, 0), black);
        assert_eq!(mix(black, some, 50), COLORREF(0x0032_0064));
        assert_eq!(mix(black, some, 100), some);
    }
}
