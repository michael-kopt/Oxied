//! The dialog that asks for a place to go to.

use oxied_core::jump::{self, Jump};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    BS_DEFPUSHBUTTON, DLGTEMPLATE, DS_CENTER, DS_FIXEDSYS, DS_MODALFRAME, DS_SETFONT,
    DialogBoxIndirectParamW, ES_AUTOHSCROLL, EndDialog, GetDlgItemTextW, GetWindowLongPtrW,
    IDCANCEL, IDOK, SetDlgItemTextW, SetWindowLongPtrW, WINDOW_LONG_PTR_INDEX, WM_COMMAND,
    WM_INITDIALOG, WS_BORDER, WS_CAPTION, WS_CHILD, WS_POPUP, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
};
use windows::core::HSTRING;

/// After the result and the procedure of a dialog, each of pointer size.
const DWLP_USER: i32 = 2 * size_of::<usize>() as i32;
const PLACE: u16 = 100;
const MESSAGE: u16 = 101;

struct Ask {
    typed: String,
    caret: u64,
    len: u64,
    jump: Option<Jump>,
}

/// A dialog template: a header and controls, in 16-bit parts.
struct Template(Vec<u16>);

impl Template {
    fn long(&mut self, value: u32) {
        self.0.extend([value as u16, (value >> 16) as u16]);
    }

    fn text(&mut self, text: &str) {
        self.0.extend(text.encode_utf16().chain([0]));
    }

    fn control(&mut self, class: u16, id: u16, style: u32, place: [u16; 4], text: &str) {
        // Every control starts at a multiple of 32 bits.
        if !self.0.len().is_multiple_of(2) {
            self.0.push(0);
        }
        self.long(style | WS_CHILD.0 | WS_VISIBLE.0);
        self.long(0);
        self.0.extend(place);
        self.0.extend([id, 0xFFFF, class]);
        self.text(text);
        self.0.push(0);
    }
}

fn template() -> Vec<u32> {
    const BUTTON: u16 = 0x80;
    const EDIT: u16 = 0x81;
    const STATIC: u16 = 0x82;
    let mut t = Template(Vec::new());
    let style = (DS_MODALFRAME | DS_CENTER | DS_SETFONT | DS_FIXEDSYS) as u32;
    t.long(style | (WS_POPUP | WS_CAPTION | WS_SYSMENU).0);
    t.long(0);
    t.0.extend([6, 0, 0, 240, 92, 0, 0]);
    t.text("Go to");
    t.0.push(9);
    // Weight, and character set.
    t.0.extend([400, 0x0100]);
    t.text("Segoe UI");
    t.control(STATIC, 0xFFFF, 0, [8, 8, 224, 10], "&Offset or line:");
    let edit = (WS_BORDER | WS_TABSTOP).0 | ES_AUTOHSCROLL as u32;
    t.control(EDIT, PLACE, edit, [8, 20, 224, 13], "");
    let help = "1234, 0x4D2, +16, -0x10, end-16, or :120 for line 120";
    t.control(STATIC, 0xFFFF, 0, [8, 36, 224, 10], help);
    t.control(STATIC, MESSAGE, 0, [8, 48, 224, 18], "");
    let ok = WS_TABSTOP.0 | BS_DEFPUSHBUTTON as u32;
    t.control(BUTTON, IDOK.0 as u16, ok, [126, 72, 50, 14], "Go");
    let cancel = WS_TABSTOP.0;
    t.control(
        BUTTON,
        IDCANCEL.0 as u16,
        cancel,
        [182, 72, 50, 14],
        "Cancel",
    );
    if !t.0.len().is_multiple_of(2) {
        t.0.push(0);
    }
    let (pairs, _) = t.0.as_chunks::<2>();
    let long = |&[low, high]: &[u16; 2]| u32::from(low) | u32::from(high) << 16;
    pairs.iter().map(long).collect()
}

/// Asks where to go. `typed` is what was typed the last time, and now.
pub fn ask(owner: HWND, typed: &mut String, caret: u64, len: u64) -> Option<Jump> {
    let mut ask = Ask {
        typed: std::mem::take(typed),
        caret,
        len,
        jump: None,
    };
    let template = template();
    // SAFETY: the template is aligned and complete; it and `ask` outlive the
    // dialog, which is over when the call returns.
    unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        DialogBoxIndirectParamW(
            Some(instance.into()),
            template.as_ptr().cast::<DLGTEMPLATE>(),
            Some(owner),
            Some(dialog_proc),
            LPARAM(&raw mut ask as isize),
        );
    }
    *typed = ask.typed;
    ask.jump
}

unsafe extern "system" fn dialog_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    let user = WINDOW_LONG_PTR_INDEX(DWLP_USER);
    match msg {
        WM_INITDIALOG => {
            // SAFETY: lParam is the `Ask` that lives as long as the dialog.
            unsafe {
                SetWindowLongPtrW(hwnd, user, lparam.0);
                let ask = &*(lparam.0 as *const Ask);
                let typed = HSTRING::from(ask.typed.as_str());
                let _ = SetDlgItemTextW(hwnd, i32::from(PLACE), &typed);
            }
            // The first control gets the keyboard, with its text selected.
            1
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as i32;
            if id == IDOK.0 {
                let mut buffer = [0; 256];
                // SAFETY: the pointer was stored in WM_INITDIALOG, and only
                // this thread uses it.
                unsafe {
                    let ask = &mut *(GetWindowLongPtrW(hwnd, user) as *mut Ask);
                    let count = GetDlgItemTextW(hwnd, i32::from(PLACE), &mut buffer);
                    ask.typed = String::from_utf16_lossy(&buffer[..count as usize]);
                    match jump::parse(&ask.typed, ask.caret, ask.len) {
                        Ok(jump) => {
                            ask.jump = Some(jump);
                            let _ = EndDialog(hwnd, 1);
                        }
                        Err(why) => {
                            let why = HSTRING::from(why);
                            let _ = SetDlgItemTextW(hwnd, i32::from(MESSAGE), &why);
                        }
                    }
                }
                1
            } else if id == IDCANCEL.0 {
                // SAFETY: ends this live dialog.
                let _ = unsafe { EndDialog(hwnd, 0) };
                1
            } else {
                0
            }
        }
        _ => 0,
    }
}
