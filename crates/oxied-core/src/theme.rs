//! The colors of the two themes, as `0xRRGGBB`. The values are those of
//! Ferrum Navigator; section M7 of the plan says what each is for.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colors {
    /// Ground of the editor.
    pub ground: u32,
    pub text: u32,
    /// Offsets, line numbers and control characters.
    pub dim: u32,
    /// Ground of tabs, menu and status bar.
    pub bar: u32,
    pub bar_text: u32,
    /// Frames and separators.
    pub line: u32,
    /// The mark of the active tab, and the ground of a selection.
    pub accent: u32,
    pub selected: u32,
    /// The ground of a match, with text as on the accent.
    pub found: u32,
}

pub const LIGHT: Colors = Colors {
    ground: 0xECECEC,
    text: 0x000000,
    dim: 0x5C5C5C,
    bar: 0xDADADA,
    bar_text: 0x000000,
    line: 0xB0B0B0,
    accent: 0x00AAAA,
    selected: 0x000000,
    found: 0xEDD400,
};

pub const DARK: Colors = Colors {
    ground: 0x141718,
    text: 0xFFFFFF,
    dim: 0x909090,
    bar: 0x2A2F31,
    bar_text: 0xD8DCDE,
    line: 0x505258,
    accent: 0x008383,
    selected: 0x000000,
    found: 0xEDD400,
};

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(color: u32) -> f64 {
        let part = |shift: u32| {
            let c = f64::from((color >> shift) & 0xFF) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0)
    }

    fn contrast(a: u32, b: u32) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn text_is_readable_in_both_themes() {
        for colors in [LIGHT, DARK] {
            for (text, ground) in [
                (colors.text, colors.ground),
                (colors.dim, colors.ground),
                (colors.bar_text, colors.bar),
                (colors.selected, colors.accent),
                (colors.selected, colors.found),
            ] {
                assert!(contrast(text, ground) >= 4.5, "{text:06X} on {ground:06X}");
            }
        }
    }
}
