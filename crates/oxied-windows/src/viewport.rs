//! One view of a file, drawn with Direct2D and DirectWrite: its rows, caret,
//! scroll bars, keys and mouse. What they mean is up to the core.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use oxied_core::editor::{Command, Editor, Frame, HexRow, Input, Job, Move, Rows, Size, View};
use oxied_core::hex::{self, Format};
use oxied_core::metrics;
use oxied_core::ops::Op;
use oxied_core::pages::Miss;
use oxied_core::rows::Row;
use oxied_core::syntax::Span;
use oxied_core::tuning;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1CreateFactory, ID2D1Factory, ID2D1RenderTarget,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BITMAPINFO, BITMAPINFOHEADER, BeginPaint, CreateRectRgn, DIB_RGB_COLORS, DeleteObject,
    EndPaint, GetRegionData, GetUpdateRect, GetUpdateRgn, HDC, InvalidateRect, InvalidateRgn,
    NULLREGION, OffsetRgn, PAINTSTRUCT, RGNDATAHEADER, SetDIBitsToDevice, UpdateWindow,
    ValidateRect,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGR, IWICBitmap, IWICImagingFactory,
    WICBitmapCacheOnLoad, WICBitmapLockRead, WICRect,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Controls::{SetScrollInfo, SetWindowTheme, ShowScrollBar};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::Ime::{GCS_COMPSTR, GCS_RESULTSTR, ISC_SHOWUICOMPOSITIONWINDOW};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, GetKeyState, ReleaseCapture, SetCapture, SetFocus, VIRTUAL_KEY, VK_BACK, VK_CONTROL,
    VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN,
    VK_RIGHT, VK_SHIFT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CreateCaret, CreateWindowExW, DefWindowProcW, DestroyCaret, GWLP_USERDATA,
    GetCaretPos, GetClientRect, GetCursorPos, GetParent, GetScrollInfo, GetWindowLongPtrW,
    IDC_IBEAM, IsWindowVisible, KillTimer, LoadCursorW, PostMessageW, RegisterClassExW, SB_BOTTOM,
    SB_HORZ, SB_LINEDOWN, SB_LINEUP, SB_PAGEDOWN, SB_PAGEUP, SB_THUMBPOSITION, SB_THUMBTRACK,
    SB_TOP, SB_VERT, SCROLLINFO, SIF_ALL, SIF_DISABLENOSCROLL, SIF_TRACKPOS,
    SPI_GETWHEELSCROLLLINES, SW_HIDE, SW_INVALIDATE, SW_SHOWNA,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, ScrollWindowEx, SendMessageW, SetCaretPos, SetTimer,
    SetWindowLongPtrW, ShowCaret, ShowWindow, SystemParametersInfoW, WINDOW_EX_STYLE, WM_APP,
    WM_CAPTURECHANGED, WM_CHAR, WM_DESTROY, WM_DROPFILES, WM_ERASEBKGND, WM_GETOBJECT, WM_HSCROLL,
    WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_SETCONTEXT, WM_IME_STARTCOMPOSITION,
    WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEHWHEEL,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_PAINT, WM_SETFOCUS, WM_SIZE, WM_SYSKEYDOWN,
    WM_TIMER, WM_VSCROLL, WNDCLASSEXW, WS_CHILD, WS_CLIPSIBLINGS, WS_HSCROLL, WS_VSCROLL,
};
use windows::core::{PCWSTR, Result, w};

use crate::draw::{Brushes, Fonts, Line, Mark, color};
use crate::palette::Palette;
use crate::{ime, uia};

/// Sent to the parent when content is on screen for the first time; wParam is
/// the number that [`Viewport::show`] gave it.
pub const WM_APP_PAINTED: u32 = WM_APP + 1;
/// Sent to the parent when a command changed the editor.
pub const WM_APP_CHANGED: u32 = WM_APP + 3;
/// Sent to the parent when this view got the keyboard.
pub const WM_APP_FOCUSED: u32 = WM_APP + 4;
/// Asks the parent whether Esc stopped something of its own.
pub const WM_APP_ESCAPE: u32 = WM_APP + 16;
const CLASS: PCWSTR = w!("OxiedViewport");
/// Around the content, in units of 1/96 inch.
pub fn margin() -> f32 {
    tuning::get().margin as f32
}
const PATIENCE_TIMER: usize = 1;
/// Scrolls while the mouse is held outside.
const DRAG_TIMER: usize = 2;
/// Between two pictures while the user keeps going. A little less than a frame
/// at 120 Hz, as painting takes some time, too.
/// Steps of the vertical scroll bar.
const STEPS: u64 = 1 << 30;

#[derive(Debug, Clone)]
pub enum Content {
    Message(String),
    Editor(Rc<RefCell<Editor>>),
}

/// Where the processor draws. The graphics driver would add 70 MB and 70 ms to
/// the start, and few rows change at once, see `State::update`. The bitmap
/// stays, because Direct2D would lose its glyphs with it.
#[derive(Clone)]
struct Canvas {
    bitmap: IWICBitmap,
    target: ID2D1RenderTarget,
    size: D2D_SIZE_U,
}

impl Canvas {
    /// Copies an area to the same place of a window.
    fn copy(&self, dc: HDC, area: &RECT) -> Result<()> {
        let rows = (area.bottom - area.top).max(0);
        let wide = (area.right - area.left).max(0);
        if rows == 0 || wide == 0 {
            return Ok(());
        }
        let part = WICRect {
            X: area.left,
            Y: area.top,
            Width: wide,
            Height: rows,
        };
        // SAFETY: the lock is held until the pixels were copied. They are
        // `rows` lines of `stride` bytes, which the header describes, from
        // the top down.
        unsafe {
            let lock = self.bitmap.Lock(&part, WICBitmapLockRead.0 as u32)?;
            let stride = lock.GetStride()?;
            let (mut size, mut pixels) = (0, std::ptr::null_mut());
            lock.GetDataPointer(&mut size, &mut pixels)?;
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: (stride / 4) as i32,
                    biHeight: -rows,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            SetDIBitsToDevice(
                dc,
                area.left,
                area.top,
                wide as u32,
                rows as u32,
                0,
                0,
                0,
                rows as u32,
                pixels.cast(),
                &info,
                DIB_RGB_COLORS,
            );
        }
        Ok(())
    }
}

/// Some text of a row.
#[derive(Debug, Clone, Default, PartialEq)]
struct Part {
    x: f32,
    /// Columns of it that are scrolled out.
    left: usize,
    text: String,
    dim: bool,
    /// The characters that are selected or found.
    marked: Vec<Mark>,
    /// Those that have a color in the language of the text.
    colors: Vec<Span>,
    /// Those that are not saved.
    edited: Vec<Range<usize>>,
    /// Bytes that are no text.
    invalid: Vec<Range<usize>>,
}

/// One row as it is painted.
#[derive(Debug, Clone, Default, PartialEq)]
struct Strip {
    offset: u64,
    parts: Vec<Part>,
    /// Where a caret is marked, and how wide; without a width by a line.
    boxes: Vec<(f32, f32)>,
    /// It has a bookmark.
    kept: bool,
    /// From where to where a line is below what is being composed.
    under: Option<(f32, f32)>,
}

/// Everything that is painted, but for the caret that blinks.
#[derive(Debug, Default)]
struct Picture {
    strips: Vec<Strip>,
    /// Where that is, and in which row.
    caret: Option<(f32, usize)>,
    /// It is as wide as one character, not as two digits.
    slim: bool,
}

pub struct State {
    view: View,
    picture: RefCell<Picture>,
    /// The picture is not of what the editor has now.
    stale: Cell<bool>,
    d2d: ID2D1Factory,
    fonts: RefCell<Rc<Fonts>>,
    canvas: RefCell<Option<Canvas>>,
    palette: Cell<Palette>,
    content: RefCell<Content>,
    shown: Cell<usize>,
    told: Cell<usize>,
    /// Paint what is there, even if some is missing.
    now: Cell<bool>,
    /// When the last command came, until its result is on screen.
    asked: Cell<Option<Instant>>,
    /// The parent was told of a change and has not come to it yet.
    changed: Cell<bool>,
    /// When the last picture was started.
    painted: Cell<Option<Instant>>,
    /// The last picture had gaps, or was put off for them.
    missing: Cell<bool>,
    dragging: Cell<bool>,
    /// That makes a rectangle.
    boxed: Cell<bool>,
    /// What an input method has so far, and the caret in it, in characters.
    composed: RefCell<(String, usize)>,
    /// The first half of a character that comes in two messages.
    high: Cell<Option<u16>>,
    /// The caret of Windows was made for the character column.
    slim: Cell<bool>,
    /// Parts of a wheel's notch, down and to the right.
    wheel: Cell<(i32, i32)>,
    announced: RefCell<uia::Announced>,
}

#[derive(Debug, Clone, Copy)]
pub struct Viewport(pub HWND);

pub fn register_class(instance: HINSTANCE) -> Result<()> {
    let class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: CS_DBLCLKS,
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        // SAFETY: loads a predefined system cursor.
        hCursor: unsafe { LoadCursorW(None, IDC_IBEAM)? },
        lpszClassName: CLASS,
        ..Default::default()
    };
    // SAFETY: `class` and the static class name outlive the call.
    if unsafe { RegisterClassExW(&class) } == 0 {
        return Err(windows::core::Error::from_thread());
    }
    Ok(())
}

/// Breaks a message into rows, between words where that is possible.
fn wrap(text: &str, columns: usize) -> Vec<String> {
    let columns = columns.max(8);
    let (mut rows, mut row, mut used) = (Vec::new(), String::new(), 0);
    for word in text.split(' ') {
        let mut word: Vec<char> = word.chars().collect();
        if used > 0 && used + 1 + word.len() > columns {
            rows.push(std::mem::take(&mut row));
            used = 0;
        }
        if used > 0 {
            row.push(' ');
            used += 1;
        }
        while word.len() > columns {
            let rest = word.split_off(columns);
            rows.push(word.iter().collect());
            word = rest;
        }
        used += word.len();
        row.extend(&word);
    }
    rows.push(row);
    rows
}

/// The columns of the hex view, in characters.
#[derive(Debug, Clone, Copy)]
struct HexColumns {
    digits: usize,
    bytes: usize,
    text: usize,
    end: usize,
}

fn hex_columns(len: u64, format: Format) -> HexColumns {
    let digits = hex::offset_digits(len);
    let bytes = digits + tuning::get().hex_gap;
    let text = bytes + format.width() + tuning::get().hex_gap;
    HexColumns {
        digits,
        bytes,
        text,
        end: text + format.row,
    }
}

impl Viewport {
    pub fn create(parent: HWND, instance: HINSTANCE, palette: Palette, view: View) -> Result<Self> {
        let state = State {
            view,
            picture: RefCell::default(),
            stale: Cell::new(true),
            // SAFETY: creates an object for this thread, which alone uses it.
            d2d: unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? },
            fonts: RefCell::new(Rc::new(Fonts::new()?)),
            canvas: RefCell::new(None),
            palette: Cell::new(palette),
            content: RefCell::new(Content::Message(String::new())),
            shown: Cell::new(0),
            told: Cell::new(0),
            now: Cell::new(true),
            asked: Cell::new(None),
            changed: Cell::new(false),
            painted: Cell::new(None),
            missing: Cell::new(false),
            dragging: Cell::new(false),
            boxed: Cell::new(false),
            composed: RefCell::default(),
            high: Cell::new(None),
            slim: Cell::new(false),
            wheel: Cell::new((0, 0)),
            announced: RefCell::default(),
        };
        let name = match view {
            View::Hex => w!("Hex view"),
            View::Text => w!("Text view"),
        };
        // SAFETY: the class is registered, `parent` is live. The state is
        // stored before anything can need it, and freed in WM_NCDESTROY.
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                CLASS,
                name,
                WS_CHILD | WS_CLIPSIBLINGS | WS_VSCROLL | WS_HSCROLL,
                0,
                0,
                0,
                0,
                Some(parent),
                None,
                Some(instance),
                None,
            )?;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(Box::new(state)) as isize);
            if view == View::Hex {
                ime::switch_off(hwnd);
            }
            Ok(Self(hwnd))
        }
    }

    /// Replaces what is shown. Returns the number that `WM_APP_PAINTED` will
    /// carry; content that is replaced before it was painted is never told.
    pub fn show(&self, content: Content) -> usize {
        let Some(state) = state(self.0) else { return 0 };
        // A file's first picture may take a moment; a message never does.
        state.now.set(matches!(content, Content::Message(_)));
        state.content.replace(content);
        state.shown.set(state.shown.get() + 1);
        state.fit(self.0);
        self.refresh();
        state.shown.get()
    }

    pub fn set_visible(&self, visible: bool) {
        // SAFETY: a live window of this thread.
        let _ = unsafe { ShowWindow(self.0, if visible { SW_SHOWNA } else { SW_HIDE }) };
        if !visible
            && let Some(state) = state(self.0)
            && let Some(editor) = state.editor()
        {
            editor.borrow_mut().set_size(state.view, Size::default());
        }
    }

    /// Shows what the editor has now.
    pub fn refresh(&self) {
        let Some(state) = state(self.0) else { return };
        state.changed.set(false);
        state.update_bars(self.0);
        state.renew(self.0);
        // Windows paints when nothing else is to do, which a fast wheel or a
        // dragged scroll bar can put off for as long as it moves.
        if state
            .painted
            .get()
            .is_some_and(|last| last.elapsed() >= Duration::from_millis(tuning::get().frame))
        {
            // SAFETY: a live window of this thread; no borrow is held.
            let _ = unsafe { UpdateWindow(self.0) };
        }
    }

    /// Something was asked for now; its time counts until it is painted.
    pub fn asked(&self) {
        // SAFETY: asks about our own window. A hidden one would only answer
        // when it is shown.
        let shown = unsafe { IsWindowVisible(self.0) }.as_bool();
        if shown && let Some(state) = state(self.0) {
            state.asked.set(Some(Instant::now()));
        }
    }

    /// Paints again if something was missing the last time.
    pub fn arrived(&self) {
        // The colors of a language come later than the text.
        let colored = |state: &State| {
            let editor = state.editor();
            state.view == View::Text && editor.is_some_and(|e| e.borrow().language() > 0)
        };
        if let Some(state) = state(self.0)
            && (state.missing.get() || colored(state))
        {
            state.renew(self.0);
        }
    }

    /// The width at which nothing of the hex view is cut off, in pixels.
    pub fn full_width(&self, len: u64, format: Format) -> i32 {
        let Some(state) = state(self.0) else { return 0 };
        let wide = hex_columns(len, format).end as f32 * state.fonts().width + 2.0 * margin();
        // SAFETY: reads system metrics; no preconditions.
        let bar = unsafe {
            use windows::Win32::UI::HiDpi::GetSystemMetricsForDpi;
            use windows::Win32::UI::WindowsAndMessaging::SM_CXVSCROLL;
            GetSystemMetricsForDpi(SM_CXVSCROLL, GetDpiForWindow(self.0))
        };
        (wide / scale(self.0)).ceil() as i32 + bar
    }

    pub fn set_palette(&self, palette: Palette) {
        if let Some(state) = state(self.0) {
            state.palette.set(palette);
            state.now.set(true);
        }
        let theme = if palette.is_dark() {
            w!("DarkMode_Explorer")
        } else {
            w!("Explorer")
        };
        // SAFETY: a live window of this thread; the scroll bars change.
        let _ = unsafe { SetWindowTheme(self.0, theme, None) };
        self.repaint();
    }

    /// Takes the font that was set last.
    pub fn renew_font(&self) {
        if let (Some(state), Ok(fonts)) = (state(self.0), Fonts::new()) {
            state.fonts.replace(Rc::new(fonts));
            state.now.set(true);
            state.fit(self.0);
            state.tell_change(self.0);
        }
        self.repaint();
    }

    /// Makes a new target, which takes the resolution of the display.
    pub fn dpi_changed(&self) {
        if let Some(state) = state(self.0) {
            state.canvas.replace(None);
            state.now.set(true);
        }
        self.repaint();
    }

    pub fn focus(&self) {
        // SAFETY: a live window of this thread.
        let _ = unsafe { SetFocus(Some(self.0)) };
    }

    /// Paints everything anew.
    fn repaint(&self) {
        if let Some(state) = state(self.0) {
            state.stale.set(true);
        }
        // SAFETY: as above.
        let _ = unsafe { InvalidateRect(Some(self.0), None, false) };
    }
}

pub fn state(hwnd: HWND) -> Option<&'static State> {
    // SAFETY: null, or the box that lives until WM_NCDESTROY. Callers are on
    // the thread of the window and keep the reference only during a message.
    unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State).as_ref() }
}

/// Units of 1/96 inch in a pixel.
pub fn scale(hwnd: HWND) -> f32 {
    // SAFETY: reads the resolution of a live window.
    96.0 / unsafe { GetDpiForWindow(hwnd) }.max(96) as f32
}

fn pressed(key: VIRTUAL_KEY) -> bool {
    // SAFETY: reads the state of a key; no preconditions.
    unsafe { GetKeyState(i32::from(key.0)) < 0 }
}

fn tell(hwnd: HWND, message: u32, wparam: usize) {
    // SAFETY: posts plain values to the live parent.
    unsafe {
        if let Ok(parent) = GetParent(hwnd) {
            let _ = PostMessageW(Some(parent), message, WPARAM(wparam), LPARAM(0));
        }
    }
}

fn thumb(offset: u64, len: u64) -> i32 {
    (u128::from(offset) * u128::from(STEPS) / u128::from(len.max(1))).min(u128::from(STEPS)) as i32
}

/// The rectangles that wait to be painted. Few and wide, as rows are.
fn update_areas(hwnd: HWND) -> Vec<RECT> {
    // SAFETY: a live window; the buffer has the size that was asked for and
    // the alignment of the header, after which the rectangles follow. The
    // region is freed again.
    unsafe {
        let region = CreateRectRgn(0, 0, 0, 0);
        let _ = GetUpdateRgn(hwnd, region, false);
        let size = GetRegionData(region, 0, None);
        let mut data = vec![RECT::default(); (size as usize).div_ceil(size_of::<RECT>())];
        let read = GetRegionData(region, size, Some(data.as_mut_ptr().cast()));
        let _ = DeleteObject(region.into());
        let header = size_of::<RGNDATAHEADER>();
        if read == 0 || data.is_empty() {
            return Vec::new();
        }
        const { assert!(size_of::<RGNDATAHEADER>() == 2 * size_of::<RECT>()) };
        let count = (*data.as_ptr().cast::<RGNDATAHEADER>()).nCount as usize;
        data[header / size_of::<RECT>()..][..count].to_vec()
    }
}

impl State {
    pub fn view(&self) -> View {
        self.view
    }

    /// The editor, if a file is shown.
    pub fn editor(&self) -> Option<Rc<RefCell<Editor>>> {
        match &*self.content.borrow() {
            Content::Editor(editor) => Some(editor.clone()),
            Content::Message(_) => None,
        }
    }

    pub fn message(&self) -> String {
        match &*self.content.borrow() {
            Content::Editor(_) => String::new(),
            Content::Message(message) => message.clone(),
        }
    }

    fn pixels(hwnd: HWND) -> D2D_SIZE_U {
        let mut area = RECT::default();
        // SAFETY: measures a live window.
        let _ = unsafe { GetClientRect(hwnd, &mut area) };
        D2D_SIZE_U {
            width: area.right.max(1) as u32,
            height: area.bottom.max(1) as u32,
        }
    }

    pub fn fonts(&self) -> Rc<Fonts> {
        self.fonts.borrow().clone()
    }

    /// Tells the editor how much can be seen.
    fn fit(&self, hwnd: HWND) {
        self.fonts().snap(scale(hwnd));
        let Some(editor) = self.editor() else { return };
        let (pixels, scale) = (Self::pixels(hwnd), scale(hwnd));
        let count = |pixels: u32, margins: f32, each: f32| {
            ((pixels as f32 * scale - margins) / each).floor().max(1.0) as usize
        };
        let size = Size {
            rows: count(pixels.height, margin(), self.fonts().height.get()),
            columns: count(pixels.width, 2.0 * margin(), self.fonts().width),
        };
        let mut editor = editor.borrow_mut();
        if editor.shows(self.view) {
            editor.set_size(self.view, size);
        }
    }

    fn update_bars(&self, hwnd: HWND) {
        let bars = self.editor().map(|editor| {
            let editor = editor.borrow();
            let (len, format) = (editor.len(), editor.format());
            let columns = match self.view {
                View::Hex => hex_columns(len, format).end,
                View::Text if editor.wrap() => 0,
                View::Text => tuning::get().row_characters,
            };
            let first = editor.top(self.view);
            (first, len, columns, editor.left(self.view), format.row)
        });
        let (first, len, columns, left, row) = bars.unwrap_or((0, 0, 0, 0, 16));
        let (pixels, scale) = (Self::pixels(hwnd), scale(hwnd));
        let rows = (pixels.height as f32 * scale / self.fonts().height.get()) as u64;
        let seen = ((pixels.width as f32 * scale - 2.0 * margin()) / self.fonts().width) as usize;
        let vertical = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_ALL | SIF_DISABLENOSCROLL,
            nMax: STEPS as i32 - 1,
            // As if every row had as many bytes as in the hex view.
            nPage: (thumb(rows * row as u64, len) as u32).max(1),
            nPos: thumb(first, len),
            ..Default::default()
        };
        let horizontal = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_ALL,
            nMax: columns.saturating_sub(1) as i32,
            nPage: seen.max(1) as u32,
            nPos: left as i32,
            ..Default::default()
        };
        // SAFETY: a live window; the structures outlive the calls.
        unsafe {
            SetScrollInfo(hwnd, SB_VERT, &vertical, true);
            if columns > seen {
                SetScrollInfo(hwnd, SB_HORZ, &horizontal, true);
            }
            let _ = ShowScrollBar(hwnd, SB_HORZ, columns > seen);
        }
    }

    /// Has a new picture made when it is time to paint.
    fn renew(&self, hwnd: HWND) {
        self.stale.set(true);
        // One pixel brings WM_PAINT; the rest is found out there.
        let pixel = RECT {
            right: 1,
            bottom: 1,
            ..Default::default()
        };
        // SAFETY: a live window of this thread.
        let _ = unsafe { InvalidateRect(Some(hwnd), Some(&pixel), false) };
    }

    fn tell_change(&self, hwnd: HWND) {
        if !self.changed.replace(true) {
            tell(hwnd, WM_APP_CHANGED, 0);
        }
    }

    fn command(&self, hwnd: HWND, command: Command) {
        let Some(editor) = self.editor() else { return };
        let started = Instant::now();
        editor.borrow_mut().command(self.view, command);
        if self.asked.get().is_none() {
            self.asked.set(Some(started));
        }
        self.tell_change(hwnd);
        if metrics::enabled() {
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            metrics::log(format_args!("input {command:?} ms={ms:.2}"));
        }
    }

    fn input(&self, hwnd: HWND, input: Input) {
        let Some(editor) = self.editor() else { return };
        let started = Instant::now();
        let kind = metrics::enabled().then(|| format!("{input:?}"));
        editor.borrow_mut().input(self.view, input);
        if self.asked.get().is_none() {
            self.asked.set(Some(started));
        }
        self.tell_change(hwnd);
        if let Some(kind) = kind {
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            metrics::log(format_args!("input {kind} ms={ms:.2}"));
        }
    }

    /// Text from the keyboard, one UTF-16 unit at a time.
    fn character(&self, hwnd: HWND, unit: u16) {
        let units = match (unit, self.high.take()) {
            (0xD800..=0xDBFF, _) => {
                self.high.set(Some(unit));
                return;
            }
            (0xDC00..=0xDFFF, Some(high)) => vec![high, unit],
            _ => vec![unit],
        };
        // Enter, Tab and the like are keys, see `key`.
        let Some(Ok(c)) = char::decode_utf16(units).next().filter(|c| match c {
            Ok(c) => !c.is_control(),
            Err(_) => false,
        }) else {
            return;
        };
        match self.view {
            View::Text => self.input(hwnd, Input::Type(c.to_string().into(), false)),
            View::Hex if self.in_characters() => {
                self.input(hwnd, Input::Type(c.to_string().into(), false));
            }
            View::Hex => {
                if let Some(digit) = c.to_digit(16) {
                    self.input(hwnd, Input::Digit(digit as u8));
                }
            }
        }
    }

    fn in_characters(&self) -> bool {
        self.editor().is_some_and(|e| e.borrow().in_characters())
    }

    /// Takes what an input method has now, and what the user accepted.
    fn compose(&self, hwnd: HWND, what: u32) {
        if what & GCS_RESULTSTR.0 != 0 {
            let text = ime::text(hwnd, GCS_RESULTSTR);
            self.composed.replace(Default::default());
            if !text.is_empty() && (self.view == View::Text || self.in_characters()) {
                self.input(hwnd, Input::Type(text.into(), true));
            }
        }
        if what & GCS_COMPSTR.0 != 0 || what == 0 {
            let text = ime::text(hwnd, GCS_COMPSTR);
            let mut units = 0;
            let before = text.chars().take_while(|c| {
                units += c.len_utf16();
                units <= ime::caret(hwnd)
            });
            let caret = before.count();
            self.composed.replace((text, caret));
        }
        self.renew(hwnd);
    }

    /// Ends a composition, because the caret goes somewhere else.
    fn finish(&self, hwnd: HWND) {
        let some = !self.composed.borrow().0.is_empty();
        if some {
            ime::finish(hwnd);
        }
    }

    fn place_candidates(&self, hwnd: HWND) {
        let row = self.band(hwnd, 0..1);
        let mut caret = POINT::default();
        // SAFETY: an out-parameter; the caret is that of this thread.
        if unsafe { GetCaretPos(&mut caret) }.is_ok() {
            ime::place(hwnd, caret, row.bottom - row.top);
        }
    }

    fn sideways(&self, hwnd: HWND, left: impl Fn(usize) -> usize) {
        let Some(editor) = self.editor() else { return };
        let mut editor = editor.borrow_mut();
        let left = left(editor.left(self.view));
        let columns = match self.view {
            View::Hex => hex_columns(editor.len(), editor.format()).end,
            View::Text => tuning::get().row_characters,
        };
        let seen = State::pixels(hwnd).width as f32 * scale(hwnd) - 2.0 * margin();
        let most = columns.saturating_sub((seen / self.fonts().width) as usize);
        editor.set_left(self.view, left.min(most));
        self.tell_change(hwnd);
    }

    /// `true` when the key means something here.
    fn key(&self, hwnd: HWND, key: VIRTUAL_KEY) -> bool {
        let (ctrl, shift) = (pressed(VK_CONTROL), pressed(VK_SHIFT));
        let input = match key {
            VK_BACK if !ctrl => Some(Input::Backspace),
            VK_DELETE if !ctrl && !shift => Some(Input::Delete),
            VK_RETURN if !ctrl => Some(Input::Enter),
            VK_TAB if !ctrl => {
                let Some(editor) = self.editor() else {
                    return false;
                };
                if self.view == View::Hex {
                    // From the digits to the characters and back.
                    let on = !editor.borrow().in_characters();
                    editor.borrow_mut().set_in_characters(on);
                    self.tell_change(hwnd);
                    return true;
                }
                let lines = editor.borrow().spans_lines();
                if shift || lines {
                    let op = if shift { Op::Outdent } else { Op::Indent };
                    editor.borrow_mut().start(Job::Op(Arc::new(op), false));
                    self.tell_change(hwnd);
                    return true;
                }
                let text = editor.borrow().tab_text();
                Some(Input::Type(text.into(), false))
            }
            _ => None,
        };
        if let Some(input) = input {
            self.input(hwnd, input);
            return true;
        }
        let to = match key {
            VK_ESCAPE => {
                // One thing at a time, the most recent first.
                let half = self.editor().is_some_and(|e| e.borrow_mut().drop_half());
                // SAFETY: plain values, for the live parent on this thread.
                let stopped = !half
                    && unsafe {
                        GetParent(hwnd).is_ok_and(|parent| {
                            SendMessageW(parent, WM_APP_ESCAPE, None, None).0 != 0
                        })
                    };
                let dropped = half
                    || stopped
                    || self.editor().is_some_and(|editor| {
                        let mut editor = editor.borrow_mut();
                        let marked = editor.marks_found();
                        editor.stop() || editor.drop_many() || {
                            editor.set_marked(None);
                            marked
                        }
                    });
                if dropped {
                    self.tell_change(hwnd);
                }
                return dropped;
            }
            VK_UP | VK_DOWN if ctrl => {
                let by = if key == VK_UP { -1 } else { 1 };
                self.command(hwnd, Command::Scroll(by));
                return true;
            }
            VK_LEFT if ctrl => Move::WordLeft,
            VK_RIGHT if ctrl => Move::WordRight,
            VK_LEFT => Move::Left,
            VK_RIGHT => Move::Right,
            VK_UP => Move::Up,
            VK_DOWN => Move::Down,
            VK_PRIOR => Move::PageUp,
            VK_NEXT => Move::PageDown,
            VK_HOME if ctrl => Move::Start,
            VK_END if ctrl => Move::End,
            VK_HOME => Move::RowStart,
            VK_END => Move::RowEnd,
            _ => return false,
        };
        self.command(hwnd, Command::Move(to, shift));
        true
    }

    /// Alt+Shift and an arrow make a rectangle.
    fn rect_key(&self, hwnd: HWND, key: VIRTUAL_KEY) {
        if self.view != View::Text || !pressed(VK_SHIFT) || pressed(VK_CONTROL) {
            return;
        }
        let to = match key {
            VK_LEFT => Move::Left,
            VK_RIGHT => Move::Right,
            VK_UP => Move::Up,
            VK_DOWN => Move::Down,
            VK_PRIOR => Move::PageUp,
            VK_NEXT => Move::PageDown,
            VK_HOME => Move::RowStart,
            VK_END => Move::RowEnd,
            _ => return,
        };
        self.command(hwnd, Command::Rect(to));
    }

    /// The row at a point in pixels, and the column, also past its end.
    fn corner_at(&self, hwnd: HWND, x: i32, y: i32) -> Option<(u64, usize)> {
        let (frame, _) = self.frame()?;
        let Rows::Text(rows) = &frame.rows else {
            return None;
        };
        let scale = scale(hwnd);
        let (x, y) = (x as f32 * scale - margin(), y as f32 * scale - margin());
        let index = (y / self.fonts().height.get()).max(0.0) as usize;
        let row = rows.get(index).or(rows.last())?;
        let line = self.line(hwnd, &row.text, frame.left);
        let cells = row.cells.len();
        let past = ((x - line.x(cells)) / self.fonts().width).round();
        let column = if past > 0.0 {
            row.column(cells) + past as usize
        } else {
            row.column(line.cell(x))
        };
        Some((row.start, column))
    }

    fn wheel(&self, hwnd: HWND, delta: i32, sideways: bool) {
        let mut lines = 3u32;
        // SAFETY: an out-parameter of the size this setting has.
        let _ = unsafe {
            SystemParametersInfoW(
                SPI_GETWHEELSCROLLLINES,
                0,
                Some((&raw mut lines).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        };
        let rows = self.editor().map_or(1, |_| {
            (Self::pixels(hwnd).height as f32 * scale(hwnd) / self.fonts().height.get()) as i32
        });
        // The largest value stands for a page.
        let lines = i32::try_from(lines).unwrap_or(rows).clamp(1, rows.max(1));
        let (mut down, mut right) = self.wheel.get();
        let part = if sideways { &mut right } else { &mut down };
        *part += delta * lines;
        let whole = *part / 120;
        *part -= whole * 120;
        self.wheel.set((down, right));
        if whole == 0 {
        } else if sideways {
            let by = whole as isize * 2;
            self.sideways(hwnd, |left| left.saturating_add_signed(by));
        } else {
            self.command(hwnd, Command::Scroll(i64::from(-whole)));
        }
    }

    fn scroll(&self, hwnd: HWND, code: i32, bar: bool) {
        let page = i64::from(Self::pixels(hwnd).height) * 9 / 10;
        let page = (page as f32 * scale(hwnd) / self.fonts().height.get()) as i64;
        let mut info = SCROLLINFO {
            cbSize: size_of::<SCROLLINFO>() as u32,
            fMask: SIF_ALL | SIF_TRACKPOS,
            ..Default::default()
        };
        let which = if bar { SB_VERT } else { SB_HORZ };
        // SAFETY: an out-parameter with its size, for a live window.
        let _ = unsafe { GetScrollInfo(hwnd, which, &mut info) };
        let track = info.nTrackPos.max(0);
        if !bar {
            match code {
                c if c == SB_LINEUP.0 => self.sideways(hwnd, |left| left.saturating_sub(4)),
                c if c == SB_LINEDOWN.0 => self.sideways(hwnd, |left| left + 4),
                c if c == SB_PAGEUP.0 => self.sideways(hwnd, |left| left.saturating_sub(40)),
                c if c == SB_PAGEDOWN.0 => self.sideways(hwnd, |left| left + 40),
                c if c == SB_THUMBTRACK.0 || c == SB_THUMBPOSITION.0 => {
                    self.sideways(hwnd, |_| track as usize);
                }
                _ => {}
            }
            return;
        }
        let Some(len) = self.editor().map(|editor| editor.borrow().len()) else {
            return;
        };
        let command = match code {
            c if c == SB_LINEUP.0 => Command::Scroll(-1),
            c if c == SB_LINEDOWN.0 => Command::Scroll(1),
            c if c == SB_PAGEUP.0 => Command::Scroll(-page),
            c if c == SB_PAGEDOWN.0 => Command::Scroll(page),
            c if c == SB_TOP.0 => Command::ScrollTo(0),
            c if c == SB_BOTTOM.0 => Command::ScrollTo(len),
            c if c == SB_THUMBTRACK.0 || c == SB_THUMBPOSITION.0 => {
                let at_end = i64::from(track) + i64::from(info.nPage) >= STEPS as i64;
                let to = u128::from(track.unsigned_abs()) * u128::from(len) / u128::from(STEPS);
                Command::ScrollTo(if at_end { len } else { to as u64 })
            }
            _ => return,
        };
        self.command(hwnd, command);
    }

    fn frame(&self) -> Option<(Frame, Format)> {
        let editor = self.editor()?;
        let editor = editor.borrow();
        Some((editor.frame(self.view), editor.format()))
    }

    fn line(&self, hwnd: HWND, text: &str, left: usize) -> Line {
        let wide = Self::pixels(hwnd).width as f32 * scale(hwnd);
        self.fonts()
            .line(text, left, (wide / self.fonts().width) as usize + 1)
    }

    /// The offset at a point in pixels. When dragging, the byte under it
    /// counts as passed.
    fn offset_at(&self, hwnd: HWND, x: i32, y: i32, dragging: bool) -> Option<u64> {
        let (frame, format) = self.frame()?;
        let scale = scale(hwnd);
        let (x, y) = (x as f32 * scale - margin(), y as f32 * scale - margin());
        let index = (y / self.fonts().height.get()).max(0.0) as usize;
        match &frame.rows {
            Rows::Hex(rows) => {
                let row = rows.get(index).or(rows.last())?;
                let columns = hex_columns(frame.len, format);
                let column = x / self.fonts().width + frame.left as f32;
                let byte = if column < columns.text as f32 - 1.0 {
                    let inside = (column - columns.bytes as f32).max(0.0);
                    format.index(inside as usize)
                } else {
                    ((column - columns.text as f32).max(0.0) as usize).min(format.row - 1)
                };
                let offset = row.offset + byte as u64;
                let editor = self.editor()?;
                let selection = editor.borrow().selection();
                let forward = dragging && offset >= selection.start && {
                    let caret = editor.borrow().caret();
                    caret != selection.start || selection.is_empty()
                };
                Some((offset + u64::from(forward)).min(frame.len))
            }
            Rows::Text(rows) => {
                let row = rows.get(index).or(rows.last())?;
                let cell = self.line(hwnd, &row.text, frame.left).cell(x);
                Some(row.offset(cell, frame.len))
            }
        }
    }

    fn click(&self, hwnd: HWND, x: i32, y: i32) {
        Viewport(hwnd).focus();
        self.finish(hwnd);
        let shift = pressed(VK_SHIFT);
        let text = self.view == View::Text;
        self.boxed.set(text && pressed(VK_MENU));
        if self.boxed.get() {
            if let Some((row, column)) = self.corner_at(hwnd, x, y) {
                self.command(hwnd, Command::Corner(row, column, shift));
            }
            self.dragging.set(true);
            // SAFETY: as below.
            unsafe { SetCapture(hwnd) };
            return;
        }
        if text && pressed(VK_CONTROL) {
            if let Some(offset) = self.offset_at(hwnd, x, y, false) {
                self.command(hwnd, Command::AddCaret(offset));
            }
            return;
        }
        if let Some(offset) = self.offset_at(hwnd, x, y, shift) {
            if !text && let Some(editor) = self.editor() {
                let (len, format, left) = {
                    let editor = editor.borrow();
                    (editor.len(), editor.format(), editor.left(self.view))
                };
                let column = (x as f32 * scale(hwnd) - margin()) / self.fonts().width + left as f32;
                let on = column >= hex_columns(len, format).text as f32 - 1.0;
                editor.borrow_mut().set_in_characters(on);
            }
            self.command(hwnd, Command::Place(offset, shift));
            self.dragging.set(true);
            // SAFETY: a live window of this thread; released in WM_LBUTTONUP.
            unsafe { SetCapture(hwnd) };
        }
    }

    fn drag(&self, hwnd: HWND, x: i32, y: i32) {
        let height = Self::pixels(hwnd).height as i32;
        let outside = if y < 0 {
            -1
        } else if y >= height {
            1
        } else {
            0
        };
        // SAFETY: a timer of this live window.
        unsafe {
            if outside == 0 {
                let _ = KillTimer(Some(hwnd), DRAG_TIMER);
            } else {
                SetTimer(Some(hwnd), DRAG_TIMER, tuning::get().drag_scroll, None);
                self.command(hwnd, Command::Scroll(outside));
            }
        }
        if self.boxed.get() {
            if let Some((row, column)) = self.corner_at(hwnd, x, y.clamp(0, height - 1)) {
                self.command(hwnd, Command::Corner(row, column, true));
            }
            return;
        }
        if let Some(offset) = self.offset_at(hwnd, x, y.clamp(0, height - 1), true)
            && self.editor().map(|editor| editor.borrow().caret()) != Some(offset)
        {
            self.command(hwnd, Command::Place(offset, true));
        }
    }

    fn drag_on(&self, hwnd: HWND) {
        let mut at = windows::Win32::Foundation::POINT::default();
        // SAFETY: an out-parameter; the window is live.
        unsafe {
            let _ = GetCursorPos(&mut at);
            let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut at);
        }
        self.drag(hwnd, at.x, at.y);
    }

    fn drop_drag(&self, hwnd: HWND) {
        if self.dragging.replace(false) {
            // SAFETY: a live window that has the mouse.
            unsafe {
                let _ = KillTimer(Some(hwnd), DRAG_TIMER);
                let _ = ReleaseCapture();
            }
        }
    }

    /// The bitmap to draw into, at least as large as the view.
    fn canvas(&self, hwnd: HWND) -> Result<Canvas> {
        let need = Self::pixels(hwnd);
        if let Some(canvas) = &*self.canvas.borrow()
            && canvas.size.width >= need.width
            && canvas.size.height >= need.height
        {
            return Ok(canvas.clone());
        }
        // SAFETY: COM is there for this thread; the structure outlives the
        // call, and the target keeps the bitmap.
        let canvas = unsafe {
            let dpi = GetDpiForWindow(hwnd).max(96) as f32;
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let bitmap = factory.CreateBitmap(
                need.width,
                need.height,
                &GUID_WICPixelFormat32bppBGR,
                WICBitmapCacheOnLoad,
            )?;
            let target = self.d2d.CreateWicBitmapRenderTarget(
                &bitmap,
                &D2D1_RENDER_TARGET_PROPERTIES {
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_IGNORE,
                    },
                    dpiX: dpi,
                    dpiY: dpi,
                    ..Default::default()
                },
            )?;
            Canvas {
                bitmap,
                target,
                size: need,
            }
        };
        self.canvas.replace(Some(canvas.clone()));
        Ok(canvas)
    }

    /// What the view is to show now, or `None` when some of it is missing and
    /// the old picture can stay a little longer.
    fn picture(&self, hwnd: HWND) -> Option<Picture> {
        let shown = self.frame();
        let complete = shown.as_ref().is_none_or(|(frame, _)| frame.complete);
        self.missing.set(!complete);
        if !complete && !self.now.get() {
            return None;
        }
        // SAFETY: asks who has the keyboard.
        let focused = unsafe { GetFocus() } == hwnd;
        let mut picture = Picture::default();
        match &shown {
            None => {
                let wide = Self::pixels(hwnd).width as f32 * scale(hwnd);
                let columns = ((wide - 2.0 * margin()) / self.fonts().width) as usize;
                for (i, text) in wrap(&self.message(), columns).into_iter().enumerate() {
                    picture.strips.push(Strip {
                        offset: i as u64,
                        parts: vec![Part {
                            text,
                            dim: true,
                            ..Default::default()
                        }],
                        ..Default::default()
                    });
                }
            }
            Some((frame, format)) => match &frame.rows {
                Rows::Hex(rows) => {
                    for row in rows {
                        let last = std::ptr::eq(row, &rows[rows.len() - 1]);
                        self.hex_strip(&mut picture, frame, *format, row, last, focused);
                    }
                }
                Rows::Text(rows) => {
                    for row in rows {
                        let mut strip = Strip {
                            offset: row.start,
                            kept: frame.marks.iter().any(|&at| row.has(at, frame.len)),
                            ..Default::default()
                        };
                        let mut text = row.text.clone();
                        let mut selected = vec![row.span(&frame.selection)];
                        selected.extend(frame.more.iter().map(|sel| row.span(&sel.range())));
                        // Carets of this row, that of the system first.
                        let mut carets = Vec::new();
                        if row.has(frame.caret, frame.len) {
                            carets.push((row.cell(frame.caret) + frame.pad, true));
                        }
                        for sel in &frame.more {
                            if row.has(sel.caret, frame.len) {
                                carets.push((row.cell(sel.caret) + sel.pad, false));
                            }
                        }
                        if let Some(rect) = frame.rect.as_ref().filter(|_| !carets.is_empty()) {
                            // It goes on where the row has ended.
                            let (cells, end) = (row.cells.len(), row.column(row.cells.len()));
                            let room = rect.end.saturating_sub(end);
                            text.extend(std::iter::repeat_n(' ', room));
                            selected.push(cells + rect.start.saturating_sub(end)..cells + room);
                            let right = frame.rect_right;
                            let to = if right { rect.end } else { rect.start };
                            for (cell, _) in &mut carets {
                                *cell = if to > end { cells + to - end } else { *cell };
                            }
                        } else if let Some(most) = carets.iter().map(|(cell, _)| *cell).max() {
                            let room = most.saturating_sub(row.cells.len());
                            text.extend(std::iter::repeat_n(' ', room));
                        }
                        if !carets.is_empty() {
                            let line = self.line(hwnd, &text, frame.left);
                            for (cell, main) in carets {
                                let x = line.x(cell);
                                if main {
                                    picture.caret = Some((x, picture.strips.len()));
                                }
                                if !main || !focused {
                                    strip.boxes.push((x, 0.0));
                                }
                            }
                        }
                        let near = |hit: &&Range<u64>| hit.end > row.start && hit.start < row.next;
                        let found = frame.hits.iter().filter(near).map(|hit| row.span(hit));
                        let spans = |ranges: &[Range<u64>]| -> Vec<Range<usize>> {
                            let near = ranges
                                .iter()
                                .filter(|one| one.end > row.start && one.start < row.next);
                            let spans = near.map(|one| row.span(one));
                            spans.filter(|span| !span.is_empty()).collect()
                        };
                        let colors = frame.colors.iter();
                        let colors =
                            colors.filter(|(one, _)| one.end > row.start && one.start < row.next);
                        let colors = colors.map(|(one, kind)| (row.span(one), *kind));
                        let wrong = row.text.chars().zip(0..).filter(|(c, _)| *c == '\u{FFFD}');
                        strip.parts.push(Part {
                            colors: colors.collect(),
                            edited: spans(&frame.edited),
                            invalid: wrong.map(|(_, cell)| cell..cell + 1).collect(),
                            marked: Mark::arrange(selected, found.collect()),
                            text,
                            left: frame.left,
                            dim: row.cells.is_empty(),
                            x: 0.0,
                        });
                        self.show_composed(hwnd, &mut picture, frame, row, &mut strip, focused);
                        picture.strips.push(strip);
                    }
                }
            },
        }
        Some(picture)
    }

    /// Puts what is being composed where it will go.
    fn show_composed(
        &self,
        hwnd: HWND,
        picture: &mut Picture,
        frame: &Frame,
        row: &Row,
        strip: &mut Strip,
        focused: bool,
    ) {
        let composed = self.composed.borrow();
        let at = frame.selection.start;
        if composed.0.is_empty() || !focused || !row.has(at, frame.len) {
            return;
        }
        let cell = row.cell(at);
        let mut text: String = row.text.chars().take(cell).collect();
        text += &composed.0;
        text.extend(row.text.chars().skip(cell));
        let line = self.line(hwnd, &text, frame.left);
        let end = cell + composed.0.chars().count();
        strip.under = Some((line.x(cell), line.x(end)));
        picture.caret = Some((line.x(cell + composed.1), picture.strips.len()));
        strip.parts[0].text = text;
        let part = &mut strip.parts[0];
        part.marked = Vec::new();
        (part.colors, part.edited, part.invalid) = Default::default();
    }

    fn hex_strip(
        &self,
        picture: &mut Picture,
        frame: &Frame,
        format: Format,
        row: &HexRow,
        last: bool,
        focused: bool,
    ) {
        let columns = hex_columns(frame.len, format);
        let width = self.fonts().width;
        let (mut digits, text, count) = match &row.bytes {
            Ok(bytes) => (format.digits(bytes), hex::characters(bytes), bytes.len()),
            Err(Miss::Pending(_)) => (String::from(".."), String::new(), 0),
            Err(Miss::Failed(why)) => (format!("[cannot be read: {why}]"), String::new(), 0),
        };
        let offset = format!("{:0width$X}", row.offset, width = columns.digits);
        // The first digit of a byte that is being typed, in its place.
        let end = row.offset + format.row as u64;
        let at = frame.selection.start;
        if let Some(half) = frame.half
            && ((row.offset..end).contains(&at) || (last && at == end))
        {
            let column = format.column((at - row.offset) as usize);
            digits = format!("{digits:<width$}", width = column + 2);
            digits.replace_range(column..column + 2, &format!("{half:X}_"));
        }
        let byte = |offset: u64| (offset.saturating_sub(row.offset)).min(count as u64) as usize;
        let mut marked = (Vec::new(), Vec::new());
        let mut found = (Vec::new(), Vec::new());
        for hit in &frame.hits {
            let (from, to) = (byte(hit.start), byte(hit.end));
            if from < to {
                found.0.push(format.column(from)..format.column(to - 1) + 2);
                found.1.push(from..to);
            }
        }
        let more = frame.more.iter().map(|sel| sel.range());
        for range in std::iter::once(frame.selection.clone()).chain(more) {
            let (from, to) = (byte(range.start), byte(range.end));
            if from < to {
                marked
                    .0
                    .push(format.column(from)..format.column(to - 1) + 2);
                marked.1.push(from..to);
            }
        }
        let part = |column: usize, text, dim, marked, found| Part {
            x: (column as f32 - frame.left as f32).max(0.0) * width,
            left: frame.left.saturating_sub(column),
            text,
            dim,
            marked: Mark::arrange(marked, found),
            ..Default::default()
        };
        let mut strip = Strip {
            offset: row.offset,
            parts: vec![
                part(0, offset, true, Vec::new(), Vec::new()),
                part(columns.bytes, digits, false, marked.0, found.0),
                part(columns.text, text, false, marked.1, found.1),
            ],
            kept: frame.marks.iter().any(|at| (row.offset..end).contains(at)),
            ..Default::default()
        };
        for range in &frame.edited {
            let (from, to) = (byte(range.start), byte(range.end));
            if from < to {
                let digits = format.column(from)..format.column(to - 1) + 2;
                strip.parts[1].edited.push(digits);
                strip.parts[2].edited.push(from..to);
            }
        }
        // At the very end the caret stands after the last byte.
        let next = row.offset + format.row as u64;
        let at_end = last && frame.caret == frame.len && frame.caret == next;
        if (row.offset..next).contains(&frame.caret) || at_end {
            let byte = (frame.caret - row.offset) as usize;
            let x = |column: usize| (column as f32 - frame.left as f32) * width;
            let digits = x(columns.bytes + format.column(byte));
            let character = x(columns.text + byte);
            // The other column has a box, and both when another window has
            // the keyboard.
            if !focused || frame.chars {
                strip.boxes.push((digits, 2.0 * width));
            }
            if !focused || !frame.chars {
                strip.boxes.push((character, width));
            }
            let caret = if frame.chars { character } else { digits };
            picture.caret = Some((caret, picture.strips.len()));
            picture.slim = frame.chars;
        }
        picture.strips.push(strip);
    }

    /// The rows from the top of one to the end of another, in pixels.
    fn band(&self, hwnd: HWND, rows: Range<usize>) -> RECT {
        let (scale, pixels) = (scale(hwnd), Self::pixels(hwnd));
        let row = (self.fonts().height.get() / scale).round() as i32;
        let top = (margin() / scale).round() as i32;
        RECT {
            left: 0,
            top: top + rows.start as i32 * row,
            right: pixels.width as i32,
            bottom: top + rows.end as i32 * row,
        }
    }

    /// Takes the new picture. Rows that are on screen already are moved, and
    /// only what differs has to be painted.
    fn update(&self, hwnd: HWND) {
        let Some(new) = self.picture(hwnd) else {
            // SAFETY: a timer of this live window.
            unsafe { SetTimer(Some(hwnd), PATIENCE_TIMER, tuning::get().patience, None) };
            return;
        };
        self.stale.set(false);
        // The pixel from `renew` has done its work.
        // SAFETY: an out-parameter, for a live window.
        unsafe {
            let mut area = RECT::default();
            let _ = GetUpdateRect(hwnd, Some(&mut area), false);
            if area.right <= 1 && area.bottom <= 1 {
                let _ = ValidateRect(Some(hwnd), None);
            }
        }
        let mut old = self.picture.replace(Picture::default());
        let find = |rows: &[Strip], first: Option<&Strip>| {
            let first = first?;
            rows.iter().position(|strip| strip.offset == first.offset)
        };
        let up = find(&old.strips, new.strips.first());
        let down = find(&new.strips, old.strips.first());
        let by = match (up, down) {
            (Some(up), _) => -(up as i32),
            (_, Some(down)) => down as i32,
            _ => 0,
        };
        if by != 0 {
            let row = self.band(hwnd, 0..1);
            let pixels = by * (row.bottom - row.top);
            let area = RECT {
                bottom: Self::pixels(hwnd).height as i32,
                ..row
            };
            // What is not painted yet is moved, too, and is still not painted
            // where it was.
            // SAFETY: a live window; the region is freed again.
            unsafe {
                let pending = CreateRectRgn(0, 0, 0, 0);
                let some = GetUpdateRgn(hwnd, pending, false) != NULLREGION;
                let _ = ValidateRect(Some(hwnd), None);
                let (area, flags) = (Some(&raw const area), SW_INVALIDATE);
                ScrollWindowEx(hwnd, 0, pixels, area, area, None, None, flags);
                if some {
                    let _ = InvalidateRgn(hwnd, Some(pending), false);
                    OffsetRgn(pending, 0, pixels);
                    let _ = InvalidateRgn(hwnd, Some(pending), false);
                }
                let _ = DeleteObject(pending.into());
            }
            if by < 0 {
                old.strips.drain(..by.unsigned_abs() as usize);
            } else {
                let empty = vec![Strip::default(); by as usize];
                old.strips.splice(0..0, empty);
            }
        }
        for i in 0..old.strips.len().max(new.strips.len()) {
            if old.strips.get(i) != new.strips.get(i) {
                let band = self.band(hwnd, i..i + 1);
                // SAFETY: a live window of this thread.
                let _ = unsafe { InvalidateRect(Some(hwnd), Some(&band), false) };
            }
        }
        // SAFETY: asks who has the keyboard; the caret is then this window's.
        if unsafe { GetFocus() } == hwnd {
            if self.slim.replace(new.slim) != new.slim {
                self.make_caret(hwnd);
            }
            let (scale, place) = (scale(hwnd), new.caret);
            let (x, y) = place.map_or((-100, -100), |(x, row)| {
                let x = ((margin() + x) / scale).round() as i32;
                (x, self.band(hwnd, row..row + 1).top)
            });
            // SAFETY: as above.
            let _ = unsafe { SetCaretPos(x, y) };
        }
        self.picture.replace(new);
    }

    fn paint(&self, hwnd: HWND) {
        let started = Instant::now();
        self.painted.set(Some(started));
        if self.stale.get() {
            self.update(hwnd);
        }
        let areas = update_areas(hwnd);
        let mut paint = PAINTSTRUCT::default();
        // SAFETY: handles WM_PAINT of this live window; EndPaint follows. The
        // caret is off the picture meanwhile.
        let result = unsafe {
            let dc = BeginPaint(hwnd, &mut paint);
            let result = self.canvas(hwnd).and_then(|canvas| {
                self.draw(hwnd, &canvas.target, &areas)?;
                areas.iter().try_for_each(|area| canvas.copy(dc, area))
            });
            let _ = EndPaint(hwnd, &paint);
            result
        };
        if let Err(error) = result {
            self.canvas.replace(None);
            metrics::log(format_args!("paint failed: {error}"));
            return;
        }
        if metrics::enabled() {
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            let (from, to) = (paint.rcPaint.top, paint.rcPaint.bottom);
            metrics::log(format_args!("paint ms={ms:.2} from={from} to={to}"));
        }
        if self.missing.get() || self.stale.get() {
            return;
        }
        self.now.set(false);
        // SAFETY: as above.
        let _ = unsafe { KillTimer(Some(hwnd), PATIENCE_TIMER) };
        let waiting = self.editor().is_some_and(|e| e.borrow().waiting());
        if !waiting && let Some(asked) = self.asked.take() {
            let ms = asked.elapsed().as_secs_f64() * 1000.0;
            metrics::log(format_args!("visible ms={ms:.2}"));
        }
        let shown = self.shown.get();
        if self.told.replace(shown) != shown {
            tell(hwnd, WM_APP_PAINTED, shown);
        }
        if !self.composed.borrow().0.is_empty() {
            self.place_candidates(hwnd);
        }
        uia::announce(hwnd, self, &self.announced);
    }

    /// Draws the parts of the picture that are in these areas, in pixels.
    fn draw(&self, hwnd: HWND, target: &ID2D1RenderTarget, areas: &[RECT]) -> Result<()> {
        let brushes = Brushes::new(target, &self.palette.get())?;
        // SAFETY: drawing calls between BeginDraw and EndDraw on the thread
        // of the target; everything passed outlives its call.
        unsafe {
            target.BeginDraw();
            for area in areas {
                self.draw_area(hwnd, target, &brushes, area);
            }
            target.EndDraw(None, None)
        }
    }

    fn draw_area(&self, hwnd: HWND, target: &ID2D1RenderTarget, brushes: &Brushes, area: &RECT) {
        let scale = scale(hwnd);
        let part = D2D_RECT_F {
            left: area.left as f32 * scale,
            top: area.top as f32 * scale,
            right: area.right as f32 * scale,
            bottom: area.bottom as f32 * scale,
        };
        // SAFETY: between BeginDraw and EndDraw; the values outlive the calls.
        unsafe {
            target.PushAxisAlignedClip(&part, D2D1_ANTIALIAS_MODE_ALIASED);
            target.Clear(Some(&color(self.palette.get().ground)));
        }
        for (i, strip) in self.picture.borrow().strips.iter().enumerate() {
            let band = self.band(hwnd, i..i + 1);
            if band.bottom <= area.top || band.top >= area.bottom {
                continue;
            }
            let y = band.top as f32 * scale;
            let height = self.fonts().height.get();
            let row = D2D_RECT_F {
                left: 0.0,
                top: y,
                right: 1.0e6,
                bottom: y + height,
            };
            // Nothing may reach into rows that are not painted now.
            // SAFETY: as above.
            unsafe { target.PushAxisAlignedClip(&row, D2D1_ANTIALIAS_MODE_ALIASED) };
            if strip.kept {
                let mark = D2D_RECT_F {
                    left: 1.0,
                    top: y + 2.0,
                    right: 5.0,
                    bottom: y + height - 2.0,
                };
                // SAFETY: as above.
                unsafe { target.FillRectangle(&mark, &brushes.accent) };
            }
            for part in &strip.parts {
                let line = self.line(hwnd, &part.text, part.left);
                let ink = if part.dim {
                    &brushes.dim
                } else {
                    &brushes.text
                };
                let at = (margin() + part.x, y);
                let (fonts, marks) = (&self.fonts(), &part.marked);
                line.draw(target, fonts, brushes, ink, at, marks, &part.colors);
                let place = |cells: &Range<usize>| D2D_RECT_F {
                    left: at.0 + line.x(cells.start).max(0.0),
                    top: y + height - 2.0,
                    right: at.0 + line.x(cells.end).max(0.0),
                    bottom: y + height - 1.0,
                };
                for cells in &part.edited {
                    // SAFETY: as above.
                    unsafe { target.FillRectangle(&place(cells), &brushes.edited) };
                }
                for cells in &part.invalid {
                    let area = place(cells);
                    let frame = D2D_RECT_F {
                        left: area.left + 0.5,
                        top: y + 1.5,
                        right: area.right - 0.5,
                        bottom: y + height - 0.5,
                    };
                    if frame.left < frame.right {
                        // SAFETY: as above.
                        unsafe { target.DrawRectangle(&frame, &brushes.invalid, 1.0, None) };
                    }
                }
            }
            if let Some((from, to)) = strip.under {
                let line = D2D_RECT_F {
                    left: margin() + from,
                    top: y + height - 2.0,
                    right: margin() + to,
                    bottom: y + height - 1.0,
                };
                // SAFETY: as above.
                unsafe { target.FillRectangle(&line, &brushes.text) };
            }
            for &(x, width) in &strip.boxes {
                let left = margin() + x;
                // SAFETY: as above.
                unsafe {
                    if width == 0.0 {
                        let line = D2D_RECT_F {
                            left,
                            right: left + 2.0,
                            ..row
                        };
                        target.FillRectangle(&line, &brushes.dim);
                    } else {
                        let frame = D2D_RECT_F {
                            left: left + 0.5,
                            top: y + 0.5,
                            right: left + width - 0.5,
                            bottom: y + height - 0.5,
                        };
                        target.DrawRectangle(&frame, &brushes.dim, 1.0, None);
                    }
                }
            }
            // SAFETY: ends the clip from above.
            unsafe { target.PopAxisAlignedClip() };
        }
        // SAFETY: ends the clip from above.
        unsafe { target.PopAxisAlignedClip() };
    }

    /// The system's caret, which screen readers and magnifiers follow.
    fn make_caret(&self, hwnd: HWND) {
        let scale = scale(hwnd);
        let width = match self.view {
            View::Hex if self.slim.get() => self.fonts().width / scale,
            View::Hex => 2.0 * self.fonts().width / scale,
            View::Text => 2.0 / scale,
        };
        let height = self.fonts().height.get() / scale;
        // SAFETY: this window just got the keyboard.
        unsafe {
            let _ = CreateCaret(hwnd, None, width.round() as i32, height.round() as i32);
            let _ = SetCaretPos(-100, -100);
            let _ = ShowCaret(Some(hwnd));
        }
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let low = |value: usize| (value & 0xFFFF) as u16;
    if let Some(state) = state(hwnd) {
        let point = (
            i32::from(low(lparam.0 as usize) as i16),
            i32::from(low(lparam.0 as usize >> 16) as i16),
        );
        match msg {
            WM_PAINT => {
                state.paint(hwnd);
                return LRESULT(0);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => {
                state.now.set(true);
                state.fit(hwnd);
                Viewport(hwnd).repaint();
                state.tell_change(hwnd);
                return LRESULT(0);
            }
            WM_TIMER if wparam.0 == PATIENCE_TIMER => {
                // SAFETY: a timer of this live window.
                let _ = unsafe { KillTimer(Some(hwnd), PATIENCE_TIMER) };
                state.now.set(true);
                state.renew(hwnd);
                return LRESULT(0);
            }
            WM_TIMER if wparam.0 == DRAG_TIMER => {
                state.drag_on(hwnd);
                return LRESULT(0);
            }
            WM_SETFOCUS => {
                state.make_caret(hwnd);
                state.renew(hwnd);
                tell(hwnd, WM_APP_FOCUSED, state.view as usize);
                return LRESULT(0);
            }
            WM_KILLFOCUS => {
                state.finish(hwnd);
                state.drop_drag(hwnd);
                // SAFETY: the caret made in WM_SETFOCUS.
                let _ = unsafe { DestroyCaret() };
                state.renew(hwnd);
                return LRESULT(0);
            }
            WM_KEYDOWN if state.key(hwnd, VIRTUAL_KEY(low(wparam.0))) => return LRESULT(0),
            // Windows has to know, or letting go of Alt opens the menu.
            WM_SYSKEYDOWN => state.rect_key(hwnd, VIRTUAL_KEY(low(wparam.0))),
            WM_CHAR => {
                state.character(hwnd, low(wparam.0));
                return LRESULT(0);
            }
            // The view draws the composition, and Windows only the rest.
            WM_IME_SETCONTEXT => {
                let shown = lparam.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize);
                // SAFETY: the usual handling, with one thing less to show.
                return unsafe { DefWindowProcW(hwnd, msg, wparam, LPARAM(shown)) };
            }
            WM_IME_STARTCOMPOSITION => {
                state.place_candidates(hwnd);
                return LRESULT(0);
            }
            WM_IME_COMPOSITION => {
                state.compose(hwnd, lparam.0 as u32);
                return LRESULT(0);
            }
            WM_IME_ENDCOMPOSITION => {
                state.composed.replace(Default::default());
                state.renew(hwnd);
                return LRESULT(0);
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                state.click(hwnd, point.0, point.1);
                if msg == WM_LBUTTONDBLCLK
                    && state.view == View::Text
                    && let Some(editor) = state.editor()
                    && editor.borrow_mut().select_word()
                {
                    state.drop_drag(hwnd);
                    state.tell_change(hwnd);
                }
                return LRESULT(0);
            }
            WM_MOUSEMOVE if state.dragging.get() => {
                state.drag(hwnd, point.0, point.1);
                return LRESULT(0);
            }
            WM_LBUTTONUP | WM_CAPTURECHANGED => {
                state.drop_drag(hwnd);
                return LRESULT(0);
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let delta = i32::from(low(wparam.0 >> 16) as i16);
                if msg == WM_MOUSEHWHEEL {
                    state.wheel(hwnd, delta, true);
                } else if pressed(VK_SHIFT) {
                    state.wheel(hwnd, -delta, true);
                } else {
                    state.wheel(hwnd, delta, false);
                }
                return LRESULT(0);
            }
            WM_VSCROLL | WM_HSCROLL => {
                state.scroll(hwnd, i32::from(low(wparam.0)), msg == WM_VSCROLL);
                return LRESULT(0);
            }
            WM_GETOBJECT => {
                if let Some(result) = uia::provide(hwnd, wparam, lparam) {
                    return result;
                }
            }
            WM_DESTROY => uia::forget(hwnd),
            // Files dropped here are for the main window.
            WM_DROPFILES => {
                // SAFETY: hands the message on; the parent frees the files.
                return unsafe {
                    match GetParent(hwnd) {
                        Ok(parent) => SendMessageW(parent, msg, Some(wparam), Some(lparam)),
                        Err(_) => LRESULT(0),
                    }
                };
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

/// Where the columns of a hex row are on screen, for [`uia`].
pub fn hex_place(len: u64, format: Format, byte: usize) -> usize {
    hex_columns(len, format).bytes + format.column(byte)
}

#[cfg(test)]
mod tests {
    use super::wrap;

    #[test]
    fn messages_break_between_words() {
        assert_eq!(wrap("", 10), [""]);
        assert_eq!(wrap("one two three", 13), ["one two three"]);
        assert_eq!(wrap("one two three", 12), ["one two", "three"]);
        assert_eq!(wrap("a 0123456789 b", 8), ["a", "01234567", "89 b"]);
    }
}
