//! The colors of the main window for the other windows: dialogs, messages
//! and panels. From Ferrum Navigator, without the controls that Oxied lacks.
//!
//! They consist of controls that Windows draws. Most of them have a dark
//! version or take the colors they are told. Only the texts of check boxes
//! are drawn here. With a contrast theme everything stays as Windows does it.

use std::cell::RefCell;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, DRAW_TEXT_FORMAT, DT_CALCRECT, DT_HIDEPREFIX, DT_LEFT, DT_SINGLELINE,
    DT_VCENTER, DeleteObject, DrawFocusRect, DrawTextW, FillRect, HBRUSH, HDC, HGDIOBJ,
    RDW_ALLCHILDREN, RDW_ERASE, RDW_FRAME, RDW_INVALIDATE, RedrawWindow, SelectObject, SetBkColor,
    SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::UI::Controls::{
    BP_CHECKBOX, BP_RADIOBUTTON, CDDS_ITEMPREPAINT, CDDS_PREPAINT, CDIS_DISABLED, CDIS_FOCUS,
    CDIS_HOT, CDIS_SELECTED, CDRF_DODEFAULT, CDRF_NOTIFYITEMDRAW, CDRF_SKIPDEFAULT, COMBOBOXINFO,
    CloseThemeData, DrawThemeBackground, GetComboBoxInfo, GetThemePartSize, LVM_GETHEADER,
    LVM_SETBKCOLOR, LVM_SETTEXTBKCOLOR, LVM_SETTEXTCOLOR, NM_CUSTOMDRAW, NMCUSTOMDRAW, NMHDR,
    OpenThemeData, SetWindowTheme, TS_DRAW,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GWL_STYLE, GetClassNameW, GetClientRect, GetParent, GetWindowLongPtrW,
    GetWindowTextLengthW, GetWindowTextW, SendMessageW, WM_CTLCOLORBTN, WM_CTLCOLORDLG,
    WM_CTLCOLOREDIT, WM_CTLCOLORLISTBOX, WM_CTLCOLORSTATIC, WM_ERASEBKGND, WM_GETFONT,
    WM_NCDESTROY, WM_NOTIFY, WM_QUERYUISTATE,
};
use windows::core::{BOOL, PCWSTR, w};

use crate::palette::{self, Palette};

const BM_GETCHECK: u32 = 0x00F0;
/// Told apart from the subclasses of the windows themselves.
const SUBCLASS: usize = 0xFE;
const UISF_HIDEFOCUS: isize = 1;
const UISF_HIDEACCEL: isize = 2;

struct Skin {
    palette: Palette,
    ground: HBRUSH,
    field: HBRUSH,
}

thread_local! {
    static NOW: RefCell<Option<Skin>> = const { RefCell::new(None) };
    /// The windows that follow.
    static WINDOWS: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) };
}

/// Takes over the colors of the main window, also for windows that are open.
pub fn set(palette: Palette) {
    // SAFETY: the brushes are kept until the next ones replace them.
    let new = unsafe {
        Skin {
            palette,
            ground: CreateSolidBrush(palette.bar),
            field: CreateSolidBrush(palette.ground),
        }
    };
    if let Some(old) = NOW.replace(Some(new)) {
        // SAFETY: no message is being painted with them now.
        unsafe {
            let _ = DeleteObject(old.ground.into());
            let _ = DeleteObject(old.field.into());
        }
    }
    for hwnd in WINDOWS.with_borrow(Clone::clone) {
        color(hwnd);
        let all = RDW_INVALIDATE | RDW_ERASE | RDW_FRAME | RDW_ALLCHILDREN;
        // SAFETY: repaints a live window of this thread.
        let _ = unsafe { RedrawWindow(Some(hwnd), None, None, all) };
    }
}

fn brushes() -> Option<(Palette, HBRUSH, HBRUSH)> {
    NOW.with_borrow(|now| {
        let now = now.as_ref().filter(|now| !now.palette.is_contrast())?;
        Some((now.palette, now.ground, now.field))
    })
}

/// Gives a window that has all its controls the colors, now and whenever
/// they change.
pub fn dress(hwnd: HWND) {
    // SAFETY: a subclass on a live window of this thread, removed in its
    // WM_NCDESTROY.
    let _ = unsafe { SetWindowSubclass(hwnd, Some(window_proc), SUBCLASS, 0) };
    WINDOWS.with_borrow_mut(|windows| windows.push(hwnd));
    for child in children(hwnd) {
        if kind(child) == Kind::List {
            // SAFETY: as above, for a control.
            let _ = unsafe { SetWindowSubclass(child, Some(list_proc), SUBCLASS, 0) };
        }
    }
    color(hwnd);
}

fn children(hwnd: HWND) -> Vec<HWND> {
    extern "system" fn each(child: HWND, found: LPARAM) -> BOOL {
        // SAFETY: the vector below, which outlives the enumeration.
        unsafe { (*(found.0 as *mut Vec<HWND>)).push(child) };
        true.into()
    }
    let mut found: Vec<HWND> = Vec::new();
    // SAFETY: the callback gets the vector only during this call.
    unsafe {
        let _ = EnumChildWindows(Some(hwnd), Some(each), LPARAM(&raw mut found as isize));
        // Not the parts of the controls.
        found.retain(|child| GetParent(*child).is_ok_and(|parent| parent == hwnd));
    }
    found
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A check box or radio button.
    Check,
    List,
    Other,
}

fn class_of(hwnd: HWND) -> String {
    let mut name = [0; 64];
    // SAFETY: the buffer is passed with its length.
    let len = unsafe { GetClassNameW(hwnd, &mut name) };
    String::from_utf16_lossy(&name[..len.max(0) as usize]).to_lowercase()
}

fn kind(hwnd: HWND) -> Kind {
    // SAFETY: reads the style of a control.
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
    match class_of(hwnd).as_str() {
        // Those that look like push buttons are drawn by Windows.
        "button" if style & 0x1000 != 0 => Kind::Other,
        "button" => match style & 0xF {
            2..=6 | 9 => Kind::Check,
            _ => Kind::Other,
        },
        "syslistview32" => Kind::List,
        _ => Kind::Other,
    }
}

fn send(hwnd: HWND, msg: u32, wparam: usize, lparam: isize) -> isize {
    // SAFETY: the messages used here carry plain values, or pointers that
    // are valid for the call.
    unsafe { SendMessageW(hwnd, msg, Some(WPARAM(wparam)), Some(LPARAM(lparam))) }.0
}

fn color(hwnd: HWND) {
    let Some(palette) = NOW.with_borrow(|now| now.as_ref().map(|now| now.palette)) else {
        return;
    };
    let dark = palette.is_dark();
    palette::frame(hwnd, dark);
    let explorer = w!("DarkMode_Explorer");
    for child in children(hwnd) {
        match class_of(child).as_str() {
            "syslistview32" => {
                look(child, dark, explorer);
                let header = HWND(send(child, LVM_GETHEADER, 0, 0) as *mut _);
                if !header.is_invalid() {
                    look(header, dark, w!("DarkMode_ItemsView"));
                }
                for (msg, color) in [
                    (LVM_SETBKCOLOR, palette.ground),
                    (LVM_SETTEXTBKCOLOR, palette.ground),
                    (LVM_SETTEXTCOLOR, palette.text),
                ] {
                    send(child, msg, 0, color.0 as isize);
                }
            }
            "edit" => look(child, dark, w!("DarkMode_CFD")),
            "combobox" => {
                look(child, dark, w!("DarkMode_CFD"));
                let mut info = COMBOBOXINFO {
                    cbSize: size_of::<COMBOBOXINFO>() as u32,
                    ..Default::default()
                };
                // SAFETY: a live control, and an out-parameter of its size.
                if unsafe { GetComboBoxInfo(child, &mut info) }.is_ok() {
                    look(info.hwndList, dark, explorer);
                }
            }
            "static" => {}
            _ => look(child, dark, explorer),
        }
    }
}

/// The dark version of a control, or its usual look.
fn look(hwnd: HWND, dark: bool, name: PCWSTR) {
    let name = if dark { name } else { PCWSTR::null() };
    // SAFETY: a static name, or null for the usual look, on a live control.
    let _ = unsafe { SetWindowTheme(hwnd, name, PCWSTR::null()) };
}

fn window_text(hwnd: HWND) -> Vec<u16> {
    // SAFETY: reads a live control into a buffer with room for the zero.
    unsafe {
        let mut text = vec![0; GetWindowTextLengthW(hwnd).max(0) as usize + 1];
        let length = GetWindowTextW(hwnd, &mut text).max(0) as usize;
        text.truncate(length);
        text
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    // SAFETY: forwards the unmodified message along the subclass chain.
    let default = || unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    if msg == WM_NCDESTROY {
        WINDOWS.with_borrow_mut(|windows| windows.retain(|w| *w != hwnd));
        // SAFETY: removes the subclass installed by `dress`.
        let _ = unsafe { RemoveWindowSubclass(hwnd, Some(window_proc), id) };
        return default();
    }
    let Some((palette, ground, fields)) = brushes() else {
        return default();
    };
    let hdc = HDC(wparam.0 as *mut _);
    let colors = |text: COLORREF, back: COLORREF, brush: HBRUSH| {
        // SAFETY: the control's DC for this message; the brush is kept.
        unsafe {
            SetTextColor(hdc, text);
            SetBkColor(hdc, back);
        }
        LRESULT(brush.0 as isize)
    };
    match msg {
        WM_ERASEBKGND => {
            let mut area = RECT::default();
            // SAFETY: fills the live window through the DC of this message.
            unsafe {
                let _ = GetClientRect(hwnd, &mut area);
                FillRect(hdc, &area, ground);
            }
            LRESULT(1)
        }
        // An edit that cannot be changed asks as if it were a label.
        WM_CTLCOLORSTATIC if palette.is_dark() && class_of(HWND(lparam.0 as *mut _)) == "edit" => {
            colors(palette.text, palette.ground, fields)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLORDLG => {
            colors(palette.bar_text, palette.bar, ground)
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX if palette.is_dark() => {
            colors(palette.text, palette.ground, fields)
        }
        WM_NOTIFY if palette.is_dark() => {
            // SAFETY: WM_NOTIFY's lParam points to an NMHDR.
            let header = unsafe { &*(lparam.0 as *const NMHDR) };
            if header.code == NM_CUSTOMDRAW && kind(header.hwndFrom) == Kind::Check {
                // SAFETY: this notification carries an NMCUSTOMDRAW.
                let draw = unsafe { &*(lparam.0 as *const NMCUSTOMDRAW) };
                if draw.dwDrawStage == CDDS_PREPAINT {
                    draw_check(draw, &palette, ground);
                    return LRESULT(CDRF_SKIPDEFAULT as isize);
                }
            }
            default()
        }
        _ => default(),
    }
}

/// A check box or radio button: its dark theme leaves the text black.
fn draw_check(draw: &NMCUSTOMDRAW, palette: &Palette, ground: HBRUSH) {
    let button = draw.hdr.hwndFrom;
    // SAFETY: reads a style and the DPI of a live control.
    let (style, dpi) = unsafe {
        let style = GetWindowLongPtrW(button, GWL_STYLE);
        (style, GetDpiForWindow(button).max(96) as i32)
    };
    let part = match style & 0xF {
        4 | 9 => BP_RADIOBUTTON,
        _ => BP_CHECKBOX,
    };
    let has = |state| draw.uItemState.0 & state != 0;
    let disabled = has(CDIS_DISABLED.0);
    let mut state = match () {
        _ if disabled => 4,
        _ if has(CDIS_SELECTED.0) => 3,
        _ if has(CDIS_HOT.0) => 2,
        _ => 1,
    };
    if send(button, BM_GETCHECK, 0, 0) == 1 {
        state += 4;
    }
    let hidden = send(button, WM_QUERYUISTATE, 0, 0);
    let mut text = window_text(button);
    // SAFETY: draws into the DC of this notification; the theme is closed
    // and what was selected is put back.
    unsafe {
        FillRect(draw.hdc, &draw.rc, ground);
        let mut size = SIZE {
            cx: 13 * dpi / 96,
            cy: 13 * dpi / 96,
        };
        let theme = OpenThemeData(Some(button), w!("Button"));
        if !theme.is_invalid() {
            if let Ok(real) = GetThemePartSize(theme, Some(draw.hdc), part.0, state, None, TS_DRAW)
            {
                size = real;
            }
            let top = (draw.rc.top + draw.rc.bottom - size.cy) / 2;
            let place = RECT {
                left: draw.rc.left,
                top,
                right: draw.rc.left + size.cx,
                bottom: top + size.cy,
            };
            let _ = DrawThemeBackground(theme, draw.hdc, part.0, state, &place, None);
            let _ = CloseThemeData(theme);
        }
        let font = HGDIOBJ(send(button, WM_GETFONT, 0, 0) as *mut _);
        let old = SelectObject(draw.hdc, font);
        SetBkMode(draw.hdc, TRANSPARENT);
        SetTextColor(
            draw.hdc,
            if disabled {
                palette.dim
            } else {
                palette.bar_text
            },
        );
        let mut flags: DRAW_TEXT_FORMAT = DT_LEFT | DT_SINGLELINE | DT_VCENTER;
        if hidden & UISF_HIDEACCEL != 0 {
            flags |= DT_HIDEPREFIX;
        }
        let mut place = RECT {
            left: draw.rc.left + size.cx + 4 * dpi / 96,
            ..draw.rc
        };
        DrawTextW(draw.hdc, &mut text, &mut place, flags);
        if has(CDIS_FOCUS.0) && hidden & UISF_HIDEFOCUS == 0 {
            let mut around = place;
            DrawTextW(draw.hdc, &mut text, &mut around, flags | DT_CALCRECT);
            let height = around.bottom - around.top;
            around.top = (place.top + place.bottom - height) / 2;
            around.bottom = around.top + height;
            around.left -= 1;
            around.right += 1;
            let _ = DrawFocusRect(draw.hdc, &around);
        }
        SelectObject(draw.hdc, old);
    }
}

/// A list: its column header asks it how to be painted. The dark look of that
/// has a dark ground, but leaves the text black.
unsafe extern "system" fn list_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        // SAFETY: removes the subclass installed by `dress`.
        let _ = unsafe { RemoveWindowSubclass(hwnd, Some(list_proc), id) };
    }
    if msg == WM_NOTIFY
        && let Some((palette, ..)) = brushes()
        && palette.is_dark()
    {
        // SAFETY: WM_NOTIFY's lParam points to an NMHDR, and with this code to
        // an NMCUSTOMDRAW, whose DC is good for the length of the message.
        unsafe {
            if (*(lparam.0 as *const NMHDR)).code == NM_CUSTOMDRAW {
                let draw = &*(lparam.0 as *const NMCUSTOMDRAW);
                let answer = match draw.dwDrawStage {
                    CDDS_PREPAINT => CDRF_NOTIFYITEMDRAW,
                    CDDS_ITEMPREPAINT => {
                        SetTextColor(draw.hdc, palette.bar_text);
                        CDRF_DODEFAULT
                    }
                    _ => CDRF_DODEFAULT,
                };
                return LRESULT(answer as isize);
            }
        }
    }
    // SAFETY: forwards the unmodified message along the subclass chain.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}
