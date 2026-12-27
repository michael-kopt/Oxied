//! The tab strip and the status bar. Both are controls of Windows, so screen
//! readers know them; only their painting is done here. With a contrast
//! theme Windows does that, too.

use std::cell::Cell;

use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DRAW_TEXT_FORMAT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT,
    DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawTextW, EndPaint, FillRect, HDC,
    HFONT, HGDIOBJ, InvalidateRect, PAINTSTRUCT, SelectObject, SetBkMode, SetTextColor,
    TRANSPARENT,
};
use windows::Win32::UI::Controls::{
    TCIF_TEXT, TCITEMW, TCM_DELETEALLITEMS, TCM_GETCURSEL, TCM_GETITEMCOUNT, TCM_GETITEMRECT,
    TCM_GETITEMW, TCM_INSERTITEMW, TCM_SETCURSEL, TCS_FOCUSNEVER, WC_TABCONTROLW,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, GetClientRect, HMENU, SendMessageW, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_ERASEBKGND, WM_GETFONT, WM_NCDESTROY, WM_PAINT, WM_SETFONT, WS_CHILD, WS_CLIPSIBLINGS,
    WS_VISIBLE,
};
use windows::core::{HSTRING, PCWSTR, PWSTR, Result, w};

use crate::palette::Palette;

pub const TABS_ID: u16 = 10;
pub const STATUS_ID: u16 = 11;
const STATUS_CLASS: PCWSTR = w!("msctls_statusbar32");
const SBARS_SIZEGRIP: u32 = 0x0100;
const SB_SETPARTS: u32 = 0x0404;
const SB_GETPARTS: u32 = 0x0406;
const SB_GETRECT: u32 = 0x040A;
const SB_SETTEXTW: u32 = 0x040B;
const SB_GETTEXTLENGTHW: u32 = 0x040C;
const SB_GETTEXTW: u32 = 0x040D;

thread_local! {
    static PALETTE: Cell<Option<Palette>> = const { Cell::new(None) };
}

/// The colors for both controls, from now on.
pub fn set_palette(palette: Palette) {
    PALETTE.set(Some(palette));
}

fn send(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize {
    // SAFETY: the messages used here carry plain values, or pointers that
    // are valid for the call.
    unsafe { SendMessageW(hwnd, msg, Some(WPARAM(wparam)), Some(LPARAM(lparam))) }.0
}

fn child(parent: HWND, instance: HINSTANCE, class: PCWSTR, style: u32, id: u16) -> Result<HWND> {
    // SAFETY: `parent` is a live window; class names are static; the control
    // id is passed in the menu slot as required for children.
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            None,
            WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WINDOW_STYLE(style),
            0,
            0,
            0,
            0,
            Some(parent),
            Some(HMENU(usize::from(id) as *mut _)),
            Some(instance),
            None,
        )?
    };
    // SAFETY: a subclass on a live control of this thread, removed in its
    // WM_NCDESTROY.
    let _ = unsafe { SetWindowSubclass(hwnd, Some(control_proc), usize::from(id), 0) };
    Ok(hwnd)
}

#[derive(Debug, Clone, Copy)]
pub struct TabStrip(pub HWND);

impl TabStrip {
    pub fn create(parent: HWND, instance: HINSTANCE) -> Result<Self> {
        child(parent, instance, WC_TABCONTROLW, TCS_FOCUSNEVER, TABS_ID).map(Self)
    }

    /// Shows these names. Tells the parent nothing.
    pub fn show(&self, names: &[String], active: Option<usize>) {
        send(self.0, TCM_DELETEALLITEMS, 0, 0);
        for (index, name) in names.iter().enumerate() {
            // The control would underline what follows an ampersand.
            let mut text: Vec<u16> = name.replace('&', "&&").encode_utf16().collect();
            text.push(0);
            let item = TCITEMW {
                mask: TCIF_TEXT,
                pszText: PWSTR(text.as_mut_ptr()),
                ..Default::default()
            };
            send(self.0, TCM_INSERTITEMW, index, &raw const item as isize);
        }
        if let Some(active) = active {
            send(self.0, TCM_SETCURSEL, active, 0);
        }
        self.repaint();
    }

    pub fn selected(&self) -> Option<usize> {
        usize::try_from(send(self.0, TCM_GETCURSEL, 0, 0)).ok()
    }

    pub fn set_font(&self, font: HFONT) {
        send(self.0, WM_SETFONT, font.0 as usize, 1);
    }

    pub fn repaint(&self) {
        // SAFETY: a live window of this thread.
        let _ = unsafe { InvalidateRect(Some(self.0), None, false) };
    }
}

#[derive(Debug, Clone, Copy)]
pub struct StatusBar(pub HWND);

impl StatusBar {
    pub fn create(parent: HWND, instance: HINSTANCE) -> Result<Self> {
        child(parent, instance, STATUS_CLASS, SBARS_SIZEGRIP, STATUS_ID).map(Self)
    }

    /// Divides the bar at these distances from its left; the last part goes
    /// to the end.
    pub fn set_parts(&self, edges: &[i32]) {
        send(self.0, SB_SETPARTS, edges.len(), edges.as_ptr() as isize);
    }

    pub fn set(&self, part: usize, text: &str) {
        send(
            self.0,
            SB_SETTEXTW,
            part,
            HSTRING::from(text).as_ptr() as isize,
        );
    }

    pub fn set_font(&self, font: HFONT) {
        send(self.0, WM_SETFONT, font.0 as usize, 1);
    }

    pub fn repaint(&self) {
        // SAFETY: a live window of this thread.
        let _ = unsafe { InvalidateRect(Some(self.0), None, false) };
    }
}

unsafe extern "system" fn control_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        // SAFETY: removes the subclass installed by `child`.
        let _ = unsafe { RemoveWindowSubclass(hwnd, Some(control_proc), id) };
    }
    if let Some(palette) = PALETTE.get()
        && !palette.is_contrast()
    {
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                paint(hwnd, |hdc, area| {
                    if id == usize::from(TABS_ID) {
                        draw_tabs(hwnd, hdc, area, &palette);
                    } else {
                        draw_status(hwnd, hdc, area, &palette);
                    }
                });
                return LRESULT(0);
            }
            _ => {}
        }
    }
    // SAFETY: forwards the unmodified message along the subclass chain.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

fn paint(hwnd: HWND, draw: impl FnOnce(HDC, RECT)) {
    let mut paint = PAINTSTRUCT::default();
    let mut area = RECT::default();
    // SAFETY: paints a live control of this thread in its own font, which
    // stays selected only until the DC is given back.
    unsafe {
        let hdc = BeginPaint(hwnd, &mut paint);
        let _ = GetClientRect(hwnd, &mut area);
        let old = SelectObject(hdc, HGDIOBJ(send(hwnd, WM_GETFONT, 0, 0) as *mut _));
        SetBkMode(hdc, TRANSPARENT);
        draw(hdc, area);
        SelectObject(hdc, old);
        let _ = EndPaint(hwnd, &paint);
    }
}

fn fill(hdc: HDC, area: &RECT, color: COLORREF) {
    // SAFETY: the DC of a paint message; the brush is deleted.
    unsafe {
        let brush = CreateSolidBrush(color);
        FillRect(hdc, area, brush);
        let _ = DeleteObject(brush.into());
    }
}

fn write(hdc: HDC, text: &mut [u16], area: RECT, color: COLORREF, flags: DRAW_TEXT_FORMAT) {
    if text.is_empty() {
        return;
    }
    let mut area = area;
    let flags = flags | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS;
    // SAFETY: the DC of a paint message, with the font selected.
    unsafe {
        SetTextColor(hdc, color);
        DrawTextW(hdc, text, &mut area, flags);
    }
}

fn draw_tabs(hwnd: HWND, hdc: HDC, area: RECT, palette: &Palette) {
    fill(hdc, &area, palette.bar);
    // SAFETY: reads the DPI of a live window.
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
    let selected = send(hwnd, TCM_GETCURSEL, 0, 0);
    for index in 0..send(hwnd, TCM_GETITEMCOUNT, 0, 0) {
        let mut place = RECT::default();
        send(
            hwnd,
            TCM_GETITEMRECT,
            index as usize,
            &raw mut place as isize,
        );
        let mut buffer = [0u16; 260];
        let mut item = TCITEMW {
            mask: TCIF_TEXT,
            pszText: PWSTR(buffer.as_mut_ptr()),
            cchTextMax: buffer.len() as i32,
            ..Default::default()
        };
        send(hwnd, TCM_GETITEMW, index as usize, &raw mut item as isize);
        let length = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        let name = String::from_utf16_lossy(&buffer[..length]).replace("&&", "&");
        let mut name: Vec<u16> = name.encode_utf16().collect();
        place.top = area.top;
        place.bottom = area.bottom;
        let color = if index == selected {
            fill(hdc, &place, palette.ground);
            let mark = RECT {
                bottom: place.top + 2 * dpi / 96,
                ..place
            };
            fill(hdc, &mark, palette.accent);
            palette.text
        } else {
            let edge = RECT {
                left: place.right - 1,
                top: place.top + 5 * dpi / 96,
                right: place.right,
                bottom: place.bottom - 5 * dpi / 96,
            };
            fill(hdc, &edge, palette.line);
            palette.bar_text
        };
        write(hdc, &mut name, place, color, DT_CENTER);
    }
}

fn draw_status(hwnd: HWND, hdc: HDC, area: RECT, palette: &Palette) {
    fill(hdc, &area, palette.bar);
    for part in 0..send(hwnd, SB_GETPARTS, 0, 0).max(1) as usize {
        let mut place = RECT::default();
        send(hwnd, SB_GETRECT, part, &raw mut place as isize);
        let length = (send(hwnd, SB_GETTEXTLENGTHW, part, 0) & 0xFFFF) as usize;
        let mut text = vec![0u16; length + 1];
        send(hwnd, SB_GETTEXTW, part, text.as_mut_ptr() as isize);
        place.left += 6;
        place.right -= 4;
        write(hdc, &mut text[..length], place, palette.bar_text, DT_LEFT);
    }
}
