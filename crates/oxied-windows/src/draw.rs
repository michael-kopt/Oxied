//! Text for the views: how it is measured, drawn and hit by the mouse. Plain
//! ASCII goes to the font directly, which is several times as fast as laying
//! it out; everything else is laid out by DirectWrite.

use std::cell::{Cell, RefCell};
use std::mem::ManuallyDrop;
use std::ops::Range;

use oxied_core::rows;
use oxied_core::syntax::{Kind, Span};
use windows::Win32::Foundation::{COLORREF, E_FAIL};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, ID2D1RenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_METRICS, DWRITE_FONT_STRETCH_NORMAL,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_GLYPH_METRICS, DWRITE_GLYPH_RUN,
    DWRITE_HIT_TEST_METRICS, DWRITE_LINE_SPACING_METHOD_UNIFORM, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_TEXT_RANGE, DWRITE_WORD_WRAPPING_NO_WRAP, DWriteCreateFactory, IDWriteFactory,
    IDWriteFont1, IDWriteFontFace, IDWriteTextFormat, IDWriteTextLayout,
};
use windows::core::{BOOL, HSTRING, Interface, Result, w};
use windows_numerics::Vector2;

use crate::palette::Palette;

thread_local! {
    /// The name of the font, and its size in units of 1/96 inch.
    static FONT: RefCell<(HSTRING, f32)> =
        RefCell::new((HSTRING::from("Consolas"), 10.0 * 96.0 / 72.0));
}

/// The font for all [`Fonts`] that are made from now on, with its size in
/// points.
pub fn set_font(name: &str, size: u32) {
    FONT.set((HSTRING::from(name), size as f32 * 96.0 / 72.0));
}

/// The installed fonts whose characters are all equally wide, by name.
pub fn fixed_fonts() -> Vec<String> {
    let mut names = installed().unwrap_or_default();
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup();
    names
}

fn installed() -> Result<Vec<String>> {
    let mut names = Vec::new();
    // SAFETY: asks DirectWrite about its fonts; every name is read into a
    // buffer with room for its closing zero.
    unsafe {
        let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let mut found = None;
        write.GetSystemFontCollection(&mut found, false)?;
        let fonts = found.ok_or(E_FAIL)?;
        for index in 0..fonts.GetFontFamilyCount() {
            let name = || -> Result<Option<String>> {
                let family = fonts.GetFontFamily(index)?;
                let font = family.GetFirstMatchingFont(
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                )?;
                let fixed = font.cast::<IDWriteFont1>()?.IsMonospacedFont().as_bool();
                if !fixed || font.IsSymbolFont().as_bool() {
                    return Ok(None);
                }
                let all = family.GetFamilyNames()?;
                let (mut place, mut exists) = (0, BOOL(0));
                all.FindLocaleName(w!("en-us"), &mut place, &mut exists)?;
                let place = if exists.as_bool() { place } else { 0 };
                let mut name = vec![0; all.GetStringLength(place)? as usize + 1];
                all.GetString(place, &mut name)?;
                name.pop();
                Ok(Some(String::from_utf16_lossy(&name)))
            };
            // One that is broken is left out.
            names.extend(name().ok().flatten());
        }
    }
    Ok(names)
}

pub struct Fonts {
    write: IDWriteFactory,
    format: IDWriteTextFormat,
    face: IDWriteFontFace,
    /// The glyph of each ASCII character.
    glyphs: [u16; 128],
    /// Of one character.
    pub width: f32,
    /// Of a row: whole pixels, so that rows can be moved on screen.
    pub height: Cell<f32>,
    natural: f32,
    baseline: f32,
    size: f32,
}

/// The visible part of a row of text.
pub struct Line {
    /// The first character of the row that is in it, and where it is.
    first: usize,
    x: f32,
    text: String,
    layout: Option<IDWriteTextLayout>,
    width: f32,
}

pub struct Brushes {
    pub text: ID2D1SolidColorBrush,
    pub dim: ID2D1SolidColorBrush,
    pub accent: ID2D1SolidColorBrush,
    pub selected: ID2D1SolidColorBrush,
    pub found: ID2D1SolidColorBrush,
    pub found_text: ID2D1SolidColorBrush,
    pub edited: ID2D1SolidColorBrush,
    pub invalid: ID2D1SolidColorBrush,
    parts: Vec<ID2D1SolidColorBrush>,
}

pub fn color(value: COLORREF) -> D2D1_COLOR_F {
    let part = |shift: u32| ((value.0 >> shift) & 0xFF) as f32 / 255.0;
    D2D1_COLOR_F {
        r: part(0),
        g: part(8),
        b: part(16),
        a: 1.0,
    }
}

/// Characters on another ground: selected, or a match of a search.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub cells: Range<usize>,
    pub found: bool,
}

impl Mark {
    pub fn selected(cells: Range<usize>) -> Self {
        Self {
            cells,
            found: false,
        }
    }

    /// In order and without overlaps; what is selected covers matches.
    pub fn arrange(selected: Vec<Range<usize>>, found: Vec<Range<usize>>) -> Vec<Self> {
        let mut selected: Vec<_> = selected.into_iter().filter(|r| !r.is_empty()).collect();
        selected.sort_by_key(|range| range.start);
        let mut marks: Vec<Self> = Vec::new();
        for range in found {
            let mut at = range.start;
            let near = |s: &&Range<usize>| s.end > range.start && s.start < range.end;
            for over in selected.iter().filter(near) {
                if over.start > at {
                    marks.push(Self {
                        cells: at..over.start,
                        found: true,
                    });
                }
                at = at.max(over.end);
            }
            if at < range.end {
                marks.push(Self {
                    cells: at..range.end,
                    found: true,
                });
            }
        }
        marks.extend(selected.into_iter().map(Self::selected));
        marks.sort_by_key(|mark| mark.cells.start);
        marks
    }
}

impl Brushes {
    pub fn new(target: &ID2D1RenderTarget, palette: &Palette) -> Result<Self> {
        // SAFETY: the color outlives the call.
        let brush = |value| unsafe { target.CreateSolidColorBrush(&color(value), None) };
        Ok(Self {
            text: brush(palette.text)?,
            dim: brush(palette.dim)?,
            accent: brush(palette.accent)?,
            selected: brush(palette.selected)?,
            found: brush(palette.found)?,
            found_text: brush(palette.found_text)?,
            edited: brush(palette.edited)?,
            invalid: brush(palette.invalid)?,
            parts: Kind::ALL
                .into_iter()
                .map(|kind| brush(palette.part(kind)))
                .collect::<Result<_>>()?,
        })
    }
}

impl Fonts {
    pub fn new() -> Result<Self> {
        // SAFETY: static names; every array has the length that is stated.
        unsafe {
            let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mut found = None;
            write.GetSystemFontCollection(&mut found, false)?;
            let fonts = found.ok_or(E_FAIL)?;
            let (mut index, mut exists) = (0, BOOL(0));
            let (mut name, size) = FONT.with_borrow(Clone::clone);
            fonts.FindFamilyName(&name, &mut index, &mut exists)?;
            if !exists.as_bool() {
                name = HSTRING::from("Consolas");
                fonts.FindFamilyName(&name, &mut index, &mut exists)?;
            }
            // Without Consolas the first font stands in; Windows has it.
            let font = fonts.GetFontFamily(index)?.GetFirstMatchingFont(
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
            )?;
            let face = font.CreateFontFace()?;
            let points: Vec<u32> = (0..128).collect();
            let mut glyphs = [0; 128];
            face.GetGlyphIndices(points.as_ptr(), 128, glyphs.as_mut_ptr())?;
            let mut metrics = DWRITE_FONT_METRICS::default();
            face.GetMetrics(&mut metrics);
            let mut zero = DWRITE_GLYPH_METRICS::default();
            face.GetDesignGlyphMetrics(&glyphs[usize::from(b'0')], 1, &mut zero, false)?;
            let scale = size / f32::from(metrics.designUnitsPerEm);
            let (up, down) = (f32::from(metrics.ascent), f32::from(metrics.descent));
            let height = ((up + down + f32::from(metrics.lineGap)) * scale).ceil();
            let baseline = (up * scale).round();
            let format = write.CreateTextFormat(
                &name,
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-us"),
            )?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            // Fonts that stand in for missing characters may be taller.
            format.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, height, baseline)?;
            Ok(Self {
                write,
                format,
                face,
                glyphs,
                width: zero.advanceWidth as f32 * scale,
                height: Cell::new(height),
                natural: height,
                baseline,
                size,
            })
        }
    }

    /// Fits the height of a row to the resolution: `scale` is that of a pixel.
    pub fn snap(&self, scale: f32) {
        self.height.set((self.natural / scale).ceil() * scale);
    }

    /// The part of a row that shows when `left` columns are scrolled out.
    pub fn line(&self, text: &str, left: usize, columns: usize) -> Line {
        let (mut first, mut column) = (0, 0);
        let mut chars = text.char_indices();
        let mut from = text.len();
        for (at, c) in chars.by_ref() {
            let next = column + rows::width(c);
            if next > left {
                from = at;
                break;
            }
            (first, column) = (first + 1, next);
        }
        let start = column;
        let mut to = from;
        for (at, c) in text[from..].char_indices() {
            if column > left + columns {
                break;
            }
            column += rows::width(c);
            to = from + at + c.len_utf8();
        }
        let text = text[from..to].to_string();
        let x = (start as f32 - left as f32) * self.width;
        let layout = if text.bytes().all(|b| matches!(b, 0x20..=0x7E)) {
            None
        } else {
            let wide: Vec<u16> = text.encode_utf16().collect();
            // SAFETY: the text is copied.
            unsafe {
                self.write
                    .CreateTextLayout(&wide, &self.format, 1.0e6, self.height.get())
            }
            .ok()
        };
        Line {
            first,
            x,
            text,
            layout,
            width: self.width,
        }
    }
}

impl Line {
    /// Where the character with this index in the row starts.
    pub fn x(&self, cell: usize) -> f32 {
        let inside = cell.saturating_sub(self.first);
        if cell < self.first {
            return self.x - (self.first - cell) as f32 * self.width;
        }
        let Some(layout) = &self.layout else {
            return self.x + inside as f32 * self.width;
        };
        let before: usize = self.text.chars().take(inside).map(char::len_utf16).sum();
        let (mut x, mut y) = (0.0, 0.0);
        let mut hit = DWRITE_HIT_TEST_METRICS::default();
        // SAFETY: out-parameters that outlive the call.
        let _ =
            unsafe { layout.HitTestTextPosition(before as u32, false, &mut x, &mut y, &mut hit) };
        self.x + x
    }

    /// The character boundary nearest to `x`.
    pub fn cell(&self, x: f32) -> usize {
        let x = x - self.x;
        let count = self.text.chars().count();
        let Some(layout) = &self.layout else {
            let inside = (x / self.width).round().max(0.0) as usize;
            return self.first + inside.min(count);
        };
        let (mut after, mut inside) = (BOOL(0), BOOL(0));
        let mut hit = DWRITE_HIT_TEST_METRICS::default();
        // SAFETY: out-parameters that outlive the call.
        let _ = unsafe { layout.HitTestPoint(x, 0.0, &mut after, &mut inside, &mut hit) };
        let units = hit.textPosition + if after.as_bool() { hit.length } else { 0 };
        let mut at = 0;
        let before = self.text.chars().take_while(|c| {
            at += c.len_utf16() as u32;
            at <= units
        });
        self.first + before.count()
    }

    /// Draws it at `(x, y)`, with the grounds of the marks, which are in order
    /// and do not overlap. So are the colors, which show where no mark is.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        target: &ID2D1RenderTarget,
        fonts: &Fonts,
        brushes: &Brushes,
        ink: &ID2D1SolidColorBrush,
        (x, y): (f32, f32),
        marks: &[Mark],
        colors: &[Span],
    ) {
        let count = self.text.chars().count();
        let inside = |cell: usize| cell.saturating_sub(self.first).min(count);
        let marks = marks.iter().filter_map(|mark| {
            let (from, to) = (inside(mark.cells.start), inside(mark.cells.end));
            let brushes = if mark.found {
                (&brushes.found, &brushes.found_text)
            } else {
                (&brushes.accent, &brushes.selected)
            };
            (from < to).then_some((from, to, brushes))
        });
        let marks: Vec<_> = marks.collect();
        for &(from, to, (ground, _)) in &marks {
            let area = D2D_RECT_F {
                left: x + self.x(self.first + from),
                top: y,
                right: x + self.x(self.first + to),
                bottom: y + fonts.height.get(),
            };
            // SAFETY: between BeginDraw and EndDraw; the area outlives it.
            unsafe { target.FillRectangle(&area, ground) };
            if std::ptr::eq(ground, &brushes.found) {
                // A match has a frame, too, not only a color.
                let frame = D2D_RECT_F {
                    left: area.left + 0.5,
                    top: area.top + 0.5,
                    right: area.right - 0.5,
                    bottom: area.bottom - 0.5,
                };
                // SAFETY: as above.
                unsafe { target.DrawRectangle(&frame, &brushes.dim, 1.0, None) };
            }
        }
        let colors = colors.iter().filter_map(|(cells, kind)| {
            let (from, to) = (inside(cells.start), inside(cells.end));
            (from < to).then(|| (from, to, &brushes.parts[*kind as usize]))
        });
        let colors: Vec<_> = colors.collect();
        let Some(layout) = &self.layout else {
            let bytes = self.text.as_bytes();
            let draw = |start: usize, end: usize, ink: &ID2D1SolidColorBrush| {
                let at = x + self.x + start as f32 * self.width;
                self.glyphs(target, fonts, &bytes[start..end], (at, y), ink);
            };
            let mut next = 0;
            let mut colored = |mut done: usize, end: usize| {
                while let Some(&(from, to, brush)) = colors.get(next) {
                    if from >= end {
                        break;
                    }
                    if from > done {
                        draw(done, from, ink);
                    }
                    let (from, stop) = (from.max(done), to.min(end));
                    if from < stop {
                        draw(from, stop, brush);
                    }
                    done = done.max(stop);
                    if to > end {
                        break;
                    }
                    next += 1;
                }
                draw(done, end.max(done), ink);
            };
            let mut done = 0;
            for &(from, to, (_, text)) in &marks {
                colored(done, from);
                draw(from, to, text);
                done = to;
            }
            colored(done, count);
            return;
        };
        let units = |cells: usize| -> u32 {
            let units = self.text.chars().take(cells).map(char::len_utf16);
            units.sum::<usize>() as u32
        };
        // SAFETY: as above; the layout keeps the brushes alive.
        unsafe {
            for &(from, to, brush) in &colors {
                let range = DWRITE_TEXT_RANGE {
                    startPosition: units(from),
                    length: units(to) - units(from),
                };
                let _ = layout.SetDrawingEffect(brush, range);
            }
            for &(from, to, (_, text)) in &marks {
                let range = DWRITE_TEXT_RANGE {
                    startPosition: units(from),
                    length: units(to) - units(from),
                };
                let _ = layout.SetDrawingEffect(text, range);
            }
            let origin = Vector2 { x: x + self.x, y };
            let options = D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;
            target.DrawTextLayout(origin, layout, ink, options);
        }
    }

    fn glyphs(
        &self,
        target: &ID2D1RenderTarget,
        fonts: &Fonts,
        bytes: &[u8],
        (x, y): (f32, f32),
        ink: &ID2D1SolidColorBrush,
    ) {
        if bytes.iter().all(|&b| b == b' ') {
            return;
        }
        let indices: Vec<u16> = bytes
            .iter()
            .map(|&b| fonts.glyphs[usize::from(b)])
            .collect();
        let advances = vec![fonts.width; bytes.len()];
        let mut run = DWRITE_GLYPH_RUN {
            fontFace: ManuallyDrop::new(Some(fonts.face.clone())),
            fontEmSize: fonts.size,
            glyphCount: indices.len() as u32,
            glyphIndices: indices.as_ptr(),
            glyphAdvances: advances.as_ptr(),
            ..Default::default()
        };
        let origin = Vector2 {
            x,
            y: y + fonts.baseline,
        };
        // SAFETY: between BeginDraw and EndDraw; the arrays have the stated
        // length and outlive the call. The font face is released once.
        unsafe {
            target.DrawGlyphRun(origin, &run, ink, DWRITE_MEASURING_MODE_NATURAL);
            ManuallyDrop::drop(&mut run.fontFace);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_selected_covers_matches() {
        let marks = Mark::arrange(vec![8..9, 2..4, 5..5], vec![1..6, 8..9]);
        let marks: Vec<_> = marks.into_iter().map(|m| (m.cells, m.found)).collect();
        assert_eq!(
            marks,
            [(1..2, true), (2..4, false), (4..6, true), (8..9, false)]
        );
    }

    #[test]
    fn only_fonts_of_one_width_are_offered() {
        let fonts = fixed_fonts();
        for (name, there) in [
            ("Consolas", true),
            ("Courier New", true),
            ("Segoe UI", false),
        ] {
            assert_eq!(
                fonts.iter().any(|font| font == name),
                there,
                "{name}: {fonts:?}"
            );
        }
    }
}
