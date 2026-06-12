//! printf/fmt-compatible floating point formatting helpers.
//!
//! The C++ plotters use `fmt::print` with `{:g}`, `{:.3g}`, `{:f}`, `{:#f}`
//! and `{:.Nf}` presentations.  Rust's `format!` has no `%g` equivalent, so
//! we reimplement it here with printf semantics (default precision 6,
//! switch to scientific when exponent < -4 or >= precision, trailing zeros
//! stripped).

/// printf `%g` (= fmt `{:g}`), default precision 6.
pub fn fmt_g(v: f64) -> String {
    fmt_g_prec(v, 6)
}

/// printf `%.<prec>g` (= fmt `{:.<prec>g}`).
pub fn fmt_g_prec(v: f64, prec: usize) -> String {
    let p = prec.max(1);

    if v == 0.0 {
        return if v.is_sign_negative() { "-0".to_owned() } else { "0".to_owned() };
    }

    if v.is_nan() {
        return "nan".to_owned();
    }

    if v.is_infinite() {
        return if v < 0.0 { "-inf".to_owned() } else { "inf".to_owned() };
    }

    // Determine the decimal exponent after rounding to `p` significant digits.
    let sci = format!("{:.*e}", p - 1, v);
    let (mantissa, exp_str) = sci.split_once('e').unwrap_or((sci.as_str(), "0"));
    let x: i32 = exp_str.parse().unwrap_or(0);

    if x < -4 || x >= p as i32 {
        // Scientific notation, mantissa with trailing zeros stripped, two-digit
        // exponent with explicit sign (printf style).
        let mut m = mantissa.to_owned();

        if m.contains('.') {
            while m.ends_with('0') {
                m.pop();
            }

            if m.ends_with('.') {
                m.pop();
            }
        }

        format!("{}e{}{:02}", m, if x < 0 { '-' } else { '+' }, x.abs())
    } else {
        let decimals = (p as i32 - 1 - x).max(0) as usize;
        let mut s = format!("{:.*}", decimals, v);

        if s.contains('.') {
            while s.ends_with('0') {
                s.pop();
            }

            if s.ends_with('.') {
                s.pop();
            }
        }

        s
    }
}

/// printf `%f` / fmt `{:f}` and `{:#f}`: fixed notation, 6 decimals.
pub fn fmt_f(v: f64) -> String {
    format!("{:.6}", v)
}

/// Days-from-civil (Howard Hinnant) for the deterministic clock-free
/// fallback date used when the caller does not provide one.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365; // [0, 399]
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32; // [1, 12]
    (y + i64::from(m <= 2), m, d)
}

/// Split a unix timestamp into (year, month, day, hour, minute, second), UTC.
pub fn civil_from_unix(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    (y, m, d, (rem / 3600) as u32, ((rem % 3600) / 60) as u32, (rem % 60) as u32)
}

#[cfg(not(target_arch = "wasm32"))]
fn unix_now() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};

    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(_) => 0,
    }
}

/// wasm32-unknown-unknown has no `std` wall clock (`SystemTime::now()` panics),
/// so plot creation-date headers fall back to the Unix epoch. This keeps output
/// deterministic; the wasm bindings layer can inject a real clock if a true
/// timestamp is required (see docs/wasm-io-audit.md).
#[cfg(target_arch = "wasm32")]
fn unix_now() -> i64 {
    0
}

/// ISO-8601 combined date-time with the given separator (UTC), like
/// `wxDateTime::FormatISOCombined`.
pub fn iso8601_datetime(separator: char) -> String {
    let (y, mo, d, h, mi, s) = civil_from_unix(unix_now());
    format!("{:04}-{:02}-{:02}{}{:02}:{:02}:{:02}", y, mo, d, separator, h, mi, s)
}

/// `ctime()`-style date "Www Mmm dd hh:mm:ss yyyy\n" (UTC) for the PS
/// `%%CreationDate` header line.
pub fn ctime_now() -> String {
    let now = unix_now();
    let (y, mo, d, h, mi, s) = civil_from_unix(now);
    let wday = (now.div_euclid(86400) + 4).rem_euclid(7); // 1970-01-01 was a Thursday
    const WDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] =
        ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

    format!(
        "{} {} {:2} {:02}:{:02}:{:02} {}\n",
        WDAYS[wday as usize],
        MONTHS[(mo - 1) as usize],
        d,
        h,
        mi,
        s,
        y
    )
}

/// PDF `D:YYYY:MM:DD:HH:MM:SS` creation date (mirrors
/// `fmt::format("D:{:%Y:%m:%d:%H:%M:%S}", tm)` in `PDF_plotter.cpp:1990`).
pub fn pdf_date_now() -> String {
    let (y, mo, d, h, mi, s) = civil_from_unix(unix_now());
    format!("D:{:04}:{:02}:{:02}:{:02}:{:02}:{:02}", y, mo, d, h, mi, s)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Expected values hand-checked against C printf("%g").
    #[test]
    fn test_fmt_g_basic() {
        assert_eq!(fmt_g(0.0), "0");
        assert_eq!(fmt_g(1.5), "1.5");
        assert_eq!(fmt_g(25.4), "25.4");
        assert_eq!(fmt_g(254.0), "254");
        assert_eq!(fmt_g(-1.5), "-1.5");
        assert_eq!(fmt_g(0.0001), "0.0001");
        assert_eq!(fmt_g(0.00001), "1e-05");
        assert_eq!(fmt_g(1234567.0), "1.23457e+06");
        assert_eq!(fmt_g(999999.0), "999999");
        assert_eq!(fmt_g(9999999.0), "1e+07");
        assert_eq!(fmt_g(0.1), "0.1");
        assert_eq!(fmt_g(1.0 / 3.0), "0.333333");
        assert_eq!(fmt_g(100.0), "100");
    }

    #[test]
    fn test_fmt_g_prec3() {
        // PS_PLOTTER::emitSetRGBColor uses {:.3g}.
        assert_eq!(fmt_g_prec(0.0, 3), "0");
        assert_eq!(fmt_g_prec(1.0, 3), "1");
        assert_eq!(fmt_g_prec(0.5, 3), "0.5");
        assert_eq!(fmt_g_prec(0.333333, 3), "0.333");
        assert_eq!(fmt_g_prec(0.666666, 3), "0.667");
    }

    #[test]
    fn test_fmt_f() {
        assert_eq!(fmt_f(1.5), "1.500000");
        assert_eq!(fmt_f(0.0), "0.000000");
        assert_eq!(fmt_f(-25.4), "-25.400000");
    }

    #[test]
    fn test_civil_from_unix() {
        // 2026-01-01T00:00:00Z = 1767225600
        assert_eq!(civil_from_unix(1767225600), (2026, 1, 1, 0, 0, 0));
        assert_eq!(civil_from_unix(0), (1970, 1, 1, 0, 0, 0));
    }
}
