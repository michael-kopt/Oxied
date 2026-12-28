//! Icons by type, drawn from an embedded part of the icon font Phosphor Fill
//! (MIT, see `assets/PHOSPHOR-LICENSE.txt`), so they are sharp on every
//! display and need no call to the shell. Taken over from Ferrum Navigator.

use oxied_core::icon_kind::IconKind;
use windows::Win32::Foundation::{COLORREF, HANDLE};
use windows::Win32::Graphics::Gdi::{
    ANTIALIASED_QUALITY, AddFontMemResourceEx, BI_RGB, BITMAPINFO, BITMAPINFOHEADER,
    CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection, CreateFontW, DEFAULT_CHARSET,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, FW_NORMAL, GdiFlush, HBITMAP, HDC, HFONT,
    OUT_TT_ONLY_PRECIS, SelectObject, SetBkMode, SetTextColor, TRANSPARENT, TextOutW,
};
use windows::Win32::UI::Controls::{HIMAGELIST, ILC_COLOR32, ImageList_Add, ImageList_Create};
use windows::core::HSTRING;

use crate::palette::Palette;

/// The subset font, embedded in the executable.
pub const FONT: &[u8] = include_bytes!("../assets/phosphor-fill-subset.ttf");
/// Its family name.
pub const FAMILY: &str = "Phosphor-Fill";

/// The glyph of each kind.
pub fn glyph(kind: IconKind) -> char {
    match kind {
        IconKind::File => '\u{e230}',         // file
        IconKind::Text => '\u{e23a}',         // file-text
        IconKind::Document => '\u{eb1e}',     // file-doc
        IconKind::Pdf => '\u{e702}',          // file-pdf
        IconKind::Spreadsheet => '\u{eb22}',  // file-xls
        IconKind::Presentation => '\u{eb20}', // file-ppt
        IconKind::Image => '\u{ea24}',        // file-image
        IconKind::Audio => '\u{ea20}',        // file-audio
        IconKind::Video => '\u{ea22}',        // file-video
        IconKind::Archive => '\u{e958}',      // file-zip
        IconKind::Code => '\u{e914}',         // file-code
        IconKind::Script => '\u{eae8}',       // terminal-window
        IconKind::Executable => '\u{e5da}',   // app-window
        IconKind::Library => '\u{e272}',      // gear-six
        IconKind::Config => '\u{eb33}',       // file-ini
        IconKind::DiskImage => '\u{e564}',    // disc
        IconKind::Package => '\u{e390}',      // package
        IconKind::Database => '\u{e1de}',     // database
        IconKind::Certificate => '\u{e766}',  // certificate
        IconKind::Font => '\u{e6ee}',         // text-aa
        IconKind::Ebook => '\u{e0e6}',        // book-open
        IconKind::Email => '\u{e218}',        // envelope-simple
        IconKind::Model3d => '\u{e1da}',      // cube
        IconKind::Temporary => '\u{e704}',    // file-dashed
    }
}

/// Registers the embedded font for this process only. Call once; the font
/// stays registered until the process exits.
pub fn register_font() -> Option<HANDLE> {
    let mut count = 0u32;
    // SAFETY: FONT is a static byte slice; `count` is a valid out-parameter.
    let handle = unsafe {
        AddFontMemResourceEx(
            FONT.as_ptr().cast(),
            FONT.len() as u32,
            None,
            &raw mut count,
        )
    };
    (!handle.is_invalid() && count > 0).then_some(handle)
}

/// A list with an image of each kind, in their order, for icons of `size`
/// pixels. The caller destroys it.
pub fn build_image_list(size: i32, palette: &Palette) -> Option<HIMAGELIST> {
    let mut painter = Painter::new(size)?;
    let count = IconKind::ALL.len() as i32;
    // SAFETY: creates an image list, which goes to the caller.
    let list = unsafe { ImageList_Create(size, size, ILC_COLOR32, count, 16) };
    if list.is_invalid() {
        return None;
    }
    for kind in IconKind::ALL {
        let color = rgb(match kind {
            IconKind::Archive | IconKind::DiskImage => palette.icon_archive,
            _ => palette.icon_file,
        });
        let ink = painter.coverage(glyph(kind), size, 0, 0);
        let pixels: Vec<u32> = ink
            .iter()
            .map(|&i| premultiplied(color, u32::from(i)))
            .collect();
        painter.add(list, &pixels);
    }
    Some(list)
}

/// 0xRRGGBB.
fn rgb(COLORREF(bgr): COLORREF) -> u32 {
    ((bgr & 0xFF) << 16) | (bgr & 0xFF00) | ((bgr >> 16) & 0xFF)
}

/// Renders glyphs into a 32-bit DIB to measure their coverage, and hands
/// finished pixels to an image list.
struct Painter {
    dc: HDC,
    bitmap: HBITMAP,
    bits: *mut u32,
    size: i32,
    fonts: Vec<(i32, HFONT)>,
}

impl Painter {
    fn new(size: i32) -> Option<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        // SAFETY: a memory DC and a DIB section owned by the painter; `bits`
        // receives the pixel pointer, valid while the bitmap lives.
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return None;
            }
            let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                let _ = DeleteDC(dc);
                return None;
            };
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(0x00FF_FFFF));
            Some(Self {
                dc,
                bitmap,
                bits: bits.cast(),
                size,
                fonts: Vec::new(),
            })
        }
    }

    fn font(&mut self, em: i32) -> HFONT {
        if let Some(&(_, font)) = self.fonts.iter().find(|(size, _)| *size == em) {
            return font;
        }
        // SAFETY: creates a font from the registered private family. Gray
        // antialiasing gives one coverage value per pixel.
        let font = unsafe {
            CreateFontW(
                -em,
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_TT_ONLY_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                0,
                &HSTRING::from(FAMILY),
            )
        };
        self.fonts.push((em, font));
        font
    }

    fn pixels(&mut self) -> &mut [u32] {
        let len = (self.size * self.size) as usize;
        // SAFETY: the DIB section holds `size * size` 32-bit pixels and lives
        // as long as `self`; GDI is flushed before the pixels are touched.
        unsafe { std::slice::from_raw_parts_mut(self.bits, len) }
    }

    /// Coverage (0–255) of `ch` drawn with an em of `em` pixels at
    /// (`x`, `y`), one value per pixel of the image.
    fn coverage(&mut self, ch: char, em: i32, x: i32, y: i32) -> Vec<u8> {
        self.pixels().fill(0);
        let font = self.font(em);
        let mut unit = [0u16; 2];
        let text = ch.encode_utf16(&mut unit);
        // SAFETY: draws into our own DC and bitmap, then restores the DC.
        unsafe {
            let old_bitmap = SelectObject(self.dc, self.bitmap.into());
            let old_font = SelectObject(self.dc, font.into());
            let _ = TextOutW(self.dc, x, y, text);
            SelectObject(self.dc, old_font);
            SelectObject(self.dc, old_bitmap);
            let _ = GdiFlush();
        }
        // White text on black: any channel is the coverage.
        self.pixels().iter().map(|&p| (p & 0xFF) as u8).collect()
    }

    /// Appends premultiplied BGRA `pixels` to `list`; returns the index.
    fn add(&mut self, list: HIMAGELIST, pixels: &[u32]) -> i32 {
        self.pixels().copy_from_slice(pixels);
        // SAFETY: GDI has no pending work on the bitmap, and it is not
        // selected into the DC, so the list can copy it.
        unsafe { ImageList_Add(list, self.bitmap, None) }
    }
}

impl Drop for Painter {
    fn drop(&mut self) {
        // SAFETY: the painter created these objects and nothing selects them.
        unsafe {
            for &(_, font) in &self.fonts {
                let _ = DeleteObject(font.into());
            }
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

/// A BGRA pixel of `rgb` at `alpha`, premultiplied as alpha blending expects.
fn premultiplied(rgb: u32, alpha: u32) -> u32 {
    let scale = |shift: u32| ((((rgb >> shift) & 0xFF) * alpha + 127) / 255) << shift;
    (alpha << 24) | scale(16) | scale(8) | scale(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_a_glyph_of_its_own() {
        assert!(register_font().is_some());
        let mut painter = Painter::new(16).expect("painter");
        let mut seen = std::collections::HashSet::new();
        for kind in IconKind::ALL {
            assert!(seen.insert(glyph(kind)), "{kind:?}");
            let ink = painter.coverage(glyph(kind), 16, 0, 0);
            let ink: u32 = ink.iter().map(|&c| u32::from(c)).sum();
            assert!(ink > 255 * 10, "{kind:?} drew almost nothing");
        }
    }

    #[test]
    fn colors_are_scaled_by_alpha() {
        assert_eq!(premultiplied(0xFF8000, 255), 0xFFFF_8000);
        assert_eq!(premultiplied(0xFF8000, 0), 0);
        assert_eq!(premultiplied(0xFF8000, 128), 0x8080_4000);
    }
}
