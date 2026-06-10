//! Port of the double-formatting and string-escaping helpers from
//! `common/string_utils.cpp`.
//!
//! `FormatDouble2Str()` and `UIDouble2Str()` are the functions every KiCad
//! s-expression writer funnels doubles through, so their output must match the
//! C++ byte for byte.  The C++ versions are thin wrappers around
//! `fmt::format("{:.16f}")` / `fmt::format("{:.10g}")` (FormatDouble2Str) and
//! `snprintf("%.16f")` / `snprintf("%.10g")` (UIDouble2Str) plus trailing-zero
//! trimming.  Both underlying formatters are correctly rounded (round to
//! nearest, ties to even, on the *exact* binary value), so we reimplement
//! glibc-compatible `%.*f` / `%.*g` here on top of an exact decimal expansion
//! of the IEEE-754 value (every finite f64 has a finite decimal expansion).
//!
//! Differentially tested against a compiled C oracle in
//! `tests/fmt_oracle.rs` / `tests/oracle/fmt_oracle.c`.

/// Exact decimal expansion of a finite f64: `(int_digits, frac_digits)`,
/// both ASCII (`b'0'..=b'9'`), most significant first.  `int_digits` has no
/// leading zeros and is empty when the integer part is 0.  `frac_digits` is
/// the *complete* (finite) fraction expansion, possibly empty.
fn exact_decimal(mantissa: u64, exp2: i32) -> (Vec<u8>, Vec<u8>) {
    // Base-1e9 little-endian bignum of the mantissa.
    let mut limbs: Vec<u32> = Vec::with_capacity(96);
    let mut m = mantissa;
    while m > 0 {
        limbs.push((m % 1_000_000_000) as u32);
        m /= 1_000_000_000;
    }

    fn mul_small(limbs: &mut Vec<u32>, mult: u32) {
        let mut carry: u64 = 0;
        for l in limbs.iter_mut() {
            let x = (*l as u64) * (mult as u64) + carry;
            *l = (x % 1_000_000_000) as u32;
            carry = x / 1_000_000_000;
        }
        while carry > 0 {
            limbs.push((carry % 1_000_000_000) as u32);
            carry /= 1_000_000_000;
        }
    }

    fn limbs_to_digits(limbs: &[u32]) -> Vec<u8> {
        let mut digits: Vec<u8> = Vec::with_capacity(limbs.len() * 9 + 1);
        let mut iter = limbs.iter().rev();
        if let Some(&top) = iter.next() {
            let mut buf = [0u8; 10];
            let mut n = top;
            let mut i = 0;
            loop {
                buf[i] = b'0' + (n % 10) as u8;
                n /= 10;
                i += 1;
                if n == 0 {
                    break;
                }
            }
            digits.extend(buf[..i].iter().rev());
        }
        for &limb in iter {
            let mut buf = [b'0'; 9];
            let mut n = limb;
            let mut i = 9;
            while n > 0 {
                i -= 1;
                buf[i] = b'0' + (n % 10) as u8;
                n /= 10;
            }
            digits.extend_from_slice(&buf);
        }
        digits
    }

    if exp2 >= 0 {
        // v = m * 2^exp2 is an integer.
        let mut e = exp2;
        while e >= 29 {
            mul_small(&mut limbs, 1 << 29);
            e -= 29;
        }
        if e > 0 {
            mul_small(&mut limbs, 1 << e);
        }
        (limbs_to_digits(&limbs), Vec::new())
    } else {
        // v = m * 5^k / 10^k with k = -exp2; the fraction has exactly k digits.
        let k = (-exp2) as usize;
        let mut e = k;
        const POW5_13: u32 = 1_220_703_125; // 5^13
        while e >= 13 {
            mul_small(&mut limbs, POW5_13);
            e -= 13;
        }
        if e > 0 {
            mul_small(&mut limbs, 5u32.pow(e as u32));
        }
        let digits = limbs_to_digits(&limbs);
        if digits.len() <= k {
            let mut frac = vec![b'0'; k - digits.len()];
            frac.extend_from_slice(&digits);
            (Vec::new(), frac)
        } else {
            let split = digits.len() - k;
            let frac = digits[split..].to_vec();
            let mut int = digits;
            int.truncate(split);
            (int, frac)
        }
    }
}

/// Splits a finite, non-zero f64 into `(mantissa, exp2)` with `v.abs() == mantissa * 2^exp2`.
fn decompose(v: f64) -> (u64, i32) {
    let bits = v.to_bits();
    let raw_exp = ((bits >> 52) & 0x7ff) as i32;
    let raw_mant = bits & ((1u64 << 52) - 1);
    if raw_exp == 0 {
        (raw_mant, -1074) // subnormal
    } else {
        (raw_mant | (1u64 << 52), raw_exp - 1075)
    }
}

/// Increments an ASCII digit string in place; returns true on carry out
/// (i.e. the string was all '9's, which are now all '0's).
fn increment_digits(digits: &mut [u8]) -> bool {
    for d in digits.iter_mut().rev() {
        if *d == b'9' {
            *d = b'0';
        } else {
            *d += 1;
            return false;
        }
    }
    true
}

/// Should we round up at the cut point?  glibc printf rounds to nearest with
/// ties to even on the exact decimal expansion (default FP rounding mode).
fn round_up(first_dropped: u8, sticky: bool, last_kept_even: bool) -> bool {
    match first_dropped.cmp(&b'5') {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => sticky || !last_kept_even,
    }
}

fn is_even_digit(d: u8) -> bool {
    (d - b'0').is_multiple_of(2)
}

/// glibc-compatible `snprintf( buf, …, "%.*f", prec, v )`.
fn format_f(v: f64, prec: usize) -> String {
    if v.is_nan() {
        return if v.is_sign_negative() { "-nan".into() } else { "nan".into() };
    }
    if v.is_infinite() {
        return if v < 0.0 { "-inf".into() } else { "inf".into() };
    }

    let neg = v.is_sign_negative();
    let (mut int, mut frac) = if v == 0.0 {
        (Vec::new(), Vec::new())
    } else {
        let (m, e) = decompose(v);
        exact_decimal(m, e)
    };

    if frac.len() > prec {
        let first_dropped = frac[prec];
        let sticky = frac[prec + 1..].iter().any(|&d| d != b'0');
        frac.truncate(prec);
        let last_kept = if prec > 0 {
            frac[prec - 1]
        } else {
            *int.last().unwrap_or(&b'0')
        };
        if round_up(first_dropped, sticky, is_even_digit(last_kept)) {
            let carry = increment_digits(&mut frac);
            if carry && increment_digits(&mut int) {
                int.insert(0, b'1');
            }
        }
    } else {
        frac.resize(prec, b'0');
    }

    let mut out = String::with_capacity(int.len() + prec + 3);
    if neg {
        out.push('-');
    }
    if int.is_empty() {
        out.push('0');
    } else {
        out.push_str(std::str::from_utf8(&int).unwrap_or("0"));
    }
    if prec > 0 {
        out.push('.');
        out.push_str(std::str::from_utf8(&frac).unwrap_or(""));
    }
    out
}

/// glibc-compatible `snprintf( buf, …, "%.*g", prec, v )`.
fn format_g(v: f64, prec: usize) -> String {
    if v.is_nan() {
        return if v.is_sign_negative() { "-nan".into() } else { "nan".into() };
    }
    if v.is_infinite() {
        return if v < 0.0 { "-inf".into() } else { "inf".into() };
    }

    let neg = v.is_sign_negative();
    let p = prec.max(1) as i32;

    if v == 0.0 {
        return if neg { "-0".into() } else { "0".into() };
    }

    let (m, e) = decompose(v);
    let (int, frac) = exact_decimal(m, e);

    // All significant digits and the decimal exponent x0 such that the value
    // is d[0].d[1..] x 10^x0.
    let (mut sig, mut x0): (Vec<u8>, i32) = if !int.is_empty() {
        let x0 = int.len() as i32 - 1;
        let mut sig = int;
        sig.extend_from_slice(&frac);
        (sig, x0)
    } else {
        let z = frac
            .iter()
            .position(|&d| d != b'0')
            .unwrap_or(frac.len() - 1); // unreachable fallback: v != 0
        (frac[z..].to_vec(), -(z as i32) - 1)
    };

    // Round to p significant digits.
    if sig.len() > p as usize {
        let first_dropped = sig[p as usize];
        let sticky = sig[p as usize + 1..].iter().any(|&d| d != b'0');
        sig.truncate(p as usize);
        let last_kept = sig[p as usize - 1];
        if round_up(first_dropped, sticky, is_even_digit(last_kept)) && increment_digits(&mut sig)
        {
            sig.clear();
            sig.push(b'1');
            x0 += 1;
        }
    }

    // %g strips trailing zeros from the fractional portion (no '#' flag).
    while sig.len() > 1 && *sig.last().unwrap() == b'0' {
        sig.pop();
    }

    let mut out = String::with_capacity(sig.len() + 8);
    if neg {
        out.push('-');
    }

    if x0 < -4 || x0 >= p {
        // Style e with the (already stripped) significant digits.
        out.push(sig[0] as char);
        if sig.len() > 1 {
            out.push('.');
            out.push_str(std::str::from_utf8(&sig[1..]).unwrap_or(""));
        }
        out.push('e');
        if x0 < 0 {
            out.push('-');
        } else {
            out.push('+');
        }
        let exp = x0.unsigned_abs();
        if exp < 10 {
            out.push('0'); // minimum two exponent digits
        }
        out.push_str(&exp.to_string());
    } else if x0 >= 0 {
        let int_len = (x0 + 1) as usize;
        if sig.len() > int_len {
            out.push_str(std::str::from_utf8(&sig[..int_len]).unwrap_or(""));
            out.push('.');
            out.push_str(std::str::from_utf8(&sig[int_len..]).unwrap_or(""));
        } else {
            out.push_str(std::str::from_utf8(&sig).unwrap_or(""));
            for _ in 0..int_len - sig.len() {
                out.push('0');
            }
        }
    } else {
        out.push_str("0.");
        for _ in 0..(-x0 - 1) {
            out.push('0');
        }
        out.push_str(std::str::from_utf8(&sig).unwrap_or(""));
    }
    out
}

/// Port of `FormatDouble2Str()` from `common/string_utils.cpp`.
///
/// Prints a float in a non-scientific, trimmed representation: values with
/// `0 < |v| <= 0.0001` use `{:.16f}` with trailing zeros (and a bare decimal
/// point) removed; everything else uses `{:.10g}`.
pub fn format_double_2_str(value: f64) -> String {
    if value != 0.0 && value.abs() <= 0.0001 {
        let mut buf = format_f(value, 16).into_bytes();

        // remove trailing zeros (and the decimal marker if needed)
        while let Some(&b'0') = buf.last() {
            buf.pop();
        }
        if let Some(&b'.') = buf.last() {
            buf.pop();
        }
        // Digits are ASCII; this cannot fail.
        String::from_utf8(buf).unwrap_or_default()
    } else {
        format_g(value, 10)
    }
}

/// Port of `UIDouble2Str()` from `common/string_utils.cpp`.
///
/// Same output as [`format_double_2_str`] in the "C" locale; the C++ versions
/// only differ in their formatting backends (`snprintf` vs libfmt) and in the
/// exact trimming loop, both of which are replicated here.
pub fn ui_double_2_str(value: f64) -> String {
    if value != 0.0 && value.abs() <= 0.0001 {
        let buf = format_f(value, 16).into_bytes();
        // Port of: while( --len > 0 && buf[len] == '0' ) buf[len] = '\0';
        //          if( buf[len] == '.' || buf[len] == ',' ) buf[len] = '\0'; else ++len;
        let mut len = buf.len();
        loop {
            len -= 1;
            if !(len > 0 && buf[len] == b'0') {
                break;
            }
        }
        if !(buf[len] == b'.' || buf[len] == b',') {
            len += 1;
        }
        String::from_utf8(buf[..len].to_vec()).unwrap_or_default()
    } else {
        format_g(value, 10)
    }
}

/// Port of `EscapedUTF8()` from `common/string_utils.cpp`: returns the input
/// wrapped in quotes with `\` and `"` escaped (compatible with
/// `ReadDelimitedText()` and the DSN lexer's quoted-string rules).
///
/// NOTE(kicad parity): the C++ function computes newline replacements
/// (`\r\n` → `\r`, `\n` → `\r`) into a local `str` variable but then escapes
/// the *original* string (`TO_UTF8( aString )`), so the replacements are
/// dead code.  We faithfully port the actual behaviour: newlines pass
/// through unescaped.
pub fn escaped_utf8(s: &str) -> String {
    let mut ret = String::with_capacity(s.len() + 2);
    ret.push('"');
    for c in s.chars() {
        match c {
            '"' => ret.push_str("\\\""),
            '\\' => ret.push_str("\\\\"),
            _ => ret.push(c),
        }
    }
    ret.push('"');
    ret
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ported from `qa/tests/common/test_kicad_string.cpp`, BOOST_AUTO_TEST_CASE( Double2Str ).
    #[test]
    fn double2str_qa_cases() {
        let cases: &[(f64, &str)] = &[
            (0.0, "0"),
            (1.000, "1"),
            (1.050, "1.05"),                  // single trailing zero
            (0.00001523, "0.00001523"),       // value less than the magic 0.0001 threshold
            (0.00000000000000001523, "0"),    // really small decimal that gets cut off
            (623523.0, "623523"),             // large whole number
        ];
        for &(v, expected) in cases {
            assert_eq!(format_double_2_str(v), expected, "FormatDouble2Str({v})");
            assert_eq!(ui_double_2_str(v), expected, "UIDouble2Str({v})");
        }
    }

    #[test]
    fn known_glibc_outputs() {
        // Verified against glibc printf (see also tests/fmt_oracle.rs).
        let cases: &[(f64, &str)] = &[
            (-0.0, "-0"),
            (25.4, "25.4"),
            (0.1 + 0.2, "0.3"),
            (1.0 / 3.0, "0.3333333333"),
            (1e-10, "0.0000000001"),
            (1e10, "1e+10"),
            (12345678901.0, "1.23456789e+10"),
            (12345678905.0, "1.23456789e+10"),  // tie -> even (round down)
            (12345678915.0, "1.234567892e+10"), // tie -> even (round up)
            // Smallest subnormal: |v| <= 0.0001, so it takes the %.16f branch
            // and trims to "0" (the %g representation is never produced).
            (5e-324, "0"),
            (1.7976931348623157e308, "1.797693135e+308"),
            (0.0001, "0.0001"),
            (123.45, "123.45"),
            (7.62939453125e-6, "0.0000076293945312"), // 2^-17: tie at frac digit 16 -> even
            (f64::INFINITY, "inf"),
            (f64::NEG_INFINITY, "-inf"),
            (f64::NAN, "nan"),
        ];
        for &(v, expected) in cases {
            assert_eq!(ui_double_2_str(v), expected, "UIDouble2Str({v})");
            assert_eq!(format_double_2_str(v), expected, "FormatDouble2Str({v})");
        }
    }

    #[test]
    fn negative_tiny_values_keep_sign() {
        // 1e-300 collapses to "0" after trimming; the sign survives ("-0").
        assert_eq!(format_double_2_str(1e-300), "0");
        assert_eq!(format_double_2_str(-1e-300), "-0");
        assert_eq!(ui_double_2_str(-1e-300), "-0");
        assert_eq!(format_double_2_str(-0.00001523), "-0.00001523");
    }

    #[test]
    fn escaped_utf8_behaviour() {
        assert_eq!(escaped_utf8("plain"), "\"plain\"");
        assert_eq!(escaped_utf8("a\"b"), "\"a\\\"b\"");
        assert_eq!(escaped_utf8("a\\b"), "\"a\\\\b\"");
        // NOTE(kicad parity): newlines are NOT escaped (C++ discards its replacements).
        assert_eq!(escaped_utf8("a\nb"), "\"a\nb\"");
        assert_eq!(escaped_utf8("µ Ω"), "\"µ Ω\"");
    }
}
