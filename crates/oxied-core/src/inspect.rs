//! What the bytes at the caret are as numbers and characters.

use crate::encoding::{Encoding, decode};
use crate::hex;

/// So many bytes are needed for the longest value.
pub const NEEDED: usize = 8;

/// A kind of value, in both byte orders. Where the order does not matter, the
/// second one is empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Value {
    pub name: String,
    pub little: String,
    pub big: String,
}

fn shown(c: char, count: usize) -> String {
    let code = u32::from(c);
    let bytes = if count == 1 { "byte" } else { "bytes" };
    if c == '\u{FFFD}' {
        "not valid".into()
    } else if c.is_control() {
        format!("U+{code:04X}, {count} {bytes}")
    } else {
        format!("{c}  U+{code:04X}, {count} {bytes}")
    }
}

/// All values of the bytes from the caret on. Fewer than [`NEEDED`] mean that
/// the file ends there.
pub fn values(bytes: &[u8], encoding: Encoding) -> Vec<Value> {
    let bytes = &bytes[..bytes.len().min(NEEDED)];
    let mut out = Vec::new();
    let mut add = |name: &str, little: String, big: String| {
        out.push(Value {
            name: name.into(),
            little,
            big,
        });
    };
    let missing = |need: usize| match bytes.len() {
        0 => "end of the file".to_string(),
        there => format!("only {there} of {need} bytes"),
    };
    add("Bytes", hex::digits(bytes), String::new());
    let bits = bytes.first().map(|byte| format!("{byte:08b}"));
    add("Bits", bits.unwrap_or_else(|| missing(1)), String::new());
    macro_rules! numbers {
        ($($name:literal $kind:ty),*) => {$(
            const SIZE: usize = size_of::<$kind>();
            let (little, big) = match bytes.first_chunk::<SIZE>() {
                Some(bytes) => (
                    format!("{:?}", <$kind>::from_le_bytes(*bytes)),
                    format!("{:?}", <$kind>::from_be_bytes(*bytes)),
                ),
                None => (missing(SIZE), missing(SIZE)),
            };
            add($name, little, if SIZE == 1 { String::new() } else { big });
        )*};
    }
    {
        numbers!("8-bit signed" i8);
    }
    {
        numbers!("8-bit unsigned" u8);
    }
    {
        numbers!("16-bit signed" i16);
    }
    {
        numbers!("16-bit unsigned" u16);
    }
    {
        numbers!("32-bit signed" i32);
    }
    {
        numbers!("32-bit unsigned" u32);
    }
    {
        numbers!("64-bit signed" i64);
    }
    {
        numbers!("64-bit unsigned" u64);
    }
    {
        numbers!("32-bit float" f32);
    }
    {
        numbers!("64-bit float" f64);
    }
    let character = |encoding: Encoding| match decode(encoding, bytes, 0, true) {
        Some((c, count)) => shown(c, count),
        None => missing(encoding.unit()),
    };
    add("UTF-8", character(Encoding::Utf8), String::new());
    let (little, big) = (character(Encoding::Utf16Le), character(Encoding::Utf16Be));
    add("UTF-16", little, big);
    if ![Encoding::Utf8, Encoding::Utf16Le, Encoding::Utf16Be].contains(&encoding) {
        add(encoding.label(), character(encoding), String::new());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(bytes: &[u8], name: &str) -> (String, String) {
        let all = values(bytes, Encoding::Windows1252);
        let value = all.into_iter().find(|value| value.name == name).unwrap();
        (value.little, value.big)
    }

    #[test]
    fn both_byte_orders_are_there() {
        let bytes = [0xFE, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0x80, 7];
        let is = |name, little: &str, big: &str| {
            assert_eq!(find(&bytes, name), (little.into(), big.into()), "{name}");
        };
        is("Bits", "11111110", "");
        is("8-bit signed", "-2", "");
        is("16-bit signed", "-2", "-257");
        is("16-bit unsigned", "65534", "65279");
        is("32-bit signed", "-2", "-16777217");
        is("32-bit unsigned", "4294967294", "4278190079");
        is(
            "64-bit unsigned",
            "9223372041149743102",
            "18374686475376656512",
        );
        is("Windows-1252", "þ  U+00FE, 1 byte", "");
        is("UTF-8", "not valid", "");
        let one = 1.5f32.to_be_bytes();
        assert_eq!(find(&one, "32-bit float").1, "1.5");
        assert_eq!(find(&1e300f64.to_le_bytes(), "64-bit float").0, "1e300");
        assert_eq!(find("€".as_bytes(), "UTF-8").0, "€  U+20AC, 3 bytes");
        assert_eq!(find(b"\n\0", "UTF-16").0, "U+000A, 2 bytes");
    }

    #[test]
    fn what_is_not_complete_says_so() {
        assert_eq!(find(&[1, 2, 3], "16-bit unsigned").0, "513");
        assert_eq!(find(&[1, 2, 3], "32-bit signed").0, "only 3 of 4 bytes");
        assert_eq!(find(&[], "8-bit unsigned").0, "end of the file");
        assert_eq!(find(&[], "UTF-8").0, "end of the file");
        assert_eq!(find(&[], "Bytes").0, "");
    }
}
