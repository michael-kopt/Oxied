//! The editor area, drawn with Direct2D and DirectWrite. For now it shows the
//! first rows of a file as hex; it neither scrolls nor edits.

use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::time::Instant;

use oxied_core::hex::{self, ROW};
use oxied_core::metrics;
use windows::Win32::Foundation::{
    COLORREF, D2DERR_RECREATE_TARGET, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_PROPERTIES,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1CreateFactory, ID2D1Factory, ID2D1HwndRenderTarget,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_MEASURING_MODE_NATURAL, DWRITE_TEXT_METRICS,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{InvalidateRect, ValidateRect};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CreateWindowExW, DefWindowProcW, GWLP_USERDATA, GetClientRect, GetParent,
    GetWindowLongPtrW, IDC_ARROW, LoadCursorW, PostMessageW, RegisterClassExW, SendMessageW,
    SetWindowLongPtrW, WINDOW_EX_STYLE, WM_APP, WM_DROPFILES, WM_ERASEBKGND, WM_LBUTTONDOWN,
    WM_NCDESTROY, WM_PAINT, WM_SIZE, WNDCLASSEXW, WS_CHILD, WS_CLIPSIBLINGS, WS_VISIBLE,
};
use windows::core::{PCWSTR, Result, w};

use crate::palette::Palette;

/// Sent to the parent when content is on screen for the first time; wParam is
/// the number that [`Viewport::show`] gave it.
pub const WM_APP_PAINTED: u32 = WM_APP + 1;
const CLASS: PCWSTR = w!("OxiedViewport");
/// 10 points, in units of 1/96 inch.
const FONT_SIZE: f32 = 10.0 * 96.0 / 72.0;
const MARGIN: f32 = 8.0;

#[derive(Debug, Clone)]
pub enum Content {
    Message(String),
    /// The start of a file of this length.
    Bytes {
        len: u64,
        first: Arc<Vec<u8>>,
    },
}

struct Fonts {
    format: IDWriteTextFormat,
    /// Of one character.
    width: f32,
    height: f32,
}

struct State {
    d2d: ID2D1Factory,
    fonts: Fonts,
    target: RefCell<Option<ID2D1HwndRenderTarget>>,
    palette: Cell<Palette>,
    content: RefCell<Content>,
    shown: Cell<usize>,
    told: Cell<usize>,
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

impl Viewport {
    pub fn create(parent: HWND, instance: HINSTANCE, palette: Palette) -> Result<Self> {
        // SAFETY: creates objects for this thread, which alone uses them.
        let state = unsafe {
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            State {
                d2d: D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?,
                fonts: fonts(&write)?,
                target: RefCell::new(None),
                palette: Cell::new(palette),
                content: RefCell::new(Content::Message(String::new())),
                shown: Cell::new(0),
                told: Cell::new(0),
            }
        };
        // SAFETY: the class is registered, `parent` is live. The state is
        // stored before anything can need it, and freed in WM_NCDESTROY.
        unsafe {
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                CLASS,
                w!("Editor"),
                WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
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
            Ok(Self(hwnd))
        }
    }

    /// Replaces what is shown. Returns the number that `WM_APP_PAINTED` will
    /// carry; content that is replaced before it was painted is never told.
    pub fn show(&self, content: Content) -> usize {
        let Some(state) = state(self.0) else { return 0 };
        state.content.replace(content);
        state.shown.set(state.shown.get() + 1);
        self.repaint();
        state.shown.get()
    }

    pub fn set_palette(&self, palette: Palette) {
        if let Some(state) = state(self.0) {
            state.palette.set(palette);
        }
        self.repaint();
    }

    /// Makes a new target, which takes the resolution of the display.
    pub fn dpi_changed(&self) {
        if let Some(state) = state(self.0) {
            state.target.replace(None);
        }
        self.repaint();
    }

    pub fn focus(&self) {
        // SAFETY: a live window of this thread.
        let _ = unsafe { SetFocus(Some(self.0)) };
    }

    fn repaint(&self) {
        // SAFETY: as above.
        let _ = unsafe { InvalidateRect(Some(self.0), None, false) };
    }
}

fn state(hwnd: HWND) -> Option<&'static State> {
    // SAFETY: null, or the box that lives until WM_NCDESTROY. Callers are on
    // the thread of the window and keep the reference only during a message.
    unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const State).as_ref() }
}

fn fonts(write: &IDWriteFactory) -> Result<Fonts> {
    // SAFETY: static names; the layout is only measured.
    unsafe {
        let format = write.CreateTextFormat(
            w!("Consolas"),
            None,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            FONT_SIZE,
            w!("en-us"),
        )?;
        format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        let sample = write.CreateTextLayout(&[u16::from(b'0'); 10], &format, 1000.0, 100.0)?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        sample.GetMetrics(&mut metrics)?;
        Ok(Fonts {
            format,
            width: metrics.width / 10.0,
            height: metrics.height.ceil(),
        })
    }
}

fn color(value: COLORREF) -> D2D1_COLOR_F {
    let part = |shift: u32| ((value.0 >> shift) & 0xFF) as f32 / 255.0;
    D2D1_COLOR_F {
        r: part(0),
        g: part(8),
        b: part(16),
        a: 1.0,
    }
}

impl State {
    fn size(hwnd: HWND) -> D2D_SIZE_U {
        let mut area = RECT::default();
        // SAFETY: measures a live window.
        let _ = unsafe { GetClientRect(hwnd, &mut area) };
        D2D_SIZE_U {
            width: area.right.max(1) as u32,
            height: area.bottom.max(1) as u32,
        }
    }

    fn target(&self, hwnd: HWND) -> Result<ID2D1HwndRenderTarget> {
        if let Some(target) = &*self.target.borrow() {
            return Ok(target.clone());
        }
        // SAFETY: a live window; the structures outlive the call.
        let target = unsafe {
            let dpi = GetDpiForWindow(hwnd).max(96) as f32;
            self.d2d.CreateHwndRenderTarget(
                &D2D1_RENDER_TARGET_PROPERTIES {
                    // The graphics driver would add 70 MB and 70 ms to the start.
                    // It paints faster; M1 decides once there is scrolling.
                    r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_IGNORE,
                    },
                    dpiX: dpi,
                    dpiY: dpi,
                    ..Default::default()
                },
                &D2D1_HWND_RENDER_TARGET_PROPERTIES {
                    hwnd,
                    pixelSize: Self::size(hwnd),
                    ..Default::default()
                },
            )?
        };
        self.target.replace(Some(target.clone()));
        Ok(target)
    }

    fn paint(&self, hwnd: HWND) {
        let started = Instant::now();
        let result = self.target(hwnd).and_then(|target| self.draw(&target));
        if let Err(error) = result {
            self.target.replace(None);
            metrics::log(format_args!("paint failed: {error}"));
            if error.code() == D2DERR_RECREATE_TARGET {
                // The graphics card was reset; the next paint starts afresh.
                // SAFETY: a live window of this thread.
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            }
            return;
        }
        if metrics::enabled() {
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            metrics::log(format_args!("paint ms={ms:.2}"));
        }
        let shown = self.shown.get();
        if self.told.replace(shown) != shown {
            // SAFETY: posts plain values to the live parent.
            unsafe {
                if let Ok(parent) = GetParent(hwnd) {
                    let _ = PostMessageW(Some(parent), WM_APP_PAINTED, WPARAM(shown), LPARAM(0));
                }
            }
        }
    }

    fn draw(&self, target: &ID2D1HwndRenderTarget) -> Result<()> {
        let palette = self.palette.get();
        // SAFETY: drawing calls between BeginDraw and EndDraw on the thread
        // of the target; everything passed outlives its call.
        unsafe {
            let text = target.CreateSolidColorBrush(&color(palette.text), None)?;
            let dim = target.CreateSolidColorBrush(&color(palette.dim), None)?;
            let size = target.GetSize();
            let write = |line: &str, x: f32, y: f32, brush| {
                let line: Vec<u16> = line.encode_utf16().collect();
                let area = D2D_RECT_F {
                    left: x,
                    top: y,
                    right: size.width.max(x),
                    bottom: y + self.fonts.height,
                };
                target.DrawText(
                    &line,
                    &self.fonts.format,
                    &area,
                    brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            };
            target.BeginDraw();
            target.Clear(Some(&color(palette.ground)));
            match &*self.content.borrow() {
                Content::Message(message) => write(message, MARGIN, MARGIN, &dim),
                Content::Bytes { len, first } => {
                    let digits = hex::offset_digits(*len);
                    let rows = ((size.height - MARGIN) / self.fonts.height).ceil().max(0.0);
                    let bytes_at = MARGIN + (digits + 2) as f32 * self.fonts.width;
                    let text_at = bytes_at + (hex::BYTES_WIDTH + 2) as f32 * self.fonts.width;
                    for (i, bytes) in first.chunks(ROW).take(rows as usize).enumerate() {
                        let row = hex::row((i * ROW) as u64, bytes, digits);
                        let y = MARGIN + i as f32 * self.fonts.height;
                        write(&row.offset, MARGIN, y, &dim);
                        write(&row.bytes, bytes_at, y, &text);
                        write(&row.text, text_at, y, &text);
                    }
                }
            }
            target.EndDraw(None, None)
        }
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
            WM_PAINT => {
                // First, so that a request to paint again is not lost.
                // SAFETY: a live window of this thread.
                let _ = unsafe { ValidateRect(Some(hwnd), None) };
                state.paint(hwnd);
                return LRESULT(0);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_SIZE => {
                let target = state.target.borrow().clone();
                if let Some(target) = target {
                    // SAFETY: the target of this live window.
                    if unsafe { target.Resize(&State::size(hwnd)) }.is_err() {
                        state.target.replace(None);
                    }
                }
                // SAFETY: a live window of this thread.
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => Viewport(hwnd).focus(),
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
