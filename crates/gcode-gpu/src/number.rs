//! Number reading for G-code words, straight from the bytes.

const POW10: [f64; 16] = [
    1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15,
];

/// Reads a decimal number (`-12.5`, `+.4`, `3`, `1e-3`) at the start of `s`.
/// Returns it and how many bytes it took; `None` when `s` doesn't start with one.
pub fn read(s: &[u8]) -> Option<(f64, usize)> {
    let mut i = 0;
    let negative = match s.first() {
        Some(b'-') => {
            i = 1;
            true
        }
        Some(b'+') => {
            i = 1;
            false
        }
        _ => false,
    };
    let mut whole: u64 = 0;
    let mut digits = 0;
    while let Some(&b) = s.get(i) {
        if !b.is_ascii_digit() {
            break;
        }
        whole = whole.wrapping_mul(10).wrapping_add(u64::from(b - b'0'));
        digits += 1;
        i += 1;
    }
    let mut value = whole as f64;
    if s.get(i) == Some(&b'.') {
        i += 1;
        let mut frac: u64 = 0;
        let mut places = 0usize;
        while let Some(&b) = s.get(i) {
            if !b.is_ascii_digit() {
                break;
            }
            if places < POW10.len() - 1 {
                frac = frac * 10 + u64::from(b - b'0');
                places += 1;
            }
            digits += 1;
            i += 1;
        }
        value += frac as f64 / POW10[places];
    }
    if digits == 0 {
        return None;
    }
    if matches!(s.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        let exp_negative = match s.get(j) {
            Some(b'-') => {
                j += 1;
                true
            }
            Some(b'+') => {
                j += 1;
                false
            }
            _ => false,
        };
        let mut exp: i32 = 0;
        let start = j;
        while let Some(&b) = s.get(j) {
            if !b.is_ascii_digit() {
                break;
            }
            exp = exp.saturating_mul(10).saturating_add(i32::from(b - b'0'));
            j += 1;
        }
        if j > start {
            value *= 10f64.powi(if exp_negative { -exp } else { exp });
            i = j;
        }
    }
    Some((if negative { -value } else { value }, i))
}

#[cfg(test)]
mod tests {
    use super::read;

    #[test]
    fn reads_gcode_numbers() {
        assert_eq!(read(b"12.5 Y"), Some((12.5, 4)));
        assert_eq!(read(b"-0.04"), Some((-0.04, 5)));
        assert_eq!(read(b"+.4"), Some((0.4, 3)));
        assert_eq!(read(b"3"), Some((3.0, 1)));
        assert_eq!(read(b"7."), Some((7.0, 2)));
        assert_eq!(read(b"1e-3"), Some((0.001, 4)));
        assert_eq!(read(b"-"), None);
        assert_eq!(read(b"X"), None);
        let (v, n) = read(b"123.456789").unwrap_or_default();
        assert!((v - 123.456789).abs() < 1e-9 && n == 10);
    }
}
