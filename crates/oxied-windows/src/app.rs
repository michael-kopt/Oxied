//! The main window: menu, tabs, editor area and status bar.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Instant;

use oxied_core::source::{FileSource, Source};
use oxied_core::tabs::{Opened, State, TabId, Tabs};
use oxied_core::{APP_NAME, VERSION, metrics, text};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateFontIndirectW, DeleteObject, HBRUSH, HFONT};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    ICC_BAR_CLASSES, ICC_TAB_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, NMHDR,
    TCN_SELCHANGE,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
    SystemParametersInfoForDpi,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_O, VK_TAB, VK_W};
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    ACCEL, AppendMenuW, CS_DBLCLKS, CW_USEDEFAULT, CreateAcceleratorTableW, CreateMenu,
    CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyAcceleratorTable, DestroyWindow,
    DispatchMessageW, EnableMenuItem, FCONTROL, FSHIFT, FVIRTKEY, GWLP_USERDATA, GetClientRect,
    GetMessageW, GetWindowLongPtrW, GetWindowRect, HACCEL, HICON, HMENU, IDC_ARROW, LoadCursorW,
    LoadIconW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MF_BYCOMMAND, MF_ENABLED, MF_GRAYED,
    MF_POPUP, MF_SEPARATOR, MF_STRING, MSG, MessageBoxW, MoveWindow, NONCLIENTMETRICSW,
    PostMessageW, PostQuitMessage, RegisterClassExW, SPI_GETNONCLIENTMETRICS, SW_SHOWNORMAL,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SendMessageW, SetWindowLongPtrW, SetWindowPos,
    SetWindowTextW, ShowWindow, TranslateAcceleratorW, TranslateMessage, WINDOW_EX_STYLE, WM_APP,
    WM_COMMAND, WM_DESTROY, WM_DPICHANGED, WM_DROPFILES, WM_ERASEBKGND, WM_NCDESTROY, WM_NOTIFY,
    WM_SETFOCUS, WM_SETTINGCHANGE, WM_SIZE, WM_SYSCOLORCHANGE, WM_THEMECHANGED, WNDCLASSEXW,
    WS_CLIPCHILDREN, WS_OVERLAPPEDWINDOW,
};
use windows::core::{HSTRING, PCWSTR, Result, w};

use crate::chrome::{self, StatusBar, TabStrip};
use crate::palette::{self, Palette};
use crate::viewport::{self, Content, Viewport, WM_APP_PAINTED};
use crate::{file_dialog, menu_bar, timing};

const CLASS: PCWSTR = w!("OxiedMain");
/// lParam is a boxed [`Loaded`].
const WM_APP_LOADED: u32 = WM_APP + 2;
/// Read when a file is opened: more than any window shows at once.
const FIRST: usize = 64 * 1024;
/// The number of the icon that build.rs embeds.
const ICON: u16 = 1;
const START_SIZE: (i32, i32) = (1000, 680);

const OPEN: u16 = 101;
const CLOSE: u16 = 102;
const EXIT: u16 = 103;
const NEXT: u16 = 104;
const PREVIOUS: u16 = 105;
const ABOUT: u16 = 106;

struct Loaded {
    id: TabId,
    result: std::result::Result<Opened, String>,
}

struct App {
    hwnd: HWND,
    strip: TabStrip,
    viewport: Viewport,
    status: StatusBar,
    tabs: RefCell<Tabs>,
    palette: Cell<Palette>,
    font: Cell<HFONT>,
    /// The content that is waited for, and since when.
    awaited: Cell<Option<(usize, Instant)>>,
    /// When each file was asked for, until it is shown.
    asked: RefCell<Vec<(TabId, Instant)>>,
    painted: Cell<bool>,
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
        let (width, height) = (START_SIZE.0 * dpi / 96, START_SIZE.1 * dpi / 96);
        let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
        SetWindowPos(hwnd, None, 0, 0, width, height, flags)?;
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
        item(file, CLOSE, w!("&Close Tab\tCtrl+W"))?;
        AppendMenuW(file, MF_SEPARATOR, 0, None)?;
        item(file, EXIT, w!("E&xit\tAlt+F4"))?;
        let window = CreatePopupMenu()?;
        item(window, NEXT, w!("&Next Tab\tCtrl+Tab"))?;
        item(window, PREVIOUS, w!("&Previous Tab\tCtrl+Shift+Tab"))?;
        let help = CreatePopupMenu()?;
        item(help, ABOUT, w!("&About Oxied"))?;
        let bar = CreateMenu()?;
        AppendMenuW(bar, MF_POPUP, file.0 as usize, w!("&File"))?;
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
    // SAFETY: the table is copied.
    unsafe {
        CreateAcceleratorTableW(&[
            key(FCONTROL, VK_O.0, OPEN),
            key(FCONTROL, VK_W.0, CLOSE),
            key(FCONTROL, VK_TAB.0, NEXT),
            key(FCONTROL | FSHIFT, VK_TAB.0, PREVIOUS),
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

/// Opens a file and reads its start. Runs on a thread of its own, because a
/// sleeping disk or a silent server can take long.
fn load(path: &Path) -> std::io::Result<Opened> {
    let started = Instant::now();
    let source = FileSource::open(path)?;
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
    let loaded = Box::into_raw(Box::new(Loaded { id, result }));
    // SAFETY: the window takes over the box. When it is gone already, the
    // message is not delivered and the box is freed here.
    unsafe {
        let hwnd = HWND(main as *mut _);
        if PostMessageW(
            Some(hwnd),
            WM_APP_LOADED,
            WPARAM(0),
            LPARAM(loaded as isize),
        )
        .is_err()
        {
            drop(Box::from_raw(loaded));
        }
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

impl App {
    fn create(hwnd: HWND, instance: HINSTANCE) -> Result<Self> {
        let palette = Palette::current();
        chrome::set_palette(palette);
        let app = Self {
            hwnd,
            strip: TabStrip::create(hwnd, instance)?,
            viewport: Viewport::create(hwnd, instance, palette)?,
            status: StatusBar::create(hwnd, instance)?,
            tabs: RefCell::new(Tabs::default()),
            palette: Cell::new(palette),
            font: Cell::new(HFONT::default()),
            awaited: Cell::new(None),
            asked: RefCell::new(Vec::new()),
            painted: Cell::new(false),
        };
        app.update_font();
        app.apply_palette(palette);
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
        self.viewport.focus();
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
        self.viewport.set_palette(palette);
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
            let _ = MoveWindow(self.viewport.0, 0, strip, area.right, editor, true);
            let right = (area.right - scale(110)).max(0);
            self.status
                .set_parts(&[(right - scale(330)).max(0), right, -1]);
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
        let known = self.tabs.borrow_mut().loaded(id, loaded.result);
        let active = self.tabs.borrow().active().map(|tab| tab.id);
        if known && active == Some(id) {
            self.refresh_content();
        }
    }

    /// Shows the tabs as they are now.
    fn refresh(&self) {
        let (names, active) = {
            let tabs = self.tabs.borrow();
            let names: Vec<String> = tabs.all().iter().map(|tab| tab.title()).collect();
            (names, tabs.active_index())
        };
        self.strip.show(&names, active);
        let state = if active.is_some() {
            MF_ENABLED
        } else {
            MF_GRAYED
        };
        // SAFETY: changes the menu of our own window.
        unsafe {
            let bar = windows::Win32::UI::WindowsAndMessaging::GetMenu(self.hwnd);
            for id in [CLOSE, NEXT, PREVIOUS] {
                let _ = EnableMenuItem(bar, u32::from(id), MF_BYCOMMAND | state);
            }
        }
        self.refresh_content();
    }

    /// Shows the active tab in the editor area, title and status bar.
    fn refresh_content(&self) {
        let (title, content, status, ready) = {
            let tabs = self.tabs.borrow();
            let Some(tab) = tabs.active() else {
                let hint = "Open a file with Ctrl+O, or drop one here.";
                drop(tabs);
                self.show(
                    APP_NAME,
                    Content::Message(hint.into()),
                    ["Ready", "", ""],
                    None,
                );
                return;
            };
            let path = tab.path.display().to_string();
            let title = format!("{} - {APP_NAME}", tab.title());
            match &tab.state {
                State::Loading => (
                    title,
                    Content::Message(format!("Opening {path}…")),
                    [format!("Opening {path}"), String::new(), String::new()],
                    None,
                ),
                State::Failed(reason) => (
                    title,
                    Content::Message(format!("{path} cannot be opened: {reason}")),
                    [format!("Failed: {reason}"), String::new(), String::new()],
                    Some(tab.id),
                ),
                State::Ready(opened) => {
                    let len = opened.source.len();
                    let content = if len == 0 {
                        Content::Message("The file is empty.".into())
                    } else {
                        Content::Bytes {
                            len,
                            first: opened.first.clone(),
                        }
                    };
                    let status = [path, text::length(len), "Read-only".into()];
                    (title, content, status, Some(tab.id))
                }
            }
        };
        let status = [status[0].as_str(), &status[1], &status[2]];
        self.show(&title, content, status, ready);
    }

    fn show(&self, title: &str, content: Content, status: [&str; 3], ready: Option<TabId>) {
        let number = self.viewport.show(content);
        let asked = ready.and_then(|id| {
            let mut asked = self.asked.borrow_mut();
            let at = asked.iter().position(|(tab, _)| *tab == id)?;
            Some((number, asked.swap_remove(at).1))
        });
        self.awaited.set(asked);
        for (part, text) in status.into_iter().enumerate() {
            self.status.set(part, text);
        }
        // SAFETY: the string outlives the call.
        let _ = unsafe { SetWindowTextW(self.hwnd, &HSTRING::from(title)) };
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
                let closed = self.tabs.borrow_mut().close_active();
                if let Some(tab) = closed {
                    self.asked.borrow_mut().retain(|(id, _)| *id != tab.id);
                    self.refresh();
                }
            }
            NEXT | PREVIOUS => {
                self.tabs.borrow_mut().step(id == PREVIOUS);
                self.refresh();
            }
            EXIT => {
                // SAFETY: our own window, on its thread.
                let _ = unsafe { DestroyWindow(self.hwnd) };
                return;
            }
            ABOUT => {
                self.about();
                return;
            }
            _ => return,
        }
        if metrics::enabled() {
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            metrics::log(format_args!("input command={id} ms={ms:.2}"));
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
            // The children cover everything.
            WM_ERASEBKGND => Some(LRESULT(1)),
            WM_SETFOCUS => {
                self.viewport.focus();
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
            WM_APP_PAINTED => {
                self.on_painted(wparam.0);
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
                self.viewport.dpi_changed();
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
