//! What a row of the hex view shows.

/// Bytes in a row.
pub const ROW: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HexRow {
    pub offset: String,
    /// Two digits per byte, with a wider gap in the middle.
    pub bytes: String,
    pub text: String,
}

/// Digits that every offset in a file of this length fits in; at least 8.
pub fn offset_digits(len: u64) -> usize {
    let last = len.saturating_sub(1);
    let digits = (u64::BITS - last.leading_zeros()).div_ceil(4) as usize;
    digits.max(8)
}

/// Characters that the bytes of a full row take.
pub const BYTES_WIDTH: usize = ROW * 3;

/// The row for at most [`ROW`] bytes that start at `offset`.
pub fn row(offset: u64, bytes: &[u8], digits: usize) -> HexRow {
    let bytes = &bytes[..bytes.len().min(ROW)];
    let mut hex = String::with_capacity(BYTES_WIDTH);
    for (i, byte) in bytes.iter().enumerate() {
        if i > 0 {
            hex.push_str(if i == ROW / 2 { "  " } else { " " });
        }
        hex.push_str(&format!("{byte:02X}"));
    }
    let text = bytes
        .iter()
        .map(|&byte| match byte {
            0x20..=0x7E => byte as char,
            _ => '.',
        })
        .collect();
    HexRow {
        offset: format!("{offset:0digits$X}"),
        bytes: hex,
        text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_row_has_a_gap_in_the_middle() {
        let bytes: Vec<u8> = (0x30..0x40).collect();
        let row = row(0x10, &bytes, 8);
        assert_eq!(row.offset, "00000010");
        assert_eq!(
            row.bytes,
            "30 31 32 33 34 35 36 37  38 39 3A 3B 3C 3D 3E 3F"
        );
        assert_eq!(row.bytes.len(), BYTES_WIDTH);
        assert_eq!(row.text, "0123456789:;<=>?");
    }

    #[test]
    fn a_short_row_shows_what_is_there() {
        let row = row(0, &[0x00, 0x41, 0xFF], 8);
        assert_eq!((row.bytes.as_str(), row.text.as_str()), ("00 41 FF", ".A."));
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
