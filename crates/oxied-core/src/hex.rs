//! What a row of the hex view shows.

use crate::tuning;

/// How many bytes a row has, and how many stand together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    pub row: usize,
    pub group: usize,
}

impl Default for Format {
    fn default() -> Self {
        let (row, group) = (tuning::get().bytes_per_row, tuning::get().bytes_per_group);
        Self {
            row: if Self::ROWS.contains(&row) { row } else { 16 },
            group: if Self::GROUPS.contains(&group) {
                group
            } else {
                1
            },
        }
    }
}

impl Format {
    pub const ROWS: [usize; 4] = [8, 16, 24, 32];
    pub const GROUPS: [usize; 4] = [1, 2, 4, 8];

    /// Where the digits of the byte with this index start, in characters.
    /// Groups have a space between them, and every eighth byte a second one.
    pub fn column(self, index: usize) -> usize {
        index * 2 + index / self.group.max(1) + index / 8
    }

    /// Characters that the digits of a full row take.
    pub fn width(self) -> usize {
        self.column(self.row - 1) + 2
    }

    /// The byte whose digits, or the gap after them, are at this column.
    pub fn index(self, column: usize) -> usize {
        (1..self.row)
            .take_while(|&i| self.column(i) <= column)
            .last()
            .unwrap_or(0)
    }

    pub fn digits(self, bytes: &[u8]) -> String {
        let mut out = String::with_capacity(self.width());
        for (i, byte) in bytes.iter().enumerate() {
            while out.len() < self.column(i) {
                out.push(' ');
            }
            out.push_str(&format!("{byte:02X}"));
        }
        out
    }
}

/// Digits that every offset in a file of this length fits in; at least 8.
pub fn offset_digits(len: u64) -> usize {
    let last = len.saturating_sub(1);
    let digits = (u64::BITS - last.leading_zeros()).div_ceil(4) as usize;
    digits.max(8)
}

/// The byte as a character, where ASCII has one that can be seen.
pub fn character(byte: u8) -> Option<char> {
    matches!(byte, 0x20..=0x7E).then_some(byte as char)
}

pub fn characters(bytes: &[u8]) -> String {
    let shown = bytes.iter().map(|&byte| character(byte).unwrap_or('.'));
    shown.collect()
}

/// Bytes as pairs of digits with a space between them.
pub fn digits(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 3);
    for &byte in bytes {
        if !out.is_empty() {
            out.push(' ');
        }
        for digit in [byte >> 4, byte & 15] {
            out.push(char::from(b"0123456789ABCDEF"[usize::from(digit)]));
        }
    }
    out
}

/// Bytes from text such as `0A 1b`, `0x0A, 0x1B`, `{0x0A, 0x1B};`, `\x0A\x1B`
/// or `0A1B`, or from a dump. `None` when there is anything else in it.
pub fn parse(text: &str) -> Option<Vec<u8>> {
    // First, as the characters of a dump can look like digits.
    parse_dump(text).or_else(|| parse_words(text))
}

fn parse_words(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 3 + 1);
    let split = |c: char| c.is_whitespace() || matches!(c, ',' | ';' | '{' | '}');
    let slashes = text.contains("\\x").then(|| text.replace("\\x", " "));
    for word in slashes
        .as_deref()
        .unwrap_or(text)
        .split(split)
        .filter(|word| !word.is_empty())
    {
        let word = word
            .strip_prefix("0x")
            .or(word.strip_prefix("0X"))
            .unwrap_or(word);
        if word.is_empty() || !word.len().is_multiple_of(2) {
            return None;
        }
        for pair in word.as_bytes().chunks(2) {
            let digit = |c: u8| char::from(c).to_digit(16);
            out.push((digit(pair[0])? << 4 | digit(pair[1])?) as u8);
        }
    }
    (!out.is_empty()).then_some(out)
}

/// How copied bytes are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// `48 8B 05`
    Pairs,
    /// `488B05`
    Plain,
    /// `0x48, 0x8B, 0x05`, for the source text of a program.
    Array,
    /// Offsets, digits and characters.
    Dump,
    Base64,
}

/// Bytes as text; `start` is where they are in the file.
pub fn write(form: Form, start: u64, bytes: &[u8]) -> String {
    let rows = bytes.chunks(DUMP.row);
    match form {
        Form::Pairs => digits(bytes),
        Form::Plain => bytes.iter().map(|byte| format!("{byte:02X}")).collect(),
        Form::Array => {
            let row = |row: &[u8]| {
                let all: Vec<String> = row.iter().map(|byte| format!("0x{byte:02X}")).collect();
                all.join(", ")
            };
            rows.map(row).collect::<Vec<_>>().join(",\r\n")
        }
        Form::Dump => {
            let wide = offset_digits(start + bytes.len() as u64);
            let mut out = String::with_capacity(bytes.len() * 5);
            for (at, row) in (start..).step_by(DUMP.row).zip(rows) {
                let (digits, width) = (DUMP.digits(row), DUMP.width());
                let line = format!("{at:0wide$X}  {digits:<width$}  {}\r\n", characters(row));
                out.push_str(&line);
            }
            out
        }
        Form::Base64 => {
            const LETTERS: &[u8; 64] =
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let mut out = String::with_capacity(bytes.len() * 4 / 3 + 4);
            for part in bytes.chunks(3) {
                let byte = |i: usize| u32::from(part.get(i).copied().unwrap_or(0));
                let bits = byte(0) << 16 | byte(1) << 8 | byte(2);
                for i in 0..4 {
                    let letter = LETTERS[(bits >> (18 - 6 * i) & 63) as usize];
                    out.push(if i <= part.len() { letter as char } else { '=' });
                }
            }
            out
        }
    }
}

/// The rows of a dump.
const DUMP: Format = Format { row: 16, group: 1 };

/// Bytes from a dump as [`write`] makes it, or `hexdump -C`: offsets that
/// count up, two spaces, the digits in their columns, and characters.
fn parse_dump(text: &str) -> Option<Vec<u8>> {
    let (mut out, mut next) = (Vec::new(), None);
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        let (offset, rest) = line.split_once("  ").unwrap_or((line.trim_end(), ""));
        if offset.len() < 8 {
            return None;
        }
        let offset = u64::from_str_radix(offset, 16).ok()?;
        if next.is_some_and(|next| next != offset) {
            return None;
        }
        // The last line of `hexdump` is only an offset.
        if rest.is_empty() && next.is_some() {
            continue;
        }
        // That has a wider gap in the middle, and `|` around the characters.
        let bar = rest.find("  |").filter(|&at| at <= DUMP.width() + 1);
        let end = bar.unwrap_or(DUMP.width());
        if rest.len() <= end {
            return None;
        }
        let row = parse_words(rest.get(..end)?)?;
        next = offset.checked_add(row.len() as u64);
        out.extend(row);
    }
    (!out.is_empty()).then_some(out)
}

/// One byte of a pattern: the bits that count, and what they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Want {
    pub mask: u8,
    pub value: u8,
}

/// Reads `48 8B ?? 0?`. A `?` stands for any digit, `"text"` for its bytes
/// in UTF-8, and `LE"text"` and `BE"text"` for those in UTF-16.
pub fn pattern(text: &str) -> Result<Vec<Want>, String> {
    let mut out = Vec::new();
    let mut rest = text;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ',' | ';'));
        if rest.is_empty() {
            return Ok(out);
        }
        let lower: String = rest
            .chars()
            .take(3)
            .collect::<String>()
            .to_ascii_lowercase();
        let kind = ["\"", "le\"", "be\""]
            .iter()
            .position(|kind| lower.starts_with(kind));
        if let Some(kind) = kind {
            let inside = &rest[if kind == 0 { 1 } else { 3 }..];
            let end = inside
                .find('"')
                .ok_or("A \" is missing at the end of a text")?;
            let text = &inside[..end];
            let units = |bytes: fn(u16) -> [u8; 2]| text.encode_utf16().flat_map(bytes).collect();
            let bytes: Vec<u8> = match kind {
                0 => text.as_bytes().to_vec(),
                1 => units(u16::to_le_bytes),
                _ => units(u16::to_be_bytes),
            };
            out.extend(bytes.into_iter().map(|value| Want { mask: 0xFF, value }));
            rest = &inside[end + 1..];
            continue;
        }
        let end = rest.find(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '"'));
        let (word, after) = rest.split_at(end.unwrap_or(rest.len()));
        rest = after;
        let digits = word.strip_prefix("0x").or(word.strip_prefix("0X"));
        let digits = digits.unwrap_or(word);
        if digits == "?" {
            out.push(Want { mask: 0, value: 0 });
            continue;
        }
        let digit = |c: u8| match c {
            b'?' => Some((0, 0)),
            _ => char::from(c).to_digit(16).map(|digit| (0xF, digit as u8)),
        };
        let pairs = digits.as_bytes().chunks(2).map(|pair| {
            let (high, low) = (digit(pair[0])?, digit(*pair.get(1)?)?);
            Some(Want {
                mask: high.0 << 4 | low.0,
                value: high.1 << 4 | low.1,
            })
        });
        let pairs: Option<Vec<Want>> = pairs.collect();
        match pairs.filter(|pairs| !pairs.is_empty()) {
            Some(pairs) => out.extend(pairs),
            None => {
                return Err(format!(
                    "{word} is no byte; write 48 8B ?? 00, or a text in \"quotes\""
                ));
            }
        }
    }
}

/// The same without anything that is open.
pub fn exact(text: &str) -> Result<Vec<u8>, String> {
    let all = pattern(text)?;
    if all.iter().any(|want| want.mask != 0xFF) {
        return Err("A ? can only be looked for".into());
    }
    Ok(all.into_iter().map(|want| want.value).collect())
}

#[cfg(test)]
mod tests {
    #[test]
    fn what_is_written_is_read_again() {
        let bytes: Vec<u8> = (0..=255).cycle().take(300).collect();
        for form in [Form::Pairs, Form::Plain, Form::Array, Form::Dump] {
            for len in [1, 15, 16, 17, 300] {
                let text = write(form, 0x1_2345_6780, &bytes[..len]);
                assert_eq!(parse(&text).as_deref(), Some(&bytes[..len]), "{text}");
            }
        }
        // Characters that look like digits are none.
        let dump = write(Form::Dump, 0, b"00 11 22");
        assert_eq!(parse(&dump).unwrap(), b"00 11 22");
        let bytes = |row: &str| format!("{row:<48}");
        let other = format!(
            "00000000  {}  |H......H........|\n00000010  {}  |AB|\n00000012\n",
            bytes("48 8b 05 00 00 00 00 48  89 01 02 03 04 05 06 07"),
            bytes("41 42"),
        );
        let all = parse(&other).unwrap();
        assert_eq!((all.len(), &all[14..]), (18, &[6, 7, 0x41, 0x42][..]));
        // Without characters it is no dump, but plain digits.
        assert_eq!(parse("00000001  02 03").unwrap(), [0, 0, 0, 1, 2, 3]);
        assert_eq!(parse("{ 0x48, 0x8B };\n").unwrap(), [0x48, 0x8B]);
        assert_eq!(parse("\\x48\\x8b").unwrap(), [0x48, 0x8B]);
        for (bytes, text) in [("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v")] {
            assert_eq!(write(Form::Base64, 0, bytes.as_bytes()), text);
        }
    }

    #[test]
    fn patterns_have_open_places_and_texts() {
        let bytes = |text: &str| -> Vec<(u8, u8)> {
            let all = pattern(text).unwrap();
            all.iter().map(|want| (want.mask, want.value)).collect()
        };
        let want = [(255, 0x48), (0, 0), (0xF0, 0x40), (0x0F, 5), (0, 0)];
        assert_eq!(bytes("48 ?? 4? ?5 ?"), want);
        assert_eq!(bytes("0x48,??4??5??"), want);
        assert_eq!(exact("\"é\" 00").unwrap(), [0xC3, 0xA9, 0]);
        assert_eq!(exact("le\"A\"BE\"A\" BE").unwrap(), [65, 0, 0, 65, 0xBE]);
        for wrong in ["4", "48 8", "xy", "\"a", "0x", "é"] {
            assert!(pattern(wrong).is_err(), "{wrong}");
        }
        assert!(exact("4?").is_err());
        assert_eq!(exact(" "), Ok(Vec::new()));
    }

    #[test]
    fn hex_is_read_in_the_usual_forms_only() {
        for text in ["0A 1b", "0x0A, 0x1B", "0a1B\r\n"] {
            assert_eq!(super::parse(text), Some(vec![0x0A, 0x1B]), "{text}");
        }
        for text in ["", "0A 1", "xy", "é0", "0x"] {
            assert_eq!(super::parse(text), None, "{text}");
        }
    }

    use super::*;

    #[test]
    fn a_full_row_has_a_gap_in_the_middle() {
        let bytes: Vec<u8> = (0x30..0x40).collect();
        let format = Format::default();
        let digits = format.digits(&bytes);
        assert_eq!(digits, "30 31 32 33 34 35 36 37  38 39 3A 3B 3C 3D 3E 3F");
        assert_eq!(digits.len(), format.width());
        assert_eq!(characters(&bytes), "0123456789:;<=>?");
    }

    #[test]
    fn a_short_row_shows_what_is_there() {
        assert_eq!(Format::default().digits(&[0x00, 0x41, 0xFF]), "00 41 FF");
        assert_eq!(characters(&[0x00, 0x41, 0xFF]), ".A.");
    }

    #[test]
    fn bytes_can_stand_in_groups() {
        let bytes: Vec<u8> = (0..16).collect();
        let row = |group| Format { row: 16, group }.digits(&bytes);
        assert_eq!(row(2), "0001 0203 0405 0607  0809 0A0B 0C0D 0E0F");
        assert_eq!(row(4), "00010203 04050607  08090A0B 0C0D0E0F");
        assert_eq!(row(8), "0001020304050607  08090A0B0C0D0E0F");
    }

    #[test]
    fn every_column_of_a_byte_leads_back_to_it() {
        for row in Format::ROWS {
            for group in Format::GROUPS {
                let format = Format { row, group };
                for i in 0..row {
                    assert_eq!(format.index(format.column(i)), i);
                    assert_eq!(format.index(format.column(i) + 1), i);
                }
                assert_eq!(format.index(1000), row - 1);
            }
        }
    }

    #[test]
    fn offsets_grow_with_the_file() {
        assert_eq!(offset_digits(0), 8);
        assert_eq!(offset_digits(1 << 32), 8);
        assert_eq!(offset_digits((1 << 32) + 1), 9);
        assert_eq!(offset_digits(2 << 40), 11);
        assert_eq!(offset_digits(u64::MAX), 16);
    }
}
