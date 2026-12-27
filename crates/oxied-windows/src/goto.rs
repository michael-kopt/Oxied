//! The dialog that asks for a place to go to.

use oxied_core::jump::{self, Jump};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{IDCANCEL, IDOK};

use crate::dialog::{self, Kind, MESSAGE, Value, control};

const PLACE: u16 = 100;

/// Asks where to go. `typed` is what was typed the last time, and now.
pub fn ask(owner: HWND, typed: &mut String, caret: u64, len: u64) -> Option<Jump> {
    let help = "1234, 0x4D2, +16, -0x10, end-16, or :120 for line 120";
    let controls = [
        control(Kind::Label, 0, [8, 8, 224, 10], "&Offset or line:"),
        control(Kind::Edit, PLACE, [8, 20, 224, 13], ""),
        control(Kind::Label, 0, [8, 36, 224, 10], help),
        control(Kind::Label, MESSAGE, [8, 48, 224, 18], ""),
        control(Kind::Default, IDOK.0 as u16, [126, 72, 50, 14], "Go"),
        control(Kind::Button, IDCANCEL.0 as u16, [182, 72, 50, 14], "Cancel"),
    ];
    let mut values = vec![(PLACE, Value::Text(std::mem::take(typed)))];
    let parse = |values: &[(u16, Value)]| jump::parse(values[0].1.text(), caret, len);
    let test = |values: &[(u16, Value)]| parse(values).map(|_| ());
    let yes = dialog::ask(owner, "Go to", [240, 92], &controls, &mut values, &test);
    *typed = values[0].1.text().to_string();
    parse(&values).ok().filter(|_| yes)
}
