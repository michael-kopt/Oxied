//! What can be typed to go somewhere.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Jump {
    Offset(u64),
    /// From 1.
    Line(u64),
}

/// Reads a place: `1234`, `0x4D2`, `4D2h`, `+16` or `-0x10` from `caret`,
/// `end` or `end-16`, and `:120` for a line. Commas, spaces and underscores
/// between digits do not matter. The end of the file counts as a place.
pub fn parse(typed: &str, caret: u64, len: u64) -> Result<Jump, String> {
    let text: String = typed
        .chars()
        .filter(|c| !matches!(c, ' ' | ',' | '_'))
        .collect::<String>()
        .to_ascii_lowercase();
    if let Some(line) = text.strip_prefix(':') {
        return match number(line)? {
            0 => Err("Lines count from 1.".into()),
            line => Ok(Jump::Line(line)),
        };
    }
    let (from, rest) = match text.strip_prefix("end") {
        Some(rest) => (len, rest),
        None => (caret, text.as_str()),
    };
    let at_end = rest.len() < text.len();
    let place = if let Some(more) = rest.strip_prefix('+') {
        from.checked_add(number(more)?)
    } else if let Some(less) = rest.strip_prefix('-') {
        match from.checked_sub(number(less)?) {
            Some(place) => Some(place),
            None => return Err("That is before the start of the file.".into()),
        }
    } else if at_end && rest.is_empty() {
        Some(from)
    } else if at_end {
        return Err("After \"end\" comes - and a number.".into());
    } else {
        Some(number(rest)?)
    };
    match place {
        Some(place) if place <= len => Ok(Jump::Offset(place)),
        _ => Err(format!("The file ends at {len} (0x{len:X}).")),
    }
}

/// `1234`, `0x4D2` or `4D2h`.
pub fn number(text: &str) -> Result<u64, String> {
    let (digits, radix) = if let Some(hex) = text.strip_prefix("0x") {
        (hex, 16)
    } else if let Some(hex) = text.strip_suffix('h') {
        (hex, 16)
    } else {
        (text, 10)
    };
    // from_str_radix would take a sign.
    if digits.is_empty() || !digits.chars().all(|c| c.is_digit(radix)) {
        return Err(
            "Type an offset such as 1234, 0x4D2, +16 or end-16, or a line such as :120.".into(),
        );
    }
    u64::from_str_radix(digits, radix).map_err(|_| "That number is too large.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(typed: &str) -> Option<u64> {
        match parse(typed, 100, 2 << 40) {
            Ok(Jump::Offset(offset)) => Some(offset),
            _ => None,
        }
    }

    #[test]
    fn absolute_places() {
        assert_eq!(at("1234"), Some(1234));
        assert_eq!(at("0x4D2"), Some(1234));
        assert_eq!(at("4d2H"), Some(1234));
        assert_eq!(at("1,099,511,627,776"), Some(1 << 40));
        assert_eq!(at(" 0x100_0000_0000 "), Some(1 << 40));
    }

    #[test]
    fn relative_places() {
        assert_eq!(at("+0x10"), Some(116));
        assert_eq!(at("-100"), Some(0));
        assert_eq!(at("-101"), None);
        assert_eq!(at("end"), Some(2 << 40));
        assert_eq!(at("end - 1"), Some((2 << 40) - 1));
        assert_eq!(at("end+1"), None);
        assert_eq!(at("end5"), None);
    }

    #[test]
    fn lines_and_mistakes() {
        assert_eq!(parse(":120", 0, 10), Ok(Jump::Line(120)));
        for wrong in [
            "",
            ":",
            ":0",
            "x",
            "4D2",
            "0x",
            "--1",
            "1.5",
            "99999999999999999999999",
        ] {
            assert!(parse(wrong, 0, u64::MAX).is_err(), "{wrong}");
        }
        assert!(parse("+1", u64::MAX, u64::MAX).is_err());
    }
}
