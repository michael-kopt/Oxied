//! The window for the settings that are changed most often. Everything else
//! is only in `ox.ini`.

use oxied_core::encoding::Encoding;
use oxied_core::settings::{TABS as STOPS, Theme};
use windows::Win32::UI::WindowsAndMessaging::{IDCANCEL, IDOK};

use super::*;
use crate::dialog::{Kind, MESSAGE, Value, control};

const THEMES: u16 = 100;
const TAB: u16 = 110;
const SPACES: u16 = 111;
const FINAL: u16 = 112;
const ANSI: u16 = 113;
const FONT: u16 = 114;
const SIZE: u16 = 115;
const RELOADS: u16 = 120;
const KEEPS: u16 = 121;
const CLIPS: u16 = 122;
const LISTED: u16 = 123;
const PORTABLE: u16 = 124;

/// The page that this names, if it is one for ANSI. Empty is that of Windows.
fn page(text: &str) -> std::result::Result<Option<u32>, String> {
    if text.is_empty() {
        return Ok(None);
    }
    let page = text.parse().ok();
    let known = page.and_then(Encoding::of_page);
    match known.filter(|encoding| !encoding.is_unicode()) {
        Some(encoding) => Ok(Some(encoding.page())),
        None => Err("There is no such code page for ANSI, like 1252".into()),
    }
}

fn number(
    text: &str,
    range: std::ops::RangeInclusive<usize>,
    what: &str,
) -> std::result::Result<usize, String> {
    let number = text.parse().ok().filter(|number| range.contains(number));
    let (low, high) = (range.start(), range.end());
    number.ok_or_else(|| format!("{what} is a number from {low} to {high}"))
}

fn test(values: &[(u16, Value)]) -> std::result::Result<(), String> {
    let text = |id| {
        let found = values.iter().find(|(i, _)| *i == id);
        found.map_or("", |(_, value)| value.text())
    };
    number(text(TAB), STOPS, "The tab width")?;
    number(text(SIZE), 5..=72, "The size of the font")?;
    page(text(ANSI))?;
    if text(FONT).is_empty() {
        return Err("The font needs a name".into());
    }
    Ok(())
}

impl App {
    pub(super) fn options(&self) {
        let exe = std::env::current_exe().ok();
        let listed = exe.as_deref().is_some_and(explorer::listed);
        let portable = files::portable();
        let old = self.settings.borrow().clone();
        let on = Value::On;
        let mut values = vec![
            (THEMES, on(old.theme == Theme::System)),
            (THEMES + 1, on(old.theme == Theme::Light)),
            (THEMES + 2, on(old.theme == Theme::Dark)),
            (TAB, Value::Text(old.tab.to_string())),
            (SPACES, on(old.tab_spaces)),
            (FINAL, on(old.final_newline)),
            (
                ANSI,
                Value::Text(old.ansi.map(|page| page.to_string()).unwrap_or_default()),
            ),
            (FONT, Value::Text(old.font.clone())),
            (SIZE, Value::Text(old.font_size.to_string())),
            (RELOADS, on(old.auto_reload)),
            (KEEPS, on(old.session)),
            (CLIPS, on(old.history)),
            (LISTED, on(listed)),
            (PORTABLE, on(portable)),
        ];
        let label = |place, text| control(Kind::Label, 0, place, text);
        let check = |id, y, text| control(Kind::Check, id, [8, y, 304, 11], text);
        let controls = [
            label([8, 9, 60, 10], "Theme:"),
            control(Kind::FirstRadio, THEMES, [70, 8, 64, 11], "As &Windows"),
            control(Kind::Radio, THEMES + 1, [138, 8, 44, 11], "&Light"),
            control(Kind::Radio, THEMES + 2, [186, 8, 44, 11], "&Dark"),
            label([8, 28, 60, 10], "&Font:"),
            control(Kind::Edit, FONT, [70, 26, 112, 13], ""),
            label([190, 28, 24, 10], "Si&ze:"),
            control(Kind::Edit, SIZE, [216, 26, 26, 13], ""),
            label([248, 28, 68, 10], "(next start)"),
            label([8, 46, 60, 10], "&Tab width:"),
            control(Kind::Edit, TAB, [70, 44, 26, 13], ""),
            label([8, 64, 60, 10], "&ANSI code page:"),
            control(Kind::Edit, ANSI, [70, 62, 40, 13], ""),
            label([116, 64, 196, 10], "Empty for that of Windows"),
            check(SPACES, 82, "Indent with &spaces"),
            check(FINAL, 96, "&End with a line break when saving"),
            check(RELOADS, 110, "&Reload files that other programs changed"),
            check(
                KEEPS,
                124,
                "&Keep tabs and unsaved changes for the next start",
            ),
            check(
                CLIPS,
                138,
                "Keep clipboard &history (see Edit > Clipboard History)",
            ),
            check(LISTED, 152, "Show Oxied in \"&Open with\" of Explorer"),
            check(
                PORTABLE,
                166,
                "&Portable: keep settings and unsaved changes beside ox.exe",
            ),
            control(Kind::Label, MESSAGE, [8, 184, 304, 10], ""),
            control(Kind::Default, IDOK.0 as u16, [206, 198, 50, 14], "OK"),
            control(
                Kind::Button,
                IDCANCEL.0 as u16,
                [262, 198, 50, 14],
                "Cancel",
            ),
        ];
        let size = [320, 218];
        if !dialog::ask(self.hwnd, "Settings", size, &controls, &mut values, &test) {
            return;
        }
        let get = |id| {
            let found = values.iter().find(|(i, _)| *i == id);
            found.map(|(_, value)| value)
        };
        let on = |id| get(id).is_some_and(Value::on);
        let text = |id| get(id).map_or("", Value::text);
        {
            let mut settings = self.settings.borrow_mut();
            settings.theme = match (on(THEMES + 1), on(THEMES + 2)) {
                (true, _) => Theme::Light,
                (_, true) => Theme::Dark,
                _ => Theme::System,
            };
            settings.tab = text(TAB).parse().unwrap_or(old.tab);
            settings.tab_spaces = on(SPACES);
            settings.final_newline = on(FINAL);
            settings.ansi = page(text(ANSI)).unwrap_or(old.ansi);
            settings.font = text(FONT).to_owned();
            settings.font_size = text(SIZE).parse().unwrap_or(old.font_size);
            settings.auto_reload = on(RELOADS);
            settings.session = on(KEEPS);
            settings.history = on(CLIPS);
        }
        self.save_settings();
        self.use_settings(&old);
        let mut notes = Vec::new();
        if let Some(exe) = exe.filter(|_| on(LISTED) != listed)
            && let Err(error) = explorer::list(&exe, on(LISTED))
        {
            notes.push(format!("Explorer was not changed: {}", error.message()));
        }
        if on(PORTABLE) != portable {
            let mut settings = self.settings.borrow_mut();
            notes.push(match files::set_portable(on(PORTABLE), &mut settings) {
                Ok(place) => format!(
                    "The settings are in {} now. Changes that are not saved move there at the \
                     next start.",
                    place.display()
                ),
                Err(why) => format!("Settings and changes stay where they are: {why}"),
            });
        }
        match (old.session, on(KEEPS)) {
            (false, true) => notes.push(
                "From the next start on, Oxied opens the same tabs again and keeps changes that \
                 are not saved."
                    .into(),
            ),
            (true, false) => notes.push(
                "From the next start on, Oxied begins without tabs and asks before changes are \
                 lost. Changes that are kept now stay where they are until you close their tabs."
                    .into(),
            ),
            _ => {}
        }
        if !notes.is_empty() {
            self.say(&notes.join("\n\n"));
        }
    }

    /// What was changed counts from now on.
    fn use_settings(&self, old: &Settings) {
        let new = self.settings.borrow().clone();
        if new.ansi != old.ansi {
            self.use_ansi(new.ansi);
        }
        if !new.history {
            self.clear_history();
        }
        self.refresh_theme();
        for editor in self.editors.borrow().values() {
            editor.borrow_mut().set_tab(new.tab, new.tab_spaces);
        }
        self.refresh_menu();
        self.on_changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_cannot_be_is_told() {
        assert_eq!(page(""), Ok(None));
        assert_eq!(page("1251"), Ok(Some(1251)));
        assert!(page("65001").is_err() && page("x").is_err());
        assert_eq!(number("8", STOPS, ""), Ok(8));
        assert!(number("0", STOPS, "").is_err() && number("17", STOPS, "").is_err());
    }
}
