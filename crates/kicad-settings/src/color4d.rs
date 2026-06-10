//! Port of the string parse/format subset of `common/gal/color4d.cpp`
//! (`SetFromWxString`, `SetFromHexString`, `ToCSSString`, `ToHexString`, `ToColour`
//! and the JSON conversions).  The GAL color math is deliberately not ported.

/// RGBA color with channels in [0.0, 1.0], mirroring `KIGFX::COLOR4D`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color4d {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl Default for Color4d {
    /// C++ `COLOR4D()` default-constructs to opaque white.
    fn default() -> Self {
        Color4d {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 1.0,
        }
    }
}

/// `COLOR4D::UNSPECIFIED` (rgba(0, 0, 0, 0)).
pub const UNSPECIFIED: Color4d = Color4d {
    r: 0.0,
    g: 0.0,
    b: 0.0,
    a: 0.0,
};

impl Color4d {
    pub const fn new(r: f64, g: f64, b: f64, a: f64) -> Self {
        Color4d { r, g, b, a }
    }

    /// `KIGFX::from_json` semantics: `SetFromWxString` on a default-constructed
    /// (white) color; an unparseable string leaves the color white.
    pub fn from_wx_string_or_default(s: &str) -> Self {
        let mut c = Color4d::default();
        c.set_from_wx_string(s);
        c
    }

    /// `COLOR4D::SetFromWxString` → `wxColour::Set`/`FromString`: handles
    /// `rgb(r, g, b)`, `rgba(r, g, b, a)` and `#RRGGBB` / `#RRGGBBAA` forms.
    ///
    /// NOTE(kicad parity): the wxWidgets color-name database (e.g. "red") is not
    /// ported; KiCad's JSON settings only use the rgb()/rgba()/hex forms.
    pub fn set_from_wx_string(&mut self, s: &str) -> bool {
        let str = s.trim();

        if let Some(rest) = str.strip_prefix('#') {
            return self.set_from_wx_hex(str, rest);
        }

        let rest = match str.strip_prefix("rgb").or_else(|| str.strip_prefix("RGB")) {
            Some(rest) => rest,
            None => return false,
        };

        let (has_alpha, rest) = match rest.strip_prefix('a').or_else(|| rest.strip_prefix('A')) {
            Some(r) => (true, r),
            None => (false, rest),
        };

        let inner = rest
            .trim()
            .strip_prefix('(')
            .and_then(|r| r.trim_end().strip_suffix(')'));

        let Some(inner) = inner else {
            return false;
        };

        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();

        let wrap = |v: i64| -> u8 { (v & 0xFF) as u8 }; // C cast int → unsigned char

        if has_alpha {
            if parts.len() != 4 {
                return false;
            }

            let (Ok(red), Ok(green), Ok(blue), Ok(alpha)) = (
                parts[0].parse::<i64>(),
                parts[1].parse::<i64>(),
                parts[2].parse::<i64>(),
                parts[3].parse::<f64>(),
            ) else {
                return false;
            };

            // wxColour: alpha = wxRound( a * 255 )
            let alpha = wrap((alpha * 255.0).round() as i64);
            self.set_channels(wrap(red), wrap(green), wrap(blue), alpha);
            true
        } else {
            if parts.len() != 3 {
                return false;
            }

            let (Ok(red), Ok(green), Ok(blue)) = (
                parts[0].parse::<i64>(),
                parts[1].parse::<i64>(),
                parts[2].parse::<i64>(),
            ) else {
                return false;
            };

            self.set_channels(wrap(red), wrap(green), wrap(blue), 255);
            true
        }
    }

    /// wxColour hex parsing inside `FromString`: length-based ("#RRGGBB" or
    /// "#RRGGBBAA").
    fn set_from_wx_hex(&mut self, full: &str, digits: &str) -> bool {
        let Ok(tmp) = u64::from_str_radix(digits, 16) else {
            return false;
        };

        match full.len() {
            7 => {
                self.set_channels(
                    ((tmp >> 16) & 0xFF) as u8,
                    ((tmp >> 8) & 0xFF) as u8,
                    (tmp & 0xFF) as u8,
                    255,
                );
                true
            }
            9 => {
                self.set_channels(
                    ((tmp >> 24) & 0xFF) as u8,
                    ((tmp >> 16) & 0xFF) as u8,
                    ((tmp >> 8) & 0xFF) as u8,
                    (tmp & 0xFF) as u8,
                );
                true
            }
            _ => false,
        }
    }

    /// `COLOR4D::SetFromHexString`: more lenient than wxColour (`>= 7` / `>= 9`
    /// length, sscanf-style leading-hex parse).
    pub fn set_from_hex_string(&mut self, s: &str) -> bool {
        let str = s.trim();

        if str.len() < 7 || !str.starts_with('#') {
            return false;
        }

        // wxSscanf( "%lx" ) parses the longest leading hex prefix.
        let digits: String = str[1..]
            .chars()
            .take_while(|c| c.is_ascii_hexdigit())
            .collect();

        if digits.is_empty() {
            return false;
        }

        let Ok(tmp) = u64::from_str_radix(&digits, 16) else {
            return false;
        };

        if str.len() >= 9 {
            self.r = ((tmp >> 24) & 0xFF) as f64 / 255.0;
            self.g = ((tmp >> 16) & 0xFF) as f64 / 255.0;
            self.b = ((tmp >> 8) & 0xFF) as f64 / 255.0;
            self.a = (tmp & 0xFF) as f64 / 255.0;
        } else {
            self.r = ((tmp >> 16) & 0xFF) as f64 / 255.0;
            self.g = ((tmp >> 8) & 0xFF) as f64 / 255.0;
            self.b = (tmp & 0xFF) as f64 / 255.0;
            self.a = 1.0;
        }

        true
    }

    fn set_channels(&mut self, r: u8, g: u8, b: u8, a: u8) {
        self.r = f64::from(r) / 255.0;
        self.g = f64::from(g) / 255.0;
        self.b = f64::from(b) / 255.0;
        self.a = f64::from(a) / 255.0;
    }

    /// `COLOR4D::ToColour`: channel = static_cast<u8>( c * 255 + 0.5 ).
    pub fn to_colour(&self) -> (u8, u8, u8, u8) {
        let conv = |c: f64| -> u8 { (c * 255.0 + 0.5) as u8 };
        (conv(self.r), conv(self.g), conv(self.b), conv(self.a))
    }

    /// `COLOR4D::ToCSSString`: `rgb(r, g, b)` when opaque, otherwise
    /// `rgba(r, g, b, a)` with the alpha formatted to three decimals.
    pub fn to_css_string(&self) -> String {
        let (red, green, blue, alpha) = self.to_colour();

        if alpha == 255 {
            format!("rgb({red}, {green}, {blue})")
        } else {
            // wxString::FromCDouble( alpha / 255.0, 3 )
            format!(
                "rgba({red}, {green}, {blue}, {:.3})",
                f64::from(alpha) / 255.0
            )
        }
    }

    /// `COLOR4D::ToHexString` (KiROUND = round half away from zero).
    pub fn to_hex_string(&self) -> String {
        let round = |c: f64| (c * 255.0).round() as i64;
        format!(
            "#{:02X}{:02X}{:02X}{:02X}",
            round(self.r),
            round(self.g),
            round(self.b),
            round(self.a)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ported from qa/tests/common/test_color4d.cpp BOOST_AUTO_TEST_CASE( BasicOps )
    #[test]
    fn basic_ops() {
        let c = Color4d::new(0.4, 0.5, 0.6, 0.7);
        assert_eq!(c.r, 0.4);
        assert_eq!(c.g, 0.5);
        assert_eq!(c.b, 0.6);
        assert_eq!(c.a, 0.7);

        let copied = c;
        assert_eq!(c, copied);

        let c2 = Color4d::new(0.1, 0.2, 0.3, 0.4);
        assert_ne!(c, c2);
    }

    // Ported from qa/tests/common/test_color4d.cpp BOOST_AUTO_TEST_CASE( ToWx )
    #[test]
    fn to_wx() {
        let cases: Vec<((u8, u8, u8, u8), Color4d)> = vec![
            ((0x00, 0x00, 0x00, 0x00), Color4d::new(0.0, 0.0, 0.0, 0.0)),
            ((0x66, 0x80, 0x99, 0xB3), Color4d::new(0.4, 0.5, 0.6, 0.7)),
            ((0xFF, 0xFF, 0xFF, 0xFF), Color4d::new(1.0, 1.0, 1.0, 1.0)),
            ((0xFF, 0x00, 0x00, 0xFF), Color4d::new(0.999, 0.001, 0.0, 1.0)),
        ];

        for (wx, c4d) in cases {
            assert_eq!(c4d.to_colour(), wx);
        }
    }

    // Ported from qa/tests/common/test_color4d.cpp BOOST_AUTO_TEST_CASE( FromWx )
    #[test]
    fn from_wx() {
        let tol = 0.5 / 255.0; // One bit of quantised error
        let cases: Vec<((u8, u8, u8, u8), Color4d)> = vec![
            ((0x00, 0x00, 0x00, 0x00), Color4d::new(0.0, 0.0, 0.0, 0.0)),
            ((0x66, 0x80, 0x99, 0xB3), Color4d::new(0.4, 0.5, 0.6, 0.7)),
            ((0xFF, 0xFF, 0xFF, 0xFF), Color4d::new(1.0, 1.0, 1.0, 1.0)),
        ];

        for ((r, g, b, a), expect) in cases {
            let mut col = Color4d::default();
            col.set_channels(r, g, b, a);
            assert!((col.r - expect.r).abs() <= tol);
            assert!((col.g - expect.g).abs() <= tol);
            assert!((col.b - expect.b).abs() <= tol);
            assert!((col.a - expect.a).abs() <= tol);
        }
    }

    #[test]
    fn parse_rgb_forms() {
        let mut c = Color4d::default();
        assert!(c.set_from_wx_string("rgb(72, 72, 72)"));
        assert_eq!(c.to_colour(), (72, 72, 72, 255));
        assert_eq!(c.to_css_string(), "rgb(72, 72, 72)");

        assert!(c.set_from_wx_string("rgba(0, 0, 0, 0.000)"));
        assert_eq!(c.to_colour(), (0, 0, 0, 0));
        assert_eq!(c.to_css_string(), "rgba(0, 0, 0, 0.000)");

        assert!(c.set_from_wx_string("rgba(194, 0, 194, 0.502)"));
        assert_eq!(c.to_colour(), (194, 0, 194, 128));
        assert_eq!(c.to_css_string(), "rgba(194, 0, 194, 0.502)");
    }

    #[test]
    fn parse_hex_forms() {
        let mut c = Color4d::default();
        assert!(c.set_from_wx_string("#C200C2"));
        assert_eq!(c.to_colour(), (0xC2, 0x00, 0xC2, 0xFF));

        assert!(c.set_from_wx_string("#C200C280"));
        assert_eq!(c.to_colour(), (0xC2, 0x00, 0xC2, 0x80));

        // COLOR4D::SetFromHexString variant
        let mut c2 = Color4d::default();
        assert!(c2.set_from_hex_string(" #FF8000 "));
        assert_eq!(c2.to_colour(), (255, 128, 0, 255));
        assert_eq!(c2.to_hex_string(), "#FF8000FF");
    }

    #[test]
    fn unparseable_string_leaves_default_white() {
        let c = Color4d::from_wx_string_or_default("not-a-color");
        assert_eq!(c, Color4d::default());
    }

    #[test]
    fn css_roundtrip() {
        for s in ["rgb(132, 0, 132)", "rgba(18, 52, 86, 0.392)"] {
            let c = Color4d::from_wx_string_or_default(s);
            assert_eq!(c.to_css_string(), s);
        }
    }
}
