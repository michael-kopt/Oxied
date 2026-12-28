//! The colors in use: Light or Dark as Windows is set, or those of a
//! contrast theme.

use std::ffi::c_void;

use oxied_core::settings::Theme;
use oxied_core::syntax::Kind as Part;
use oxied_core::theme::{self, Colors, Syntax};
use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, COLOR_BTNTEXT, COLOR_GRAYTEXT, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT,
    COLOR_WINDOW, COLOR_WINDOWTEXT, GetSysColor, SYS_COLOR_INDEX,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::{BOOL, w};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Light,
    Dark,
    Contrast,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    kind: Kind,
    pub ground: COLORREF,
    pub text: COLORREF,
    pub dim: COLORREF,
    pub bar: COLORREF,
    pub bar_text: COLORREF,
    pub line: COLORREF,
    pub accent: COLORREF,
    /// Text on the accent, for a selection.
    pub selected: COLORREF,
    /// The ground of a match, and the text on it.
    pub found: COLORREF,
    pub found_text: COLORREF,
    pub edited: COLORREF,
    pub invalid: COLORREF,
    pub icon_archive: COLORREF,
    pub icon_file: COLORREF,
    /// Not with a contrast theme.
    syntax: Option<&'static Syntax>,
}

impl Palette {
    /// What the user chose, or else what Windows is set to now. A contrast
    /// theme always counts.
    pub fn current(theme: Theme) -> Self {
        if high_contrast() {
            Self {
                kind: Kind::Contrast,
                ground: system(COLOR_WINDOW),
                text: system(COLOR_WINDOWTEXT),
                dim: system(COLOR_GRAYTEXT),
                bar: system(COLOR_BTNFACE),
                bar_text: system(COLOR_BTNTEXT),
                line: system(COLOR_BTNTEXT),
                accent: system(COLOR_HIGHLIGHT),
                selected: system(COLOR_HIGHLIGHTTEXT),
                found: system(COLOR_WINDOWTEXT),
                found_text: system(COLOR_WINDOW),
                edited: system(COLOR_WINDOWTEXT),
                invalid: system(COLOR_WINDOWTEXT),
                icon_archive: system(COLOR_BTNTEXT),
                icon_file: system(COLOR_BTNTEXT),
                syntax: None,
            }
        } else if theme == Theme::Dark || theme == Theme::System && windows_is_dark() {
            {
                let (colors, syntax) = &theme::get()[1];
                Self::from_colors(Kind::Dark, colors, syntax)
            }
        } else {
            {
                let (colors, syntax) = &theme::get()[0];
                Self::from_colors(Kind::Light, colors, syntax)
            }
        }
    }

    fn from_colors(kind: Kind, colors: &Colors, syntax: &'static Syntax) -> Self {
        Self {
            kind,
            ground: from_rgb(colors.ground),
            text: from_rgb(colors.text),
            dim: from_rgb(colors.dim),
            bar: from_rgb(colors.bar),
            bar_text: from_rgb(colors.bar_text),
            line: from_rgb(colors.line),
            accent: from_rgb(colors.accent),
            selected: from_rgb(colors.selected),
            found: from_rgb(colors.found),
            found_text: from_rgb(colors.selected),
            edited: from_rgb(colors.edited),
            invalid: from_rgb(colors.invalid),
            icon_archive: from_rgb(colors.icon_archive),
            icon_file: from_rgb(colors.icon_file),
            syntax: Some(syntax),
        }
    }

    /// The color of a part of a text in a language.
    pub fn part(&self, part: Part) -> COLORREF {
        self.syntax.map_or(self.text, |all| from_rgb(all.of(part)))
    }

    pub fn is_dark(&self) -> bool {
        self.kind == Kind::Dark
    }

    /// With a contrast theme the controls stay as Windows draws them.
    pub fn is_contrast(&self) -> bool {
        self.kind == Kind::Contrast
    }

    /// For the menus that drop down.
    pub fn popups(&self) -> Option<bool> {
        (!self.is_contrast()).then(|| self.is_dark())
    }
}

/// `0xRRGGBB` as Windows has it, with red and blue exchanged.
fn from_rgb(value: u32) -> COLORREF {
    COLORREF((value >> 16) & 0xFF | value & 0xFF00 | (value & 0xFF) << 16)
}

fn system(index: SYS_COLOR_INDEX) -> COLORREF {
    // SAFETY: reads a system color; no preconditions.
    COLORREF(unsafe { GetSysColor(index) })
}

fn high_contrast() -> bool {
    let mut contrast = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    // SAFETY: `contrast` is a correctly sized out-parameter.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            Some((&raw mut contrast).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    read.is_ok() && contrast.dwFlags.0 & HCF_HIGHCONTRASTON.0 != 0
}

/// Settings > Personalization > Colors > the mode for apps.
fn windows_is_dark() -> bool {
    let mut light = 1u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: reads one DWORD into a buffer of that size.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut light).cast::<c_void>()),
            Some(&raw mut size),
        )
    };
    read.is_ok() && light == 0
}

/// Makes the title bar of a top-level window dark or light.
pub fn frame(hwnd: HWND, dark: bool) {
    let value = BOOL::from(dark);
    // SAFETY: passes a BOOL and its size for a live window. A failure leaves
    // the frame as it is.
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const value).cast::<c_void>(),
            size_of::<BOOL>() as u32,
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn red_and_blue_change_places() {
        assert_eq!(from_rgb(0x123456), COLORREF(0x563412));
    }
}
