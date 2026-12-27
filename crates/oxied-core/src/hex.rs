//! What a row of the hex view shows.

/// How many bytes a row has, and how many stand together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    pub row: usize,
    pub group: usize,
}

impl Default for Format {
    fn default() -> Self {
        Self { row: 16, group: 1 }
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

/// Bytes from text such as `0A 1b`, `0x0A, 0x1B` or `0A1B`. `None` when there
/// is anything else in it.
pub fn parse(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 3 + 1);
    let split = |c: char| c.is_whitespace() || matches!(c, ',' | ';');
    for word in text.split(split).filter(|word| !word.is_empty()) {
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

#[cfg(test)]
mod tests {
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
