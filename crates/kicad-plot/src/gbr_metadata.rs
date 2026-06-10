//! Gerber metadata (X2 attributes) — port of `include/gbr_metadata.h`,
//! `include/gbr_netlist_metadata.h` and `common/gbr_metadata.cpp`.

/// `GBR_APERTURE_METADATA::GBR_APERTURE_ATTRIB` (`gbr_metadata.h:92`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GbrApertureAttrib {
    #[default]
    None,
    EtchedCmp,
    Conductor,
    EdgeCut,
    NonConductor,
    ViaPad,
    ComponentPad,
    SmdPadSmDef,
    SmdPadCuDef,
    BgaPadSmDef,
    BgaPadCuDef,
    ConnectorPad,
    WasherPad,
    TestPoint,
    FiducialGlbl,
    FiducialLocal,
    HeatsinkPad,
    CastellatedPad,
    CastellatedDrill,
    PressfitDrill,
    ViaDrill,
    BackDrill,
    CmpDrill,
    CmpOblongDrill,
    CmpPosition,
    Pad1Pos,
    PadOtherPos,
    CmpBody,
    CmpLead2Lead,
    CmpFootprint,
    CmpCourtyard,
    Other,
}

impl GbrApertureAttrib {
    /// Stable integer id, mirroring the C++ enum values (used for aperture
    /// dedup comparisons).
    pub fn as_int(self) -> i32 {
        self as i32
    }

    /// `GBR_APERTURE_METADATA::FormatAttribute` (`gbr_metadata.cpp:157`).
    ///
    /// Returns the full command string corresponding to the aperture
    /// attribute, like `%TA.AperFunction,<function>*%\n`.
    pub fn format_attribute(self, use_x1_structured_comment: bool, custom_attribute: &str) -> String {
        let mut comment_string = ""; // optional G04 comment line before the TA. line
        let mut owned;

        let attribute_string: &str = match self {
            GbrApertureAttrib::None => "",
            GbrApertureAttrib::EtchedCmp => "TA.AperFunction,EtchedComponent",
            GbrApertureAttrib::Conductor => "TA.AperFunction,Conductor",
            GbrApertureAttrib::EdgeCut => "TA.AperFunction,Profile",
            GbrApertureAttrib::ViaPad => "TA.AperFunction,ViaPad",
            GbrApertureAttrib::NonConductor => "TA.AperFunction,NonConductor",
            GbrApertureAttrib::ComponentPad => "TA.AperFunction,ComponentPad",
            GbrApertureAttrib::SmdPadSmDef => "TA.AperFunction,SMDPad,SMDef",
            GbrApertureAttrib::SmdPadCuDef => "TA.AperFunction,SMDPad,CuDef",
            GbrApertureAttrib::BgaPadSmDef => "TA.AperFunction,BGAPad,SMDef",
            GbrApertureAttrib::BgaPadCuDef => "TA.AperFunction,BGAPad,CuDef",
            GbrApertureAttrib::ConnectorPad => "TA.AperFunction,ConnectorPad",
            GbrApertureAttrib::WasherPad => "TA.AperFunction,WasherPad",
            GbrApertureAttrib::HeatsinkPad => "TA.AperFunction,HeatsinkPad",
            GbrApertureAttrib::TestPoint => "TA.AperFunction,TestPad",
            GbrApertureAttrib::FiducialGlbl => "TA.AperFunction,FiducialPad,Global",
            GbrApertureAttrib::FiducialLocal => "TA.AperFunction,FiducialPad,Local",
            GbrApertureAttrib::CastellatedPad => "TA.AperFunction,CastellatedPad",
            GbrApertureAttrib::CastellatedDrill => "TA.AperFunction,CastellatedDrill",
            GbrApertureAttrib::ViaDrill => "TA.AperFunction,ViaDrill",
            GbrApertureAttrib::BackDrill => "TA.AperFunction,BackDrill",
            GbrApertureAttrib::CmpDrill => "TA.AperFunction,ComponentDrill",
            GbrApertureAttrib::PressfitDrill => "TA.AperFunction,ComponentDrill,PressFit",
            GbrApertureAttrib::CmpOblongDrill => {
                comment_string = "aperture for slot hole";
                "TA.AperFunction,ComponentDrill"
            }
            GbrApertureAttrib::CmpPosition => "TA.AperFunction,ComponentMain",
            GbrApertureAttrib::Pad1Pos => "TA.AperFunction,ComponentPin",
            GbrApertureAttrib::PadOtherPos => "TA.AperFunction,ComponentPin",
            GbrApertureAttrib::CmpBody => "TA.AperFunction,ComponentOutline,Body",
            GbrApertureAttrib::CmpLead2Lead => "TA.AperFunction,ComponentOutline,Lead2Lead",
            GbrApertureAttrib::CmpFootprint => "TA.AperFunction,ComponentOutline,Footprint",
            GbrApertureAttrib::CmpCourtyard => "TA.AperFunction,ComponentOutline,Courtyard",
            GbrApertureAttrib::Other => {
                owned = String::from("TA.AperFunction,Other,");
                owned.push_str(custom_attribute);
                &owned
            }
        };

        let mut full_attribute_string = String::new();
        let mut eol_string = "";

        if !attribute_string.is_empty() {
            if !comment_string.is_empty() {
                full_attribute_string.push_str("G04 ");
                full_attribute_string.push_str(comment_string);
                full_attribute_string.push_str("*\n");
            }

            if use_x1_structured_comment {
                full_attribute_string.push_str("G04 #@! ");
                eol_string = "*\n";
            } else {
                full_attribute_string.push('%');
                eol_string = "*%\n";
            }
        }

        full_attribute_string.push_str(attribute_string);
        full_attribute_string.push_str(eol_string);

        full_attribute_string
    }
}

/// `GBR_APERTURE_METADATA` (`gbr_metadata.h:89`).
#[derive(Debug, Clone, Default)]
pub struct GbrApertureMetadata {
    pub apert_attribute: GbrApertureAttrib,
    pub custom_attribute: String,
}

impl GbrApertureMetadata {
    /// `GBR_APERTURE_METADATA::FormatAttribute( bool )`.
    pub fn format_attribute(&self, use_x1_structured_comment: bool) -> String {
        self.apert_attribute
            .format_attribute(use_x1_structured_comment, &self.custom_attribute)
    }
}

/// `GBR_NETLIST_METADATA::GBR_NETINFO_*` (`gbr_netlist_metadata.h:157`).
pub const GBR_NETINFO_UNSPECIFIED: i32 = 0;
pub const GBR_NETINFO_PAD: i32 = 1;
pub const GBR_NETINFO_NET: i32 = 2;
pub const GBR_NETINFO_CMP: i32 = 4;
/// Flashed pads use the full attribute set.
pub const GBR_NETINFO_ALL: i32 = GBR_NETINFO_PAD | GBR_NETINFO_NET | GBR_NETINFO_CMP;

/// `GBR_DATA_FIELD` (`gbr_netlist_metadata.h:102`).
#[derive(Debug, Clone, Default)]
pub struct GbrDataField {
    field: String,
    use_utf8: bool,
    escape_string: bool,
}

impl GbrDataField {
    pub fn clear(&mut self) {
        self.field.clear();
        self.use_utf8 = false;
        self.escape_string = false;
    }

    pub fn get_value(&self) -> &str {
        &self.field
    }

    pub fn set_field(&mut self, field: &str, use_utf8: bool, escape_string: bool) {
        self.field = field.to_owned();
        self.use_utf8 = use_utf8;
        self.escape_string = escape_string;
    }

    pub fn is_empty(&self) -> bool {
        self.field.is_empty()
    }

    /// `GBR_DATA_FIELD::GetGerberString` (`gbr_metadata.cpp:510`).
    pub fn get_gerber_string(&self) -> String {
        if self.field.is_empty() {
            String::new()
        } else {
            convert_not_allowed_chars_in_gerber(&self.field, self.use_utf8, self.escape_string)
        }
    }
}

/// `GBR_NETLIST_METADATA` (`gbr_netlist_metadata.h:151`).
#[derive(Debug, Clone, Default)]
pub struct GbrNetlistMetadata {
    /// The type of net info (OR of `GBR_NETINFO_*`).
    pub net_attrib_type: i32,
    /// True if a pad of a footprint cannot be connected.
    pub not_in_net: bool,
    /// For a flashed pad: the pad name (TO.P attribute).
    pub padname: GbrDataField,
    /// For a pad: the pin function.
    pub pad_pin_function: GbrDataField,
    /// The component reference parent of the data.
    pub cmpref: String,
    /// For items associated to a net: the netname.
    pub netname: String,
    /// A string printed after %TO object attributes, "as this".
    pub extra_data: String,
    /// If true, do not clear all attributes when an attribute has changed.
    pub try_keep_previous_attributes: bool,
}

/// `GBR_METADATA` (`gbr_metadata.h:220`).
#[derive(Debug, Clone, Default)]
pub struct GbrMetadata {
    pub aperture_metadata: GbrApertureMetadata,
    pub netlist_metadata: GbrNetlistMetadata,
    is_copper: bool,
}

impl GbrMetadata {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_aperture_attrib(&mut self, attrib: GbrApertureAttrib) {
        self.aperture_metadata.apert_attribute = attrib;
    }

    pub fn set_custom_aperture_attrib(&mut self, custom: &str) {
        self.aperture_metadata.apert_attribute = GbrApertureAttrib::Other;
        self.aperture_metadata.custom_attribute = custom.to_owned();
    }

    pub fn get_aperture_attrib(&self) -> GbrApertureAttrib {
        self.aperture_metadata.apert_attribute
    }

    pub fn get_custom_attribute(&self) -> &str {
        &self.aperture_metadata.custom_attribute
    }

    pub fn set_net_attrib_type(&mut self, net_attrib_type: i32) {
        self.netlist_metadata.net_attrib_type = net_attrib_type;
    }

    pub fn get_net_attrib_type(&self) -> i32 {
        self.netlist_metadata.net_attrib_type
    }

    pub fn set_net_name(&mut self, netname: &str) {
        self.netlist_metadata.netname = netname.to_owned();
    }

    pub fn set_pad_name(&mut self, padname: &str, use_utf8: bool, escape_string: bool) {
        self.netlist_metadata.padname.set_field(padname, use_utf8, escape_string);
    }

    pub fn set_pad_pin_function(&mut self, function: &str, use_utf8: bool, escape_string: bool) {
        self.netlist_metadata.pad_pin_function.set_field(function, use_utf8, escape_string);
    }

    pub fn set_cmp_reference(&mut self, reference: &str) {
        self.netlist_metadata.cmpref = reference.to_owned();
    }

    pub fn is_copper(&self) -> bool {
        self.is_copper
    }

    pub fn set_copper(&mut self, value: bool) {
        self.is_copper = value;
    }
}

/// `ConvertNotAllowedCharsInGerber` (`gbr_metadata.cpp:448`).
///
/// Normalize `string`: escape unauthorized codes (`,` `*` `%` `\` and,
/// when quoting, `"`) to `\uXXXX` sequences; when `allow_utf8_chars` is
/// false also escape any code > 0x7F.
pub fn convert_not_allowed_chars_in_gerber(
    string: &str,
    allow_utf8_chars: bool,
    quote_string: bool,
) -> String {
    let mut txt = String::new();

    if quote_string {
        txt.push('"');
    }

    for code in string.chars() {
        let mut convert = false;

        match code {
            '\\' | '%' | '*' | ',' => convert = true,
            '"' if quote_string => convert = true,
            _ => {}
        }

        if !allow_utf8_chars && (code as u32) > 0x7F {
            convert = true;
        }

        if convert {
            // Convert code to 4 hexadecimal digit (Gerber allows only 4
            // hexadecimal digits) in escape seq "\uXXXX"
            txt.push_str(&format!("\\u{:04X}", (code as u32) & 0xFFFF));
        } else {
            txt.push(code);
        }
    }

    if quote_string {
        txt.push('"');
    }

    txt
}

/// `FormatStringToGerber` (`gbr_metadata.cpp:525`).
pub fn format_string_to_gerber(string: &str) -> String {
    let chars: Vec<char> = string.chars().collect();

    if !chars.is_empty() && (chars[0] != '"' || chars[chars.len() - 1] != '"') {
        convert_not_allowed_chars_in_gerber(string, false, false)
    } else {
        string.to_owned()
    }
}

/// `GbrMakeProjectGUIDfromString` (`gbr_metadata.cpp:82`): build a RFC4122
/// version 4 - formatted GUID from a project name.
pub fn gbr_make_project_guid_from_string(text: &str) -> String {
    let mut bname: Vec<u32> = text.chars().map(|c| c as u32).collect();

    while bname.len() < 16 {
        bname.push('X' as u32);
    }

    let mut guid = String::with_capacity(36);
    let mut chr_idx = 0usize;

    // Output the 8 first hex digits:
    for _ in 0..4 {
        let cc = bname[chr_idx] & 0xFF;
        chr_idx += 1;
        guid.push_str(&format!("{:02x}", cc));
    }

    // Output the 4 next hex digits:
    guid.push('-');

    for _ in 0..2 {
        let cc = bname[chr_idx] & 0xFF;
        chr_idx += 1;
        guid.push_str(&format!("{:02x}", cc));
    }

    // Output the 4 next hex digits (UUID version and 3 digits):
    guid.push_str("-4"); // first digit: UUID version 4 (M = 4)
    {
        let mut cc = (bname[chr_idx] << 4) & 0xFF0;
        chr_idx += 1;
        cc += (bname[chr_idx] >> 4) & 0x0F;
        guid.push_str(&format!("{:03x}", cc));
    }

    // Output the 4 next hex digits (UUID variant and 3 digits):
    guid.push_str("-9"); // first digit: UUID variant 1 (N = 9)
    {
        let mut cc = (bname[chr_idx] & 0x0F) << 8;
        chr_idx += 1;
        cc += bname[chr_idx] & 0xFF;
        chr_idx += 1;
        guid.push_str(&format!("{:03x}", cc));
    }

    // Output the 12 last hex digits:
    guid.push('-');

    for _ in 0..6 {
        let cc = bname[chr_idx] & 0xFF;
        chr_idx += 1;
        guid.push_str(&format!("{:02x}", cc));
    }

    guid
}

// Netname and pad num fields cannot be empty in Gerber files.
const NO_NET_NAME: &str = "N/C"; // net name of not connected pads
const NO_PAD_NAME: &str = ""; // pad name of pads without pad name/number

/// `FormatNetAttribute` (`gbr_metadata.cpp:555`).
///
/// Generate the string to set a net attribute for a graphic object.
/// Returns `(printed_text, clear_previous_attributes)` wrapped in `Some`,
/// or `None` when nothing can be done. `last_net_attributes` is the current
/// full set of attributes (the object attributes dictionary) and is updated.
pub fn format_net_attribute(
    last_net_attributes: &mut String,
    data: &GbrNetlistMetadata,
    use_x1_structured_comment: bool,
) -> Option<(String, bool)> {
    let mut clear_previous_attributes = false;

    let (prepend_string, eol_string) = if use_x1_structured_comment {
        ("G04 #@! ", "*\n")
    } else {
        ("%", "*%\n")
    };

    if data.net_attrib_type == GBR_NETINFO_UNSPECIFIED {
        return None; // idle command: do nothing
    }

    let mut pad_attribute_string = String::new();
    let mut net_attribute_string = String::new();
    let mut cmp_attribute_string = String::new();

    if data.net_attrib_type & GBR_NETINFO_PAD != 0 {
        // print info associated to a flashed pad (cmpref, pad name, and
        // optionally pin function); example: %TO.P,R5,3*%
        pad_attribute_string.push_str(prepend_string);
        pad_attribute_string.push_str("TO.P,");
        pad_attribute_string.push_str(&format_string_to_gerber(&data.cmpref));
        pad_attribute_string.push(',');

        if data.padname.is_empty() {
            // Happens for "mechanical" or never connected pads
            pad_attribute_string.push_str(&format_string_to_gerber(NO_PAD_NAME));
        } else {
            pad_attribute_string.push_str(&data.padname.get_gerber_string());

            // The pin function exists only for named pads
            if !data.pad_pin_function.is_empty() {
                pad_attribute_string.push(',');
                pad_attribute_string.push_str(&data.pad_pin_function.get_gerber_string());
            }
        }

        pad_attribute_string.push_str(eol_string);
    }

    if data.net_attrib_type & GBR_NETINFO_NET != 0 {
        // print info associated to a net; example: %TO.N,Clk3*%
        net_attribute_string.push_str(prepend_string);
        net_attribute_string.push_str("TO.N,");

        if data.netname.is_empty() {
            if data.not_in_net {
                // The net name must be left empty
            } else {
                net_attribute_string.push_str(&format_string_to_gerber(NO_NET_NAME));
            }
        } else {
            net_attribute_string.push_str(&format_string_to_gerber(&data.netname));
        }

        net_attribute_string.push_str(eol_string);
    }

    if (data.net_attrib_type & GBR_NETINFO_CMP != 0)
        && (data.net_attrib_type & GBR_NETINFO_PAD == 0)
    {
        // print info associated to a footprint; example: %TO.C,R2*%
        cmp_attribute_string.push_str(prepend_string);
        cmp_attribute_string.push_str("TO.C,");
        cmp_attribute_string.push_str(&format_string_to_gerber(&data.cmpref));
        cmp_attribute_string.push_str(eol_string);
    }

    // the full list of requested attributes:
    let full_attribute_string =
        format!("{}{}{}", pad_attribute_string, net_attribute_string, cmp_attribute_string);

    // the short list of requested attributes (only modified or new
    // attributes are stored here):
    let mut short_attribute_string = String::new();
    let mut printed_text = String::new();

    if *last_net_attributes != full_attribute_string {
        let mut clear_dict = false;

        if last_net_attributes.contains("TO.P,") {
            if pad_attribute_string.is_empty() {
                if data.try_keep_previous_attributes {
                    short_attribute_string
                        .insert_str(0, &format!("{}TO.P{}", prepend_string, eol_string));
                } else {
                    clear_dict = true;
                }
            } else if !last_net_attributes.contains(&pad_attribute_string) {
                short_attribute_string.push_str(&pad_attribute_string);
            }
        } else {
            short_attribute_string.push_str(&pad_attribute_string);
        }

        if last_net_attributes.contains("TO.N,") {
            if net_attribute_string.is_empty() {
                if data.try_keep_previous_attributes {
                    short_attribute_string
                        .insert_str(0, &format!("{}TO.N{}", prepend_string, eol_string));
                } else {
                    clear_dict = true;
                }
            } else if !last_net_attributes.contains(&net_attribute_string) {
                short_attribute_string.push_str(&net_attribute_string);
            }
        } else {
            short_attribute_string.push_str(&net_attribute_string);
        }

        if last_net_attributes.contains("TO.C,") {
            if cmp_attribute_string.is_empty() {
                if data.try_keep_previous_attributes {
                    // the attribute is cleared only if there is no pad attribute
                    if pad_attribute_string.is_empty() {
                        short_attribute_string
                            .insert_str(0, &format!("{}TO.C{}", prepend_string, eol_string));
                    }
                } else {
                    clear_dict = true;
                }
            } else if !last_net_attributes.contains(&cmp_attribute_string) {
                short_attribute_string.push_str(&cmp_attribute_string);
            }
        } else {
            short_attribute_string.push_str(&cmp_attribute_string);
        }

        clear_previous_attributes = clear_dict;

        *last_net_attributes = full_attribute_string.clone();

        if clear_dict {
            printed_text = full_attribute_string;
        } else {
            printed_text = short_attribute_string;
        }
    }

    Some((printed_text, clear_previous_attributes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_aperture_attribute() {
        assert_eq!(
            GbrApertureAttrib::Conductor.format_attribute(false, ""),
            "%TA.AperFunction,Conductor*%\n"
        );
        assert_eq!(
            GbrApertureAttrib::Conductor.format_attribute(true, ""),
            "G04 #@! TA.AperFunction,Conductor*\n"
        );
        assert_eq!(GbrApertureAttrib::None.format_attribute(false, ""), "");
        assert_eq!(
            GbrApertureAttrib::CmpOblongDrill.format_attribute(false, ""),
            "G04 aperture for slot hole*\n%TA.AperFunction,ComponentDrill*%\n"
        );
        assert_eq!(
            GbrApertureAttrib::Other.format_attribute(false, "MyAttr"),
            "%TA.AperFunction,Other,MyAttr*%\n"
        );
    }

    #[test]
    fn escapes_gerber_chars() {
        assert_eq!(format_string_to_gerber("a,b"), "a\\u002Cb");
        assert_eq!(format_string_to_gerber("a*b"), "a\\u002Ab");
        assert_eq!(format_string_to_gerber("net"), "net");
        // non-ASCII7 escaped
        assert_eq!(format_string_to_gerber("é"), "\\u00E9");
    }

    #[test]
    fn net_attribute_full_set_then_change() {
        let mut dict = String::new();

        let mut data = GbrNetlistMetadata {
            net_attrib_type: GBR_NETINFO_PAD | GBR_NETINFO_NET,
            cmpref: "R5".to_owned(),
            netname: "Clk3".to_owned(),
            ..Default::default()
        };
        data.padname.set_field("3", false, false);

        let (text, clear) = format_net_attribute(&mut dict, &data, false).unwrap();
        assert!(!clear);
        assert_eq!(text, "%TO.P,R5,3*%\n%TO.N,Clk3*%\n");

        // Same attributes again: nothing to print
        let (text, clear) = format_net_attribute(&mut dict, &data, false).unwrap();
        assert!(!clear);
        assert_eq!(text, "");

        // Net change only: only the net attribute is re-printed
        data.netname = "Clk4".to_owned();
        let (text, _) = format_net_attribute(&mut dict, &data, false).unwrap();
        assert_eq!(text, "%TO.N,Clk4*%\n");
    }

    #[test]
    fn project_guid() {
        let guid = gbr_make_project_guid_from_string("test");
        assert_eq!(guid.len(), 36);
        // RFC4122 shape: 8-4-4-4-12 with version '4' and variant '9'
        let parts: Vec<&str> = guid.split('-').collect();
        assert_eq!(parts.len(), 5);
        assert!(parts[2].starts_with('4'));
        assert!(parts[3].starts_with('9'));
    }
}
