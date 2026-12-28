//! Messages and questions in the colors of the program, which a message box
//! of Windows does not have. As large as their text needs.

use oxied_core::APP_NAME;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    DT_CALCRECT, DT_EDITCONTROL, DT_NOPREFIX, DT_WORDBREAK, DrawTextW, GetDC, GetMonitorInfoW,
    HGDIOBJ, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, ReleaseDC, SelectObject,
};
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    DLGTEMPLATE, DialogBoxIndirectParamW, EndDialog, GWL_EXSTYLE, GWL_STYLE, GetDlgItem, GetParent,
    GetWindowLongPtrW, GetWindowRect, MB_ICONWARNING, MoveWindow, SWP_NOACTIVATE, SWP_NOZORDER,
    SendMessageW, SetWindowPos, WINDOW_EX_STYLE, WINDOW_STYLE, WM_COMMAND, WM_GETFONT,
    WM_INITDIALOG, WM_KEYDOWN, WM_NCDESTROY,
};

use crate::dialog::{self, Kind, control};
use crate::{clipboard, skin};

pub const OK: (&str, u16) = ("OK", CANCEL);
pub const YES: (&str, u16) = ("&Yes", 6);
pub const NO: (&str, u16) = ("&No", 7);
/// What Esc and the cross answer, too.
pub const CANCEL: u16 = 2;
const TEXT: u16 = 10;

struct Message<'a> {
    owner: HWND,
    text: &'a str,
    buttons: &'a [(&'a str, u16)],
}

/// Tells the user something that needs no answer. Runs a modal loop, as all
/// of these: hold no borrows.
pub fn tell(owner: HWND, title: &str, text: &str) {
    show(owner, title, text, &[OK], 0);
}

/// Shows a text, and says which button was chosen. The one at `usual` is what
/// Enter means.
pub fn ask(owner: HWND, text: &str, buttons: &[(&str, u16)], usual: usize) -> u16 {
    // SAFETY: plays the sound for warnings.
    let _ = unsafe { MessageBeep(MB_ICONWARNING) };
    show(owner, APP_NAME, text, buttons, usual)
}

fn show(owner: HWND, title: &str, text: &str, buttons: &[(&str, u16)], usual: usize) -> u16 {
    let mut controls = vec![control(Kind::Text, TEXT, [0; 4], text)];
    for (index, (label, id)) in buttons.iter().enumerate() {
        let kind = if index == usual {
            Kind::Default
        } else {
            Kind::Button
        };
        controls.push(control(kind, *id, [0; 4], label));
    }
    let template = dialog::template(title, [200, 60], &controls, true);
    let message = Message {
        owner,
        text,
        buttons,
    };
    // SAFETY: the template is aligned and complete; it and `message` outlive
    // the dialog, which is over when the call returns.
    let result = unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        DialogBoxIndirectParamW(
            Some(instance.into()),
            template.as_ptr().cast::<DLGTEMPLATE>(),
            Some(owner),
            Some(message_proc),
            LPARAM(&raw const message as isize),
        )
    };
    u16::try_from(result).unwrap_or(CANCEL)
}

unsafe extern "system" fn message_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    match msg {
        WM_INITDIALOG => {
            // SAFETY: lParam is the message, which lives as long as the dialog.
            lay_out(hwnd, unsafe { &*(lparam.0 as *const Message<'_>) });
            skin::dress(hwnd);
            // The dialog gives the keyboard to its default button.
            1
        }
        WM_COMMAND => {
            // SAFETY: ends this live dialog.
            let _ = unsafe { EndDialog(hwnd, (wparam.0 & 0xFFFF) as isize) };
            1
        }
        _ => 0,
    }
}

fn item(dialog: HWND, id: u16) -> HWND {
    // SAFETY: a control of a live dialog.
    unsafe { GetDlgItem(Some(dialog), i32::from(id)) }.unwrap_or_default()
}

/// Gives the text and the dialog the size that they need, and puts it over
/// the middle of its owner.
fn lay_out(dialog: HWND, message: &Message<'_>) {
    // SAFETY: measures with the DC of the live dialog, which is given back
    // with its old font; places its children and the dialog itself, and gives
    // the buttons a subclass that they lose when they are destroyed.
    unsafe {
        let dpi = GetDpiForWindow(dialog).max(96);
        let s = |value: i32| value * dpi as i32 / 96;
        let (margin, gap, button, row) = (s(18), s(8), s(88), s(26));
        let mut screen = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let monitor = MonitorFromWindow(message.owner, MONITOR_DEFAULTTONEAREST);
        let _ = GetMonitorInfoW(monitor, &mut screen);
        let screen = screen.rcWork;

        let mut need = RECT {
            right: s(460),
            ..Default::default()
        };
        let font = SendMessageW(dialog, WM_GETFONT, None, None);
        let dc = GetDC(Some(dialog));
        let old = SelectObject(dc, HGDIOBJ(font.0 as *mut _));
        let mut text: Vec<u16> = message.text.encode_utf16().collect();
        let how = DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL;
        DrawTextW(dc, &mut text, &mut need, how);
        SelectObject(dc, old);
        ReleaseDC(Some(dialog), dc);

        let buttons = message.buttons.len() as i32 * (button + gap) - gap;
        let width = need.right.max(buttons).max(s(260)) + 2 * margin;
        let bottom = margin + need.bottom + margin;
        let _ = MoveWindow(
            item(dialog, TEXT),
            margin,
            margin,
            width - 2 * margin,
            need.bottom,
            false,
        );
        let mut x = width - margin - buttons;
        for (_, id) in message.buttons {
            let child = item(dialog, *id);
            let _ = MoveWindow(child, x, bottom, button, row, false);
            let _ = SetWindowSubclass(child, Some(copy_proc), 1, 0);
            x += button + gap;
        }

        let mut frame = RECT {
            right: width,
            bottom: bottom + row + s(14),
            ..Default::default()
        };
        let style = WINDOW_STYLE(GetWindowLongPtrW(dialog, GWL_STYLE) as u32);
        let more = WINDOW_EX_STYLE(GetWindowLongPtrW(dialog, GWL_EXSTYLE) as u32);
        let _ = AdjustWindowRectExForDpi(&mut frame, style, false, more, dpi);
        let (width, height) = (frame.right - frame.left, frame.bottom - frame.top);
        let mut owner = RECT::default();
        if GetWindowRect(message.owner, &mut owner).is_err() {
            owner = screen;
        }
        let x = (owner.left + owner.right - width) / 2;
        let y = (owner.top + owner.bottom - height) / 2;
        let x = x.min(screen.right - width).max(screen.left);
        let y = y.min(screen.bottom - height).max(screen.top);
        let flags = SWP_NOZORDER | SWP_NOACTIVATE;
        let _ = SetWindowPos(dialog, None, x, y, width, height, flags);
    }
}

/// Ctrl+C on a button copies the text, as in a message box of Windows.
unsafe extern "system" fn copy_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    // SAFETY: works on this live button and its parent.
    unsafe {
        if msg == WM_KEYDOWN
            && wparam.0 == usize::from(b'C')
            && GetKeyState(i32::from(VK_CONTROL.0)) < 0
            && let Ok(parent) = GetParent(hwnd)
        {
            let _ = clipboard::set_text(parent, &dialog::text(parent, TEXT));
        }
        if msg == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(hwnd, Some(copy_proc), id);
        }
        DefSubclassProc(hwnd, msg, wparam, lparam)
    }
}
