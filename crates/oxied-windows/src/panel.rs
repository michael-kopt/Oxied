//! A window with a list that stays beside the editor: search results,
//! characters, what was copied, values, checksums and so on. Its rows are asked for one by one, so
//! there can be many.

use std::cell::{Cell, RefCell};

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::Controls::{
    LIST_VIEW_ITEM_STATE_FLAGS, LVCF_TEXT, LVCF_WIDTH, LVCOLUMNW, LVFI_STRING, LVIF_TEXT,
    LVIS_FOCUSED, LVIS_SELECTED, LVITEMW, LVM_ENSUREVISIBLE, LVM_GETNEXTITEM, LVM_INSERTCOLUMNW,
    LVM_REDRAWITEMS, LVM_SETCOLUMNWIDTH, LVM_SETEXTENDEDLISTVIEWSTYLE, LVM_SETITEMCOUNT,
    LVM_SETITEMSTATE, LVN_GETDISPINFOW, LVN_ITEMACTIVATE, LVN_KEYDOWN, LVN_ODFINDITEMW,
    LVNI_FOCUSED, LVS_EX_DOUBLEBUFFER, LVS_EX_FULLROWSELECT, LVS_NOCOLUMNHEADER, LVS_OWNERDATA,
    LVS_REPORT, LVS_SHOWSELALWAYS, LVS_SINGLESEL, LVSICF_NOSCROLL, NMHDR, NMLVDISPINFOW,
    NMLVFINDITEMW, NMLVKEYDOWN, WC_LISTVIEWW,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VK_DELETE, VK_ESCAPE};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GWLP_USERDATA, GetClientRect, GetParent, GetWindowLongPtrW,
    GetWindowRect, IDC_ARROW, IsWindowVisible, LoadCursorW, MoveWindow, PostMessageW,
    RegisterClassExW, SW_HIDE, SW_SHOWNA, SendMessageW, SetWindowLongPtrW, SetWindowTextW,
    ShowWindow, WINDOW_STYLE, WM_APP, WM_CLOSE, WM_NCDESTROY, WM_NOTIFY, WM_SETFOCUS, WM_SIZE,
    WNDCLASSEXW, WS_CAPTION, WS_CHILD, WS_EX_TOOLWINDOW, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
    WS_VISIBLE,
};
use windows::core::{HSTRING, PCWSTR, PWSTR, Result, w};

use crate::skin;

/// Sent to the main window: wParam names the panel, lParam is the row that
/// was chosen.
pub const WM_APP_CHOSEN: u32 = WM_APP + 12;
const CLASS: PCWSTR = w!("OxiedPanel");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Results,
    Characters,
    History,
    Values,
    Sums,
    Differences,
    Marks,
}

/// Added to the number of the panel when Del was pressed on a row.
pub const DELETED: usize = 0x100;

/// Rows that are there, or made when they are asked for.
pub enum Rows {
    Some(Vec<Vec<String>>),
    Made(usize, fn(usize) -> Vec<String>),
}

struct State {
    which: Which,
    columns: usize,
    list: Cell<HWND>,
    rows: RefCell<Rows>,
    /// The text that the list shows, until it asks for the next one.
    text: RefCell<Vec<u16>>,
}

#[derive(Clone, Copy)]
pub struct Panel(pub HWND);

fn state(hwnd: HWND) -> Option<&'static State> {
    // SAFETY: null, or the box that lives until WM_NCDESTROY.
    unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State).as_ref() }
}

pub fn register_class(instance: HINSTANCE) -> Result<()> {
    let class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        // SAFETY: loads a predefined system cursor.
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW)? },
        lpszClassName: CLASS,
        ..Default::default()
    };
    // SAFETY: `class` and the static class name outlive the call.
    if unsafe { RegisterClassExW(&class) } == 0 {
        return Err(windows::core::Error::from_thread());
    }
    Ok(())
}

impl Panel {
    /// `columns` are their titles and widths. `size` is at 96 dots per inch.
    pub fn create(
        owner: HWND,
        instance: HINSTANCE,
        which: Which,
        title: &str,
        size: (i32, i32),
        columns: &[(&str, i32)],
    ) -> Result<Self> {
        let state = State {
            which,
            columns: columns.len(),
            list: Cell::new(HWND::default()),
            rows: RefCell::new(Rows::Some(Vec::new())),
            text: RefCell::default(),
        };
        // SAFETY: the class is registered and the owner live. The state is
        // stored before the list can ask for anything, and freed in
        // WM_NCDESTROY. All strings are copied during their calls.
        unsafe {
            let dpi = GetDpiForWindow(owner).max(96) as i32;
            let scale = |value: i32| value * dpi / 96;
            let mut place = RECT::default();
            GetWindowRect(owner, &mut place)?;
            let (width, height) = (scale(size.0), scale(size.1));
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                CLASS,
                &HSTRING::from(title),
                WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME,
                (place.right - width - scale(30)).max(place.left),
                (place.bottom - height - scale(50)).max(place.top),
                width,
                height,
                Some(owner),
                None,
                Some(instance),
                None,
            )?;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(Box::new(state)) as isize);
            let mut style = LVS_REPORT | LVS_OWNERDATA | LVS_SINGLESEL | LVS_SHOWSELALWAYS;
            if columns.len() == 1 {
                style |= LVS_NOCOLUMNHEADER;
            }
            let list = CreateWindowExW(
                Default::default(),
                WC_LISTVIEWW,
                &HSTRING::from(title),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
                0,
                0,
                0,
                0,
                Some(hwnd),
                None,
                Some(instance),
                None,
            )?;
            if let Some(state) = self::state(hwnd) {
                state.list.set(list);
            }
            let more = LPARAM((LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as isize);
            SendMessageW(list, LVM_SETEXTENDEDLISTVIEWSTYLE, None, Some(more));
            for (index, (name, width)) in columns.iter().enumerate() {
                let mut name: Vec<u16> = name.encode_utf16().chain([0]).collect();
                let column = LVCOLUMNW {
                    mask: LVCF_TEXT | LVCF_WIDTH,
                    cx: scale(*width),
                    pszText: PWSTR(name.as_mut_ptr()),
                    ..Default::default()
                };
                let column = LPARAM(&raw const column as isize);
                SendMessageW(list, LVM_INSERTCOLUMNW, Some(WPARAM(index)), Some(column));
            }
            let panel = Self(hwnd);
            panel.fit();
            skin::dress(hwnd);
            Ok(panel)
        }
    }

    fn list(self) -> HWND {
        state(self.0).map_or_else(HWND::default, |state| state.list.get())
    }

    fn send(self, message: u32, wparam: usize, lparam: isize) -> isize {
        // SAFETY: a message of the list, which is live; what lParam may point
        // to outlives the call.
        let result = unsafe {
            SendMessageW(
                self.list(),
                message,
                Some(WPARAM(wparam)),
                Some(LPARAM(lparam)),
            )
        };
        result.0
    }

    /// The last column takes the room that is left.
    fn fit(self) {
        let mut area = RECT::default();
        // SAFETY: measures and moves our own live windows.
        unsafe {
            let _ = GetClientRect(self.0, &mut area);
            let _ = MoveWindow(self.list(), 0, 0, area.right, area.bottom, true);
        }
        let last = state(self.0).map_or(0, |state| state.columns.saturating_sub(1));
        // Up to the edge.
        self.send(LVM_SETCOLUMNWIDTH, last, -2);
    }

    pub fn set_title(self, title: &str) {
        // SAFETY: the string outlives the call.
        let _ = unsafe { SetWindowTextW(self.0, &HSTRING::from(title)) };
    }

    /// Replaces all rows.
    pub fn set(self, rows: Rows) {
        let Some(state) = state(self.0) else { return };
        let count = match &rows {
            Rows::Some(rows) => rows.len(),
            Rows::Made(count, _) => *count,
        };
        state.rows.replace(rows);
        self.send(LVM_SETITEMCOUNT, count, 0);
        self.send(LVM_REDRAWITEMS, 0, count as isize);
        if count > 0 {
            self.choose(0);
        }
    }

    /// Shows other values in the same rows, and leaves the choice alone.
    pub fn update(self, rows: Vec<Vec<String>>) {
        let Some(state) = state(self.0) else { return };
        let count = rows.len();
        let before = match &*state.rows.borrow() {
            Rows::Some(rows) => rows.len(),
            Rows::Made(count, _) => *count,
        };
        if before == 0 {
            return self.set(Rows::Some(rows));
        }
        state.rows.replace(Rows::Some(rows));
        if before != count {
            self.send(LVM_SETITEMCOUNT, count, LVSICF_NOSCROLL as isize);
        }
        self.send(LVM_REDRAWITEMS, 0, count as isize);
    }

    pub fn visible(self) -> bool {
        // SAFETY: asks about our own live window.
        unsafe { IsWindowVisible(self.0).as_bool() }
    }

    /// Adds rows at the end.
    pub fn add(self, more: Vec<Vec<String>>) {
        let Some(state) = state(self.0) else { return };
        let (before, count) = match &mut *state.rows.borrow_mut() {
            Rows::Some(rows) => {
                let before = rows.len();
                rows.extend(more);
                (before, rows.len())
            }
            Rows::Made(..) => return,
        };
        self.send(LVM_SETITEMCOUNT, count, LVSICF_NOSCROLL as isize);
        if before == 0 && count > 0 {
            self.choose(0);
        }
    }

    pub fn choose(self, row: usize) {
        let marks = LIST_VIEW_ITEM_STATE_FLAGS(LVIS_FOCUSED.0 | LVIS_SELECTED.0);
        let item = LVITEMW {
            state: marks,
            stateMask: marks,
            ..Default::default()
        };
        self.send(LVM_SETITEMSTATE, row, &raw const item as isize);
        self.send(LVM_ENSUREVISIBLE, row, 0);
    }

    /// The row with the focus.
    pub fn chosen(self) -> Option<usize> {
        let row = self.send(LVM_GETNEXTITEM, usize::MAX, LVNI_FOCUSED as isize);
        usize::try_from(row).ok()
    }

    pub fn show(self, focus: bool) {
        // SAFETY: our own live windows.
        unsafe {
            let _ = ShowWindow(self.0, SW_SHOWNA);
            if focus {
                let _ = SetFocus(Some(self.list()));
            }
        }
    }

    pub fn hide(self) {
        // SAFETY: our own live window; the owner gets the keyboard.
        unsafe {
            let _ = ShowWindow(self.0, SW_HIDE);
            if let Ok(owner) = GetParent(self.0) {
                let _ = SetFocus(Some(owner));
            }
        }
    }
}

impl State {
    fn cell(&self, row: usize, column: usize) -> String {
        let mut cells = match &*self.rows.borrow() {
            Rows::Some(rows) => rows.get(row).cloned().unwrap_or_default(),
            Rows::Made(_, make) => make(row),
        };
        if column < cells.len() {
            // Long lines would only slow the list down.
            cells.swap_remove(column).chars().take(500).collect()
        } else {
            String::new()
        }
    }

    /// The row whose text starts with this one, after `from`.
    fn find(&self, text: &str, from: usize) -> Option<usize> {
        let count = match &*self.rows.borrow() {
            Rows::Some(rows) => rows.len(),
            Rows::Made(count, _) => *count,
        };
        let fits = |row: usize| {
            (0..3).any(|column| self.cell(row, column).to_lowercase().starts_with(text))
        };
        (from..count)
            .chain(0..from.min(count))
            .find(|&row| fits(row))
    }

    fn notify(&self, hwnd: HWND, lparam: LPARAM) -> LRESULT {
        // SAFETY: WM_NOTIFY's lParam points to a header, and for these codes
        // to the larger structure that starts with it. The text that the list
        // is given stays until it asks again, on this thread.
        unsafe {
            let header = &*(lparam.0 as *const NMHDR);
            match header.code {
                LVN_GETDISPINFOW => {
                    let item = &mut (*(lparam.0 as *mut NMLVDISPINFOW)).item;
                    if item.mask.contains(LVIF_TEXT) {
                        let text = self.cell(item.iItem as usize, item.iSubItem as usize);
                        let mut held = self.text.borrow_mut();
                        *held = text.encode_utf16().chain([0]).collect();
                        item.pszText = PWSTR(held.as_mut_ptr());
                    }
                }
                LVN_ODFINDITEMW => {
                    let wanted = &*(lparam.0 as *const NMLVFINDITEMW);
                    if wanted.lvfi.flags.contains(LVFI_STRING) {
                        let text = wanted.lvfi.psz.to_string().unwrap_or_default();
                        let found = self.find(&text.to_lowercase(), wanted.iStart.max(0) as usize);
                        return LRESULT(found.map_or(-1, |row| row as isize));
                    }
                    return LRESULT(-1);
                }
                LVN_ITEMACTIVATE => {
                    if let (Some(row), Ok(owner)) = (Panel(hwnd).chosen(), GetParent(hwnd)) {
                        let which = WPARAM(self.which as usize);
                        let _ =
                            PostMessageW(Some(owner), WM_APP_CHOSEN, which, LPARAM(row as isize));
                    }
                }
                LVN_KEYDOWN => {
                    let key = (*(lparam.0 as *const NMLVKEYDOWN)).wVKey;
                    if key == VK_ESCAPE.0 {
                        Panel(hwnd).hide();
                    }
                    if key == VK_DELETE.0
                        && let (Some(row), Ok(owner)) = (Panel(hwnd).chosen(), GetParent(hwnd))
                    {
                        let which = WPARAM(self.which as usize | DELETED);
                        let row = LPARAM(row as isize);
                        let _ = PostMessageW(Some(owner), WM_APP_CHOSEN, which, row);
                    }
                }
                _ => {}
            }
        }
        LRESULT(0)
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(state) = state(hwnd) {
        match msg {
            WM_SIZE => {
                Panel(hwnd).fit();
                return LRESULT(0);
            }
            WM_SETFOCUS => {
                // SAFETY: a live child of this window.
                let _ = unsafe { SetFocus(Some(state.list.get())) };
                return LRESULT(0);
            }
            WM_NOTIFY => return state.notify(hwnd, lparam),
            WM_CLOSE => {
                Panel(hwnd).hide();
                return LRESULT(0);
            }
            WM_NCDESTROY => {
                // SAFETY: the pointer came from Box::into_raw, and is cleared
                // before the box is freed.
                unsafe {
                    let state = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut State;
                    drop(Box::from_raw(state));
                }
            }
            _ => {}
        }
    }
    // SAFETY: the usual handling of everything else.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
