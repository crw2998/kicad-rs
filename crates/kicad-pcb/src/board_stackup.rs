//! `BOARD_STACKUP` / `BOARD_STACKUP_ITEM` / `DIELECTRIC_PRMS`
//! (`pcbnew/board_stackup_manager/board_stackup.h/.cpp`,
//! `stackup_predefined_prms.h`), including `BuildDefaultStackupList` which
//! synthesizes the stackup when a board file has no `(stackup)` section.
//!
//! `FormatBoardStackup` (the s-expr writer) and the synchronization /
//! dialog helpers are left to the writer crate.

use kicad_core::base_units::PCB_IU_SCALE;

use crate::layer_ids::PcbLayerId;
use crate::lset::Lset;

/// `BOARD_STACKUP_ITEM_TYPE` (`board_stackup.h:43`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum BoardStackupItemType {
    #[default]
    Undefined,
    Copper,
    Dielectric,
    Solderpaste,
    Soldermask,
    Silkscreen,
}

/// `BS_EDGE_CONNECTOR_CONSTRAINTS` (`board_stackup.h:56`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum BsEdgeConnectorConstraints {
    #[default]
    None,
    InUse,
    Bevelled,
}

/// `DIELECTRIC_MODEL` (`common/transline_calculations/
/// transline_calculation_base.h:126`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum DielectricModel {
    /// epsR and tan delta are frequency-independent.
    #[default]
    Constant,
    /// Causal wideband Debye (Djordjevic-Sarkar).
    DjordjevicSarkar,
}

/// `NotSpecifiedPrm()` (`stackup_predefined_prms.h:51`) — keyword for
/// unspecified color/material parameters (translatable in dialogs only).
pub const NOT_SPECIFIED: &str = "Not specified";

/// `KEY_CORE` / `KEY_PREPREG` / `KEY_COPPER` (`stackup_predefined_prms.h`).
pub const KEY_CORE: &str = "core";
pub const KEY_PREPREG: &str = "prepreg";
pub const KEY_COPPER: &str = "copper";

/// `DEFAULT_EPSILON_R_SOLDERMASK` (`stackup_predefined_prms.h:66`).
pub const DEFAULT_EPSILON_R_SOLDERMASK: f64 = 3.3;
/// `DEFAULT_EPSILON_R_SILKSCREEN` (`stackup_predefined_prms.h:69`).
pub const DEFAULT_EPSILON_R_SILKSCREEN: f64 = 1.0;

/// `DIELECTRIC_PRMS` (`board_stackup.h:68`) — one dielectric sublayer.
#[derive(Debug, Clone, PartialEq)]
pub struct DielectricPrms {
    /// `m_Material` (for dielectric and solder mask).
    pub material: String,
    /// `m_Thickness` in IU.
    pub thickness: i32,
    /// `m_ThicknessLocked` — fixed thickness for impedance control.
    pub thickness_locked: bool,
    /// `m_EpsilonR`.
    pub epsilon_r: f64,
    /// `m_LossTangent`.
    pub loss_tangent: f64,
    /// `m_SpecFreq` (Hz) at which epsilon_r is specified.
    pub spec_freq: f64,
    /// `m_DielectricModel`.
    pub dielectric_model: DielectricModel,
    /// `m_Color` (mainly silkscreen / solder mask).
    pub color: String,
}

impl Default for DielectricPrms {
    /// `DIELECTRIC_PRMS::DIELECTRIC_PRMS` (`board_stackup.h:71`).
    fn default() -> Self {
        DielectricPrms {
            material: String::new(),
            thickness: 0,
            thickness_locked: false,
            epsilon_r: 1.0,
            loss_tangent: 0.0,
            spec_freq: 0.0,
            dielectric_model: DielectricModel::Constant,
            color: String::new(),
        }
    }
}

/// `BOARD_STACKUP_ITEM` (`board_stackup.h:112`) — one physical layer
/// (copper, dielectric, mask, paste or silk).
#[derive(Debug, Clone, PartialEq)]
pub struct BoardStackupItem {
    /// `m_Type`.
    pub item_type: BoardStackupItemType,
    /// `m_LayerName` — as shown in the layer manager.
    pub layer_name: String,
    /// `m_TypeName` — "copper", "core", "prepreg", "soldermask", ...
    pub type_name: String,
    /// `m_LayerId`; `None` (UNDEFINED_LAYER) for dielectric layers.
    pub layer_id: Option<PcbLayerId>,
    /// `m_DielectricLayerId` — 1 (top) .. 31 (bottom) for dielectrics.
    pub dielectric_layer_id: i32,
    /// `m_DielectricPrmsList` — usually one entry; complex (microwave)
    /// boards can have several sublayers between two copper layers.
    pub dielectric_prms_list: Vec<DielectricPrms>,
    /// `m_enabled`.
    pub enabled: bool,
}

impl BoardStackupItem {
    /// `BOARD_STACKUP_ITEM::GetCopperDefaultThickness`: 0.035 mm.
    pub fn copper_default_thickness() -> i32 {
        PCB_IU_SCALE.mm_to_iu(0.035)
    }

    /// `BOARD_STACKUP_ITEM::GetMaskDefaultThickness`: 0.01 mm.
    pub fn mask_default_thickness() -> i32 {
        PCB_IU_SCALE.mm_to_iu(0.01)
    }

    /// `BOARD_STACKUP_ITEM::BOARD_STACKUP_ITEM( BOARD_STACKUP_ITEM_TYPE )`
    /// (`board_stackup.cpp:46`).
    pub fn new(item_type: BoardStackupItemType) -> Self {
        let mut item = BoardStackupItem {
            item_type,
            layer_name: String::new(),
            type_name: String::new(),
            layer_id: None,
            dielectric_layer_id: 1,
            dielectric_prms_list: vec![DielectricPrms::default()],
            enabled: true,
        };

        match item_type {
            BoardStackupItemType::Copper => {
                item.type_name = KEY_COPPER.to_owned();
                item.prms_mut(0).thickness = Self::copper_default_thickness();
            }
            BoardStackupItemType::Dielectric => {
                item.type_name = KEY_CORE.to_owned(); // or prepreg
                item.prms_mut(0).color = NOT_SPECIFIED.to_owned();
                item.prms_mut(0).material = "FR4".to_owned();
                item.prms_mut(0).loss_tangent = 0.02; // for FR4
                item.prms_mut(0).epsilon_r = 4.5; // for FR4
                item.prms_mut(0).spec_freq = 1e9; // for FR4
                item.prms_mut(0).dielectric_model = DielectricModel::Constant;
            }
            BoardStackupItemType::Solderpaste => {
                item.type_name = "solderpaste".to_owned();
            }
            BoardStackupItemType::Soldermask => {
                item.type_name = "soldermask".to_owned();
                item.prms_mut(0).color = NOT_SPECIFIED.to_owned();
                item.prms_mut(0).material = NOT_SPECIFIED.to_owned();
                item.prms_mut(0).thickness = Self::mask_default_thickness();
                item.prms_mut(0).epsilon_r = DEFAULT_EPSILON_R_SOLDERMASK;
            }
            BoardStackupItemType::Silkscreen => {
                item.type_name = "silkscreen".to_owned();
                item.prms_mut(0).color = NOT_SPECIFIED.to_owned();
                item.prms_mut(0).material = NOT_SPECIFIED.to_owned();
                item.prms_mut(0).epsilon_r = DEFAULT_EPSILON_R_SILKSCREEN;
            }
            BoardStackupItemType::Undefined => {}
        }

        item
    }

    fn prms_mut(&mut self, sublayer: usize) -> &mut DielectricPrms {
        &mut self.dielectric_prms_list[sublayer]
    }

    /// `GetSublayersCount`.
    pub fn sublayers_count(&self) -> usize {
        self.dielectric_prms_list.len()
    }

    /// `IsPrmSpecified` (`board_stackup.cpp:934`): non-empty and not the
    /// (case-insensitive) "Not specified" keyword.
    pub fn is_prm_specified(value: &str) -> bool {
        !value.is_empty() && !value.eq_ignore_ascii_case(NOT_SPECIFIED)
    }

    /// `HasMaterialValue` (`board_stackup.cpp:333`): material editable, set,
    /// and not the "Not specified" keyword.
    pub fn has_material_value(&self, sublayer: usize) -> bool {
        match self.dielectric_prms_list.get(sublayer) {
            Some(p) => self.is_material_editable() && Self::is_prm_specified(&p.material),
            None => false,
        }
    }

    /// `IsMaterialEditable` (`board_stackup.cpp:340`).
    pub fn is_material_editable(&self) -> bool {
        matches!(
            self.item_type,
            BoardStackupItemType::Dielectric
                | BoardStackupItemType::Soldermask
                | BoardStackupItemType::Silkscreen
        )
    }

    /// `HasEpsilonRValue` (`board_stackup.cpp:313`).
    pub fn has_epsilon_r_value(&self) -> bool {
        matches!(
            self.item_type,
            BoardStackupItemType::Dielectric | BoardStackupItemType::Soldermask
        )
    }

    /// `HasLossTangentValue` (`board_stackup.cpp:320`).
    pub fn has_loss_tangent_value(&self) -> bool {
        matches!(
            self.item_type,
            BoardStackupItemType::Dielectric | BoardStackupItemType::Soldermask
        )
    }

    /// `HasSpecFreqValue` (`board_stackup.cpp:327`).
    pub fn has_spec_freq_value(&self) -> bool {
        self.item_type == BoardStackupItemType::Dielectric
    }

    /// `IsThicknessEditable` (`board_stackup.cpp:356`).
    pub fn is_thickness_editable(&self) -> bool {
        matches!(
            self.item_type,
            BoardStackupItemType::Copper
                | BoardStackupItemType::Dielectric
                | BoardStackupItemType::Soldermask
        )
    }

    /// `IsColorEditable`: dielectric, soldermask and silkscreen have color.
    pub fn is_color_editable(&self) -> bool {
        matches!(
            self.item_type,
            BoardStackupItemType::Dielectric
                | BoardStackupItemType::Soldermask
                | BoardStackupItemType::Silkscreen
        )
    }
}

/// `BOARD_STACKUP` (`board_stackup.h:243`).
#[derive(Debug, Clone, PartialEq)]
pub struct BoardStackup {
    /// `m_list` — ordered top to bottom.
    pub list: Vec<BoardStackupItem>,
    /// `m_FinishType` (ctor "None").
    pub finish_type: String,
    /// `m_HasDielectricConstrains`.
    pub has_dielectric_constraints: bool,
    /// `m_HasThicknessConstrains`.
    pub has_thickness_constraints: bool,
    /// `m_EdgeConnectorConstraints`.
    pub edge_connector_constraints: BsEdgeConnectorConstraints,
    /// `m_EdgePlating`.
    pub edge_plating: bool,
}

impl Default for BoardStackup {
    /// `BOARD_STACKUP::BOARD_STACKUP` (`board_stackup.cpp`).
    fn default() -> Self {
        BoardStackup {
            list: Vec::new(),
            finish_type: "None".to_owned(),
            has_dielectric_constraints: false,
            has_thickness_constraints: false,
            edge_connector_constraints: BsEdgeConnectorConstraints::None,
            edge_plating: false,
        }
    }
}

impl BoardStackup {
    /// `StackupAllowedBrdLayers` (`board_stackup.h:258`): SilkS, Mask,
    /// Paste both sides + all copper layers.
    pub fn stackup_allowed_brd_layers() -> Lset {
        Lset::from_layers(&[
            PcbLayerId::FSilkS,
            PcbLayerId::FMask,
            PcbLayerId::FPaste,
            PcbLayerId::BSilkS,
            PcbLayerId::BMask,
            PcbLayerId::BPaste,
        ]) | Lset::external_cu_mask()
            | Lset::internal_cu_mask()
    }

    /// `BOARD_STACKUP::BuildDefaultStackupList( aSettings,
    /// aActiveCopperLayersCount )` (`board_stackup.cpp:655`) — the stackup
    /// synthesized when a board file has no `(stackup)` section.
    ///
    /// Instead of a `BOARD_DESIGN_SETTINGS*`, this takes the values the C++
    /// reads from it: `enabled_layers` + `copper_layer_count` +
    /// `board_thickness` (pass `None` to mirror `aSettings == nullptr`).
    pub fn build_default_stackup_list(
        &mut self,
        settings: Option<(Lset, i32, i32)>,
        active_copper_layers_count: i32,
    ) {
        let enabled_layer = match &settings {
            Some((layers, _, _)) => *layers,
            None => Self::stackup_allowed_brd_layers(),
        };
        let copper_layer_count = match &settings {
            Some((_, count, _)) => *count,
            None => 32,
        };

        let mut active_cu_layer_count = copper_layer_count;

        if settings.is_none() && active_copper_layers_count > 0 {
            active_cu_layer_count = active_copper_layers_count;
        }

        let brd_thickness = match &settings {
            Some((_, _, thickness)) => *thickness,
            None => PCB_IU_SCALE.mm_to_iu(1.6),
        };

        let mut diel_thickness = brd_thickness
            - BoardStackupItem::copper_default_thickness() * active_cu_layer_count;

        // Take in account the solder mask thickness:
        let sm_count = (enabled_layer
            & Lset::from_layers(&[PcbLayerId::FMask, PcbLayerId::BMask]))
        .count() as i32;
        diel_thickness -= BoardStackupItem::mask_default_thickness() * sm_count;
        diel_thickness /= std::cmp::max(1, active_cu_layer_count - 1);

        // Add silk screen, solder mask and solder paste layers on top
        if enabled_layer.test(PcbLayerId::FSilkS) {
            let mut item = BoardStackupItem::new(BoardStackupItemType::Silkscreen);
            item.layer_id = Some(PcbLayerId::FSilkS);
            item.type_name = "Top Silk Screen".to_owned();
            self.list.push(item);
        }

        if enabled_layer.test(PcbLayerId::FPaste) {
            let mut item = BoardStackupItem::new(BoardStackupItemType::Solderpaste);
            item.layer_id = Some(PcbLayerId::FPaste);
            item.type_name = "Top Solder Paste".to_owned();
            self.list.push(item);
        }

        if enabled_layer.test(PcbLayerId::FMask) {
            let mut item = BoardStackupItem::new(BoardStackupItemType::Soldermask);
            item.layer_id = Some(PcbLayerId::FMask);
            item.type_name = "Top Solder Mask".to_owned();
            self.list.push(item);
        }

        // Add copper and dielectric layers. The C++ keeps a running
        // `dielectric_idx`; it equals the iteration index because every
        // iteration except the terminating B_Cu one adds a dielectric.
        for (dielectric_idx, layer) in enabled_layer.cu_stack().into_iter().enumerate() {
            let mut item = BoardStackupItem::new(BoardStackupItemType::Copper);
            item.layer_id = Some(layer);
            item.type_name = KEY_COPPER.to_owned();
            self.list.push(item);

            if layer == PcbLayerId::BCu {
                break;
            }

            // Add the dielectric layer:
            let mut item = BoardStackupItem::new(BoardStackupItemType::Dielectric);
            item.prms_mut(0).thickness = diel_thickness;
            item.dielectric_layer_id = dielectric_idx as i32 + 1;

            if (dielectric_idx & 1) == 0 {
                item.type_name = KEY_CORE.to_owned();
            } else {
                item.type_name = KEY_PREPREG.to_owned();
            }
            item.prms_mut(0).material = "FR4".to_owned();

            self.list.push(item);
        }

        // Add silk screen, solder mask and solder paste layers on bottom
        if enabled_layer.test(PcbLayerId::BMask) {
            let mut item = BoardStackupItem::new(BoardStackupItemType::Soldermask);
            item.layer_id = Some(PcbLayerId::BMask);
            item.type_name = "Bottom Solder Mask".to_owned();
            self.list.push(item);
        }

        if enabled_layer.test(PcbLayerId::BPaste) {
            let mut item = BoardStackupItem::new(BoardStackupItemType::Solderpaste);
            item.layer_id = Some(PcbLayerId::BPaste);
            item.type_name = "Bottom Solder Paste".to_owned();
            self.list.push(item);
        }

        if enabled_layer.test(PcbLayerId::BSilkS) {
            let mut item = BoardStackupItem::new(BoardStackupItemType::Silkscreen);
            item.layer_id = Some(PcbLayerId::BSilkS);
            item.type_name = "Bottom Silk Screen".to_owned();
            self.list.push(item);
        }

        // NOTE: the C++ then copies finish/edge settings from the existing
        // BOARD_DESIGN_SETTINGS stackup descriptor; callers with such state
        // should do the same.
    }

    /// `BOARD_STACKUP::FormatBoardStackup( OUTPUTFORMATTER*, const BOARD* )`
    /// (`board_stackup.cpp:778`) — the `(stackup ...)` block of `(setup)`,
    /// at the current (master) file format version.
    pub fn format_board_stackup(&self, f: &mut dyn kicad_sexpr::richio::OutputFormatter) {
        self.format_board_stackup_as_version(f, crate::board::SEXPR_BOARD_FILE_VERSION);
    }

    /// [`format_board_stackup`](Self::format_board_stackup) gated on a target
    /// file format version: `spec_frequency` / `dielectric_model`
    /// (frequency-dependent dielectric models, format 20260511) are omitted
    /// for older targets. (KiCad 9's stackup parser skips unknown tokens by
    /// design, but a faithful downgrade does not emit them at all.)
    pub fn format_board_stackup_as_version(
        &self,
        f: &mut dyn kicad_sexpr::richio::OutputFormatter,
        target_version: i32,
    ) {
        use kicad_eda::kicad_io_utils::format_bool;
        use kicad_eda::units_fmt::format_internal_units;
        use kicad_sexpr::format_double_2_str;

        // Board stackup is the ordered list from top to bottom of
        // physical layers and substrate used to build the board.
        if self.list.is_empty() {
            return;
        }

        f.write_str("(stackup");

        // Note: unspecified parameters are not stored in file.
        for item in &self.list {
            let layer_name = match item.layer_id {
                None => format!("dielectric {}", item.dielectric_layer_id),
                Some(layer) => Lset::name(layer),
            };

            f.write_str(&format!(
                "(layer {} (type {})",
                f.quotes(&layer_name),
                f.quotes(&item.type_name)
            ));

            // Output other parameters (in sub layer list there is at least
            // one item).
            for (idx, prms) in item.dielectric_prms_list.iter().enumerate() {
                if idx != 0 {
                    // not for the main (first) layer.
                    f.write_str(" addsublayer");
                }

                if item.is_color_editable() && BoardStackupItem::is_prm_specified(&prms.color) {
                    f.write_str(&format!("(color {})", f.quotes(&prms.color)));
                }

                if item.is_thickness_editable() {
                    f.write_str(&format!(
                        "(thickness {}",
                        format_internal_units(&kicad_core::base_units::PCB_IU_SCALE, prms.thickness)
                    ));

                    if item.item_type == BoardStackupItemType::Dielectric
                        && prms.thickness_locked
                    {
                        f.write_str(" locked");
                    }

                    f.write_str(")");
                }

                if item.has_material_value(idx) {
                    f.write_str(&format!("(material {})", f.quotes(&prms.material)));
                }

                if item.has_epsilon_r_value() && item.has_material_value(idx) {
                    f.write_str(&format!(
                        "(epsilon_r {})",
                        format_double_2_str(prms.epsilon_r)
                    ));
                }

                if item.has_loss_tangent_value() && item.has_material_value(idx) {
                    f.write_str(&format!(
                        "(loss_tangent {})",
                        format_double_2_str(prms.loss_tangent)
                    ));
                }

                // Frequency-dependent dielectric models: format 20260511.
                if target_version >= 20260511
                    && item.has_spec_freq_value()
                    && item.has_material_value(idx)
                {
                    f.write_str(&format!(
                        "(spec_frequency {})",
                        format_double_2_str(prms.spec_freq)
                    ));

                    let model_token = match prms.dielectric_model {
                        DielectricModel::DjordjevicSarkar => "djordjevic_sarkar",
                        DielectricModel::Constant => "constant",
                    };

                    f.write_str(&format!("(dielectric_model {model_token})"));
                }
            }

            f.write_str(")");
        }

        // Other infos about board, related to layers and other fabrication
        // specifications.
        if BoardStackupItem::is_prm_specified(&self.finish_type) {
            f.write_str(&format!("(copper_finish {})", f.quotes(&self.finish_type)));
        }

        format_bool(f, "dielectric_constraints", self.has_dielectric_constraints);

        if self.edge_connector_constraints != BsEdgeConnectorConstraints::None {
            f.write_str(&format!(
                "(edge_connector {})",
                if self.edge_connector_constraints == BsEdgeConnectorConstraints::Bevelled {
                    "bevelled"
                } else {
                    "yes"
                }
            ));
        }

        if self.edge_plating {
            format_bool(f, "edge_plating", true);
        }

        f.write_str(")");
    }

    /// `BuildBoardThicknessFromStackup` (`board_stackup.cpp:538`): sum of
    /// all enabled thickness-editable items (copper, dielectric incl.
    /// sublayers, soldermask).
    pub fn build_board_thickness_from_stackup(&self) -> i32 {
        let mut thickness = 0;

        for item in &self.list {
            if item.is_thickness_editable() && item.enabled {
                for prms in &item.dielectric_prms_list {
                    thickness += prms.thickness;
                }
            }
        }

        thickness
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Item ctor defaults (`board_stackup.cpp:46`).
    #[test]
    fn item_defaults_match_cpp() {
        let cu = BoardStackupItem::new(BoardStackupItemType::Copper);
        assert_eq!(cu.type_name, "copper");
        assert_eq!(cu.dielectric_prms_list[0].thickness, 35_000); // 0.035mm
        assert!(cu.enabled);
        assert_eq!(cu.dielectric_layer_id, 1);

        let diel = BoardStackupItem::new(BoardStackupItemType::Dielectric);
        assert_eq!(diel.type_name, "core");
        assert_eq!(diel.dielectric_prms_list[0].material, "FR4");
        assert_eq!(diel.dielectric_prms_list[0].epsilon_r, 4.5);
        assert_eq!(diel.dielectric_prms_list[0].loss_tangent, 0.02);
        assert_eq!(diel.dielectric_prms_list[0].spec_freq, 1e9);

        let mask = BoardStackupItem::new(BoardStackupItemType::Soldermask);
        assert_eq!(mask.type_name, "soldermask");
        assert_eq!(mask.dielectric_prms_list[0].thickness, 10_000); // 0.01mm
        assert_eq!(mask.dielectric_prms_list[0].epsilon_r, 3.3);
        assert!(!mask.has_material_value(0)); // "Not specified"

        let silk = BoardStackupItem::new(BoardStackupItemType::Silkscreen);
        assert_eq!(silk.dielectric_prms_list[0].epsilon_r, 1.0);
    }

    /// `BuildDefaultStackupList` for a default 2-layer board with all tech
    /// layers: silk/paste/mask + Cu + dielectric + Cu + mask/paste/silk.
    #[test]
    fn default_stackup_two_layer() {
        let enabled = BoardStackup::stackup_allowed_brd_layers()
            & (Lset::all_cu_mask(2) | Lset::all_non_cu_mask());
        let mut stackup = BoardStackup::default();
        stackup.build_default_stackup_list(
            Some((enabled, 2, PCB_IU_SCALE.mm_to_iu(1.6))),
            0,
        );

        let types: Vec<BoardStackupItemType> =
            stackup.list.iter().map(|i| i.item_type).collect();
        use BoardStackupItemType::*;
        assert_eq!(
            types,
            vec![
                Silkscreen, Solderpaste, Soldermask, Copper, Dielectric, Copper, Soldermask,
                Solderpaste, Silkscreen
            ]
        );

        // dielectric thickness = 1.6mm - 2*0.035mm - 2*0.01mm = 1.51mm
        let diel = &stackup.list[4];
        assert_eq!(diel.dielectric_prms_list[0].thickness, 1_510_000);
        assert_eq!(diel.dielectric_layer_id, 1);
        assert_eq!(diel.type_name, "core");

        // board thickness round-trips: 2 copper + dielectric + 2 masks
        assert_eq!(
            stackup.build_board_thickness_from_stackup(),
            2 * 35_000 + 1_510_000 + 2 * 10_000
        );
        assert_eq!(stackup.build_board_thickness_from_stackup(), 1_600_000);

        // ctor defaults (`board_stackup.cpp` BOARD_STACKUP::BOARD_STACKUP)
        assert_eq!(stackup.finish_type, "None");
        assert!(!stackup.edge_plating);
        assert_eq!(
            stackup.edge_connector_constraints,
            BsEdgeConnectorConstraints::None
        );
    }
}
