//! `pads_attribute_mapper.cpp` / `.h` (`common/io/pads/`).
//!
//! Maps PADS attribute names to KiCad field names (case-insensitive), and
//! classifies whether an attribute is a standard field (Reference / Value /
//! Footprint).

use std::collections::BTreeMap;

/// `PADS_ATTRIBUTE_MAPPER` (`pads_attribute_mapper.h:34`).
#[derive(Debug, Clone)]
pub struct PadsAttributeMapper {
    standard_mappings: BTreeMap<String, &'static str>,
    custom_mappings: BTreeMap<String, String>,
}

impl PadsAttributeMapper {
    // Standard KiCad field names (`pads_attribute_mapper.h:102`).
    pub const FIELD_REFERENCE: &'static str = "Reference";
    pub const FIELD_VALUE: &'static str = "Value";
    pub const FIELD_FOOTPRINT: &'static str = "Footprint";
    pub const FIELD_DATASHEET: &'static str = "Datasheet";
    pub const FIELD_MPN: &'static str = "MPN";
    pub const FIELD_MANUFACTURER: &'static str = "Manufacturer";

    /// `PADS_ATTRIBUTE_MAPPER::PADS_ATTRIBUTE_MAPPER` (`pads_attribute_mapper.cpp:26`).
    pub fn new() -> Self {
        let mut m: BTreeMap<String, &'static str> = BTreeMap::new();

        for k in ["ref.des.", "ref des", "ref-des", "refdes", "reference"] {
            m.insert(k.into(), Self::FIELD_REFERENCE);
        }
        for k in ["part type", "part-type", "parttype", "value", "part_type"] {
            m.insert(k.into(), Self::FIELD_VALUE);
        }
        for k in ["pcb decal", "pcb_decal", "decal", "footprint", "pattern"] {
            m.insert(k.into(), Self::FIELD_FOOTPRINT);
        }
        for k in ["datasheet", "data sheet", "spec", "specification"] {
            m.insert(k.into(), Self::FIELD_DATASHEET);
        }
        for k in [
            "part number",
            "part_number",
            "partnumber",
            "pn",
            "mpn",
            "mfr part number",
            "mfr_part_number",
        ] {
            m.insert(k.into(), Self::FIELD_MPN);
        }
        for k in ["manufacturer", "mfr", "mfg", "vendor"] {
            m.insert(k.into(), Self::FIELD_MANUFACTURER);
        }

        PadsAttributeMapper {
            standard_mappings: m,
            custom_mappings: BTreeMap::new(),
        }
    }

    fn normalize_attr_name(name: &str) -> String {
        name.chars().map(|c| c.to_ascii_lowercase()).collect()
    }

    /// `GetKiCadFieldName` (`pads_attribute_mapper.cpp:87`). Custom mappings take
    /// precedence over standard ones; unknown names pass through unchanged.
    pub fn get_kicad_field_name(&self, pads_attr: &str) -> String {
        let normalized = Self::normalize_attr_name(pads_attr);

        if let Some(v) = self.custom_mappings.get(&normalized) {
            return v.clone();
        }

        if let Some(v) = self.standard_mappings.get(&normalized) {
            return (*v).to_string();
        }

        pads_attr.to_string()
    }

    pub fn is_standard_field(&self, pads_attr: &str) -> bool {
        self.is_reference_field(pads_attr)
            || self.is_value_field(pads_attr)
            || self.is_footprint_field(pads_attr)
    }

    pub fn is_reference_field(&self, pads_attr: &str) -> bool {
        self.get_kicad_field_name(pads_attr) == Self::FIELD_REFERENCE
    }

    pub fn is_value_field(&self, pads_attr: &str) -> bool {
        self.get_kicad_field_name(pads_attr) == Self::FIELD_VALUE
    }

    pub fn is_footprint_field(&self, pads_attr: &str) -> bool {
        self.get_kicad_field_name(pads_attr) == Self::FIELD_FOOTPRINT
    }

    /// `AddMapping` (`pads_attribute_mapper.cpp:135`).
    pub fn add_mapping(&mut self, pads_attr: &str, kicad_field: &str) {
        let normalized = Self::normalize_attr_name(pads_attr);
        self.custom_mappings.insert(normalized, kicad_field.to_string());
    }

    pub fn mappings(&self) -> &BTreeMap<String, String> {
        &self.custom_mappings
    }
}

impl Default for PadsAttributeMapper {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    type M = PadsAttributeMapper;

    // Ported from qa/tests/common/io/pads/test_pads_attribute_mapper.cpp.

    #[test]
    fn reference_field_mapping() {
        let m = M::new();
        assert_eq!(m.get_kicad_field_name("Ref.Des."), M::FIELD_REFERENCE);
        assert_eq!(m.get_kicad_field_name("REF.DES."), M::FIELD_REFERENCE);
        assert_eq!(m.get_kicad_field_name("Ref Des"), M::FIELD_REFERENCE);
        assert_eq!(m.get_kicad_field_name("REFDES"), M::FIELD_REFERENCE);
        assert_eq!(m.get_kicad_field_name("Reference"), M::FIELD_REFERENCE);
        assert!(m.is_reference_field("Ref.Des."));
        assert!(m.is_reference_field("refdes"));
        assert!(!m.is_reference_field("Part Type"));
    }

    #[test]
    fn value_field_mapping() {
        let m = M::new();
        assert_eq!(m.get_kicad_field_name("Part Type"), M::FIELD_VALUE);
        assert_eq!(m.get_kicad_field_name("PART TYPE"), M::FIELD_VALUE);
        assert_eq!(m.get_kicad_field_name("PartType"), M::FIELD_VALUE);
        assert_eq!(m.get_kicad_field_name("VALUE"), M::FIELD_VALUE);
        assert_eq!(m.get_kicad_field_name("Part_Type"), M::FIELD_VALUE);
        assert!(m.is_value_field("Part Type"));
        assert!(m.is_value_field("value"));
        assert!(!m.is_value_field("Ref.Des."));
    }

    #[test]
    fn footprint_field_mapping() {
        let m = M::new();
        assert_eq!(m.get_kicad_field_name("PCB Decal"), M::FIELD_FOOTPRINT);
        assert_eq!(m.get_kicad_field_name("PCB_DECAL"), M::FIELD_FOOTPRINT);
        assert_eq!(m.get_kicad_field_name("DECAL"), M::FIELD_FOOTPRINT);
        assert_eq!(m.get_kicad_field_name("Footprint"), M::FIELD_FOOTPRINT);
        assert_eq!(m.get_kicad_field_name("Pattern"), M::FIELD_FOOTPRINT);
        assert!(m.is_footprint_field("PCB Decal"));
        assert!(m.is_footprint_field("decal"));
        assert!(!m.is_footprint_field("Value"));
    }

    #[test]
    fn datasheet_field_mapping() {
        let m = M::new();
        assert_eq!(m.get_kicad_field_name("Datasheet"), M::FIELD_DATASHEET);
        assert_eq!(m.get_kicad_field_name("Data Sheet"), M::FIELD_DATASHEET);
        assert_eq!(m.get_kicad_field_name("SPEC"), M::FIELD_DATASHEET);
        assert_eq!(m.get_kicad_field_name("Specification"), M::FIELD_DATASHEET);
    }

    #[test]
    fn mpn_field_mapping() {
        let m = M::new();
        assert_eq!(m.get_kicad_field_name("Part Number"), M::FIELD_MPN);
        assert_eq!(m.get_kicad_field_name("PART_NUMBER"), M::FIELD_MPN);
        assert_eq!(m.get_kicad_field_name("PartNumber"), M::FIELD_MPN);
        assert_eq!(m.get_kicad_field_name("PN"), M::FIELD_MPN);
        assert_eq!(m.get_kicad_field_name("MPN"), M::FIELD_MPN);
        assert_eq!(m.get_kicad_field_name("Mfr Part Number"), M::FIELD_MPN);
    }

    #[test]
    fn manufacturer_field_mapping() {
        let m = M::new();
        assert_eq!(m.get_kicad_field_name("Manufacturer"), M::FIELD_MANUFACTURER);
        assert_eq!(m.get_kicad_field_name("MFR"), M::FIELD_MANUFACTURER);
        assert_eq!(m.get_kicad_field_name("MFG"), M::FIELD_MANUFACTURER);
        assert_eq!(m.get_kicad_field_name("Vendor"), M::FIELD_MANUFACTURER);
    }

    #[test]
    fn unknown_attribute_passthrough() {
        let m = M::new();
        assert_eq!(m.get_kicad_field_name("CustomField"), "CustomField");
        assert_eq!(m.get_kicad_field_name("My Custom Attr"), "My Custom Attr");
        assert_eq!(m.get_kicad_field_name("XYZ_123"), "XYZ_123");
        assert!(!m.is_standard_field("CustomField"));
        assert!(!m.is_reference_field("CustomField"));
        assert!(!m.is_value_field("CustomField"));
        assert!(!m.is_footprint_field("CustomField"));
    }

    #[test]
    fn case_insensitivity() {
        let m = M::new();
        assert_eq!(m.get_kicad_field_name("ref.des."), M::FIELD_REFERENCE);
        assert_eq!(m.get_kicad_field_name("REF.DES."), M::FIELD_REFERENCE);
        assert_eq!(m.get_kicad_field_name("Ref.Des."), M::FIELD_REFERENCE);
        assert_eq!(m.get_kicad_field_name("rEf.dEs."), M::FIELD_REFERENCE);
        assert!(m.is_standard_field("REF.DES."));
        assert!(m.is_standard_field("ref.des."));
        assert!(m.is_standard_field("PART TYPE"));
        assert!(m.is_standard_field("pcb decal"));
    }

    #[test]
    fn is_standard_field_method() {
        let m = M::new();
        assert!(m.is_standard_field("Ref.Des."));
        assert!(m.is_standard_field("Part Type"));
        assert!(m.is_standard_field("PCB Decal"));
        assert!(!m.is_standard_field("Part Number"));
        assert!(!m.is_standard_field("Manufacturer"));
        assert!(!m.is_standard_field("Datasheet"));
    }

    #[test]
    fn custom_mapping_override() {
        let mut m = M::new();
        m.add_mapping("Part Type", "CustomValue");
        assert_eq!(m.get_kicad_field_name("Part Type"), "CustomValue");
        assert_eq!(m.get_kicad_field_name("PART TYPE"), "CustomValue");
        assert_eq!(m.get_kicad_field_name("Ref.Des."), M::FIELD_REFERENCE);
    }

    #[test]
    fn custom_mapping_new() {
        let mut m = M::new();
        m.add_mapping("My PADS Attr", "MyKiCadField");
        assert_eq!(m.get_kicad_field_name("My PADS Attr"), "MyKiCadField");
        assert_eq!(m.get_kicad_field_name("MY PADS ATTR"), "MyKiCadField");
        assert_eq!(m.mappings().len(), 1);
        assert_eq!(m.mappings().get("my pads attr").unwrap(), "MyKiCadField");
    }

    #[test]
    fn multiple_custom_mappings() {
        let mut m = M::new();
        m.add_mapping("Attr1", "Field1");
        m.add_mapping("Attr2", "Field2");
        m.add_mapping("Attr3", "Field3");
        assert_eq!(m.get_kicad_field_name("Attr1"), "Field1");
        assert_eq!(m.get_kicad_field_name("Attr2"), "Field2");
        assert_eq!(m.get_kicad_field_name("Attr3"), "Field3");
        assert_eq!(m.mappings().len(), 3);
    }

    #[test]
    fn field_constants() {
        assert_eq!(M::FIELD_REFERENCE, "Reference");
        assert_eq!(M::FIELD_VALUE, "Value");
        assert_eq!(M::FIELD_FOOTPRINT, "Footprint");
        assert_eq!(M::FIELD_DATASHEET, "Datasheet");
        assert_eq!(M::FIELD_MPN, "MPN");
        assert_eq!(M::FIELD_MANUFACTURER, "Manufacturer");
    }
}
