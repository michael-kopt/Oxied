//! The encodings of the text view, how to guess one, and decoding. From
//! Ferrum Navigator's viewer.

/// Bytes sampled to guess the encoding.
pub const SAMPLE: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
    Windows1252,
}

impl Encoding {
    pub const ALL: [Encoding; 4] = [
        Encoding::Utf8,
        Encoding::Utf16Le,
        Encoding::Utf16Be,
        Encoding::Windows1252,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Encoding::Utf8 => "UTF-8",
            Encoding::Utf16Le => "UTF-16 LE",
            Encoding::Utf16Be => "UTF-16 BE",
            Encoding::Windows1252 => "Windows-1252",
        }
    }

    /// Bytes of a code unit.
    pub fn unit(self) -> usize {
        match self {
            Encoding::Utf16Le | Encoding::Utf16Be => 2,
            _ => 1,
        }
    }

    pub fn bom(self) -> &'static [u8] {
        match self {
            Encoding::Utf8 => &[0xEF, 0xBB, 0xBF],
            Encoding::Utf16Le => &[0xFF, 0xFE],
            Encoding::Utf16Be => &[0xFE, 0xFF],
            Encoding::Windows1252 => &[],
        }
    }

    /// The code unit at `at`, or `None` past the end.
    pub fn unit_at(self, bytes: &[u8], at: usize) -> Option<u16> {
        match self {
            Encoding::Utf16Le => Some(u16::from_le_bytes([*bytes.get(at)?, *bytes.get(at + 1)?])),
            Encoding::Utf16Be => Some(u16::from_be_bytes([*bytes.get(at)?, *bytes.get(at + 1)?])),
            _ => bytes.get(at).copied().map(u16::from),
        }
    }
}

/// Guesses the encoding of `sample`, the start of a file, and whether it
/// looks like binary data, which is better shown as hex.
pub fn detect(sample: &[u8]) -> (Encoding, bool) {
    for encoding in [Encoding::Utf8, Encoding::Utf16Le, Encoding::Utf16Be] {
        if sample.starts_with(encoding.bom()) {
            return (encoding, false);
        }
    }
    let pairs = sample.len() / 2;
    if pairs >= 2 {
        let even = sample.iter().step_by(2).filter(|&&b| b == 0).count();
        let odd = sample
            .iter()
            .skip(1)
            .step_by(2)
            .filter(|&&b| b == 0)
            .count();
        // Mostly ASCII text in UTF-16 has a zero in every other byte.
        if odd * 10 >= pairs * 3 && even * 20 <= pairs {
            return (Encoding::Utf16Le, false);
        }
        if even * 10 >= pairs * 3 && odd * 20 <= pairs {
            return (Encoding::Utf16Be, false);
        }
    }
    let controls = sample
        .iter()
        .filter(|&&b| b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r' | 0x0C | 0x1B))
        .count();
    let binary = sample.contains(&0) || controls * 20 > sample.len();
    let utf8 = match std::str::from_utf8(sample) {
        Ok(_) => true,
        // A character cut off by the end of the sample is fine.
        Err(error) => error.error_len().is_none(),
    };
    let encoding = if utf8 && !binary {
        Encoding::Utf8
    } else {
        Encoding::Windows1252
    };
    (encoding, binary)
}

/// Windows-1252 characters for bytes 0x80–0x9F; the rest map to Latin-1.
const CP1252: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}',
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
];

/// All of these bytes as text. What is not valid becomes U+FFFD.
pub fn text(encoding: Encoding, bytes: &[u8]) -> String {
    let (mut at, mut out) = (0, String::with_capacity(bytes.len()));
    while let Some((c, n)) = decode(encoding, bytes, at, true) {
        out.push(c);
        at += n;
    }
    out
}

/// The bytes of a text, or the first character that the encoding lacks.
pub fn encode(encoding: Encoding, text: &str) -> Result<Vec<u8>, char> {
    match encoding {
        Encoding::Utf8 => Ok(text.as_bytes().to_vec()),
        Encoding::Utf16Le => Ok(text.encode_utf16().flat_map(u16::to_le_bytes).collect()),
        Encoding::Utf16Be => Ok(text.encode_utf16().flat_map(u16::to_be_bytes).collect()),
        Encoding::Windows1252 => {
            let byte = |c: char| match u32::from(c) {
                code @ (0..=0x7F | 0xA0..=0xFF) => Ok(code as u8),
                _ => {
                    let index = CP1252.iter().position(|&other| other == c).ok_or(c)?;
                    Ok(0x80 + index as u8)
                }
            };
            text.chars().map(byte).collect()
        }
    }
}

/// The line break that a text uses first; that of Windows if it has none.
pub fn line_break(encoding: Encoding, sample: &[u8]) -> &'static str {
    let unit = encoding.unit();
    for at in (0..sample.len()).step_by(unit) {
        match encoding.unit_at(sample, at) {
            Some(0x0A) => return "\n",
            Some(0x0D) if encoding.unit_at(sample, at + unit) == Some(0x0A) => return "\r\n",
            Some(0x0D) => return "\r",
            _ => {}
        }
    }
    "\r\n"
}

/// Decodes one character at `pos`. Returns `None` when the bytes end inside
/// a character and more may follow; at the end of the file a cut-off
/// character becomes U+FFFD.
pub fn decode(encoding: Encoding, bytes: &[u8], pos: usize, at_eof: bool) -> Option<(char, usize)> {
    let rest = &bytes[pos..];
    let first = *rest.first()?;
    let short = |need: usize| {
        if rest.len() < need {
            if at_eof {
                Some(Some(('\u{FFFD}', rest.len())))
            } else {
                Some(None)
            }
        } else {
            None
        }
    };
    match encoding {
        Encoding::Windows1252 => Some(match first {
            0x80..=0x9F => (CP1252[usize::from(first - 0x80)], 1),
            _ => (char::from(first), 1),
        }),
        Encoding::Utf8 => {
            let (need, min, init) = match first {
                0x00..=0x7F => return Some((char::from(first), 1)),
                0xC2..=0xDF => (2, 0x80, u32::from(first & 0x1F)),
                0xE0..=0xEF => (3, 0x800, u32::from(first & 0x0F)),
                0xF0..=0xF4 => (4, 0x10000, u32::from(first & 0x07)),
                _ => return Some(('\u{FFFD}', 1)),
            };
            let mut value = init;
            for i in 1..need {
                match rest.get(i) {
                    Some(&b) if b & 0xC0 == 0x80 => value = (value << 6) | u32::from(b & 0x3F),
                    Some(_) => return Some(('\u{FFFD}', 1)),
                    None if at_eof => return Some(('\u{FFFD}', 1)),
                    None => return None,
                }
            }
            match char::from_u32(value) {
                Some(c) if value >= min => Some((c, need)),
                _ => Some(('\u{FFFD}', 1)),
            }
        }
        Encoding::Utf16Le | Encoding::Utf16Be => {
            if let Some(cut) = short(2) {
                return cut;
            }
            let unit = |i: usize| {
                let pair = [rest[i], rest[i + 1]];
                if encoding == Encoding::Utf16Le {
                    u16::from_le_bytes(pair)
                } else {
                    u16::from_be_bytes(pair)
                }
            };
            let high = unit(0);
            match high {
                0xD800..=0xDBFF => {
                    if let Some(cut) = short(4) {
                        return cut.map(|_| ('\u{FFFD}', 2));
                    }
                    let low = unit(2);
                    if (0xDC00..=0xDFFF).contains(&low) {
                        let value = 0x10000
                            + ((u32::from(high) - 0xD800) << 10)
                            + (u32::from(low) - 0xDC00);
                        Some((char::from_u32(value).unwrap_or('\u{FFFD}'), 4))
                    } else {
                        Some(('\u{FFFD}', 2))
                    }
                }
                0xDC00..=0xDFFF => Some(('\u{FFFD}', 2)),
                _ => Some((char::from_u32(u32::from(high)).unwrap_or('\u{FFFD}'), 2)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(encoding: Encoding, bytes: &[u8]) -> String {
        let (mut out, mut pos) = (String::new(), 0);
        while let Some((c, n)) = decode(encoding, bytes, pos, true) {
            out.push(c);
            pos += n;
        }
        assert_eq!(pos, bytes.len());
        out
    }

    #[test]
    fn valid_utf8_decodes_as_std_does() {
        let text = "aé€😀\u{7FF}\u{800}\u{FFFF}\u{10000}";
        assert_eq!(all(Encoding::Utf8, text.as_bytes()), text);
    }

    #[test]
    fn invalid_bytes_are_visible_and_none_is_lost() {
        assert_eq!(
            all(Encoding::Utf8, b"a\xFFb\xE2\x82"),
            "a\u{FFFD}b\u{FFFD}\u{FFFD}"
        );
        assert_eq!(
            all(Encoding::Utf16Le, b"a\0\0\xD8b\0\x01"),
            "a\u{FFFD}b\u{FFFD}"
        );
    }

    #[test]
    fn a_cut_character_waits_for_more() {
        assert_eq!(decode(Encoding::Utf8, b"\xE2\x82", 0, false), None);
        assert_eq!(decode(Encoding::Utf16Le, b"\x3D\xD8", 0, false), None);
    }

    #[test]
    fn encodings_are_guessed() {
        assert_eq!(detect("Grüße".as_bytes()), (Encoding::Utf8, false));
        assert_eq!(detect(b"Gr\xFC\xDFe"), (Encoding::Windows1252, false));
        assert_eq!(detect(b"\xFF\xFEa\0"), (Encoding::Utf16Le, false));
        assert_eq!(detect(b"\0a\0b\0c"), (Encoding::Utf16Be, false));
        assert!(detect(&[0, 1, 2, 3, 0, 0, 0, 0, 9]).1);
        assert!(!detect(b"").1);
    }

    #[test]
    fn what_is_encoded_decodes_to_the_same() {
        let text = "aé€\u{81}\n";
        for encoding in Encoding::ALL {
            let bytes = encode(encoding, text).unwrap();
            let (mut at, mut back) = (0, String::new());
            while let Some((c, n)) = decode(encoding, &bytes, at, true) {
                back.push(c);
                at += n;
            }
            assert_eq!(back, text);
        }
        assert_eq!(encode(Encoding::Windows1252, "aあ"), Err('あ'));
        assert_eq!(encode(Encoding::Utf16Le, "😀").unwrap().len(), 4);
        assert_eq!(line_break(Encoding::Utf16Le, b"a\0\r\0\n\0"), "\r\n");
        assert_eq!(line_break(Encoding::Utf8, b"a\nb\r\n"), "\n");
        assert_eq!(line_break(Encoding::Utf8, b"a\rb"), "\r");
    }
}
