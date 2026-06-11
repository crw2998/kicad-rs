//! `pads_layer_mapper.cpp` / `.h` (`pcbnew/pcb_io/pads/`).
//!
//! Maps PADS layer numbers and names to KiCad `PcbLayerId`s and builds the
//! input-layer descriptions used by the layer-mapping dialog.

use std::collections::BTreeMap;

use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;

/// `PADS_LAYER_TYPE` (`pads_layer_mapper.h:36`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadsLayerType {
    Unknown,
    CopperTop,
    CopperBottom,
    CopperInner,
    SilkscreenTop,
    SilkscreenBottom,
    SoldermaskTop,
    SoldermaskBottom,
    PasteTop,
    PasteBottom,
    AssemblyTop,
    AssemblyBottom,
    Documentation,
    BoardOutline,
    DrillDrawing,
}

/// `PADS_LAYER_INFO` (`pads_layer_mapper.h:59`).
#[derive(Debug, Clone)]
pub struct PadsLayerInfo {
    pub pads_layer_num: i32,
    pub name: String,
    pub layer_type: PadsLayerType,
    pub required: bool,
}

/// `INPUT_LAYER_DESC` (`pcb_io/common/plugin_common_layer_mapping.h`), modeled
/// locally with the fields the PADS importer populates.
#[derive(Debug, Clone)]
pub struct InputLayerDesc {
    pub name: String,
    pub permitted_layers: Lset,
    pub auto_map_layer: PcbLayerId,
    pub required: bool,
}

/// `PADS_LAYER_MAPPER` (`pads_layer_mapper.h:81`).
#[derive(Debug, Clone)]
pub struct PadsLayerMapper {
    copper_layer_count: i32,
    layer_name_map: BTreeMap<String, PadsLayerType>,
}

impl PadsLayerMapper {
    // Well-known PADS layer numbers (`pads_layer_mapper.h:160`).
    pub const LAYER_PAD_STACK_TOP: i32 = -2;
    pub const LAYER_PAD_STACK_BOTTOM: i32 = -1;
    pub const LAYER_PAD_STACK_INNER: i32 = 0;
    pub const LAYER_DRILL_DRAWING: i32 = 18;
    pub const LAYER_DIMENSIONS: i32 = 19;
    pub const LAYER_PLACEMENT_OUTLINE: i32 = 20;
    pub const LAYER_ASSEMBLY_TOP: i32 = 21;
    pub const LAYER_ASSEMBLY_BOTTOM: i32 = 22;
    pub const LAYER_SOLDERMASK_TOP: i32 = 25;
    pub const LAYER_SILKSCREEN_TOP: i32 = 26;
    pub const LAYER_SILKSCREEN_BOTTOM: i32 = 27;
    pub const LAYER_SOLDERMASK_BOTTOM: i32 = 28;
    pub const LAYER_PASTE_TOP: i32 = 29;
    pub const LAYER_PASTE_BOTTOM: i32 = 30;
    pub const LAYER_BOARD_OUTLINE: i32 = 1;

    /// `PADS_LAYER_MAPPER::PADS_LAYER_MAPPER` (`pads_layer_mapper.cpp:28`).
    pub fn new() -> Self {
        let mut m: BTreeMap<String, PadsLayerType> = BTreeMap::new();

        for k in ["silkscreen top", "silk top", "sst", "top silk", "top overlay"] {
            m.insert(k.into(), PadsLayerType::SilkscreenTop);
        }
        for k in ["silkscreen bottom", "silk bottom", "ssb", "bottom silk", "bottom overlay"] {
            m.insert(k.into(), PadsLayerType::SilkscreenBottom);
        }
        for k in ["solder mask top", "soldermask top", "smt", "top mask", "top solder mask"] {
            m.insert(k.into(), PadsLayerType::SoldermaskTop);
        }
        for k in [
            "solder mask bottom",
            "soldermask bottom",
            "smb",
            "bottom mask",
            "bottom solder mask",
        ] {
            m.insert(k.into(), PadsLayerType::SoldermaskBottom);
        }
        for k in ["paste top", "paste mask top", "solder paste top", "top paste"] {
            m.insert(k.into(), PadsLayerType::PasteTop);
        }
        for k in ["paste bottom", "paste mask bottom", "solder paste bottom", "bottom paste"] {
            m.insert(k.into(), PadsLayerType::PasteBottom);
        }
        for k in ["assembly top", "top assembly", "assy top", "component outline top"] {
            m.insert(k.into(), PadsLayerType::AssemblyTop);
        }
        for k in ["assembly bottom", "bottom assembly", "assy bottom", "component outline bottom"] {
            m.insert(k.into(), PadsLayerType::AssemblyBottom);
        }
        for k in ["board outline", "board", "outline", "board geometry"] {
            m.insert(k.into(), PadsLayerType::BoardOutline);
        }
        for k in ["documentation", "doc"] {
            m.insert(k.into(), PadsLayerType::Documentation);
        }

        PadsLayerMapper {
            copper_layer_count: 2,
            layer_name_map: m,
        }
    }

    /// `SetCopperLayerCount` (`pads_layer_mapper.cpp:86`).
    pub fn set_copper_layer_count(&mut self, count: i32) {
        self.copper_layer_count = count.max(1);
    }

    pub fn copper_layer_count(&self) -> i32 {
        self.copper_layer_count
    }

    fn normalize_layer_name(name: &str) -> String {
        name.chars().map(|c| c.to_ascii_lowercase()).collect()
    }

    /// `GetLayerType` (`pads_layer_mapper.cpp:109`).
    pub fn get_layer_type(&self, pads_layer: i32) -> PadsLayerType {
        if pads_layer == Self::LAYER_PAD_STACK_TOP {
            return PadsLayerType::CopperTop;
        }
        if pads_layer == Self::LAYER_PAD_STACK_BOTTOM {
            return PadsLayerType::CopperBottom;
        }
        if pads_layer == Self::LAYER_PAD_STACK_INNER {
            return PadsLayerType::CopperInner;
        }

        if pads_layer == 1 {
            return PadsLayerType::CopperTop;
        }
        if pads_layer == self.copper_layer_count && self.copper_layer_count > 1 {
            return PadsLayerType::CopperBottom;
        }
        if pads_layer > 1 && pads_layer < self.copper_layer_count {
            return PadsLayerType::CopperInner;
        }

        match pads_layer {
            Self::LAYER_DRILL_DRAWING => PadsLayerType::DrillDrawing,
            Self::LAYER_DIMENSIONS | Self::LAYER_PLACEMENT_OUTLINE => PadsLayerType::Documentation,
            Self::LAYER_ASSEMBLY_TOP => PadsLayerType::AssemblyTop,
            Self::LAYER_ASSEMBLY_BOTTOM => PadsLayerType::AssemblyBottom,
            Self::LAYER_SOLDERMASK_TOP => PadsLayerType::SoldermaskTop,
            Self::LAYER_SILKSCREEN_TOP => PadsLayerType::SilkscreenTop,
            Self::LAYER_SILKSCREEN_BOTTOM => PadsLayerType::SilkscreenBottom,
            Self::LAYER_SOLDERMASK_BOTTOM => PadsLayerType::SoldermaskBottom,
            Self::LAYER_PASTE_TOP => PadsLayerType::PasteTop,
            Self::LAYER_PASTE_BOTTOM => PadsLayerType::PasteBottom,
            _ => PadsLayerType::Unknown,
        }
    }

    /// `ParseLayerName` (`pads_layer_mapper.cpp:166`).
    pub fn parse_layer_name(&self, layer_name: &str) -> PadsLayerType {
        let normalized = Self::normalize_layer_name(layer_name);

        if let Some(t) = self.layer_name_map.get(&normalized) {
            return *t;
        }

        if normalized.contains("top") || normalized.contains("layer 1") || normalized == "1" {
            return PadsLayerType::CopperTop;
        }
        if normalized.contains("bottom") || normalized.contains("bot") {
            return PadsLayerType::CopperBottom;
        }
        if normalized.contains("inner") || normalized.contains("mid") || normalized.contains("internal")
        {
            return PadsLayerType::CopperInner;
        }

        PadsLayerType::Unknown
    }

    /// `mapInnerCopperLayer` (`pads_layer_mapper.cpp:200`). KiCad inner layers
    /// are `In1_Cu`, `In2_Cu`, ... spaced by 2.
    fn map_inner_copper_layer(&self, pads_layer: i32) -> PcbLayerId {
        let mut inner_index = pads_layer - 2;
        if inner_index < 0 {
            inner_index = 0;
        }
        if inner_index >= 30 {
            inner_index = 29;
        }
        // In1_Cu = 4.
        PcbLayerId::from_i32(PcbLayerId::In1Cu as i32 + inner_index * 2)
            .unwrap_or(PcbLayerId::In1Cu)
    }

    /// `GetAutoMapLayer` (`pads_layer_mapper.cpp:216`).
    pub fn get_auto_map_layer(&self, pads_layer: i32, a_type: PadsLayerType) -> PcbLayerId {
        let t = if a_type == PadsLayerType::Unknown {
            self.get_layer_type(pads_layer)
        } else {
            a_type
        };

        match t {
            PadsLayerType::CopperTop => PcbLayerId::FCu,
            PadsLayerType::CopperBottom => PcbLayerId::BCu,
            PadsLayerType::CopperInner => self.map_inner_copper_layer(pads_layer),
            PadsLayerType::SilkscreenTop => PcbLayerId::FSilkS,
            PadsLayerType::SilkscreenBottom => PcbLayerId::BSilkS,
            PadsLayerType::SoldermaskTop => PcbLayerId::FMask,
            PadsLayerType::SoldermaskBottom => PcbLayerId::BMask,
            PadsLayerType::PasteTop => PcbLayerId::FPaste,
            PadsLayerType::PasteBottom => PcbLayerId::BPaste,
            PadsLayerType::AssemblyTop => PcbLayerId::FFab,
            PadsLayerType::AssemblyBottom => PcbLayerId::BFab,
            PadsLayerType::BoardOutline => PcbLayerId::EdgeCuts,
            PadsLayerType::Documentation => PcbLayerId::CmtsUser,
            PadsLayerType::DrillDrawing => PcbLayerId::DwgsUser,
            PadsLayerType::Unknown => PcbLayerId::UndefinedLayer,
        }
    }

    /// `GetPermittedLayers` (`pads_layer_mapper.cpp:273`).
    pub fn get_permitted_layers(&self, a_type: PadsLayerType) -> Lset {
        match a_type {
            PadsLayerType::CopperTop | PadsLayerType::CopperBottom | PadsLayerType::CopperInner => {
                Lset::all_cu()
            }
            PadsLayerType::SilkscreenTop | PadsLayerType::SilkscreenBottom => {
                Lset::from_layers(&[PcbLayerId::FSilkS, PcbLayerId::BSilkS])
            }
            PadsLayerType::SoldermaskTop | PadsLayerType::SoldermaskBottom => {
                Lset::from_layers(&[PcbLayerId::FMask, PcbLayerId::BMask])
            }
            PadsLayerType::PasteTop | PadsLayerType::PasteBottom => {
                Lset::from_layers(&[PcbLayerId::FPaste, PcbLayerId::BPaste])
            }
            PadsLayerType::AssemblyTop | PadsLayerType::AssemblyBottom => Lset::from_layers(&[
                PcbLayerId::FFab,
                PcbLayerId::BFab,
                PcbLayerId::FCrtYd,
                PcbLayerId::BCrtYd,
            ]),
            PadsLayerType::BoardOutline => Lset::from_layers(&[PcbLayerId::EdgeCuts]),
            PadsLayerType::Documentation => Lset::all_non_cu_mask(),
            PadsLayerType::DrillDrawing => Lset::from_layers(&[
                PcbLayerId::DwgsUser,
                PcbLayerId::FFab,
                PcbLayerId::BFab,
                PcbLayerId::CmtsUser,
            ]),
            PadsLayerType::Unknown => Lset::all_layers_mask(),
        }
    }

    /// `BuildInputLayerDescriptions` (`pads_layer_mapper.cpp:314`).
    pub fn build_input_layer_descriptions(
        &self,
        layer_infos: &[PadsLayerInfo],
    ) -> Vec<InputLayerDesc> {
        layer_infos
            .iter()
            .map(|info| InputLayerDesc {
                name: info.name.clone(),
                permitted_layers: self.get_permitted_layers(info.layer_type),
                auto_map_layer: self.get_auto_map_layer(info.pads_layer_num, info.layer_type),
                required: info.required,
            })
            .collect()
    }

    /// `AddLayerNameMapping` (`pads_layer_mapper.cpp:336`).
    pub fn add_layer_name_mapping(&mut self, name: &str, a_type: PadsLayerType) {
        let normalized = Self::normalize_layer_name(name);
        self.layer_name_map.insert(normalized, a_type);
    }

    /// `LayerTypeToString` (`pads_layer_mapper.cpp:343`).
    pub fn layer_type_to_string(a_type: PadsLayerType) -> &'static str {
        match a_type {
            PadsLayerType::CopperTop => "Copper Top",
            PadsLayerType::CopperBottom => "Copper Bottom",
            PadsLayerType::CopperInner => "Copper Inner",
            PadsLayerType::SilkscreenTop => "Silkscreen Top",
            PadsLayerType::SilkscreenBottom => "Silkscreen Bottom",
            PadsLayerType::SoldermaskTop => "Solder Mask Top",
            PadsLayerType::SoldermaskBottom => "Solder Mask Bottom",
            PadsLayerType::PasteTop => "Paste Top",
            PadsLayerType::PasteBottom => "Paste Bottom",
            PadsLayerType::AssemblyTop => "Assembly Top",
            PadsLayerType::AssemblyBottom => "Assembly Bottom",
            PadsLayerType::Documentation => "Documentation",
            PadsLayerType::BoardOutline => "Board Outline",
            PadsLayerType::DrillDrawing => "Drill Drawing",
            PadsLayerType::Unknown => "Unknown",
        }
    }
}

impl Default for PadsLayerMapper {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Ported from qa/tests/pcbnew/pcb_io/pads/test_pads_layer_mapper.cpp.

    #[test]
    fn copper_layer_type_two_layer() {
        let mut m = PadsLayerMapper::new();
        m.set_copper_layer_count(2);
        assert_eq!(m.get_layer_type(1), PadsLayerType::CopperTop);
        assert_eq!(m.get_layer_type(2), PadsLayerType::CopperBottom);
    }

    #[test]
    fn copper_layer_type_four_layer() {
        let mut m = PadsLayerMapper::new();
        m.set_copper_layer_count(4);
        assert_eq!(m.get_layer_type(1), PadsLayerType::CopperTop);
        assert_eq!(m.get_layer_type(2), PadsLayerType::CopperInner);
        assert_eq!(m.get_layer_type(3), PadsLayerType::CopperInner);
        assert_eq!(m.get_layer_type(4), PadsLayerType::CopperBottom);
    }

    #[test]
    fn copper_layer_type_six_layer() {
        let mut m = PadsLayerMapper::new();
        m.set_copper_layer_count(6);
        assert_eq!(m.get_layer_type(1), PadsLayerType::CopperTop);
        assert_eq!(m.get_layer_type(2), PadsLayerType::CopperInner);
        assert_eq!(m.get_layer_type(5), PadsLayerType::CopperInner);
        assert_eq!(m.get_layer_type(6), PadsLayerType::CopperBottom);
    }

    #[test]
    fn pad_stack_layer_types() {
        let mut m = PadsLayerMapper::new();
        m.set_copper_layer_count(4);
        assert_eq!(
            m.get_layer_type(PadsLayerMapper::LAYER_PAD_STACK_TOP),
            PadsLayerType::CopperTop
        );
        assert_eq!(
            m.get_layer_type(PadsLayerMapper::LAYER_PAD_STACK_BOTTOM),
            PadsLayerType::CopperBottom
        );
        assert_eq!(
            m.get_layer_type(PadsLayerMapper::LAYER_PAD_STACK_INNER),
            PadsLayerType::CopperInner
        );
    }

    #[test]
    fn non_copper_layer_types() {
        let m = PadsLayerMapper::new();
        assert_eq!(
            m.get_layer_type(PadsLayerMapper::LAYER_SILKSCREEN_TOP),
            PadsLayerType::SilkscreenTop
        );
        assert_eq!(
            m.get_layer_type(PadsLayerMapper::LAYER_SOLDERMASK_BOTTOM),
            PadsLayerType::SoldermaskBottom
        );
        assert_eq!(
            m.get_layer_type(PadsLayerMapper::LAYER_PASTE_TOP),
            PadsLayerType::PasteTop
        );
        assert_eq!(
            m.get_layer_type(PadsLayerMapper::LAYER_ASSEMBLY_BOTTOM),
            PadsLayerType::AssemblyBottom
        );
    }

    #[test]
    fn unknown_layer_type() {
        let mut m = PadsLayerMapper::new();
        m.set_copper_layer_count(2);
        assert_eq!(m.get_layer_type(100), PadsLayerType::Unknown);
        assert_eq!(m.get_layer_type(999), PadsLayerType::Unknown);
    }

    #[test]
    fn auto_map_copper() {
        let mut m = PadsLayerMapper::new();
        m.set_copper_layer_count(4);
        assert_eq!(m.get_auto_map_layer(1, PadsLayerType::Unknown), PcbLayerId::FCu);
        assert_eq!(m.get_auto_map_layer(4, PadsLayerType::Unknown), PcbLayerId::BCu);
        assert_eq!(m.get_auto_map_layer(2, PadsLayerType::Unknown), PcbLayerId::In1Cu);
        assert_eq!(m.get_auto_map_layer(3, PadsLayerType::Unknown), PcbLayerId::In2Cu);
    }

    #[test]
    fn auto_map_non_copper() {
        let m = PadsLayerMapper::new();
        let u = PadsLayerType::Unknown;
        assert_eq!(m.get_auto_map_layer(PadsLayerMapper::LAYER_SILKSCREEN_TOP, u), PcbLayerId::FSilkS);
        assert_eq!(m.get_auto_map_layer(PadsLayerMapper::LAYER_SILKSCREEN_BOTTOM, u), PcbLayerId::BSilkS);
        assert_eq!(m.get_auto_map_layer(PadsLayerMapper::LAYER_SOLDERMASK_TOP, u), PcbLayerId::FMask);
        assert_eq!(m.get_auto_map_layer(PadsLayerMapper::LAYER_SOLDERMASK_BOTTOM, u), PcbLayerId::BMask);
        assert_eq!(m.get_auto_map_layer(PadsLayerMapper::LAYER_PASTE_TOP, u), PcbLayerId::FPaste);
        assert_eq!(m.get_auto_map_layer(PadsLayerMapper::LAYER_PASTE_BOTTOM, u), PcbLayerId::BPaste);
        assert_eq!(m.get_auto_map_layer(PadsLayerMapper::LAYER_ASSEMBLY_TOP, u), PcbLayerId::FFab);
        assert_eq!(m.get_auto_map_layer(PadsLayerMapper::LAYER_ASSEMBLY_BOTTOM, u), PcbLayerId::BFab);
    }

    #[test]
    fn parse_layer_name_silkscreen() {
        let m = PadsLayerMapper::new();
        assert_eq!(m.parse_layer_name("Silkscreen Top"), PadsLayerType::SilkscreenTop);
        assert_eq!(m.parse_layer_name("SILKSCREEN TOP"), PadsLayerType::SilkscreenTop);
        assert_eq!(m.parse_layer_name("SST"), PadsLayerType::SilkscreenTop);
        assert_eq!(m.parse_layer_name("Top Silk"), PadsLayerType::SilkscreenTop);
        assert_eq!(m.parse_layer_name("Silkscreen Bottom"), PadsLayerType::SilkscreenBottom);
        assert_eq!(m.parse_layer_name("SSB"), PadsLayerType::SilkscreenBottom);
    }

    #[test]
    fn parse_layer_name_solder_mask() {
        let m = PadsLayerMapper::new();
        assert_eq!(m.parse_layer_name("Solder Mask Top"), PadsLayerType::SoldermaskTop);
        assert_eq!(m.parse_layer_name("SMT"), PadsLayerType::SoldermaskTop);
        assert_eq!(m.parse_layer_name("Top Mask"), PadsLayerType::SoldermaskTop);
        assert_eq!(m.parse_layer_name("Solder Mask Bottom"), PadsLayerType::SoldermaskBottom);
        assert_eq!(m.parse_layer_name("SMB"), PadsLayerType::SoldermaskBottom);
    }

    #[test]
    fn parse_layer_name_paste() {
        let m = PadsLayerMapper::new();
        assert_eq!(m.parse_layer_name("Paste Top"), PadsLayerType::PasteTop);
        assert_eq!(m.parse_layer_name("Solder Paste Top"), PadsLayerType::PasteTop);
        assert_eq!(m.parse_layer_name("Paste Bottom"), PadsLayerType::PasteBottom);
    }

    #[test]
    fn parse_layer_name_assembly() {
        let m = PadsLayerMapper::new();
        assert_eq!(m.parse_layer_name("Assembly Top"), PadsLayerType::AssemblyTop);
        assert_eq!(m.parse_layer_name("Top Assembly"), PadsLayerType::AssemblyTop);
        assert_eq!(m.parse_layer_name("ASSY TOP"), PadsLayerType::AssemblyTop);
        assert_eq!(m.parse_layer_name("Assembly Bottom"), PadsLayerType::AssemblyBottom);
    }

    #[test]
    fn parse_layer_name_board_outline() {
        let m = PadsLayerMapper::new();
        assert_eq!(m.parse_layer_name("Board Outline"), PadsLayerType::BoardOutline);
        assert_eq!(m.parse_layer_name("Board"), PadsLayerType::BoardOutline);
        assert_eq!(m.parse_layer_name("Outline"), PadsLayerType::BoardOutline);
    }

    #[test]
    fn parse_layer_name_copper() {
        let m = PadsLayerMapper::new();
        assert_eq!(m.parse_layer_name("Top"), PadsLayerType::CopperTop);
        assert_eq!(m.parse_layer_name("Layer 1"), PadsLayerType::CopperTop);
        assert_eq!(m.parse_layer_name("Bottom"), PadsLayerType::CopperBottom);
        assert_eq!(m.parse_layer_name("Bot"), PadsLayerType::CopperBottom);
        assert_eq!(m.parse_layer_name("Inner 1"), PadsLayerType::CopperInner);
        assert_eq!(m.parse_layer_name("Internal"), PadsLayerType::CopperInner);
        assert_eq!(m.parse_layer_name("Mid Layer"), PadsLayerType::CopperInner);
    }

    #[test]
    fn parse_layer_name_unknown() {
        let m = PadsLayerMapper::new();
        assert_eq!(m.parse_layer_name("Random Name"), PadsLayerType::Unknown);
        assert_eq!(m.parse_layer_name("XYZ123"), PadsLayerType::Unknown);
    }

    #[test]
    fn custom_layer_name_mapping() {
        let mut m = PadsLayerMapper::new();
        m.add_layer_name_mapping("Custom Layer", PadsLayerType::Documentation);
        assert_eq!(m.parse_layer_name("Custom Layer"), PadsLayerType::Documentation);
        assert_eq!(m.parse_layer_name("CUSTOM LAYER"), PadsLayerType::Documentation);
    }

    #[test]
    fn permitted_layers() {
        let m = PadsLayerMapper::new();
        let copper = m.get_permitted_layers(PadsLayerType::CopperTop);
        assert!(copper.test(PcbLayerId::FCu));
        assert!(copper.test(PcbLayerId::BCu));
        assert!(copper.test(PcbLayerId::In1Cu));

        let silk = m.get_permitted_layers(PadsLayerType::SilkscreenTop);
        assert!(silk.test(PcbLayerId::FSilkS));
        assert!(silk.test(PcbLayerId::BSilkS));
        assert!(!silk.test(PcbLayerId::FCu));

        let outline = m.get_permitted_layers(PadsLayerType::BoardOutline);
        assert!(outline.test(PcbLayerId::EdgeCuts));
        assert!(!outline.test(PcbLayerId::FCu));
        assert!(!outline.test(PcbLayerId::FSilkS));
    }

    #[test]
    fn build_input_layer_descriptions() {
        let mut m = PadsLayerMapper::new();
        m.set_copper_layer_count(4);

        let infos = vec![
            PadsLayerInfo { pads_layer_num: 1, name: "Top Copper".into(), layer_type: PadsLayerType::CopperTop, required: true },
            PadsLayerInfo { pads_layer_num: 4, name: "Bottom Copper".into(), layer_type: PadsLayerType::CopperBottom, required: true },
            PadsLayerInfo { pads_layer_num: 26, name: "Silkscreen Top".into(), layer_type: PadsLayerType::SilkscreenTop, required: false },
        ];

        let descs = m.build_input_layer_descriptions(&infos);
        assert_eq!(descs.len(), 3);
        assert_eq!(descs[0].name, "Top Copper");
        assert_eq!(descs[0].auto_map_layer, PcbLayerId::FCu);
        assert!(descs[0].required);
        assert_eq!(descs[1].name, "Bottom Copper");
        assert_eq!(descs[1].auto_map_layer, PcbLayerId::BCu);
        assert!(descs[1].required);
        assert_eq!(descs[2].name, "Silkscreen Top");
        assert_eq!(descs[2].auto_map_layer, PcbLayerId::FSilkS);
        assert!(!descs[2].required);
    }

    #[test]
    fn layer_type_to_string() {
        assert_eq!(PadsLayerMapper::layer_type_to_string(PadsLayerType::CopperTop), "Copper Top");
        assert_eq!(PadsLayerMapper::layer_type_to_string(PadsLayerType::SilkscreenTop), "Silkscreen Top");
        assert_eq!(PadsLayerMapper::layer_type_to_string(PadsLayerType::Unknown), "Unknown");
    }
}
