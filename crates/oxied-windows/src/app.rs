//! The main window: menu, tabs, editor area and status bar.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fs::File;
use std::ops::Range;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Instant;

use oxied_core::editor::{Editor, Input, Question, Show, View};
use oxied_core::encoding::{self, Encoding};
use oxied_core::hex::Format;
use oxied_core::pages::{Cache, DEFAULT_LIMIT, Host, PAGE};
use oxied_core::source::{FileId, FileSource, OnDisk, Source};
use oxied_core::tabs::{Opened, State, Tab, TabId, Tabs};
use oxied_core::{APP_NAME, VERSION, hex, metrics, text};
use windows::Win32::Foundation::{HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontIndirectW, CreateSolidBrush, DeleteObject, FillRect, GetMonitorInfoW, HBRUSH, HDC,
    HFONT, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::Storage::FileSystem::{FILE_ID_INFO, FileIdInfo, GetFileInformationByHandleEx};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
};
use windows::Win32::UI::Controls::{
    ICC_BAR_CLASSES, ICC_TAB_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, NMHDR,
    TCN_SELCHANGE,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
    SystemParametersInfoForDpi,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    IsWindowEnabled, VK_A, VK_BACK, VK_C, VK_DELETE, VK_F6, VK_F7, VK_F8, VK_F9, VK_G, VK_INSERT,
    VK_O, VK_R, VK_TAB, VK_V, VK_W, VK_X, VK_Y, VK_Z,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    ACCEL, AppendMenuW, CS_DBLCLKS, CW_USEDEFAULT, CheckMenuItem, CheckMenuRadioItem,
    CreateAcceleratorTableW, CreateMenu, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyAcceleratorTable, DestroyWindow, DispatchMessageW, EnableMenuItem, FALT, FCONTROL,
    FSHIFT, FVIRTKEY, GWLP_USERDATA, GetClientRect, GetForegroundWindow, GetMenu, GetMessageW,
    GetWindowLongPtrW, GetWindowRect, HACCEL, HICON, HMENU, IDC_ARROW, IDYES, LoadCursorW,
    LoadIconW, MB_DEFBUTTON2, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_YESNO,
    MF_BYCOMMAND, MF_CHECKED, MF_ENABLED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING,
    MF_UNCHECKED, MSG, MessageBoxW, MoveWindow, NONCLIENTMETRICSW, PostMessageW, PostQuitMessage,
    RegisterClassExW, SPI_GETNONCLIENTMETRICS, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOZORDER,
    SendMessageW, SetTimer, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow,
    TranslateAcceleratorW, TranslateMessage, WINDOW_EX_STYLE, WM_ACTIVATE, WM_APP, WM_CLOSE,
    WM_COMMAND, WM_DESTROY, WM_DPICHANGED, WM_DROPFILES, WM_ERASEBKGND, WM_INITMENUPOPUP,
    WM_NCDESTROY, WM_NOTIFY, WM_QUERYENDSESSION, WM_SETFOCUS, WM_SETTINGCHANGE, WM_SIZE,
    WM_SYSCOLORCHANGE, WM_THEMECHANGED, WM_TIMER, WNDCLASSEXW, WS_CLIPCHILDREN,
    WS_OVERLAPPEDWINDOW,
};
use windows::core::{HSTRING, PCWSTR, Result, w};

use crate::chrome::{self, StatusBar, TabStrip};
use crate::palette::{self, Palette};
use crate::viewport::{self, Content, Viewport, WM_APP_CHANGED, WM_APP_FOCUSED, WM_APP_PAINTED};
use crate::{clipboard, file_dialog, goto, menu_bar, timing};

const CLASS: PCWSTR = w!("OxiedMain");
/// lParam is a boxed [`Loaded`].
const WM_APP_LOADED: u32 = WM_APP + 2;
/// Posted by the threads of the core when something they were asked for is
/// there.
const WM_APP_WAKE: u32 = WM_APP + 5;
/// lParam is a boxed [`Checked`].
const WM_APP_CHECKED: u32 = WM_APP + 6;
/// lParam is a boxed [`Copied`].
const WM_APP_COPIED: u32 = WM_APP + 7;
/// Looks whether the file was changed by another program.
const CHECK_TIMER: usize = 1;
/// How often, in ms.
const CHECK: u32 = 1000;
/// The most that is put on the clipboard.
const MOST_COPIED: u64 = 64 * 1024 * 1024;
/// More than this is read by a thread of its own before it is copied.
const MOST_AT_ONCE: u64 = 4 * 1024 * 1024;
/// More bytes than this are not written as hex digits, too.
const MOST_DIGITS: usize = 16 * 1024 * 1024;
/// Read when a file is opened: more than any window shows at once.
const FIRST: usize = PAGE;
/// The number of the icon that build.rs embeds.
const ICON: u16 = 1;
/// Or as much of it as the screen has.
const START_SIZE: (i32, i32) = (1200, 760);

const OPEN: u16 = 101;
const CLOSE: u16 = 102;
const EXIT: u16 = 103;
const NEXT: u16 = 104;
const PREVIOUS: u16 = 105;
const ABOUT: u16 = 106;
const GO_TO: u16 = 107;
const TEXT_VIEW: u16 = 110;
const HEX_VIEW: u16 = 111;
const SPLIT_VIEW: u16 = 112;
const OTHER_VIEW: u16 = 113;
const WRAP: u16 = 114;
const LINKED: u16 = 115;
/// Followed by one for each choice.
const ROW: u16 = 120;
const GROUP: u16 = 130;
const ENCODING: u16 = 140;
const UNDO: u16 = 150;
const REDO: u16 = 151;
const CUT: u16 = 152;
const COPY: u16 = 153;
const PASTE: u16 = 154;
const DELETE: u16 = 155;
const SELECT_ALL: u16 = 156;
const OVERWRITE: u16 = 157;
const RELOAD: u16 = 160;
const AUTO_RELOAD: u16 = 161;

/// Whether a file is still what was opened.
struct Checked {
    id: TabId,
    /// Which source was asked, by its address.
    source: usize,
    found: OnDisk,
}

/// What a thread read for the clipboard.
struct Copied {
    id: TabId,
    revision: u64,
    range: Range<u64>,
    cut: bool,
    view: View,
    bytes: std::result::Result<Vec<u8>, String>,
}

struct Loaded {
    id: TabId,
    result: std::result::Result<Opened, String>,
}

struct App {
    hwnd: HWND,
    strip: TabStrip,
    hex: Viewport,
    text: Viewport,
    status: StatusBar,
    editors: RefCell<HashMap<TabId, Rc<RefCell<Editor>>>>,
    cache: Arc<Cache>,
    /// A wake is in the queue already.
    woken: Arc<AtomicBool>,
    /// What was typed in "Go to" the last time.
    typed: RefCell<String>,
    tabs: RefCell<Tabs>,
    palette: Cell<Palette>,
    font: Cell<HFONT>,
    /// The content that is waited for, and since when.
    awaited: Cell<Option<(usize, Instant)>>,
    /// When each file was asked for, until it is shown.
    asked: RefCell<Vec<(TabId, Instant)>>,
    painted: Cell<bool>,
    /// What the status bar shows.
    told: RefCell<[String; 7]>,
    /// The names on the tabs, and the title of the window.
    names: RefCell<(Vec<String>, String)>,
    /// Files that are not what was opened, and what the user knows of that.
    noticed: RefCell<HashMap<TabId, OnDisk>>,
    /// A thread looks at a file.
    checking: Cell<bool>,
    /// A thread reads what is to be copied.
    copying: Cell<bool>,
    auto_reload: Cell<bool>,
    /// Files that are read again, and the revision that the user gave up.
    reloading: RefCell<HashMap<TabId, u64>>,
}

pub fn run() -> Result<u8> {
    timing::start();
    // SAFETY: called once, before any window is created. It covers builds
    // without a manifest; with one it fails harmlessly.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let controls = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_BAR_CLASSES | ICC_TAB_CLASSES,
    };
    // SAFETY: `controls` is fully initialised and lives across the call.
    let _ = unsafe { InitCommonControlsEx(&controls) };
    // The file dialog needs COM.
    // SAFETY: balanced by CoUninitialize below.
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let result = run_window();
    if com.is_ok() {
        // SAFETY: every window and COM object of this thread is gone.
        unsafe { CoUninitialize() };
    }
    result
}

fn run_window() -> Result<u8> {
    // SAFETY: a null module name returns the running executable's handle.
    let instance: HINSTANCE = unsafe { GetModuleHandleW(None)? }.into();
    register_class(instance)?;
    viewport::register_class(instance)?;
    let hwnd = create_window(instance)?;
    let app = Box::into_raw(Box::new(App::create(hwnd, instance)?));
    // SAFETY: the pointer stays valid until after the message loop;
    // WM_NCDESTROY clears it before the box is freed below.
    let outcome = unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, app as isize);
        (*app).start();
        message_loop(hwnd)
    };
    // SAFETY: the window is destroyed and its userdata cleared, so no other
    // reference remains.
    drop(unsafe { Box::from_raw(app) });
    outcome
}

/// Says why the program cannot run.
pub fn report_fatal(error: &windows::core::Error) {
    let text = HSTRING::from(format!("{APP_NAME} could not start.\n\n{error}"));
    // SAFETY: both strings outlive the call; a null owner is allowed.
    unsafe { MessageBoxW(None, &text, &HSTRING::from(APP_NAME), MB_OK | MB_ICONERROR) };
}

fn app_icon(instance: HINSTANCE) -> HICON {
    // SAFETY: a number in place of a name, as Windows allows; a build without
    // the icon gets the usual one of Windows.
    unsafe { LoadIconW(Some(instance), PCWSTR(usize::from(ICON) as *const u16)) }
        .unwrap_or_default()
}

fn register_class(instance: HINSTANCE) -> Result<()> {
    let class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: CS_DBLCLKS,
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        // SAFETY: loads a predefined system cursor.
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW)? },
        hIcon: app_icon(instance),
        hbrBackground: HBRUSH::default(),
        lpszClassName: CLASS,
        ..Default::default()
    };
    // SAFETY: `class` and the static class name outlive the call.
    if unsafe { RegisterClassExW(&class) } == 0 {
        return Err(windows::core::Error::from_thread());
    }
    Ok(())
}

fn create_window(instance: HINSTANCE) -> Result<HWND> {
    // SAFETY: the class is registered for `instance`; strings outlive the
    // calls; the window is owned by this thread and takes over the menu.
    unsafe {
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            CLASS,
            &HSTRING::from(APP_NAME),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            None,
            Some(menu()?),
            Some(instance),
            None,
        )?;
        let dpi = GetDpiForWindow(hwnd) as i32;
        let (mut place, mut screen) = (RECT::default(), MONITORINFO::default());
        screen.cbSize = size_of::<MONITORINFO>() as u32;
        let _ = GetWindowRect(hwnd, &mut place);
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let _ = GetMonitorInfoW(monitor, &mut screen);
        let work = screen.rcWork;
        let width = (START_SIZE.0 * dpi / 96).min(work.right - work.left);
        let height = (START_SIZE.1 * dpi / 96).min(work.bottom - work.top);
        let left = place.left.min(work.right - width).max(work.left);
        let top = place.top.min(work.bottom - height).max(work.top);
        let flags = SWP_NOZORDER | SWP_NOACTIVATE;
        SetWindowPos(hwnd, None, left, top, width, height, flags)?;
        DragAcceptFiles(hwnd, true);
        Ok(hwnd)
    }
}

fn menu() -> Result<HMENU> {
    // SAFETY: static strings; the bar owns the menus appended to it.
    unsafe {
        let item = |menu, id: u16, name| AppendMenuW(menu, MF_STRING, usize::from(id), name);
        let file = CreatePopupMenu()?;
        item(file, OPEN, w!("&Open…\tCtrl+O"))?;
        item(file, RELOAD, w!("&Reload\tCtrl+R"))?;
        item(file, AUTO_RELOAD, w!("Reload Changed Files by &Themselves"))?;
        item(file, CLOSE, w!("&Close Tab\tCtrl+W"))?;
        AppendMenuW(file, MF_SEPARATOR, 0, None)?;
        item(file, EXIT, w!("E&xit\tAlt+F4"))?;
        let edit = CreatePopupMenu()?;
        item(edit, UNDO, w!("&Undo\tCtrl+Z"))?;
        item(edit, REDO, w!("&Redo\tCtrl+Y"))?;
        AppendMenuW(edit, MF_SEPARATOR, 0, None)?;
        item(edit, CUT, w!("Cu&t\tCtrl+X"))?;
        item(edit, COPY, w!("&Copy\tCtrl+C"))?;
        item(edit, PASTE, w!("&Paste\tCtrl+V"))?;
        item(edit, DELETE, w!("&Delete\tDel"))?;
        item(edit, SELECT_ALL, w!("Select &All\tCtrl+A"))?;
        AppendMenuW(edit, MF_SEPARATOR, 0, None)?;
        item(edit, OVERWRITE, w!("&Overwrite\tIns"))?;
        let search = CreatePopupMenu()?;
        item(search, GO_TO, w!("&Go to…\tCtrl+G"))?;
        let view = CreatePopupMenu()?;
        item(view, TEXT_VIEW, w!("&Text\tF7"))?;
        item(view, HEX_VIEW, w!("&Hex\tF8"))?;
        item(view, SPLIT_VIEW, w!("&Split\tF9"))?;
        AppendMenuW(view, MF_SEPARATOR, 0, None)?;
        item(view, OTHER_VIEW, w!("&Other Side\tF6"))?;
        item(view, LINKED, w!("Scroll Both Sides T&ogether"))?;
        AppendMenuW(view, MF_SEPARATOR, 0, None)?;
        item(view, WRAP, w!("&Wrap Lines\tAlt+Z"))?;
        let choices = |parent, name, first: u16, labels: Vec<String>| -> Result<()> {
            let menu = CreatePopupMenu()?;
            for (id, label) in (first..).zip(labels) {
                item(menu, id, PCWSTR(HSTRING::from(label).as_ptr()))?;
            }
            AppendMenuW(parent, MF_POPUP, menu.0 as usize, name)
        };
        let numbers = |all: [usize; 4]| all.iter().map(|n| format!("&{n}")).collect();
        choices(view, w!("&Bytes per Row"), ROW, numbers(Format::ROWS))?;
        choices(view, w!("Bytes per &Group"), GROUP, numbers(Format::GROUPS))?;
        let encoding = CreatePopupMenu()?;
        for (id, encoding_of) in (ENCODING..).zip(Encoding::ALL) {
            let label = HSTRING::from(encoding_of.label());
            item(encoding, id, PCWSTR(label.as_ptr()))?;
        }
        let window = CreatePopupMenu()?;
        item(window, NEXT, w!("&Next Tab\tCtrl+Tab"))?;
        item(window, PREVIOUS, w!("&Previous Tab\tCtrl+Shift+Tab"))?;
        let help = CreatePopupMenu()?;
        item(help, ABOUT, w!("&About Oxied"))?;
        let bar = CreateMenu()?;
        AppendMenuW(bar, MF_POPUP, file.0 as usize, w!("&File"))?;
        AppendMenuW(bar, MF_POPUP, edit.0 as usize, w!("&Edit"))?;
        AppendMenuW(bar, MF_POPUP, search.0 as usize, w!("&Search"))?;
        AppendMenuW(bar, MF_POPUP, view.0 as usize, w!("&View"))?;
        AppendMenuW(bar, MF_POPUP, encoding.0 as usize, w!("E&ncoding"))?;
        AppendMenuW(bar, MF_POPUP, window.0 as usize, w!("&Window"))?;
        AppendMenuW(bar, MF_POPUP, help.0 as usize, w!("&Help"))?;
        Ok(bar)
    }
}

fn shortcuts() -> Result<HACCEL> {
    let key = |modifiers, key: u16, cmd| ACCEL {
        fVirt: FVIRTKEY | modifiers,
        key,
        cmd,
    };
    let plain = FVIRTKEY;
    // SAFETY: the table is copied.
    unsafe {
        CreateAcceleratorTableW(&[
            key(FCONTROL, VK_O.0, OPEN),
            key(FCONTROL, VK_W.0, CLOSE),
            key(FCONTROL, VK_TAB.0, NEXT),
            key(FCONTROL | FSHIFT, VK_TAB.0, PREVIOUS),
            key(FCONTROL, VK_G.0, GO_TO),
            key(plain, VK_F6.0, OTHER_VIEW),
            key(plain, VK_F7.0, TEXT_VIEW),
            key(plain, VK_F8.0, HEX_VIEW),
            key(plain, VK_F9.0, SPLIT_VIEW),
            key(FALT, VK_Z.0, WRAP),
            key(FCONTROL, VK_R.0, RELOAD),
            key(FCONTROL, VK_Z.0, UNDO),
            key(FALT, VK_BACK.0, UNDO),
            key(FCONTROL, VK_Y.0, REDO),
            key(FCONTROL | FSHIFT, VK_Z.0, REDO),
            key(FCONTROL, VK_X.0, CUT),
            key(FSHIFT, VK_DELETE.0, CUT),
            key(FCONTROL, VK_C.0, COPY),
            key(FCONTROL, VK_INSERT.0, COPY),
            key(FCONTROL, VK_V.0, PASTE),
            key(FSHIFT, VK_INSERT.0, PASTE),
            key(FCONTROL, VK_A.0, SELECT_ALL),
            key(plain, VK_INSERT.0, OVERWRITE),
        ])
    }
}

fn message_loop(hwnd: HWND) -> Result<u8> {
    let shortcuts = shortcuts()?;
    let mut msg = MSG::default();
    let outcome = loop {
        // SAFETY: `msg` is a valid out-parameter, filled in before its use.
        unsafe {
            match GetMessageW(&mut msg, None, 0, 0).0 {
                -1 => break Err(windows::core::Error::from_thread()),
                0 => break Ok(u8::try_from(msg.wParam.0).unwrap_or(u8::MAX)),
                _ if TranslateAcceleratorW(hwnd, shortcuts, &msg) != 0 => {}
                _ => {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    };
    // SAFETY: no longer used.
    let _ = unsafe { DestroyAcceleratorTable(shortcuts) };
    outcome
}

/// The volume and the number of a file on it, where there are such.
fn identify(file: &File) -> Option<FileId> {
    let mut info = FILE_ID_INFO::default();
    // SAFETY: the handle is open during the call; `info` has the stated size.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileIdInfo,
            (&raw mut info).cast(),
            size_of::<FILE_ID_INFO>() as u32,
        )
        .ok()?;
    }
    let number = u128::from_le_bytes(info.FileId.Identifier);
    Some((info.VolumeSerialNumber, number))
}

/// Opens a file and reads its start. Runs on a thread of its own, because a
/// sleeping disk or a silent server can take long.
fn load(path: &Path) -> std::io::Result<Opened> {
    let started = Instant::now();
    let source = FileSource::open_with(path, identify)?;
    let mut first = vec![0; FIRST.min(usize::try_from(source.len()).unwrap_or(FIRST))];
    let read = source.read_at(0, &mut first)?;
    first.truncate(read);
    if metrics::enabled() {
        let ms = started.elapsed().as_secs_f64() * 1000.0;
        metrics::log(format_args!("read offset=0 length={read} ms={ms:.2}"));
    }
    Ok(Opened {
        source: Arc::new(source),
        first: Arc::new(first),
    })
}

fn load_and_tell(main: usize, id: TabId, path: &Path) {
    let result = load(path).map_err(|error| error.to_string());
    post(main, WM_APP_LOADED, Loaded { id, result });
}

/// Hands a value over to the main window. Any thread.
fn post<T>(main: usize, message: u32, value: T) {
    let value = Box::into_raw(Box::new(value));
    // SAFETY: the window takes over the box. When it is gone already, the
    // message is not delivered and the box is freed here.
    unsafe {
        let hwnd = HWND(main as *mut _);
        if PostMessageW(Some(hwnd), message, WPARAM(0), LPARAM(value as isize)).is_err() {
            drop(Box::from_raw(value));
        }
    }
}

/// For the threads of the core: how they reach this window.
fn host(hwnd: HWND, woken: &Arc<AtomicBool>) -> Host {
    let (main, woken) = (hwnd.0 as usize, woken.clone());
    Host {
        wake: Arc::new(move || {
            if !woken.swap(true, Ordering::AcqRel) {
                // SAFETY: posts plain values; a window that is gone refuses.
                let _ = unsafe {
                    let hwnd = HWND(main as *mut _);
                    PostMessageW(Some(hwnd), WM_APP_WAKE, WPARAM(0), LPARAM(0))
                };
            }
        }),
        // SAFETY: changes the thread that calls it. Its reads then give way
        // to those of everything else.
        background: || unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
        },
        private: std::env::var_os("LOCALAPPDATA").map(|local| {
            let folder = PathBuf::from(local).join(APP_NAME);
            folder.join("edits")
        }),
    }
}

/// The font of messages, in the size for this resolution.
fn message_font(dpi: u32) -> HFONT {
    let mut metrics = NONCLIENTMETRICSW {
        cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
        ..Default::default()
    };
    // SAFETY: `metrics` is a correctly sized out-parameter; the font is
    // deleted when it is replaced, or with the App.
    unsafe {
        let _ = SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS.0,
            metrics.cbSize,
            Some((&raw mut metrics).cast()),
            0,
            dpi,
        );
        CreateFontIndirectW(&metrics.lfMessageFont)
    }
}

/// The parts of the status bar for a file.
fn describe(path: String, editor: &Editor, found: Option<OnDisk>) -> [String; 7] {
    let (caret, len) = (editor.caret(), editor.len());
    let offset = format!("{} (0x{caret:X})", text::group_digits(caret));
    let position = match (editor.note(), editor.line()) {
        (Some(note), _) => note.to_string(),
        (_, Some(line)) => format!("Line {}, offset {offset}", text::group_digits(line)),
        _ => format!("Offset {offset}"),
    };
    let selected = editor.selection();
    let selection = match selected.end - selected.start {
        0 => String::new(),
        count => format!("{} selected (0x{count:X})", text::group_digits(count)),
    };
    let percent = |done: u64| (u128::from(done) * 100 / u128::from(len.max(1))) as u32;
    let state = match (editor.copied(), found, editor.counted()) {
        (Some(done), ..) => format!("Copying {} %", percent(done)),
        (_, Some(OnDisk::Changed), _) => "Changed on disk".into(),
        (_, Some(OnDisk::Gone), _) => "Not on disk".into(),
        (.., Some(done)) => format!("Counting lines {} %", percent(done)),
        _ if editor.dirty() => "Not saved".into(),
        _ => String::new(),
    };
    let position = match editor.half() {
        Some(half) => format!("{position}, typing {half:X}_"),
        None => position,
    };
    let mode = if editor.overwrite() { "OVR" } else { "INS" };
    let encoding = editor.encoding().label().into();
    [
        path,
        text::length(len),
        position,
        selection,
        encoding,
        state,
        mode.into(),
    ]
}

impl App {
    fn create(hwnd: HWND, instance: HINSTANCE) -> Result<Self> {
        let palette = Palette::current();
        chrome::set_palette(palette);
        let app = Self {
            hwnd,
            strip: TabStrip::create(hwnd, instance)?,
            hex: Viewport::create(hwnd, instance, palette, View::Hex)?,
            text: Viewport::create(hwnd, instance, palette, View::Text)?,
            editors: RefCell::default(),
            cache: Cache::new(DEFAULT_LIMIT),
            woken: Arc::default(),
            typed: RefCell::default(),
            status: StatusBar::create(hwnd, instance)?,
            tabs: RefCell::new(Tabs::default()),
            palette: Cell::new(palette),
            font: Cell::new(HFONT::default()),
            awaited: Cell::new(None),
            asked: RefCell::new(Vec::new()),
            painted: Cell::new(false),
            told: RefCell::default(),
            names: RefCell::default(),
            noticed: RefCell::default(),
            checking: Cell::new(false),
            copying: Cell::new(false),
            auto_reload: Cell::new(false),
            reloading: RefCell::default(),
        };
        app.update_font();
        app.apply_palette(palette);
        // SAFETY: a timer of our own window, which goes with it.
        unsafe { SetTimer(Some(hwnd), CHECK_TIMER, CHECK, None) };
        Ok(app)
    }

    fn start(&self) {
        self.layout();
        // SAFETY: shows our own window.
        let _ = unsafe { ShowWindow(self.hwnd, SW_SHOWNORMAL) };
        timing::since_launch("window");
        let paths: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
        if paths.is_empty() {
            self.refresh();
        } else {
            self.open(&paths);
        }
        self.focus();
    }

    /// The editor of the active tab, once its file is there.
    fn editor(&self) -> Option<Rc<RefCell<Editor>>> {
        let id = self.tabs.borrow().active()?.id;
        self.editors.borrow().get(&id).cloned()
    }

    fn views(&self) -> [&Viewport; 2] {
        [&self.hex, &self.text]
    }

    /// Gives the keyboard to the view that had it last.
    fn focus(&self) {
        let view = self.editor().map_or(View::Text, |e| e.borrow().focus());
        self.views()[view as usize].focus();
    }

    fn dpi(&self) -> i32 {
        // SAFETY: reads the DPI of our own window.
        unsafe { GetDpiForWindow(self.hwnd) }.max(96) as i32
    }

    fn update_font(&self) {
        let font = message_font(self.dpi() as u32);
        self.strip.set_font(font);
        self.status.set_font(font);
        let old = self.font.replace(font);
        // SAFETY: the controls have the new font now.
        let _ = unsafe { DeleteObject(old.into()) };
    }

    fn apply_palette(&self, palette: Palette) {
        self.palette.set(palette);
        chrome::set_palette(palette);
        palette::frame(self.hwnd, palette.is_dark());
        menu_bar::set_popups(palette.popups());
        menu_bar::repaint(self.hwnd);
        self.strip.repaint();
        self.status.repaint();
        for view in self.views() {
            view.set_palette(palette);
        }
    }

    fn layout(&self) {
        let mut area = RECT::default();
        let mut bar = RECT::default();
        // SAFETY: measures and moves our own live windows.
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut area);
            // It finds its place at the bottom by itself.
            SendMessageW(self.status.0, WM_SIZE, None, None);
            let _ = GetWindowRect(self.status.0, &mut bar);
            let scale = |value: i32| value * self.dpi() / 96;
            let strip = scale(28);
            let editor = (area.bottom - strip - (bar.bottom - bar.top)).max(0);
            let _ = MoveWindow(self.strip.0, 0, 0, area.right, strip, true);
            let shown = self.editor().map(|e| {
                let e = e.borrow();
                (e.shown(), e.len(), e.format())
            });
            // The hex view gets what it needs, but leaves some for the text.
            let split = match shown {
                Some((Show::Both, len, format)) => {
                    let wide = self.hex.full_width(len, format);
                    Some(wide.clamp(area.right * 3 / 10, area.right * 7 / 10))
                }
                _ => None,
            };
            let gap = split.map_or(0, |_| scale(2).max(1));
            let hex = split.unwrap_or(area.right);
            let text = split.map_or(0, |wide| wide + gap);
            let _ = MoveWindow(self.hex.0, 0, strip, hex, editor, true);
            let _ = MoveWindow(self.text.0, text, strip, area.right - text, editor, true);
            let mut right = area.right;
            let mut edges = [-1; 7];
            let widths = [0, 55, 130, 95, 150, 250, 270];
            for (edge, width) in edges.iter_mut().rev().zip(widths) {
                right = (right - scale(width)).max(0);
                *edge = right;
            }
            edges[6] = -1;
            self.status.set_parts(&edges);
        }
    }

    fn open(&self, paths: &[PathBuf]) {
        for path in paths {
            let asked = Instant::now();
            let started = {
                let mut tabs = self.tabs.borrow_mut();
                tabs.open(path)
                    .and_then(|id| tabs.active().map(|tab| (id, tab.path.clone())))
            };
            if let Some((id, path)) = started {
                self.asked.borrow_mut().push((id, asked));
                let main = self.hwnd.0 as usize;
                let worker = thread::Builder::new().name("open".into());
                if let Err(error) = worker.spawn(move || load_and_tell(main, id, &path)) {
                    let reason = format!("No thread to read it: {error}");
                    self.tabs.borrow_mut().loaded(id, Err(reason));
                }
            }
        }
        self.refresh();
    }

    fn on_loaded(&self, loaded: Loaded) {
        let id = loaded.id;
        let given_up = self.reloading.borrow_mut().remove(&id);
        let old = self.editors.borrow().get(&id).cloned();
        if let Some(old) = &old {
            let mut old = old.borrow_mut();
            let edited = given_up != Some(old.revision());
            let why = match &loaded.result {
                _ if edited => Some("Not read again, because it was edited meanwhile".to_string()),
                Err(why) => Some(format!("It cannot be read again: {why}")),
                Ok(_) => None,
            };
            if let Some(why) = why {
                old.tell(&why);
                drop(old);
                self.refresh_status();
                return;
            }
        }
        self.noticed.borrow_mut().remove(&id);
        let result = loaded.result.and_then(|opened| {
            let (source, cache) = (opened.source.clone(), self.cache.clone());
            let host = host(self.hwnd, &self.woken);
            let editor = Editor::new(source, &opened.first, cache, host);
            let mut editor = editor.map_err(|error| format!("No thread to read it: {error}"))?;
            if let Some(old) = &old {
                editor.show_like(&old.borrow());
            }
            Ok((opened, Rc::new(RefCell::new(editor))))
        });
        let result = result.map(|(opened, editor)| {
            self.editors.borrow_mut().insert(id, editor);
            opened
        });
        let known = self.tabs.borrow_mut().loaded(id, result);
        if !known {
            self.editors.borrow_mut().remove(&id);
        }
        let active = self.tabs.borrow().active().map(|tab| tab.id);
        self.show_names();
        if known && active == Some(id) {
            self.refresh_content();
        }
    }

    /// Shows the tabs as they are now.
    fn refresh(&self) {
        let active = self.tabs.borrow().active_index();
        self.names.borrow_mut().0.clear();
        self.show_names();
        let state = if active.is_some() {
            MF_ENABLED
        } else {
            MF_GRAYED
        };
        // SAFETY: changes the menu of our own window.
        unsafe {
            let bar = GetMenu(self.hwnd);
            for id in [CLOSE, NEXT, PREVIOUS, RELOAD] {
                let _ = EnableMenuItem(bar, u32::from(id), MF_BYCOMMAND | state);
            }
        }
        self.refresh_content();
    }

    /// The name of a tab, with a mark when it has changes that are not saved.
    fn name(&self, tab: &Tab) -> String {
        let editors = self.editors.borrow();
        let dirty = editors.get(&tab.id).is_some_and(|e| e.borrow().dirty());
        format!("{}{}", if dirty { "*" } else { "" }, tab.title())
    }

    /// Shows the names where they changed.
    fn show_names(&self) {
        let (names, title, active) = {
            let tabs = self.tabs.borrow();
            let names: Vec<String> = tabs.all().iter().map(|tab| self.name(tab)).collect();
            let active = tabs.active_index();
            let title = match active {
                Some(active) => format!("{} - {APP_NAME}", names[active]),
                None => APP_NAME.to_string(),
            };
            (names, title, active)
        };
        let old = self.names.replace((names.clone(), title.clone()));
        if old.0 != names || names.is_empty() {
            self.strip.show(&names, active);
        }
        if old.1 != title {
            // SAFETY: the string outlives the call.
            let _ = unsafe { SetWindowTextW(self.hwnd, &HSTRING::from(title)) };
        }
    }

    /// Shows the active tab in the editor area, title and status bar.
    fn refresh_content(&self) {
        for (id, editor) in self.editors.borrow().iter() {
            if self.tabs.borrow().active().map(|tab| tab.id) != Some(*id) {
                editor.borrow().hide();
            }
        }
        let editor = self.editor();
        if let Some(editor) = &editor {
            // What it waited for may have come while another tab was shown.
            editor.borrow_mut().wake();
        }
        let (message, ready) = {
            let tabs = self.tabs.borrow();
            match tabs.active() {
                None => {
                    let hint = "Open a file with Ctrl+O, or drop one here.";
                    (hint.to_string(), None)
                }
                Some(tab) => {
                    let path = tab.path.display();
                    match &tab.state {
                        State::Loading => (format!("Opening {path}"), None),
                        State::Failed(why) => {
                            let message = format!("{path} cannot be opened: {why}");
                            (message, Some(tab.id))
                        }
                        State::Ready(_) => (String::new(), Some(tab.id)),
                    }
                }
            }
        };
        let shown = editor.as_ref().map(|e| e.borrow().shown());
        let shown = shown.unwrap_or(Show::One(View::Text));
        let content = match editor {
            Some(editor) => Content::Editor(editor),
            None => Content::Message(message),
        };
        self.layout();
        let mut number = 0;
        for (view, port) in View::BOTH.into_iter().zip(self.views()) {
            if shown == Show::Both || shown == Show::One(view) {
                number = port.show(content.clone());
                port.set_visible(true);
            } else {
                port.show(Content::Message(String::new()));
                port.set_visible(false);
                if let Content::Editor(editor) = &content {
                    let nothing = oxied_core::editor::Size::default();
                    editor.borrow_mut().set_size(view, nothing);
                }
            }
        }
        // SAFETY: repaints our own window, for the line between two views.
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, true) };
        self.focus();
        let asked = ready.and_then(|id| {
            let mut asked = self.asked.borrow_mut();
            let at = asked.iter().position(|(tab, _)| *tab == id)?;
            Some((number, asked.swap_remove(at).1))
        });
        self.awaited.set(asked);
        self.show_names();
        self.refresh_menu();
        self.refresh_status();
    }

    fn refresh_status(&self) {
        let first = |text: String| {
            let mut parts = <[String; 7]>::default();
            parts[0] = text;
            parts
        };
        let parts: [String; 7] = {
            let tabs = self.tabs.borrow();
            let path = tabs.active().map(|tab| tab.path.display().to_string());
            let path = path.unwrap_or_default();
            match (tabs.active().map(|tab| &tab.state), self.editor()) {
                (None, _) => first("Ready".into()),
                (Some(State::Failed(why)), _) => {
                    let why = format!("Failed: {why}");
                    first(why)
                }
                (_, Some(editor)) => {
                    let id = tabs.active().map(|tab| tab.id);
                    let found = id.and_then(|id| self.noticed.borrow().get(&id).copied());
                    describe(path, &editor.borrow(), found)
                }
                _ => first(format!("Opening {path}")),
            }
        };
        let mut last = self.told.borrow_mut();
        for (part, text) in parts.iter().enumerate() {
            // Setting it repaints it, so only what changed.
            if last[part] != *text {
                self.status.set(part, text);
            }
        }
        *last = parts;
    }

    /// Checks and enables what is in the menu for the active tab.
    fn refresh_menu(&self) {
        let editor = self.editor();
        let state = if editor.is_some() {
            MF_ENABLED
        } else {
            MF_GRAYED
        };
        // SAFETY: changes the menu of our own window.
        unsafe {
            let bar = GetMenu(self.hwnd);
            let auto = if self.auto_reload.get() {
                MF_CHECKED
            } else {
                MF_UNCHECKED
            };
            CheckMenuItem(bar, u32::from(AUTO_RELOAD), (MF_BYCOMMAND | auto).0);
            let rows = ROW..ROW + 4;
            let groups = GROUP..GROUP + 4;
            let encodings = ENCODING..ENCODING + 4;
            let ids = [GO_TO].into_iter().chain(TEXT_VIEW..=LINKED);
            let ids = ids.chain(UNDO..=OVERWRITE);
            for id in ids.chain(rows).chain(groups).chain(encodings) {
                let _ = EnableMenuItem(bar, u32::from(id), MF_BYCOMMAND | state);
            }
            let Some(editor) = editor else { return };
            let editor = editor.borrow();
            let radio = |first: u16, last: u16, id: u16| {
                let (first, last) = (u32::from(first), u32::from(last));
                let _ = CheckMenuRadioItem(bar, first, last, u32::from(id), MF_BYCOMMAND.0);
            };
            let view = match editor.shown() {
                Show::One(View::Text) => TEXT_VIEW,
                Show::One(View::Hex) => HEX_VIEW,
                Show::Both => SPLIT_VIEW,
            };
            radio(TEXT_VIEW, SPLIT_VIEW, view);
            let place = |found: Option<usize>| found.unwrap_or(0) as u16;
            let format = editor.format();
            let row = Format::ROWS.iter().position(|&n| n == format.row);
            radio(ROW, ROW + 3, ROW + place(row));
            let group = Format::GROUPS.iter().position(|&n| n == format.group);
            radio(GROUP, GROUP + 3, GROUP + place(group));
            let encoding = Encoding::ALL.iter().position(|&e| e == editor.encoding());
            radio(ENCODING, ENCODING + 3, ENCODING + place(encoding));
            let some = !editor.selection().is_empty();
            let gray = [
                (UNDO, editor.can_undo()),
                (REDO, editor.can_redo()),
                (CUT, some),
                (COPY, some),
            ];
            for (id, _) in gray.into_iter().filter(|(_, usable)| !usable) {
                let _ = EnableMenuItem(bar, u32::from(id), MF_BYCOMMAND | MF_GRAYED);
            }
            let checks = [
                (WRAP, editor.wrap()),
                (LINKED, editor.linked()),
                (OVERWRITE, editor.overwrite()),
            ];
            for (id, on) in checks {
                let state = if on { MF_CHECKED } else { MF_UNCHECKED };
                CheckMenuItem(bar, u32::from(id), (MF_BYCOMMAND | state).0);
            }
        }
    }

    /// Shows what a command changed in the views that are there.
    fn on_changed(&self) {
        let shown = self.editor().map(|editor| editor.borrow().shown());
        for (view, port) in View::BOTH.into_iter().zip(self.views()) {
            if shown == Some(Show::Both) || shown == Some(Show::One(view)) {
                port.refresh();
            }
        }
        self.show_names();
        self.refresh_status();
    }

    /// Asks what the editor needs to know before the file can be edited.
    fn on_question(&self) {
        let Some(editor) = self.editor() else { return };
        let Some(question) = editor.borrow_mut().take_question() else {
            return;
        };
        match question {
            Question::Busy => {
                let size = text::length(editor.borrow().len());
                let copy = self.ask(&format!(
                    "Another program is writing to {}, so it cannot be edited in place.\n\n\
                     Work on a private copy of it ({size})? Otherwise the file stays open for \
                     reading only.",
                    self.path()
                ));
                if copy {
                    editor.borrow_mut().work_on_copy();
                } else {
                    editor.borrow_mut().refuse_edits();
                }
                self.on_changed();
            }
            Question::Changed => {
                let id = self.tabs.borrow().active().map(|tab| tab.id);
                if let Some(id) = id {
                    self.notice(id, OnDisk::Changed);
                }
            }
        }
    }

    fn path(&self) -> String {
        let tabs = self.tabs.borrow();
        tabs.active()
            .map_or_else(String::new, |tab| tab.path.display().to_string())
    }

    /// Yes or no. "No" is what Enter chooses.
    fn ask(&self, question: &str) -> bool {
        let flags = MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2;
        let (question, title) = (HSTRING::from(question), HSTRING::from(APP_NAME));
        // SAFETY: both strings outlive the call. No borrow is held, as other
        // messages are handled meanwhile.
        unsafe { MessageBoxW(Some(self.hwnd), &question, &title, flags) == IDYES }
    }

    /// Whether changes may be lost, if there are any in these tabs.
    fn may_lose(&self, all: bool) -> bool {
        let names: Vec<String> = {
            let (tabs, editors) = (self.tabs.borrow(), self.editors.borrow());
            let active = tabs.active().map(|tab| tab.id);
            let asked = tabs
                .all()
                .iter()
                .filter(|tab| all || Some(tab.id) == active);
            let dirty = asked.filter(|tab| {
                let editor = editors.get(&tab.id);
                editor.is_some_and(|editor| editor.borrow().dirty())
            });
            dirty.map(Tab::title).collect()
        };
        names.is_empty()
            || self.ask(&format!(
                "Changes to {} are not saved, and this version of Oxied cannot save yet.\n\n\
                 Go on and lose them?",
                names.join(", ")
            ))
    }

    /// Looks whether the active file is still what was opened.
    fn check(&self) {
        // SAFETY: asks about our own window.
        let idle =
            unsafe { GetForegroundWindow() == self.hwnd && IsWindowEnabled(self.hwnd).as_bool() };
        let Some(editor) = self.editor() else { return };
        if !idle || self.checking.get() {
            return;
        }
        let Some(id) = self.tabs.borrow().active().map(|tab| tab.id) else {
            return;
        };
        let source = editor.borrow().source();
        let main = self.hwnd.0 as usize;
        let work = move || {
            let found = source.on_disk();
            let source = Arc::as_ptr(&source).cast::<()>() as usize;
            post(main, WM_APP_CHECKED, Checked { id, source, found });
        };
        let started = thread::Builder::new().name("check".into()).spawn(work);
        self.checking.set(started.is_ok());
    }

    fn on_checked(&self, checked: &Checked) {
        self.checking.set(false);
        let editor = self.editors.borrow().get(&checked.id).cloned();
        let Some(editor) = editor else { return };
        let source = Arc::as_ptr(&editor.borrow().source()).cast::<()>() as usize;
        let active = self.tabs.borrow().active().map(|tab| tab.id);
        if source == checked.source && active == Some(checked.id) {
            self.notice(checked.id, checked.found);
        }
    }

    /// Tells the user once that the active file is another one now.
    fn notice(&self, id: TabId, found: OnDisk) {
        let old = match found {
            OnDisk::Same => self.noticed.borrow_mut().remove(&id),
            _ => self.noticed.borrow_mut().insert(id, found),
        };
        if old == Some(found) || (old.is_none() && found == OnDisk::Same) {
            return;
        }
        self.refresh_status();
        let busy = self.reloading.borrow().contains_key(&id);
        if found != OnDisk::Changed || busy {
            return;
        }
        let dirty = self.editor().is_some_and(|editor| editor.borrow().dirty());
        let reload = if dirty {
            self.ask(&format!(
                "Another program changed {}.\n\nYour changes are still here. Read the file again \
                 and lose them?",
                self.path()
            ))
        } else {
            self.auto_reload.get()
                || self.ask(&format!(
                    "Another program changed {}.\n\nRead it again?",
                    self.path()
                ))
        };
        if reload {
            self.reload();
        }
    }

    /// Reads the active file again.
    fn reload(&self) {
        let tab = {
            let tabs = self.tabs.borrow();
            tabs.active().map(|tab| (tab.id, tab.path.clone()))
        };
        let Some((id, path)) = tab else { return };
        let Some(editor) = self.editor() else {
            // It failed the last time, or is still being read.
            self.open(&[path]);
            return;
        };
        let revision = editor.borrow().revision();
        let main = self.hwnd.0 as usize;
        let worker = thread::Builder::new().name("open".into());
        match worker.spawn(move || load_and_tell(main, id, &path)) {
            Ok(_) => {
                self.reloading.borrow_mut().insert(id, revision);
            }
            Err(error) => editor
                .borrow_mut()
                .tell(&format!("No thread to read it: {error}")),
        }
    }

    fn input(&self, input: Input) {
        let Some(editor) = self.editor() else { return };
        for view in self.views() {
            view.asked();
        }
        let view = editor.borrow().focus();
        editor.borrow_mut().input(view, input);
        self.on_changed();
    }

    fn copy(&self, cut: bool) {
        let Some(editor) = self.editor() else { return };
        let Some(id) = self.tabs.borrow().active().map(|tab| tab.id) else {
            return;
        };
        let (range, view, revision) = {
            let editor = editor.borrow();
            (editor.selection(), editor.focus(), editor.revision())
        };
        let length = range.end - range.start;
        if length == 0 || self.copying.get() {
            return;
        }
        if length > MOST_COPIED {
            let most = text::length(MOST_COPIED);
            editor
                .borrow_mut()
                .tell(&format!("Not copied: more than {most}"));
            self.refresh_status();
            return;
        }
        let copied = |bytes| Copied {
            id,
            revision,
            range: range.clone(),
            cut,
            view,
            bytes,
        };
        if length <= MOST_AT_ONCE {
            let bytes = editor.borrow().selected();
            if let Ok(bytes) = bytes {
                self.on_copied(copied(Ok(bytes)));
                return;
            }
        }
        let (snapshot, main) = (editor.borrow().snapshot(), self.hwnd.0 as usize);
        let mut copied = copied(Err(String::new()));
        let work = move || {
            let mut bytes = vec![0; length as usize];
            copied.bytes = match snapshot.read_at(copied.range.start, &mut bytes) {
                Ok(read) if read == bytes.len() => Ok(bytes),
                Ok(_) => Err("the file is shorter than it was".into()),
                Err(error) => Err(error.to_string()),
            };
            post(main, WM_APP_COPIED, copied);
        };
        let started = thread::Builder::new().name("copy".into()).spawn(work);
        self.copying.set(started.is_ok());
    }

    fn on_copied(&self, copied: Copied) {
        self.copying.set(false);
        let editor = self.editors.borrow().get(&copied.id).cloned();
        let Some(editor) = editor else { return };
        let encoding = editor.borrow().encoding();
        let result = copied.bytes.and_then(|bytes| {
            let (text, encoding) = match copied.view {
                View::Text => (encoding::text(encoding, &bytes), Some(encoding)),
                View::Hex if bytes.len() <= MOST_DIGITS => (hex::digits(&bytes), None),
                View::Hex => (String::new(), None),
            };
            clipboard::set(self.hwnd, &text, &bytes, encoding).map_err(|error| error.message())
        });
        if let Err(why) = result {
            editor.borrow_mut().tell(&format!("Not copied: {why}"));
            self.refresh_status();
            return;
        }
        let same = {
            let editor = editor.borrow();
            editor.revision() == copied.revision && editor.selection() == copied.range
        };
        if copied.cut && same {
            editor.borrow_mut().input(copied.view, Input::Erase);
            self.on_changed();
        }
    }

    fn paste(&self) {
        let Some(editor) = self.editor() else { return };
        if self.copying.get() {
            editor
                .borrow_mut()
                .tell("Not pasted: the copy is not ready yet");
            self.refresh_status();
            return;
        }
        match clipboard::get(self.hwnd) {
            Ok(clip) if clip.text.is_none() && clip.bytes.is_none() => {}
            Ok(clip) => self.input(Input::Paste(clip)),
            Err(error) => {
                editor
                    .borrow_mut()
                    .tell(&format!("Not pasted: {}", error.message()));
                self.refresh_status();
            }
        }
    }

    /// Something that was waited for is there.
    fn on_wake(&self) {
        // First, so that whatever comes from now on wakes again.
        self.woken.store(false, Ordering::Release);
        let Some(editor) = self.editor() else { return };
        if editor.borrow_mut().wake() {
            self.on_changed();
            self.on_question();
            return;
        }
        for port in self.views() {
            port.arrived();
        }
        self.refresh_status();
    }

    /// Changes how the active file is shown.
    fn change(&self, change: impl FnOnce(&mut Editor)) {
        if let Some(editor) = self.editor() {
            change(&mut editor.borrow_mut());
            self.refresh_content();
        }
    }

    fn go_to(&self) {
        let Some(editor) = self.editor() else { return };
        let (caret, len) = {
            let editor = editor.borrow();
            (editor.caret(), editor.len())
        };
        let mut typed = self.typed.borrow().clone();
        let jump = goto::ask(self.hwnd, &mut typed, caret, len);
        self.typed.replace(typed);
        if let Some(jump) = jump {
            for view in self.views() {
                view.asked();
            }
            editor.borrow_mut().jump(jump);
            self.on_changed();
        }
    }

    fn on_painted(&self, number: usize) {
        if !self.painted.replace(true) {
            timing::since_launch("first_paint");
        }
        if let Some((awaited, asked)) = self.awaited.get()
            && awaited == number
        {
            self.awaited.set(None);
            let ms = asked.elapsed().as_secs_f64() * 1000.0;
            metrics::log(format_args!("content ms={ms:.1}"));
            timing::since_launch("content_since_launch");
        }
    }

    fn on_dropped(&self, files: HDROP) {
        let mut paths = Vec::new();
        // SAFETY: the files of this message; each buffer has room for the
        // stated length and the closing zero. They are freed once.
        unsafe {
            for index in 0..DragQueryFileW(files, u32::MAX, None) {
                let mut name = vec![0; DragQueryFileW(files, index, None) as usize + 1];
                let length = DragQueryFileW(files, index, Some(&mut name)) as usize;
                paths.push(HSTRING::from_wide(&name[..length]).to_os_string().into());
            }
            DragFinish(files);
        }
        self.open(&paths);
    }

    fn on_command(&self, id: u16) {
        let started = Instant::now();
        match id {
            OPEN => {
                let paths = file_dialog::ask_files(self.hwnd);
                if !paths.is_empty() {
                    self.open(&paths);
                }
                return;
            }
            CLOSE => {
                if !self.may_lose(false) {
                    return;
                }
                let closed = self.tabs.borrow_mut().close_active();
                if let Some(tab) = closed {
                    self.asked.borrow_mut().retain(|(id, _)| *id != tab.id);
                    self.editors.borrow_mut().remove(&tab.id);
                    self.noticed.borrow_mut().remove(&tab.id);
                    self.reloading.borrow_mut().remove(&tab.id);
                    self.refresh();
                }
            }
            NEXT | PREVIOUS => {
                self.tabs.borrow_mut().step(id == PREVIOUS);
                self.refresh();
            }
            EXIT => {
                self.exit();
                return;
            }
            RELOAD => {
                if self.may_lose(false) {
                    self.reload();
                }
                return;
            }
            AUTO_RELOAD => {
                self.auto_reload.set(!self.auto_reload.get());
                self.refresh_menu();
            }
            UNDO => self.input(Input::Undo),
            REDO => self.input(Input::Redo),
            DELETE => self.input(Input::Delete),
            CUT | COPY => self.copy(id == CUT),
            PASTE => self.paste(),
            SELECT_ALL | OVERWRITE => {
                if let Some(editor) = self.editor() {
                    let mut editor = editor.borrow_mut();
                    match id {
                        SELECT_ALL => editor.select_all(),
                        _ => editor.toggle_overwrite(),
                    }
                }
                self.on_changed();
            }
            ABOUT => {
                self.about();
                return;
            }
            GO_TO => {
                self.go_to();
                return;
            }
            TEXT_VIEW => self.change(|e| e.set_show(Show::One(View::Text))),
            HEX_VIEW => self.change(|e| e.set_show(Show::One(View::Hex))),
            SPLIT_VIEW => self.change(|e| e.set_show(Show::Both)),
            OTHER_VIEW => self.change(|e| e.set_focus(e.focus().other())),
            WRAP => self.change(|e| e.set_wrap(!e.wrap())),
            LINKED => self.change(|e| e.set_linked(!e.linked())),
            _ if (ROW..ROW + 4).contains(&id) => self.change(|e| {
                let row = Format::ROWS[usize::from(id - ROW)];
                e.set_format(Format { row, ..e.format() });
            }),
            _ if (GROUP..GROUP + 4).contains(&id) => self.change(|e| {
                let group = Format::GROUPS[usize::from(id - GROUP)];
                e.set_format(Format {
                    group,
                    ..e.format()
                });
            }),
            _ if (ENCODING..ENCODING + 4).contains(&id) => {
                self.change(|e| e.set_encoding(Encoding::ALL[usize::from(id - ENCODING)]));
            }
            _ => return,
        }
        if metrics::enabled() {
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            metrics::log(format_args!("input command={id} ms={ms:.2}"));
        }
    }

    fn exit(&self) {
        if self.may_lose(true) {
            // SAFETY: our own window, on its thread.
            let _ = unsafe { DestroyWindow(self.hwnd) };
        }
    }

    fn about(&self) {
        let text = HSTRING::from(format!(
            "{APP_NAME} {VERSION}\n\nA text and hex editor for files of any size.\n\n\
             MIT or Apache License 2.0"
        ));
        let flags = MB_OK | MB_ICONINFORMATION;
        // SAFETY: both strings outlive the call.
        unsafe { MessageBoxW(Some(self.hwnd), &text, &HSTRING::from("About Oxied"), flags) };
    }

    fn handle(&self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        if let Some(result) = menu_bar::handle(self.hwnd, msg, wparam, lparam, &self.palette.get())
        {
            return Some(result);
        }
        match msg {
            WM_SIZE => {
                self.layout();
                Some(LRESULT(0))
            }
            // All that shows between the children is the line that parts two
            // views.
            WM_ERASEBKGND => {
                let mut area = RECT::default();
                // SAFETY: paints our own window; the brush is freed again.
                unsafe {
                    let _ = GetClientRect(self.hwnd, &mut area);
                    let brush = CreateSolidBrush(self.palette.get().line);
                    FillRect(HDC(wparam.0 as *mut _), &area, brush);
                    let _ = DeleteObject(brush.into());
                }
                Some(LRESULT(1))
            }
            WM_SETFOCUS => {
                self.focus();
                Some(LRESULT(0))
            }
            WM_COMMAND => {
                self.on_command((wparam.0 & 0xFFFF) as u16);
                Some(LRESULT(0))
            }
            WM_NOTIFY => {
                // SAFETY: WM_NOTIFY's lParam points to an NMHDR.
                let header = unsafe { &*(lparam.0 as *const NMHDR) };
                if header.hwndFrom != self.strip.0 || header.code != TCN_SELCHANGE {
                    return None;
                }
                if let Some(index) = self.strip.selected() {
                    self.tabs.borrow_mut().activate(index);
                    self.refresh_content();
                }
                Some(LRESULT(0))
            }
            WM_DROPFILES => {
                self.on_dropped(HDROP(wparam.0 as *mut _));
                Some(LRESULT(0))
            }
            WM_APP_LOADED => {
                // SAFETY: only `load_and_tell` posts this, with a box.
                let loaded = unsafe { Box::from_raw(lparam.0 as *mut Loaded) };
                self.on_loaded(*loaded);
                Some(LRESULT(0))
            }
            WM_APP_CHECKED => {
                // SAFETY: only `check` posts this, with a box.
                let checked = unsafe { Box::from_raw(lparam.0 as *mut Checked) };
                self.on_checked(&checked);
                Some(LRESULT(0))
            }
            WM_APP_COPIED => {
                // SAFETY: only `copy` posts this, with a box.
                let copied = unsafe { Box::from_raw(lparam.0 as *mut Copied) };
                self.on_copied(*copied);
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == CHECK_TIMER => {
                self.check();
                let copies = self.editor().is_some_and(|e| e.borrow().copied().is_some());
                if copies {
                    self.refresh_status();
                }
                Some(LRESULT(0))
            }
            WM_ACTIVATE => {
                self.check();
                None
            }
            // Also comes before a shortcut is carried out.
            WM_INITMENUPOPUP => {
                self.refresh_menu();
                None
            }
            WM_CLOSE => {
                self.exit();
                Some(LRESULT(0))
            }
            // Windows then says that this program holds up the shutdown.
            WM_QUERYENDSESSION => {
                let dirty = self.editors.borrow().values().any(|e| e.borrow().dirty());
                Some(LRESULT(isize::from(!dirty)))
            }
            WM_APP_PAINTED => {
                self.on_painted(wparam.0);
                Some(LRESULT(0))
            }
            WM_APP_CHANGED => {
                self.on_changed();
                Some(LRESULT(0))
            }
            WM_APP_WAKE => {
                self.on_wake();
                Some(LRESULT(0))
            }
            WM_APP_FOCUSED => {
                let view = View::BOTH[wparam.0.min(1)];
                if let Some(editor) = self.editor() {
                    editor.borrow_mut().set_focus(view);
                }
                Some(LRESULT(0))
            }
            WM_DPICHANGED => {
                // SAFETY: lParam is the suggested RECT, valid during the
                // message; resizes our own window.
                unsafe {
                    let to = &*(lparam.0 as *const RECT);
                    let (width, height) = (to.right - to.left, to.bottom - to.top);
                    let flags = SWP_NOZORDER | SWP_NOACTIVATE;
                    let _ = SetWindowPos(self.hwnd, None, to.left, to.top, width, height, flags);
                }
                self.update_font();
                for view in self.views() {
                    view.dpi_changed();
                }
                self.layout();
                Some(LRESULT(0))
            }
            WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
                let palette = Palette::current();
                if palette != self.palette.get() {
                    self.apply_palette(palette);
                }
                None
            }
            WM_DESTROY => {
                // SAFETY: posts WM_QUIT to this thread's queue.
                unsafe { PostQuitMessage(0) };
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        // SAFETY: the controls that used it are gone.
        let _ = unsafe { DeleteObject(self.font.get().into()) };
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: null before the App exists and after WM_NCDESTROY; between
    // these the box is alive.
    let app = unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const App).as_ref() };
    if msg == WM_NCDESTROY {
        // SAFETY: from here on no message reaches the App.
        unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
    } else if let Some(result) = app.and_then(|app| app.handle(msg, wparam, lparam)) {
        return result;
    }
    // SAFETY: the usual handling of everything else.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
