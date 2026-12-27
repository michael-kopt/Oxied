//! Display text shared by every frontend.

/// Groups digits: `1,234,567`.
pub fn group_digits(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// The length of a file in full and in hexadecimal: `4,096 bytes (0x1000)`.
pub fn length(bytes: u64) -> String {
    let unit = if bytes == 1 { "byte" } else { "bytes" };
    format!("{} {unit} (0x{bytes:X})", group_digits(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_are_exact() {
        assert_eq!(length(0), "0 bytes (0x0)");
        assert_eq!(length(1), "1 byte (0x1)");
        assert_eq!(length(4096), "4,096 bytes (0x1000)");
        assert_eq!(length(2 << 40), "2,199,023,255,552 bytes (0x20000000000)");
    }
}
