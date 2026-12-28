//! The colors of the two themes, as `0xRRGGBB`. The values are those of
//! Ferrum Navigator; section M7 of the plan says what each is for.

use std::sync::OnceLock;

use crate::ini::Item;
use crate::settings::Settings;
use crate::syntax::Kind;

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
    /// The line below bytes that are not saved.
    pub edited: u32,
    /// The box around bytes that are no text.
    pub invalid: u32,
    /// Icons of archives and disk images.
    pub icon_archive: u32,
    /// The other icons by type.
    pub icon_file: u32,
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
    edited: 0xC24E00,
    invalid: 0xB80000,
    icon_archive: 0xD29500,
    icon_file: 0x000000,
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
    edited: 0xFFA640,
    invalid: 0xFF7070,
    icon_archive: 0xE0B040,
    icon_file: 0xFFFFFF,
};

/// The colors of languages, on the ground of the editor. The values are those
/// that GitHub publishes for its two themes (`@primer/primitives`, MIT); only
/// the dark headings are lighter here. Atom's One Light is too weak on our
/// light ground.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Syntax {
    pub comment: u32,
    pub keyword: u32,
    pub string: u32,
    /// Numbers, constants and names of attributes.
    pub constant: u32,
    /// Functions, and sections of a settings file.
    pub entity: u32,
    pub tag: u32,
    /// Variables and keys.
    pub variable: u32,
    pub heading: u32,
    pub error: u32,
}

pub const LIGHT_SYNTAX: Syntax = Syntax {
    comment: 0x59636E,
    keyword: 0xCF222E,
    string: 0x0A3069,
    constant: 0x0550AE,
    entity: 0x6639BA,
    tag: 0x116329,
    variable: 0x953800,
    heading: 0x0550AE,
    error: 0x82071E,
};

pub const DARK_SYNTAX: Syntax = Syntax {
    comment: 0x9198A1,
    keyword: 0xFF7B72,
    string: 0xA5D6FF,
    constant: 0x79C0FF,
    entity: 0xD2A8FF,
    tag: 0x7EE787,
    variable: 0xFFA657,
    heading: 0x79C0FF,
    error: 0xF85149,
};

impl Colors {
    fn fields(&mut self) -> [(&'static str, &mut u32); 13] {
        [
            ("ground", &mut self.ground),
            ("text", &mut self.text),
            ("dim", &mut self.dim),
            ("bar", &mut self.bar),
            ("bar_text", &mut self.bar_text),
            ("line", &mut self.line),
            ("accent", &mut self.accent),
            ("selected", &mut self.selected),
            ("found", &mut self.found),
            ("edited", &mut self.edited),
            ("invalid", &mut self.invalid),
            ("icon_archive", &mut self.icon_archive),
            ("icon_file", &mut self.icon_file),
        ]
    }
}

impl Syntax {
    fn fields(&mut self) -> [(&'static str, &mut u32); 9] {
        [
            ("comment", &mut self.comment),
            ("keyword", &mut self.keyword),
            ("string", &mut self.string),
            ("constant", &mut self.constant),
            ("entity", &mut self.entity),
            ("tag", &mut self.tag),
            ("variable", &mut self.variable),
            ("heading", &mut self.heading),
            ("error", &mut self.error),
        ]
    }

    pub fn of(&self, kind: Kind) -> u32 {
        match kind {
            Kind::Comment => self.comment,
            Kind::Keyword => self.keyword,
            Kind::String => self.string,
            Kind::Constant => self.constant,
            Kind::Entity => self.entity,
            Kind::Tag => self.tag,
            Kind::Variable => self.variable,
            Kind::Heading => self.heading,
            Kind::Error => self.error,
        }
    }
}

/// The colors of a theme and those for languages, light and then dark.
pub type Themes = [(Colors, Syntax); 2];

const USUAL: Themes = [(LIGHT, LIGHT_SYNTAX), (DARK, DARK_SYNTAX)];
const NAMES: [&str; 2] = ["light", "dark"];

static NOW: OnceLock<Themes> = OnceLock::new();

/// Goes through all colors with their keys in `ox.ini`.
fn each(themes: &mut Themes, mut act: impl FnMut(&str, &mut u32)) {
    for (name, (colors, syntax)) in NAMES.iter().zip(themes) {
        for (field, value) in colors.fields().into_iter().chain(syntax.fields()) {
            act(&format!("{name}.{field}"), value);
        }
    }
}

/// The usual colors with those that the settings change.
pub fn read(settings: &Settings) -> Themes {
    let mut themes = USUAL;
    each(&mut themes, |key, value| {
        let own = settings.find(key).and_then(|text| {
            let digits = text.strip_prefix('#').filter(|digits| digits.len() == 6)?;
            u32::from_str_radix(digits, 16).ok()
        });
        *value = own.unwrap_or(*value);
    });
    themes
}

/// Before anything else, once.
pub fn set(themes: Themes) {
    let _ = NOW.set(themes);
}

pub fn get() -> &'static Themes {
    NOW.get_or_init(|| USUAL)
}

/// The lines for `ox.ini`.
pub fn items() -> Vec<Item> {
    let mut out = Vec::new();
    each(&mut USUAL.clone(), |key, value| {
        let light = key.starts_with(NAMES[0]);
        let section = if light { "Light theme" } else { "Dark theme" };
        out.push(Item::new(section, key, &format!("#{value:06X}"), ""));
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_color_can_be_changed() {
        let text = "dark.text=#123456\nlight.comment=red\nlight.text=#12345\n";
        let themes = read(&Settings::parse(text));
        assert_eq!(themes[1].0.text, 0x123456);
        assert_eq!(themes[0], USUAL[0]);
        assert_eq!(items().len(), 44);
    }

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
    fn languages_are_readable_in_both_themes() {
        for (s, ground) in [(LIGHT_SYNTAX, LIGHT.ground), (DARK_SYNTAX, DARK.ground)] {
            for color in [
                s.comment, s.keyword, s.string, s.constant, s.entity, s.tag, s.variable, s.heading,
                s.error,
            ] {
                let found = contrast(color, ground);
                assert!(found >= 4.5, "{color:06X} on {ground:06X}: {found:.2}");
            }
        }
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
