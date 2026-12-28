//! Dialogs that are made of a list of controls, without resources.

use std::cell::RefCell;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemServices::{SS_EDITCONTROL, SS_NOPREFIX};
use windows::Win32::UI::Controls::{BST_CHECKED, CheckDlgButton, EM_SETSEL, IsDlgButtonChecked};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    BS_AUTOCHECKBOX, BS_AUTORADIOBUTTON, BS_DEFPUSHBUTTON, CB_ADDSTRING, CB_SETCURSEL,
    CBS_DROPDOWNLIST, CreateDialogIndirectParamW, DLGTEMPLATE, DS_CENTER, DS_FIXEDSYS,
    DS_MODALFRAME, DS_SETFONT, DialogBoxIndirectParamW, ES_AUTOHSCROLL, EndDialog, GetDlgItem,
    GetDlgItemTextW, GetParent, GetWindowLongPtrW, GetWindowTextLengthW, IDCANCEL, IDOK,
    SendMessageW, SetDlgItemTextW, SetWindowLongPtrW, WINDOW_LONG_PTR_INDEX, WM_APP, WM_COMMAND,
    WM_INITDIALOG, WS_BORDER, WS_CAPTION, WS_CHILD, WS_GROUP, WS_POPUP, WS_SYSMENU, WS_TABSTOP,
    WS_VISIBLE, WS_VSCROLL,
};
use windows::core::{HSTRING, Result};

use crate::skin;

/// After the result and the procedure of a dialog, each of pointer size.
pub const DWLP_USER: i32 = 2 * size_of::<usize>() as i32;
/// Sent to the owner of a dialog that stays open: wParam is the control that
/// was used, lParam the dialog.
pub const WM_APP_DIALOG: u32 = WM_APP + 11;
/// The line in which a form says what is wrong.
pub const MESSAGE: u16 = 99;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Label,
    /// A text of several lines, in which & is only that.
    Text,
    /// Belongs to the radio buttons around it, if there are any.
    Edit,
    /// Ends the group of radio buttons before it.
    FirstEdit,
    /// Offers texts to choose from.
    List,
    Check,
    /// The first of a group is another kind.
    FirstRadio,
    Radio,
    Button,
    Default,
}

pub struct Control<'a> {
    pub kind: Kind,
    pub id: u16,
    /// Left, top, width and height, in dialog units.
    pub place: [u16; 4],
    pub text: &'a str,
}

pub const fn control(kind: Kind, id: u16, place: [u16; 4], text: &str) -> Control<'_> {
    Control {
        kind,
        id,
        place,
        text,
    }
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

    fn control(&mut self, control: &Control<'_>) {
        const BUTTON: u16 = 0x80;
        const EDIT: u16 = 0x81;
        const STATIC: u16 = 0x82;
        const COMBO: u16 = 0x85;
        // Every control starts at a multiple of 32 bits.
        if !self.0.len().is_multiple_of(2) {
            self.0.push(0);
        }
        let tab = WS_TABSTOP.0;
        let (class, style) = match control.kind {
            Kind::Label => (STATIC, 0),
            Kind::Text => (STATIC, SS_NOPREFIX.0 | SS_EDITCONTROL.0),
            Kind::Edit => (EDIT, tab | WS_BORDER.0 | ES_AUTOHSCROLL as u32),
            Kind::FirstEdit => (EDIT, tab | WS_GROUP.0 | WS_BORDER.0 | ES_AUTOHSCROLL as u32),
            Kind::List => (
                COMBO,
                tab | WS_GROUP.0 | WS_VSCROLL.0 | CBS_DROPDOWNLIST as u32,
            ),
            Kind::Check => (BUTTON, tab | WS_GROUP.0 | BS_AUTOCHECKBOX as u32),
            Kind::FirstRadio => (BUTTON, tab | WS_GROUP.0 | BS_AUTORADIOBUTTON as u32),
            Kind::Radio => (BUTTON, BS_AUTORADIOBUTTON as u32),
            Kind::Button => (BUTTON, tab | WS_GROUP.0),
            Kind::Default => (BUTTON, tab | WS_GROUP.0 | BS_DEFPUSHBUTTON as u32),
        };
        self.long(style | WS_CHILD.0 | WS_VISIBLE.0);
        self.long(0);
        self.0.extend(control.place);
        self.0.extend([control.id, 0xFFFF, class]);
        self.text(control.text);
        self.0.push(0);
    }
}

pub fn template(title: &str, size: [u16; 2], controls: &[Control<'_>], modal: bool) -> Vec<u32> {
    let mut t = Template(Vec::new());
    let mut style = (DS_CENTER | DS_SETFONT | DS_FIXEDSYS | DS_MODALFRAME) as u32;
    style |= (WS_POPUP | WS_CAPTION | WS_SYSMENU).0;
    if !modal {
        style |= WS_VISIBLE.0;
    }
    t.long(style);
    t.long(0);
    t.0.extend([controls.len() as u16, 0, 0, size[0], size[1], 0, 0]);
    t.text(title);
    // Only the longer kind of template has a weight and a character set.
    t.0.push(9);
    t.text("Segoe UI");
    for control in controls {
        t.control(control);
    }
    if !t.0.len().is_multiple_of(2) {
        t.0.push(0);
    }
    let (pairs, _) = t.0.as_chunks::<2>();
    let long = |&[low, high]: &[u16; 2]| u32::from(low) | u32::from(high) << 16;
    pairs.iter().map(long).collect()
}

pub fn text(dialog: HWND, id: u16) -> String {
    // SAFETY: reads a control of a live dialog into a buffer with room for
    // the closing zero.
    unsafe {
        let Ok(control) = GetDlgItem(Some(dialog), i32::from(id)) else {
            return String::new();
        };
        let mut buffer = vec![0; GetWindowTextLengthW(control).max(0) as usize + 1];
        let count = GetDlgItemTextW(dialog, i32::from(id), &mut buffer);
        String::from_utf16_lossy(&buffer[..count as usize])
    }
}

pub fn set_text(dialog: HWND, id: u16, text: &str) {
    // SAFETY: the text is copied by a control of a live dialog.
    let _ = unsafe { SetDlgItemTextW(dialog, i32::from(id), &HSTRING::from(text)) };
}

/// Fills a list to choose from.
fn offer(dialog: HWND, id: u16, all: &[String], chosen: &str) {
    // SAFETY: a control of a live dialog copies each text.
    unsafe {
        let Ok(list) = GetDlgItem(Some(dialog), i32::from(id)) else {
            return;
        };
        for text in all {
            let text = HSTRING::from(text);
            SendMessageW(
                list,
                CB_ADDSTRING,
                None,
                Some(LPARAM(text.as_ptr() as isize)),
            );
        }
        let place = all.iter().position(|text| text == chosen).unwrap_or(0);
        SendMessageW(list, CB_SETCURSEL, Some(WPARAM(place)), None);
    }
}

pub fn checked(dialog: HWND, id: u16) -> bool {
    // SAFETY: asks a control of a live dialog.
    unsafe { IsDlgButtonChecked(dialog, i32::from(id)) == BST_CHECKED.0 }
}

pub fn check(dialog: HWND, id: u16, on: bool) {
    let state = if on { BST_CHECKED } else { Default::default() };
    // SAFETY: changes a control of a live dialog.
    let _ = unsafe { CheckDlgButton(dialog, i32::from(id), state) };
}

/// A value that a form starts with and gives back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Text(String),
    /// All that can be chosen, and what is.
    Choice(Vec<String>, String),
    On(bool),
}

impl Value {
    pub fn text(&self) -> &str {
        match self {
            Value::Text(text) | Value::Choice(_, text) => text.trim(),
            Value::On(_) => "",
        }
    }

    pub fn on(&self) -> bool {
        *self == Value::On(true)
    }
}

type Test<'a> = dyn Fn(&[(u16, Value)]) -> std::result::Result<(), String> + 'a;

struct Form<'a> {
    values: RefCell<Vec<(u16, Value)>>,
    test: &'a Test<'a>,
}

/// Asks for values until `test` likes them. `false` when the user cancels,
/// the values are then as they were. Runs a modal loop: hold no borrows.
pub fn ask(
    owner: HWND,
    title: &str,
    size: [u16; 2],
    controls: &[Control<'_>],
    values: &mut Vec<(u16, Value)>,
    test: &Test<'_>,
) -> bool {
    let form = Form {
        values: RefCell::new(values.clone()),
        test,
    };
    let template = template(title, size, controls, true);
    // SAFETY: the template is aligned and complete; it and `form` outlive the
    // dialog, which is over when the call returns.
    let result = unsafe {
        let instance = GetModuleHandleW(None).unwrap_or_default();
        DialogBoxIndirectParamW(
            Some(instance.into()),
            template.as_ptr().cast::<DLGTEMPLATE>(),
            Some(owner),
            Some(form_proc),
            LPARAM(&raw const form as isize),
        )
    };
    if result == 1 {
        *values = form.values.into_inner();
    }
    result == 1
}

unsafe extern "system" fn form_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> isize {
    let user = WINDOW_LONG_PTR_INDEX(DWLP_USER);
    match msg {
        WM_INITDIALOG => {
            // SAFETY: lParam is the form, which lives as long as the dialog.
            let form = unsafe {
                SetWindowLongPtrW(hwnd, user, lparam.0);
                &*(lparam.0 as *const Form<'_>)
            };
            for (id, value) in form.values.borrow().iter() {
                match value {
                    Value::Text(text) => set_text(hwnd, *id, text),
                    Value::Choice(all, chosen) => offer(hwnd, *id, all, chosen),
                    Value::On(on) => check(hwnd, *id, *on),
                }
            }
            skin::dress(hwnd);
            1
        }
        WM_COMMAND if (wparam.0 & 0xFFFF) as i32 == IDOK.0 => {
            // SAFETY: the pointer was stored in WM_INITDIALOG.
            let form = unsafe { &*(GetWindowLongPtrW(hwnd, user) as *const Form<'_>) };
            let mut values = form.values.borrow().clone();
            for (id, value) in &mut values {
                *value = match value {
                    Value::Text(_) => Value::Text(text(hwnd, *id)),
                    Value::Choice(all, _) => Value::Choice(all.clone(), text(hwnd, *id)),
                    Value::On(_) => Value::On(checked(hwnd, *id)),
                };
            }
            match (form.test)(&values) {
                Ok(()) => {
                    form.values.replace(values);
                    // SAFETY: ends this live dialog.
                    let _ = unsafe { EndDialog(hwnd, 1) };
                }
                Err(why) => set_text(hwnd, MESSAGE, &why),
            }
            1
        }
        WM_COMMAND if (wparam.0 & 0xFFFF) as i32 == IDCANCEL.0 => {
            // SAFETY: ends this live dialog.
            let _ = unsafe { EndDialog(hwnd, 0) };
            1
        }
        _ => 0,
    }
}

/// Opens a dialog that stays while the user goes on. What is chosen in it
/// comes to the owner as [`WM_APP_DIALOG`]; who also ends it.
pub fn open(owner: HWND, title: &str, size: [u16; 2], controls: &[Control<'_>]) -> Result<HWND> {
    let template = template(title, size, controls, false);
    // SAFETY: the template is aligned and complete, and copied.
    unsafe {
        let instance = GetModuleHandleW(None)?;
        CreateDialogIndirectParamW(
            Some(instance.into()),
            template.as_ptr().cast::<DLGTEMPLATE>(),
            Some(owner),
            Some(open_proc),
            LPARAM(0),
        )
    }
}

unsafe extern "system" fn open_proc(hwnd: HWND, msg: u32, wparam: WPARAM, _: LPARAM) -> isize {
    match msg {
        WM_INITDIALOG => {
            skin::dress(hwnd);
            1
        }
        // Only clicks, which are code 0; not what is typed into a field.
        WM_COMMAND if wparam.0 >> 16 & 0xFFFF == 0 => {
            // SAFETY: hands plain values to the owner, which is live.
            unsafe {
                if let Ok(owner) = GetParent(hwnd) {
                    let id = WPARAM(wparam.0 & 0xFFFF);
                    SendMessageW(
                        owner,
                        WM_APP_DIALOG,
                        Some(id),
                        Some(LPARAM(hwnd.0 as isize)),
                    );
                }
            }
            1
        }
        _ => 0,
    }
}

/// Gives a field the keyboard, with its text selected.
pub fn focus(dialog: HWND, id: u16) {
    // SAFETY: a control of a live dialog.
    unsafe {
        if let Ok(control) = GetDlgItem(Some(dialog), i32::from(id)) {
            let _ = SetFocus(Some(control));
            SendMessageW(control, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        }
    }
}
