//! `pads_common.cpp` / `.h` (`common/io/pads/`).
//!
//! Shared utilities for the PADS PCB and schematic importers: deterministic
//! UUID generation, file-type detection, safe number parsing, net-name
//! conversion, and line-style mapping.

use std::path::Path;

use kicad_core::kiid::Kiid;
use kicad_eda::stroke_params::LineStyle;

/// `PADS_FILE_TYPE` (`pads_common.h:61`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadsFileType {
    Unknown,
    /// PADS PowerPCB ASCII (.asc).
    PcbAscii,
    /// PADS Logic ASCII (.asc or .txt).
    SchematicAscii,
}

/// `RELATED_FILES` (`pads_common.h:72`).
#[derive(Debug, Clone, Default)]
pub struct RelatedFiles {
    pub pcb_file: String,
    pub schematic_file: String,
}

impl RelatedFiles {
    pub fn has_pcb(&self) -> bool {
        !self.pcb_file.is_empty()
    }
    pub fn has_schematic(&self) -> bool {
        !self.schematic_file.is_empty()
    }
    pub fn has_both(&self) -> bool {
        self.has_pcb() && self.has_schematic()
    }
}

/// `GenerateDeterministicUuid` (`pads_common.cpp:36`).
///
/// FNV-1a 64-bit hashing of two salted copies of the identifier, formatted
/// into an RFC-4122 version-4 UUID string. Deterministic for cross-probe
/// linking between schematic and PCB imports.
pub fn generate_deterministic_uuid(identifier: &str) -> Kiid {
    const FNV_PRIME: u64 = 0x0000_0100_0000_01B3;
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;

    let fnv1a = |salt: &str, id: &str| -> u64 {
        let mut hash = FNV_OFFSET;
        for b in salt.bytes().chain(id.bytes()) {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(FNV_PRIME);
        }
        hash
    };

    let hash1 = fnv1a("PADS1:", identifier);
    let hash2 = fnv1a("PADS2:", identifier);

    // Version 4 UUID: set version bits.
    let version: u16 = ((hash1 as u16) & 0x0FFF) | 0x4000;
    // Variant bits: 10xx (RFC 4122 variant).
    let variant: u16 = ((hash2 >> 48) as u16 & 0x3FFF) | 0x8000;

    let s = format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        hash1 >> 32,
        (hash1 >> 16) & 0xFFFF,
        version,
        variant,
        hash2 & 0xFFFF_FFFF_FFFF
    );

    Kiid::from_string(&s)
}

/// `DetectPadsFileType` (`pads_common.cpp:98`). Examines the first line of the
/// file. Mirrors the C++ `rfind(prefix, 0) == 0` (anchored prefix) checks.
pub fn detect_pads_file_type(file_path: &Path) -> PadsFileType {
    let content = match std::fs::read(file_path) {
        Ok(c) => c,
        Err(_) => return PadsFileType::Unknown,
    };

    // First line up to the first '\n'.
    let line_end = content.iter().position(|&b| b == b'\n').unwrap_or(content.len());
    let line = String::from_utf8_lossy(&content[..line_end]);
    detect_pads_file_type_from_header(&line)
}

/// Header-string variant of [`detect_pads_file_type`], used directly by the
/// importer once the first line has been read.
pub fn detect_pads_file_type_from_header(line: &str) -> PadsFileType {
    if line.starts_with("*PADS-POWERPCB") || line.starts_with("!PADS-POWERPCB") {
        return PadsFileType::PcbAscii;
    }

    if line.starts_with("*PADS2000") || line.starts_with("!PADS2000") {
        return PadsFileType::PcbAscii;
    }

    if line.starts_with("*PADS-POWERLOGIC") || line.starts_with("!PADS-POWERLOGIC") {
        return PadsFileType::SchematicAscii;
    }

    if line.starts_with("*PADS-LOGIC") || line.starts_with("!PADS-LOGIC") {
        return PadsFileType::SchematicAscii;
    }

    PadsFileType::Unknown
}

/// `FindRelatedPadsFiles` (`pads_common.cpp:140`).
pub fn find_related_pads_files(file_path: &Path) -> RelatedFiles {
    let mut result = RelatedFiles::default();

    if !file_path.is_file() {
        return result;
    }

    let source_type = detect_pads_file_type(file_path);

    if source_type == PadsFileType::Unknown {
        return result;
    }

    let source_path_str = file_path.to_string_lossy().to_string();

    match source_type {
        PadsFileType::PcbAscii => result.pcb_file = source_path_str.clone(),
        PadsFileType::SchematicAscii => result.schematic_file = source_path_str.clone(),
        PadsFileType::Unknown => {}
    }

    let source_dir = match file_path.parent() {
        Some(d) => d,
        None => return result,
    };
    let source_base = file_path.file_stem().map(|s| s.to_string_lossy().to_string());

    let entries = match std::fs::read_dir(source_dir) {
        Ok(e) => e,
        Err(_) => return result,
    };

    let valid_exts = ["asc", "txt"];

    for entry in entries.flatten() {
        let candidate = entry.path();
        let candidate_str = candidate.to_string_lossy().to_string();

        if candidate_str == source_path_str {
            continue;
        }

        let ext_ok = candidate
            .extension()
            .map(|e| valid_exts.contains(&e.to_string_lossy().to_lowercase().as_str()))
            .unwrap_or(false);

        if !ext_ok {
            continue;
        }

        let matching_base =
            candidate.file_stem().map(|s| s.to_string_lossy().to_string()) == source_base;

        let candidate_type = detect_pads_file_type(&candidate);

        if source_type == PadsFileType::PcbAscii
            && candidate_type == PadsFileType::SchematicAscii
            && (matching_base || result.schematic_file.is_empty())
        {
            result.schematic_file = candidate_str;
            if matching_base {
                continue;
            }
        } else if source_type == PadsFileType::SchematicAscii
            && candidate_type == PadsFileType::PcbAscii
            && (matching_base || result.pcb_file.is_empty())
        {
            result.pcb_file = candidate_str;
            if matching_base {
                continue;
            }
        }
    }

    result
}

/// `ParseInt` (`pads_common.cpp:251`). Mirrors C++ `std::stoi`: skips leading
/// whitespace, parses an optional sign and leading decimal digits, stops at the
/// first non-digit, and returns `default` on no-digits or overflow.
pub fn parse_int(s: &str, default: i32) -> i32 {
    parse_leading_int(s).unwrap_or(default)
}

/// `ParseDouble` (`pads_common.cpp:270`). Mirrors C++ `std::stod`.
pub fn parse_double(s: &str, default: f64) -> f64 {
    parse_leading_double(s).unwrap_or(default)
}

/// `std::stoi`-like prefix integer parse.
fn parse_leading_int(s: &str) -> Option<i32> {
    let t = s.trim_start();
    let bytes = t.as_bytes();
    let mut i = 0;

    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }

    let digits_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }

    if i == digits_start {
        return None; // no digits
    }

    // std::stoi throws out_of_range on overflow -> default.
    t[..i].parse::<i64>().ok().and_then(|v| i32::try_from(v).ok())
}

/// `std::stod`-like prefix double parse.
fn parse_leading_double(s: &str) -> Option<f64> {
    let t = s.trim_start();
    let bytes = t.as_bytes();
    let mut i = 0;

    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }

    let mut saw_digit = false;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
        saw_digit = true;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
            saw_digit = true;
        }
    }

    if !saw_digit {
        return None;
    }

    // Exponent part.
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        let mut j = i + 1;
        if j < bytes.len() && (bytes[j] == b'+' || bytes[j] == b'-') {
            j += 1;
        }
        let exp_start = j;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if j > exp_start {
            i = j;
        }
    }

    match t[..i].parse::<f64>() {
        // std::stod returns ERANGE/out_of_range on overflow (e.g. 1e999) -> default.
        Ok(v) if v.is_finite() => Some(v),
        _ => None,
    }
}

/// `ConvertInvertedNetName` (`pads_common.cpp:289`). PADS "/" prefix → KiCad
/// overbar `~{...}`.
pub fn convert_inverted_net_name(net_name: &str) -> String {
    if net_name.is_empty() {
        return String::new();
    }

    if let Some(rest) = net_name.strip_prefix('/') {
        return format!("~{{{rest}}}");
    }

    net_name.to_string()
}

/// `PadsLineStyleToKiCad` (`pads_common.cpp:301`). The PADS style int is
/// interpreted as a signed `int8_t`.
pub fn pads_line_style_to_kicad(pads_style: i32) -> LineStyle {
    let s = (pads_style & 0xFF) as u8 as i8;

    match s {
        0 => LineStyle::Dash,
        1 => LineStyle::Solid,
        -1 => LineStyle::Solid,
        -2 => LineStyle::Dash,
        -3 => LineStyle::Dot,
        -4 => LineStyle::DashDot,
        -5 => LineStyle::DashDotDot,
        _ => LineStyle::Solid,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ported from qa/tests/common/io/pads/test_pads_common.cpp.

    #[test]
    fn uuid_deterministic() {
        let u1 = generate_deterministic_uuid("R1");
        let u2 = generate_deterministic_uuid("R1");
        assert_eq!(u1, u2);
        assert_eq!(u1.as_string(), u2.as_string());
    }

    #[test]
    fn uuid_different_inputs() {
        let u1 = generate_deterministic_uuid("R1");
        let u2 = generate_deterministic_uuid("R2");
        let u3 = generate_deterministic_uuid("C1");
        assert_ne!(u1, u2);
        assert_ne!(u1, u3);
        assert_ne!(u2, u3);
    }

    #[test]
    fn uuid_valid_format() {
        let s = generate_deterministic_uuid("U1").as_string();
        assert_eq!(s.len(), 36);
        let b = s.as_bytes();
        assert_eq!(b[8], b'-');
        assert_eq!(b[13], b'-');
        assert_eq!(b[18], b'-');
        assert_eq!(b[23], b'-');
        // version nibble at index 14
        assert_eq!(b[14], b'4');
    }

    #[test]
    fn uuid_empty_string() {
        assert_eq!(generate_deterministic_uuid("").as_string().len(), 36);
    }

    #[test]
    fn uuid_long_string() {
        let id = "VERY_LONG_COMPONENT_NAME_WITH_LOTS_OF_CHARACTERS_12345";
        let u = generate_deterministic_uuid(id);
        assert_eq!(u.as_string().len(), 36);
        assert_eq!(u, generate_deterministic_uuid(id));
    }

    #[test]
    fn uuid_cross_probe_consistency() {
        let a = generate_deterministic_uuid("PADS:IC_QUAD_NAND/U1");
        let b = generate_deterministic_uuid("PADS:IC_QUAD_NAND/U1");
        assert_eq!(a, b);
    }

    #[test]
    fn parse_int_valid() {
        assert_eq!(parse_int("42", 0), 42);
        assert_eq!(parse_int("-7", 0), -7);
        assert_eq!(parse_int("0", 0), 0);
        assert_eq!(parse_int("  123", 0), 123);
    }

    #[test]
    fn parse_int_invalid() {
        assert_eq!(parse_int("abc", 0), 0);
        assert_eq!(parse_int("", 0), 0);
        assert_eq!(parse_int("abc", 99), 99);
        assert_eq!(parse_int("12.5", 0), 12);
    }

    #[test]
    fn parse_int_overflow() {
        assert_eq!(parse_int("99999999999999999", -1), -1);
    }

    #[test]
    fn parse_double_valid() {
        assert!((parse_double("3.25", 0.0) - 3.25).abs() < 0.001);
        assert!((parse_double("-2.5", 0.0) - (-2.5)).abs() < 0.001);
        assert!((parse_double("0.0", 0.0)).abs() < 0.001);
        assert!((parse_double("100", 0.0) - 100.0).abs() < 0.001);
    }

    #[test]
    fn parse_double_invalid() {
        assert!((parse_double("xyz", 0.0)).abs() < 0.001);
        assert!((parse_double("", 0.0)).abs() < 0.001);
        assert!((parse_double("xyz", 1.5) - 1.5).abs() < 0.001);
    }

    #[test]
    fn parse_double_overflow() {
        assert!((parse_double("1e999", -1.0) - (-1.0)).abs() < 0.001);
    }

    #[test]
    fn line_style_known() {
        assert_eq!(pads_line_style_to_kicad(1), LineStyle::Solid);
        assert_eq!(pads_line_style_to_kicad(-1), LineStyle::Solid);
        assert_eq!(pads_line_style_to_kicad(-2), LineStyle::Dash);
        assert_eq!(pads_line_style_to_kicad(-3), LineStyle::Dot);
        assert_eq!(pads_line_style_to_kicad(-4), LineStyle::DashDot);
        assert_eq!(pads_line_style_to_kicad(-5), LineStyle::DashDotDot);
    }

    #[test]
    fn line_style_default_fallback() {
        assert_eq!(pads_line_style_to_kicad(0), LineStyle::Dash);
        assert_eq!(pads_line_style_to_kicad(42), LineStyle::Solid);
    }

    #[test]
    fn convert_inverted_net_name_inverted() {
        assert_eq!(convert_inverted_net_name("/CNTRL"), "~{CNTRL}");
        assert_eq!(convert_inverted_net_name("/RESET"), "~{RESET}");
        assert_eq!(convert_inverted_net_name("/CS"), "~{CS}");
    }

    #[test]
    fn convert_inverted_net_name_normal() {
        assert_eq!(convert_inverted_net_name("GND"), "GND");
        assert_eq!(convert_inverted_net_name("VCC"), "VCC");
        assert_eq!(convert_inverted_net_name("NET_1"), "NET_1");
    }

    #[test]
    fn convert_inverted_net_name_special() {
        assert_eq!(convert_inverted_net_name("$3.3V"), "$3.3V");
        assert_eq!(convert_inverted_net_name("A+B"), "A+B");
        assert_eq!(convert_inverted_net_name("NET 1"), "NET 1");
    }

    #[test]
    fn convert_inverted_net_name_empty_and_slash() {
        assert_eq!(convert_inverted_net_name(""), "");
        assert_eq!(convert_inverted_net_name("/"), "~{}");
    }

    #[test]
    fn detect_file_type_unknown() {
        assert_eq!(
            detect_pads_file_type(Path::new("/nonexistent/file.asc")),
            PadsFileType::Unknown
        );
    }

    #[test]
    fn detect_file_type_from_header() {
        assert_eq!(
            detect_pads_file_type_from_header("!PADS-POWERPCB-V10.0-BASIC-250L!"),
            PadsFileType::PcbAscii
        );
        assert_eq!(
            detect_pads_file_type_from_header("*PADS-POWERLOGIC-V9.5*"),
            PadsFileType::SchematicAscii
        );
        // Regression: code-page suffix on a logic header (issue 23420).
        assert_eq!(
            detect_pads_file_type_from_header("*PADS-LOGIC-V9.0-CP1250*"),
            PadsFileType::SchematicAscii
        );
        assert_eq!(detect_pads_file_type_from_header("garbage"), PadsFileType::Unknown);
    }

    #[test]
    fn find_related_nonexistent() {
        let r = find_related_pads_files(Path::new("/nonexistent/file.asc"));
        assert!(!r.has_pcb());
        assert!(!r.has_schematic());
    }

    #[test]
    fn related_files_has_methods() {
        let empty = RelatedFiles::default();
        assert!(!empty.has_pcb() && !empty.has_schematic() && !empty.has_both());

        let pcb_only = RelatedFiles { pcb_file: "test.asc".into(), ..Default::default() };
        assert!(pcb_only.has_pcb() && !pcb_only.has_schematic() && !pcb_only.has_both());

        let sch_only = RelatedFiles { schematic_file: "test.asc".into(), ..Default::default() };
        assert!(!sch_only.has_pcb() && sch_only.has_schematic() && !sch_only.has_both());

        let both = RelatedFiles { pcb_file: "p.asc".into(), schematic_file: "s.asc".into() };
        assert!(both.has_pcb() && both.has_schematic() && both.has_both());
    }
}
