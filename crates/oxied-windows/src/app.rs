//! The main window: menu, tabs, editor area and status bar.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::thread;
use std::time::Instant;

use oxied_core::editor::{Clip, Editor, Input, Look, Question, Show, View};
use oxied_core::encoding;
use oxied_core::hex::{Form, Format};
use oxied_core::languages::{self, LANGUAGES};
use oxied_core::pages::{Cache, Host, PAGE};
use oxied_core::recovery::{Recorder, Recovered, Store, Trouble};
use oxied_core::settings::Settings;
use oxied_core::source::{FileSource, OnDisk, Source};
use oxied_core::tabs::{Opened, State, Tab, TabId, Tabs};
use oxied_core::{APP_NAME, VERSION, hex, metrics, text};
use oxied_core::{icon_kind, ini};
use oxied_core::{theme, tuning};
use windows::Win32::Foundation::POINT;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontIndirectW, CreateSolidBrush, DeleteObject, FillRect, GetMonitorInfoW, HBRUSH, HDC,
    HFONT, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
};
use windows::Win32::UI::Controls::{
    ICC_BAR_CLASSES, ICC_LISTVIEW_CLASSES, ICC_TAB_CLASSES, INITCOMMONCONTROLSEX,
    InitCommonControlsEx, NM_CLICK, NMHDR, NMMOUSE, NMTTDISPINFOW, TCN_SELCHANGE, TTN_GETDISPINFOW,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
    SystemParametersInfoForDpi,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, IsWindowEnabled, VK_BACK, VK_DELETE, VK_DOWN, VK_F3, VK_INSERT, VK_LEFT, VK_NEXT,
    VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    ACCEL, AppendMenuW, CS_DBLCLKS, CW_USEDEFAULT, CheckMenuItem, CheckMenuRadioItem,
    CreateAcceleratorTableW, CreateMenu, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyAcceleratorTable, DestroyWindow, DispatchMessageW, EnableMenuItem, FALT, FCONTROL,
    FSHIFT, FVIRTKEY, GA_ROOT, GWLP_USERDATA, GetAncestor, GetClientRect, GetCursorPos,
    GetForegroundWindow, GetMenu, GetMenuState, GetMessageW, GetSubMenu, GetWindowLongPtrW,
    GetWindowRect, HICON, HMENU, IDC_ARROW, IsChild, IsDialogMessageW, LoadCursorW, LoadIconW,
    MB_ICONERROR, MB_OK, MENU_ITEM_FLAGS, MF_BYCOMMAND, MF_CHECKED, MF_ENABLED, MF_GRAYED,
    MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, MSG, MessageBoxW, MoveWindow,
    NONCLIENTMETRICSW, PostMessageW, PostQuitMessage, RegisterClassExW, SPI_GETNONCLIENTMETRICS,
    SW_SHOWMAXIMIZED, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOZORDER, SendMessageW,
    SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow,
    TPM_BOTTOMALIGN, TPM_RETURNCMD, TrackPopupMenu, TranslateAcceleratorW, TranslateMessage,
    WINDOW_EX_STYLE, WM_ACTIVATE, WM_APP, WM_CLOSE, WM_COMMAND, WM_CONTEXTMENU, WM_COPYDATA,
    WM_DESTROY, WM_DPICHANGED, WM_DROPFILES, WM_ERASEBKGND, WM_INITMENUPOPUP, WM_KEYDOWN,
    WM_NCDESTROY, WM_NOTIFY, WM_QUERYENDSESSION, WM_SETFOCUS, WM_SETTINGCHANGE, WM_SIZE,
    WM_SYSCOLORCHANGE, WM_THEMECHANGED, WM_TIMER, WNDCLASSEXW, WS_CLIPCHILDREN,
    WS_OVERLAPPEDWINDOW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR, Result, w};

use crate::chrome::{self, StatusBar, TabStrip};
use crate::files::{self, FILES};
use crate::icons::{self, TabIcons, WM_APP_ICON};
use crate::palette::{self, Palette};
use crate::panel::{Panel, WM_APP_CHOSEN};
use crate::viewport::{
    self, Content, Viewport, WM_APP_CHANGED, WM_APP_ESCAPE, WM_APP_FOCUSED, WM_APP_PAINTED,
};
use crate::{
    clipboard, dialog, draw, explorer, file_dialog, goto, instance, menu_bar, message, panel, skin,
    timing,
};

mod convert;
mod edit;
mod keep;
mod menu;
mod options;
mod search;
mod strip;
mod tools;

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
/// wParam is a command that had to wait.
const WM_APP_LATER: u32 = WM_APP + 9;
/// lParam is a boxed [`convert::Converted`].
const WM_APP_CONVERTED: u32 = WM_APP + 10;
/// lParam is a boxed [`keep::Finished`].
const WM_APP_SAVED: u32 = WM_APP + 8;
/// lParam is a boxed [`search::Found`].
const WM_APP_FOUND: u32 = WM_APP + 13;
/// lParam is a boxed [`tools::Finished`].
const WM_APP_TOOL: u32 = WM_APP + 15;
/// Looks whether the file was changed by another program.
const CHECK_TIMER: usize = 1;
/// Read when a file is opened: more than any window shows at once.
const FIRST: usize = PAGE;
/// The number of the icon that build.rs embeds.
const ICON: u16 = 1;

const NEW: u16 = 100;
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
const UNDO: u16 = 150;
const REDO: u16 = 151;
const CUT: u16 = 152;
const COPY: u16 = 153;
const PASTE: u16 = 154;
const DELETE: u16 = 155;
const SELECT_ALL: u16 = 156;
const OVERWRITE: u16 = 157;
const RELOAD: u16 = 160;
const SAVE: u16 = 162;
const SAVE_AS: u16 = 163;
const PATCH: u16 = 164;
const SAVE_SELECTION: u16 = 165;
const EXPORT_CHANGES: u16 = 166;
const LOCATE: u16 = 167;
const RECOVERY: u16 = 169;
/// Not in the menu: saves and closes.
const SAVE_CLOSE: u16 = 170;
/// From here to the last one they close several tabs.
const CLOSE_OTHERS: u16 = 171;
const CLOSE_UNPINNED: u16 = 172;
const CLOSE_LEFT: u16 = 173;
const CLOSE_RIGHT: u16 = 174;
const CLOSE_UNCHANGED: u16 = 175;
const PIN: u16 = 176;
const RENAME: u16 = 177;
const MOVE_LEFT: u16 = 178;
const MOVE_RIGHT: u16 = 179;
/// Not in the menu: goes on closing.
const CLOSE_MORE: u16 = 180;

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
    /// Only as a text like this.
    form: Option<Form>,
    bytes: std::result::Result<Vec<u8>, String>,
}

struct Loaded {
    id: TabId,
    result: std::result::Result<Arrived, String>,
}

/// What a tab shows from now on.
enum Arrived {
    File(Opened),
    /// The same, and it turned out that the changes were saved to this path.
    Saved(Opened, PathBuf),
    /// The original, and what was changed before a restart.
    Restored(Arc<dyn Source>, Arc<Recovered>),
    Conflict(Arc<Recovered>, Trouble),
    /// The journal cannot be read. The file is as it is on the disk.
    Damaged(Opened),
}

/// What the program found out before it had a window.
struct Setup {
    settings: Settings,
    /// Without it nothing is kept.
    store: Option<Store>,
    paths: Vec<PathBuf>,
    /// What the user should know.
    note: Option<String>,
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
    told: RefCell<[String; 9]>,
    /// What the Encoding menu shows.
    encodings: RefCell<Option<convert::Shown>>,
    /// What is converted now.
    converting: RefCell<Option<convert::Converting>>,
    /// What came of it while a question was open.
    converted: RefCell<Option<convert::Converted>>,
    /// The names on the tabs, and the title of the window.
    names: RefCell<(Vec<(String, i32)>, String)>,
    icons: RefCell<TabIcons>,
    /// Files that are not what was opened, and what the user knows of that.
    noticed: RefCell<HashMap<TabId, OnDisk>>,
    /// A thread looks at a file.
    checking: Cell<bool>,
    /// A thread reads what is to be copied.
    copying: Cell<bool>,
    settings: RefCell<Settings>,
    recorder: Option<Arc<Recorder>>,
    /// The folder of the recorder.
    store: Option<PathBuf>,
    /// The session as it was given to the recorder.
    noted: RefCell<String>,
    before: RefCell<keep::Before>,
    /// How tabs looked whose files are not there.
    looks: RefCell<HashMap<TabId, Look>>,
    /// Tabs of the last time that are being read.
    restoring: RefCell<HashSet<TabId>>,
    /// Changes whose files are not what they were.
    conflicts: RefCell<HashMap<TabId, Arc<Recovered>>>,
    /// Documents whose files were patched and put back.
    touched: RefCell<HashSet<u64>>,
    /// Files that are written now.
    work: RefCell<HashMap<TabId, keep::Work>>,
    /// Commands for when everything typed is in the content.
    later: RefCell<Vec<u16>>,
    /// Files that are read again, and the revision that the user gave up.
    reloading: RefCell<HashMap<TabId, u64>>,
    search: search::Search,
    /// Lets the thread that searches go on.
    search_flow: RefCell<Option<Receiver<()>>>,
    characters: Cell<Option<Panel>>,
    history: RefCell<edit::History>,
    history_panel: Cell<Option<Panel>>,
    /// What the last command to select the next match looked at: case, and
    /// whole words.
    how_selected: Cell<(bool, bool)>,
    /// The longest line, when lines were split the last time.
    split_at: Cell<usize>,
    /// Commands that need a file.
    for_files: Vec<u16>,
    /// Tabs that are being closed.
    closing: RefCell<Option<strip::Closing>>,
    /// What was entered in the column editor the last time.
    column: RefCell<Vec<(u16, dialog::Value)>>,
    tools: tools::Tools,
    /// What is shown over a tab.
    tip: RefCell<Vec<u16>>,
}

pub fn run() -> Result<u8> {
    timing::start();
    // SAFETY: called once, before any window is created. It covers builds
    // without a manifest; with one it fails harmlessly.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let controls = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_BAR_CLASSES | ICC_TAB_CLASSES | ICC_LISTVIEW_CLASSES,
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
    let Some(setup) = set_up() else {
        // The window that is there has the files now.
        return Ok(0);
    };
    register_class(instance)?;
    viewport::register_class(instance)?;
    panel::register_class(instance)?;
    let hwnd = create_window(instance, &setup.settings)?;
    let (keys, wrong) = menu::shortcuts(&setup.settings);
    let paths = setup.paths.clone();
    let wrong = (!wrong.is_empty()).then(|| {
        format!(
            "These shortcuts in the settings are not used:\n\n{}",
            wrong.join("\n")
        )
    });
    let note = setup.note.clone().or(wrong);
    let app = Box::into_raw(Box::new(App::create(hwnd, instance, setup)?));
    // SAFETY: the pointer stays valid until after the message loop;
    // WM_NCDESTROY clears it before the box is freed below.
    let outcome = unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, app as isize);
        (*app).start(&paths, note.as_deref());
        message_loop(hwnd, &*app, &keys)
    };
    // SAFETY: the window is destroyed and its userdata cleared, so no other
    // reference remains.
    drop(unsafe { Box::from_raw(app) });
    outcome
}

/// Reads the settings and takes the session. `None` when another window has
/// it, and took over the files.
fn set_up() -> Option<Setup> {
    let mut paths: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let alone = paths
        .iter()
        .position(|path| path.as_os_str() == "--no-session");
    if let Some(at) = alone {
        paths.remove(at);
    }
    ini::set_shortcuts(menu::key_items());
    let settings = files::settings_file().map(|path| Settings::load(&path));
    let mut settings = settings.unwrap_or_default();
    tuning::set(tuning::Tuning::read(&settings));
    theme::set(theme::read(&settings));
    languages::set(&settings);
    icon_kind::set(&settings);
    draw::set_font(&settings.font, settings.font_size);
    convert::choose_ansi(settings.ansi);
    let mut note = files::start(&mut settings, alone.is_none());
    let mut store = None;
    if settings.session && alone.is_none() {
        // Another one may be starting, or on its way out.
        let started = Instant::now();
        let opened = files::session_folder().map(|folder| {
            loop {
                let opened = Store::open(&folder);
                if opened.is_ok() {
                    return Some(opened);
                }
                if instance::hand_over(CLASS, &folder, &paths) {
                    return None;
                }
                if started.elapsed().as_millis() >= u128::from(tuning::get().start_wait) {
                    return Some(opened);
                }
                thread::sleep(std::time::Duration::from_millis(50));
            }
        });
        match opened {
            Some(None) => return None,
            Some(Some(Ok(open))) => store = Some(open),
            Some(Some(Err(error))) => {
                note = Some(format!(
                    "This window keeps no changes for the next start: {error}"
                ));
            }
            None => {}
        }
    }
    Some(Setup {
        settings,
        store,
        paths,
        note,
    })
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

fn create_window(instance: HINSTANCE, settings: &Settings) -> Result<HWND> {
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
            Some(menu::bar(settings)?),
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
        let width = (tuning::get().window_width * dpi / 96).min(work.right - work.left);
        let height = (tuning::get().window_height * dpi / 96).min(work.bottom - work.top);
        let left = place.left.min(work.right - width).max(work.left);
        let top = place.top.min(work.bottom - height).max(work.top);
        let flags = SWP_NOZORDER | SWP_NOACTIVATE;
        SetWindowPos(hwnd, None, left, top, width, height, flags)?;
        DragAcceptFiles(hwnd, true);
        Ok(hwnd)
    }
}

/// Whether a message is for the main window or one inside it.
fn for_main(hwnd: HWND, msg: &MSG) -> bool {
    // SAFETY: asks about windows; one that is gone has no root.
    unsafe { GetAncestor(msg.hwnd, GA_ROOT) == hwnd }
}

fn message_loop(hwnd: HWND, app: &App, keys: &[ACCEL]) -> Result<u8> {
    // SAFETY: the table is copied.
    let shortcuts = unsafe { CreateAcceleratorTableW(keys)? };
    let mut msg = MSG::default();
    let outcome = loop {
        // SAFETY: `msg` is a valid out-parameter, filled in before its use.
        unsafe {
            match GetMessageW(&mut msg, None, 0, 0).0 {
                -1 => break Err(windows::core::Error::from_thread()),
                0 => break Ok(u8::try_from(msg.wParam.0).unwrap_or(u8::MAX)),
                _ if for_main(hwnd, &msg) && TranslateAcceleratorW(hwnd, shortcuts, &msg) != 0 => {}
                // Its fields have their own shortcuts.
                _ if app.dialog_takes(&msg) => {}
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

/// Opens a file and reads its start. Runs on a thread of its own, because a
/// sleeping disk or a silent server can take long.
fn load(path: &Path) -> std::io::Result<Opened> {
    let started = Instant::now();
    let source = FileSource::open_with(path, FILES.identify)?;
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
    let result = load(path).map(Arrived::File);
    let result = result.map_err(|error| error.to_string());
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
fn host(hwnd: HWND, woken: &Arc<AtomicBool>, store: Option<PathBuf>, limit: u64) -> Host {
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
        private: files::private_folder(),
        recovery: store,
        copy_limit: limit,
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
fn describe(path: String, editor: &Editor, found: Option<OnDisk>) -> [String; 9] {
    let (caret, len) = (editor.caret(), editor.len());
    let offset = format!("{} (0x{caret:X})", text::group_digits(caret));
    let position = match (editor.note(), editor.line()) {
        (Some(note), _) => note.to_string(),
        (_, Some(line)) => {
            let line = text::group_digits(line);
            match editor.caret_column() {
                Some(column) => format!("Line {line}, column {column}, offset {offset}"),
                None => format!("Line {line}, offset {offset}"),
            }
        }
        _ => format!("Offset {offset}"),
    };
    let count = editor.selected_len();
    let selection = match editor.sels().len() {
        1 if count == 0 => String::new(),
        1 => format!("{} selected (0x{count:X})", text::group_digits(count)),
        n => format!(
            "{n} selections, {} (0x{count:X})",
            text::group_digits(count)
        ),
    };
    let percent = |done: u64| (u128::from(done) * 100 / u128::from(len.max(1))) as u32;
    let state = match (editor.copied(), found, editor.counted()) {
        _ if editor.working().is_some_and(|done| done > 0) => {
            let done = percent(editor.working().unwrap_or(0));
            format!("Working {done} %, Esc stops")
        }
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
    let mode = match editor.overwrite() {
        _ if editor.locked() => "Locked",
        true => "OVR",
        false => "INS",
    };
    let ends = editor.line_ends().unwrap_or_default().into();
    [
        path,
        text::length(len),
        position,
        selection,
        convert::name(editor),
        ends,
        state,
        mode.into(),
        match editor.shown() {
            Show::Both => "Split",
            Show::One(View::Hex) => "Hex",
            Show::One(View::Text) => "Text",
        }
        .into(),
    ]
}

impl App {
    fn create(hwnd: HWND, instance: HINSTANCE, setup: Setup) -> Result<Self> {
        let palette = Palette::current(setup.settings.theme);
        chrome::set_palette(palette);
        let woken = Arc::default();
        let settings = setup.settings;
        let store = setup
            .store
            .as_ref()
            .map(|store| store.folder().to_path_buf());
        let recorder = setup.store.and_then(|store| {
            let wake = host(hwnd, &woken, None, 0).wake;
            keep::start_recorder(store, settings.keep_after, wake).ok()
        });
        if recorder.is_some() {
            let folder = store.as_deref().unwrap_or(Path::new(""));
            instance::mark(hwnd, folder);
        }
        let app = Self {
            hwnd,
            strip: TabStrip::create(hwnd, instance)?,
            hex: Viewport::create(hwnd, instance, palette, View::Hex)?,
            text: Viewport::create(hwnd, instance, palette, View::Text)?,
            editors: RefCell::default(),
            cache: Cache::new(tuning::get().cache),
            woken,
            typed: RefCell::default(),
            status: StatusBar::create(hwnd, instance)?,
            tabs: RefCell::new(Tabs::default()),
            palette: Cell::new(palette),
            font: Cell::new(HFONT::default()),
            awaited: Cell::new(None),
            asked: RefCell::new(Vec::new()),
            painted: Cell::new(false),
            told: RefCell::default(),
            encodings: RefCell::default(),
            converting: RefCell::default(),
            converted: RefCell::default(),
            names: RefCell::default(),
            icons: RefCell::new(TabIcons::new(hwnd)),
            noticed: RefCell::default(),
            checking: Cell::new(false),
            copying: Cell::new(false),
            settings: RefCell::new(settings),
            store: store.filter(|_| recorder.is_some()),
            recorder,
            noted: RefCell::default(),
            before: RefCell::default(),
            looks: RefCell::default(),
            restoring: RefCell::default(),
            conflicts: RefCell::default(),
            touched: RefCell::default(),
            work: RefCell::default(),
            later: RefCell::default(),
            reloading: RefCell::default(),
            search: Default::default(),
            search_flow: RefCell::default(),
            characters: Cell::new(None),
            history: RefCell::default(),
            history_panel: Cell::new(None),
            how_selected: Cell::new((false, false)),
            split_at: Cell::new(80),
            column: RefCell::default(),
            tools: Default::default(),
            tip: RefCell::default(),
            for_files: menu::for_files(),
            closing: RefCell::default(),
        };
        app.update_font();
        app.apply_palette(palette);
        // SAFETY: a timer of our own window, which goes with it.
        unsafe { SetTimer(Some(hwnd), CHECK_TIMER, tuning::get().check, None) };
        Ok(app)
    }

    fn start(&self, paths: &[PathBuf], note: Option<&str>) {
        self.layout();
        let how = match tuning::get().maximized {
            0 => SW_SHOWNORMAL,
            _ => SW_SHOWMAXIMIZED,
        };
        // SAFETY: shows our own window.
        let _ = unsafe { ShowWindow(self.hwnd, how) };
        timing::since_launch("window");
        self.restore();
        if paths.is_empty() {
            self.refresh();
        } else {
            self.open(paths);
        }
        self.focus();
        if let Some(note) = note {
            self.say(note);
        }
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

    /// Shows the icons that the settings say, at this resolution and in the
    /// colors of now.
    fn renew_icons(&self) {
        let (mode, size) = (self.settings.borrow().icons, 16 * self.dpi() / 96);
        let (new, old) = self
            .icons
            .borrow_mut()
            .build(mode, size, &self.palette.get());
        self.strip.set_images(new);
        if let Some(old) = old {
            icons::destroy_list(old);
        }
        self.names.borrow_mut().0.clear();
        self.show_names();
    }

    fn refresh_theme(&self) {
        let palette = Palette::current(self.settings.borrow().theme);
        if palette != self.palette.get() {
            self.apply_palette(palette);
        }
    }

    /// A click on a part of the status bar opens the menu for what it says.
    fn on_status(&self, part: usize) {
        if self.editor().is_none() {
            return;
        }
        let menu = match part {
            2 => return self.on_command(GO_TO),
            4 => "E&ncoding",
            7 => return self.on_command(OVERWRITE),
            8 => "&View",
            _ => return,
        };
        self.refresh_menu();
        // SAFETY: shows a part of the menu bar, which keeps it. No borrow is
        // held while it is open.
        let chosen = unsafe {
            let sub = GetSubMenu(GetMenu(self.hwnd), menu::place(menu));
            let mut at = POINT::default();
            let _ = GetCursorPos(&mut at);
            let flags = TPM_RETURNCMD | TPM_BOTTOMALIGN;
            TrackPopupMenu(sub, flags, at.x, at.y, None, self.hwnd, None)
        };
        if let Ok(id @ 1..) = u16::try_from(chosen.0) {
            self.on_command(id);
        }
    }

    fn apply_palette(&self, palette: Palette) {
        self.palette.set(palette);
        chrome::set_palette(palette);
        skin::set(palette);
        palette::frame(self.hwnd, palette.is_dark());
        menu_bar::set_popups(palette.popups());
        menu_bar::repaint(self.hwnd);
        self.renew_icons();
        self.strip.repaint();
        self.strip.dress_tooltip(palette.is_dark());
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
            let mut edges = [-1; 9];
            let widths = [0, 50, 55, 165, 60, 140, 150, 330, 170];
            for (edge, width) in edges.iter_mut().rev().zip(widths) {
                right = (right - scale(width)).max(0);
                *edge = right;
            }
            edges[8] = -1;
            self.status.set_parts(&edges);
        }
    }

    fn open(&self, paths: &[PathBuf]) {
        for path in paths {
            let asked = Instant::now();
            let started = {
                let mut tabs = self.tabs.borrow_mut();
                let known = std::path::absolute(path)
                    .ok()
                    .and_then(|path| tabs.find(&path));
                if known.is_some_and(|id| self.conflicts.borrow().contains_key(&id)) {
                    // It has changes that must not be lost.
                    tabs.open(path);
                    continue;
                }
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
        let restored = self.before_loaded(&loaded);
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
        let result = loaded.result.and_then(|arrived| {
            let limit = self.settings.borrow().copy_limit;
            let host = host(self.hwnd, &self.woken, self.store.clone(), limit);
            let cache = self.cache.clone();
            let (opened, editor) = match arrived {
                Arrived::Conflict(recovered, trouble) => {
                    return Err(self.conflict(id, recovered, &trouble));
                }
                Arrived::File(opened) | Arrived::Saved(opened, _) | Arrived::Damaged(opened) => {
                    let editor = Editor::new(opened.source.clone(), &opened.first, cache, host);
                    (opened, editor)
                }
                Arrived::Restored(source, recovered) => {
                    let opened = Opened {
                        source: source.clone(),
                        first: Arc::default(),
                    };
                    let (added, pieces) = (recovered.added.clone(), recovered.pieces.clone());
                    let editor = Editor::restored(source, added, pieces, cache, host);
                    (opened, editor)
                }
            };
            let mut editor = editor.map_err(|error| format!("It cannot be read: {error}"))?;
            {
                let settings = self.settings.borrow();
                editor.set_tab(settings.tab, settings.tab_spaces);
                let tabs = self.tabs.borrow();
                let tab = tabs.all().iter().find(|tab| tab.id == id);
                editor.set_language(tab.map_or(0, |tab| languages::of_name(&tab.title())));
            }
            if let Some(old) = &old {
                editor.show_like(&old.borrow());
            } else if let Some(look) = self.looks.borrow_mut().remove(&id) {
                editor.set_look(&look);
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
        self.keep(id);
        if old.is_some()
            && let Some(editor) = self.editors.borrow().get(&id)
        {
            // The changes to the old one were given up.
            editor.borrow().doc().log_anew();
        }
        if let Some((needed, torn)) = restored {
            self.settle_patch(id);
            self.one_is_back(needed);
            if torn && let Some(editor) = self.editors.borrow().get(&id) {
                editor
                    .borrow_mut()
                    .tell("Oxied ended while it wrote. The very last changes may be missing");
            }
        }
        let active = self.tabs.borrow().active().map(|tab| tab.id);
        self.show_names();
        if known && active == Some(id) {
            self.refresh_content();
        }
    }

    /// Takes note of what is known about a tab of the last time: the copy that
    /// it needs, and whether the end of its journal is missing.
    fn before_loaded(&self, loaded: &Loaded) -> Option<(Option<PathBuf>, bool)> {
        if !self.restoring.borrow_mut().remove(&loaded.id) {
            return None;
        }
        let folder = self.store.as_ref()?;
        Some(match &loaded.result {
            Ok(Arrived::Restored(_, recovered)) => (recovered.copy(folder), recovered.torn),
            Ok(Arrived::Conflict(recovered, _)) => (recovered.copy(folder), recovered.torn),
            Ok(Arrived::Damaged(_)) => {
                self.tabs.borrow_mut().renew(loaded.id);
                self.before.borrow_mut().damaged += 1;
                (None, false)
            }
            Ok(Arrived::Saved(_, path)) => {
                self.tabs.borrow_mut().rename(loaded.id, path.clone());
                (None, false)
            }
            _ => (None, false),
        })
    }

    /// Adds a tab without a file.
    fn add_untitled(&self) {
        let id = self.tabs.borrow_mut().add_untitled();
        let result = Ok(Arrived::File(keep::untitled()));
        self.refresh();
        self.on_loaded(Loaded { id, result });
    }

    fn title(&self) -> String {
        let tabs = self.tabs.borrow();
        tabs.active().map_or_else(String::new, Tab::title)
    }

    /// Shows the tabs as they are now.
    fn refresh(&self) {
        self.names.borrow_mut().0.clear();
        self.show_names();
        self.refresh_content();
    }

    /// The name of a tab, with a mark when it has changes that are not saved.
    fn name(&self, tab: &Tab) -> String {
        let editors = self.editors.borrow();
        let dirty = editors.get(&tab.id).is_some_and(|e| e.borrow().dirty());
        // The same when their file is not what it was.
        let dirty = dirty || self.conflicts.borrow().contains_key(&tab.id);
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
            let pin = |(name, tab): (String, &Tab)| match tab.pinned {
                true => format!("\u{1F4CC} {name}"),
                false => name,
            };
            let mut icons = self.icons.borrow_mut();
            let mut icon = |tab: &Tab| icons.place(&tab.path);
            let named = names.into_iter().zip(tabs.all());
            let names: Vec<_> = named
                .map(|(name, tab)| (pin((name, tab)), icon(tab)))
                .collect();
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
                    let hint =
                        "Open a file with Ctrl+O, or drop one here. Ctrl+N starts a new one.";
                    (hint.to_string(), None)
                }
                Some(tab) => {
                    let path = tab.label();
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
            let mut parts = <[String; 9]>::default();
            parts[0] = text;
            parts
        };
        let parts: [String; 9] = {
            let tabs = self.tabs.borrow();
            let path = tabs.active().map(Tab::label);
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
                    let mut parts = describe(path, &editor.borrow(), found);
                    if let Some(progress) = id
                        .and_then(|id| self.progress(id).or(self.conversion(id)))
                        .or_else(|| self.tool_progress())
                    {
                        parts[6] = progress;
                    } else if editor.borrow().dirty()
                        && self
                            .recorder
                            .as_ref()
                            .is_some_and(|r| r.problem().is_some())
                    {
                        parts[6] = "Not saved, not kept".into();
                    }
                    parts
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
        drop(last);
        self.refresh_tools();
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
            self.refresh_tab_commands(bar);
            let radio = |first: u16, last: u16, id: u16| {
                let (first, last) = (u32::from(first), u32::from(last));
                let _ = CheckMenuRadioItem(bar, first, last, u32::from(id), MF_BYCOMMAND.0);
            };
            let conflict = self.active_id();
            let conflict = conflict.is_some_and(|id| self.conflicts.borrow().contains_key(&id));
            let on = |on| MF_BYCOMMAND | if on { MF_ENABLED } else { MF_GRAYED };
            let _ = EnableMenuItem(bar, u32::from(LOCATE), on(conflict));
            let dirty = editor.as_ref().is_some_and(|e| e.borrow().dirty());
            let _ = EnableMenuItem(bar, u32::from(EXPORT_CHANGES), on(conflict || dirty));
            let _ = EnableMenuItem(bar, u32::from(PATCH), on(dirty));
            let rows = ROW..ROW + 4;
            let groups = GROUP..GROUP + 4;
            let ids = [GO_TO].into_iter().chain(TEXT_VIEW..=LINKED);
            let ids = ids.chain(self.for_files.iter().copied());
            let ids = ids.chain([SAVE, SAVE_AS, SAVE_SELECTION]);
            let languages = menu::LANGUAGE..menu::LANGUAGE + LANGUAGES.len() as u16;
            let ids = ids.chain(languages.clone());
            for id in ids.chain(rows).chain(groups) {
                let _ = EnableMenuItem(bar, u32::from(id), MF_BYCOMMAND | state);
            }
            let editor = editor.as_ref().map(|editor| editor.borrow());
            self.refresh_encodings(editor.as_deref());
            let Some(editor) = editor else { return };
            let language = menu::LANGUAGE + editor.language() as u16;
            radio(languages.start, languages.end - 1, language);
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
            let some = editor.selected_len() > 0;
            let one = some && !editor.many();
            let gray = [
                (UNDO, editor.can_undo()),
                (REDO, editor.can_redo()),
                (CUT, some),
                (COPY, some),
                (SAVE_SELECTION, one),
                (menu::UNDO_SELECT, editor.can_undo_sel()),
            ];
            for id in (menu::COPY_AS..menu::COPY_AS + 5).filter(|_| !one) {
                let _ = EnableMenuItem(bar, u32::from(id), MF_BYCOMMAND | MF_GRAYED);
            }
            for (id, _) in gray.into_iter().filter(|(_, usable)| !usable) {
                let _ = EnableMenuItem(bar, u32::from(id), MF_BYCOMMAND | MF_GRAYED);
            }
            let checks = [
                (WRAP, editor.wrap()),
                (LINKED, editor.linked()),
                (OVERWRITE, editor.overwrite()),
                (menu::LOCK, editor.locked()),
                (menu::TYPE_CHARS, editor.in_characters()),
                (menu::BEGIN_SELECT, editor.begun() == Some(false)),
                (menu::BEGIN_RECT, editor.begun() == Some(true)),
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
        tabs.active().map_or_else(String::new, Tab::label)
    }

    /// Yes or no. "No" is what Enter chooses.
    fn ask(&self, question: &str) -> bool {
        message::ask(self.hwnd, question, &[message::YES, message::NO], 1) == message::YES.1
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
                "Changes to {} are not saved.\n\nGo on and lose them?",
                names.join(", ")
            ))
    }

    /// Looks whether the active file is still what was opened.
    fn check(&self) {
        // SAFETY: asks about our own window.
        let idle =
            unsafe { GetForegroundWindow() == self.hwnd && IsWindowEnabled(self.hwnd).as_bool() };
        let Some(editor) = self.editor() else { return };
        if !idle || self.checking.get() || self.active_id().is_some_and(|id| self.working(id)) {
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
        let busy = self.reloading.borrow().contains_key(&id) || self.working(id);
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
            self.settings.borrow().auto_reload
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
            let file = |tab: &Tab| Some((tab.id, tab.file()?.to_path_buf()));
            tabs.active().and_then(file)
        };
        let Some((id, path)) = tab else {
            return;
        };
        if self.working(id) || self.conflicts.borrow().contains_key(&id) {
            return;
        }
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
        self.copy_as(cut, None);
    }

    /// Copies what is selected; with a form only as a text like that.
    fn copy_as(&self, cut: bool, form: Option<Form>) {
        let Some(editor) = self.editor() else { return };
        let Some(id) = self.tabs.borrow().active().map(|tab| tab.id) else {
            return;
        };
        let (range, view, revision) = {
            let editor = editor.borrow();
            (editor.selection(), editor.focus(), editor.revision())
        };
        if editor.borrow().many() && form.is_none() {
            return self.copy_many(&editor, cut);
        }
        let length = range.end - range.start;
        if length == 0 || self.copying.get() {
            return;
        }
        if form.is_some() && length > tuning::get().most_digits as u64 {
            let most = text::length(tuning::get().most_digits as u64);
            return self.note(&format!(
                "Not copied: more than {most} are no text to work with"
            ));
        }
        if length > tuning::get().most_copied {
            let most = text::length(tuning::get().most_copied);
            let question = format!(
                "More than {most} are not copied to the clipboard.\n\nSave the selection as a \
                 file instead?"
            );
            if self.ask(&question) {
                self.export_selection();
            }
            return;
        }
        let copied = |bytes| Copied {
            id,
            revision,
            range: range.clone(),
            cut,
            view,
            form,
            bytes,
        };
        if length <= tuning::get().copied_at_once {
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

    /// Copies every selection, each as a line.
    fn copy_many(&self, editor: &Rc<RefCell<Editor>>, cut: bool) {
        let result = editor.borrow().copied_many(tuning::get().copied_at_once);
        let set = result.and_then(|(text, bytes)| {
            let encoding = Some(editor.borrow().encoding());
            let set = clipboard::set(self.hwnd, &text, &bytes, encoding);
            set.map_err(|error| error.message())?;
            Ok(Clip {
                text: Some(text.into()),
                bytes: Some((bytes.into(), encoding)),
            })
        });
        match set {
            Ok(clip) => {
                self.remember(&clip);
                if cut {
                    self.input(Input::Erase);
                }
            }
            Err(why) => {
                editor.borrow_mut().tell(&format!("Not copied: {why}"));
                self.refresh_status();
            }
        }
    }

    fn on_copied(&self, copied: Copied) {
        self.copying.set(false);
        let editor = self.editors.borrow().get(&copied.id).cloned();
        let Some(editor) = editor else { return };
        let encoding = editor.borrow().encoding();
        let characters = editor.borrow().in_characters();
        let result = copied.bytes.and_then(|bytes| {
            if let Some(form) = copied.form {
                // Pasting gives this text, and not the bytes.
                let text = hex::write(form, copied.range.start, &bytes);
                let set = clipboard::set_text(self.hwnd, &text);
                set.map_err(|error| error.message())?;
                self.remember(&Clip {
                    text: Some(text.into()),
                    bytes: None,
                });
                return Ok(());
            }
            let (text, encoding) = match copied.view {
                View::Hex if characters => (encoding::text(encoding, &bytes), None),
                View::Text => (encoding::text(encoding, &bytes), Some(encoding)),
                View::Hex if bytes.len() <= tuning::get().most_digits => {
                    (hex::digits(&bytes), None)
                }
                View::Hex => (String::new(), None),
            };
            let set = clipboard::set(self.hwnd, &text, &bytes, encoding);
            set.map_err(|error| error.message())?;
            self.remember(&Clip {
                text: Some(text.into()),
                bytes: Some((bytes.into(), encoding)),
            });
            Ok(())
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
        self.do_later();
        self.go_on_replacing();
        let Some(editor) = self.editor() else {
            return;
        };
        if editor.borrow_mut().wake() {
            self.on_changed();
            self.on_question();
            self.do_later();
            return;
        }
        for port in self.views() {
            port.arrived();
        }
        self.refresh_status();
    }

    /// Whether a command has to wait until everything typed is in the content.
    fn wait_for_typing(&self, command: u16) -> bool {
        let typing = match command {
            SAVE
            | SAVE_AS
            | SAVE_CLOSE
            | PATCH
            | EXPORT_CHANGES
            | SAVE_SELECTION
            | CLOSE
            | RELOAD
            | menu::SUMS
            | menu::COMPARE => self.editor().is_some_and(|e| e.borrow().typing()),
            _ if convert::edits(command) => self.editor().is_some_and(|e| e.borrow().typing()),
            EXIT | CLOSE_OTHERS..=CLOSE_UNCHANGED => {
                self.editors.borrow().values().any(|e| e.borrow().typing())
            }
            _ => false,
        };
        let mut later = self.later.borrow_mut();
        if typing && !later.contains(&command) {
            later.push(command);
        }
        typing
    }

    /// Carries out what had to wait, as soon as it can.
    fn do_later(&self) {
        for editor in self.editors.borrow().values() {
            if !self.later.borrow().is_empty() && editor.borrow().typing() {
                editor.borrow_mut().wake();
            }
        }
        for command in std::mem::take(&mut *self.later.borrow_mut()) {
            // It waits again if it has to.
            // SAFETY: posts plain values to our own window.
            let _ = unsafe {
                let command = WPARAM(usize::from(command));
                PostMessageW(Some(self.hwnd), WM_APP_LATER, command, LPARAM(0))
            };
        }
    }

    /// Changes how the active file is shown.
    fn change(&self, change: impl FnOnce(&mut Editor)) {
        if let Some(editor) = self.editor() {
            change(&mut editor.borrow_mut());
            self.refresh_content();
        }
    }

    /// Whether a message was one for the open dialog.
    fn dialog_takes(&self, msg: &MSG) -> bool {
        let Some(dialog) = self.open_dialog() else {
            return false;
        };
        // SAFETY: windows of this thread, and a message that was just taken.
        unsafe {
            let inside = msg.hwnd == dialog || IsChild(dialog, msg.hwnd).as_bool();
            if inside && msg.message == WM_KEYDOWN && msg.wParam.0 == usize::from(VK_F3.0) {
                self.find_from_dialog(dialog, GetKeyState(i32::from(VK_SHIFT.0)) < 0);
                return true;
            }
            inside && IsDialogMessageW(dialog, msg).as_bool()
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
        if self.wait_for_typing(id) {
            return;
        }
        match id {
            NEW => self.add_untitled(),
            SAVE | SAVE_AS => return self.save(id == SAVE_AS, false),
            SAVE_CLOSE => {
                self.save(false, true);
                return self.close_goes_on();
            }
            CLOSE_OTHERS..=CLOSE_UNCHANGED => return self.close_many(id),
            CLOSE_MORE => return self.close_more(),
            RENAME => return self.rename(),
            PIN => self.toggle_pin(),
            MOVE_LEFT | MOVE_RIGHT => self.move_active(id == MOVE_LEFT),
            PATCH => return self.patch(),
            SAVE_SELECTION => return self.export_selection(),
            EXPORT_CHANGES => return self.export_changes(),
            LOCATE => return self.locate(),
            RECOVERY => return self.about_recovery(),
            OPEN => {
                let paths = file_dialog::ask_files(self.hwnd);
                if !paths.is_empty() {
                    self.open(&paths);
                }
                return;
            }
            CLOSE => {
                self.ask_close();
                return;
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
            _ if self.on_encoding(id) => {}
            _ if self.on_edit(id) => {}
            _ => return,
        }
        if metrics::enabled() {
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            metrics::log(format_args!("input command={id} ms={ms:.2}"));
        }
    }

    fn exit(&self) {
        if self.ready_to_end() {
            // SAFETY: our own window, on its thread.
            let _ = unsafe { DestroyWindow(self.hwnd) };
        }
    }

    fn about(&self) {
        let text = format!(
            "{APP_NAME} {VERSION}\n\nA text and hex editor for files of any size.\n\n\
             MIT or Apache License 2.0"
        );
        message::tell(self.hwnd, "About Oxied", &text);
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
                if header.hwndFrom == self.status.0 && header.code == NM_CLICK {
                    // SAFETY: with this code it is an NMMOUSE.
                    let mouse = unsafe { &*(lparam.0 as *const NMMOUSE) };
                    self.on_status(mouse.dwItemSpec);
                    return Some(LRESULT(1));
                }
                if header.hwndFrom == self.strip.tooltip() && header.code == TTN_GETDISPINFOW {
                    // SAFETY: with this code it is an NMTTDISPINFOW.
                    let info = unsafe { &mut *(lparam.0 as *mut NMTTDISPINFOW) };
                    let mut text = self.tooltip(header.idFrom).unwrap_or_default();
                    text.push(0);
                    info.lpszText = PWSTR(text.as_mut_ptr());
                    // It has to stay until the next one.
                    self.tip.replace(text);
                    return Some(LRESULT(0));
                }
                if header.hwndFrom != self.strip.0 || header.code != TCN_SELCHANGE {
                    return None;
                }
                if let Some(index) = self.strip.selected() {
                    self.tabs.borrow_mut().activate(index);
                    self.refresh_content();
                }
                Some(LRESULT(0))
            }
            chrome::WM_APP_TAB_MOVED => {
                self.move_tab(wparam.0, lparam.0.max(0) as usize);
                Some(LRESULT(0))
            }
            WM_CONTEXTMENU => self.on_context_menu(wparam, lparam),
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
            WM_APP_SAVED => {
                // SAFETY: only the threads of `keep` post this, with a box.
                let finished = unsafe { Box::from_raw(lparam.0 as *mut keep::Finished) };
                self.on_finished(*finished);
                Some(LRESULT(0))
            }
            WM_APP_CONVERTED => {
                // SAFETY: only the threads of `convert` post this, with a box.
                let converted = unsafe { Box::from_raw(lparam.0 as *mut convert::Converted) };
                self.on_converted(*converted);
                Some(LRESULT(0))
            }
            WM_APP_LATER => {
                self.on_command(wparam.0 as u16);
                Some(LRESULT(0))
            }
            WM_APP_FOUND => {
                // SAFETY: only the thread of `search` posts this, with a box.
                let found = unsafe { Box::from_raw(lparam.0 as *mut search::Found) };
                self.on_found(*found);
                Some(LRESULT(0))
            }
            dialog::WM_APP_DIALOG => {
                self.on_dialog(wparam.0 as u16, HWND(lparam.0 as *mut _));
                Some(LRESULT(0))
            }
            WM_APP_CHOSEN => {
                self.on_chosen(wparam.0, lparam.0.max(0) as usize);
                Some(LRESULT(0))
            }
            WM_COPYDATA => {
                let paths = instance::taken_over(self.hwnd, lparam)?;
                self.open(&paths);
                Some(LRESULT(1))
            }
            WM_TIMER if wparam.0 == CHECK_TIMER => {
                self.check();
                let copies = self.editor().is_some_and(|e| e.borrow().copied().is_some());
                self.resume_converting();
                self.go_on_replacing();
                let works = self
                    .editor()
                    .is_some_and(|e| e.borrow().working().is_some());
                let converts = self.converting.borrow().is_some();
                let tool = self.tool_progress().is_some();
                if copies || works || converts || tool || !self.work.borrow().is_empty() {
                    self.refresh_status();
                }
                self.note_session();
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
                self.on_command(EXIT);
                Some(LRESULT(0))
            }
            // Windows then says that this program holds up the shutdown.
            WM_QUERYENDSESSION => Some(LRESULT(isize::from(self.can_end()))),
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
            WM_APP_ESCAPE => {
                let stopped = self.stop_tool() || self.stop_finding();
                Some(LRESULT(isize::from(stopped)))
            }
            WM_APP_ICON => {
                // SAFETY: only the thread of `icons` posts this, with a box.
                let found = unsafe { Box::from_raw(lparam.0 as *mut icons::Found) };
                let new = self.icons.borrow_mut().on_found(*found);
                if new {
                    self.show_names();
                }
                Some(LRESULT(0))
            }
            WM_APP_TOOL => {
                // SAFETY: only the threads of `tools` post this, with a box.
                let finished = unsafe { Box::from_raw(lparam.0 as *mut tools::Finished) };
                self.on_tool(*finished);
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
                self.renew_icons();
                for view in self.views() {
                    view.dpi_changed();
                }
                self.layout();
                Some(LRESULT(0))
            }
            WM_SETTINGCHANGE | WM_SYSCOLORCHANGE | WM_THEMECHANGED => {
                self.refresh_theme();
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
