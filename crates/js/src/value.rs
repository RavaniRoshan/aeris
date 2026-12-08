//! Value helpers shared by the parser and VM.

/// Number::toString(10) per ECMA-262 6.1.6.1.20, using Rust's shortest round-trip digits.
pub fn number_to_string(v: f64) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v == 0.0 {
        return "0".into();
    }
    if v.is_infinite() {
        return if v > 0.0 {
            "Infinity".into()
        } else {
            "-Infinity".into()
        };
    }
    if v < 0.0 {
        return format!("-{}", number_to_string(-v));
    }
    // `{:e}` yields the shortest digits that round-trip, e.g. "1.2345e3".
    let e = format!("{v:e}");
    let (mant, exp) = e.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    let n = exp + 1;
    if k <= n && n <= 21 {
        format!("{digits}{}", "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat((-n) as usize))
    } else {
        let sign = if n > 0 { "+" } else { "-" };
        if k == 1 {
            format!("{digits}e{sign}{}", (n - 1).abs())
        } else {
            format!("{}.{}e{sign}{}", &digits[..1], &digits[1..], (n - 1).abs())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::number_to_string as s;
    #[test]
    fn number_to_string_cases() {
        assert_eq!(s(1.0), "1");
        assert_eq!(s(-1.5), "-1.5");
        assert_eq!(s(0.1 + 0.2), "0.30000000000000004");
        assert_eq!(s(1e21), "1e+21");
        assert_eq!(s(1e20), "100000000000000000000");
        assert_eq!(s(1.5e-7), "1.5e-7");
        assert_eq!(s(0.000001), "0.000001");
        assert_eq!(s(123456789.125), "123456789.125");
        assert_eq!(s(f64::NAN), "NaN");
        assert_eq!(s(-0.0), "0");
        assert_eq!(s(f64::NEG_INFINITY), "-Infinity");
        assert_eq!(s(5e-324), "5e-324");
    }
}
