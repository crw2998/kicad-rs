//! `BOARD` (`pcbnew/board.h`, `board.cpp`) — the board aggregate.
//!
//! Data model only: connectivity, listeners, the component-class manager,
//! the length/delay calculator, highlight state and the editor-only members
//! (`m_boardUse`, `m_timeStamp`, undo state...) are not ported.

use std::collections::BTreeMap;

use kicad_eda::embedded_files::EmbeddedFiles;
use kicad_eda::page_info::{PageInfo, PageSizeType};
use kicad_eda::title_block::TitleBlock;

use crate::board_design_settings::BoardDesignSettings;
use crate::footprint::Footprint;
use crate::layer_ids::{LayerType, PcbLayerId, PCB_LAYER_ID_COUNT};
use crate::lset::Lset;
use crate::netinfo::NetinfoList;
use crate::pcb_barcode::PcbBarcode;
use crate::pcb_dimension::{
    PcbDimAligned, PcbDimCenter, PcbDimLeader, PcbDimOrthogonal, PcbDimRadial,
};
use crate::pcb_generator::PcbGenerator;
use crate::pcb_point::PcbPoint;
use crate::pcb_group::PcbGroup;
use crate::pcb_reference_image::PcbReferenceImage;
use crate::pcb_shape::PcbShape;
use crate::pcb_table::PcbTable;
use crate::pcb_target::PcbTarget;
use crate::pcb_text::PcbText;
use crate::pcb_textbox::PcbTextbox;
use crate::pcb_track::{PcbArc, PcbTrack, PcbVia};
use crate::zone::Zone;

/// `SEXPR_BOARD_FILE_VERSION` (`pcb_io_kicad_sexpr.h:210`): 20260603,
/// "Knockout flag on table cells".
pub const SEXPR_BOARD_FILE_VERSION: i32 = 20260603;

/// The first board file version that defaults zone fills to the modern
/// (non-stroked) representation, so KiCad stopped writing
/// `(filled_areas_thickness no)`. A reader of an OLDER file treats a non-rule
/// zone's filled polygons as a `min_thickness`-wide stroke and re-inflates the
/// pour by `min_thickness / 2` unless the token is present
/// (`pcb_io_kicad_sexpr_parser/zone.rs`: `is_stroked_fill`). The writer must
/// therefore emit the token when — and only when — it targets a version below
/// this one (a downgraded save for KiCad <= 9).
pub const FILLED_AREAS_THICKNESS_DROPPED_VERSION: i32 = 20250210;

/// `DEFAULT_CHAINING_EPSILON_MM` (`board.h:88`).
pub const DEFAULT_CHAINING_EPSILON_MM: f64 = 0.01;

/// `BOARD::GetStandardLayerName` → `LayerName( int )`
/// (`common/layer_id.cpp:31`) — the default (English) layer names used to
/// initialize the board layers table. NOTE: these differ from the canonical
/// `LSET::Name` names (e.g. "F.Silkscreen" vs "F.SilkS").
pub fn standard_layer_name(layer: PcbLayerId) -> String {
    use PcbLayerId::*;
    match layer {
        FCu => "F.Cu".to_owned(),
        BCu => "B.Cu".to_owned(),
        BAdhes => "B.Adhesive".to_owned(),
        FAdhes => "F.Adhesive".to_owned(),
        BPaste => "B.Paste".to_owned(),
        FPaste => "F.Paste".to_owned(),
        BSilkS => "B.Silkscreen".to_owned(),
        FSilkS => "F.Silkscreen".to_owned(),
        BMask => "B.Mask".to_owned(),
        FMask => "F.Mask".to_owned(),
        DwgsUser => "User.Drawings".to_owned(),
        CmtsUser => "User.Comments".to_owned(),
        Eco1User => "User.Eco1".to_owned(),
        Eco2User => "User.Eco2".to_owned(),
        EdgeCuts => "Edge.Cuts".to_owned(),
        Margin => "Margin".to_owned(),
        FCrtYd => "F.Courtyard".to_owned(),
        BCrtYd => "B.Courtyard".to_owned(),
        FFab => "F.Fab".to_owned(),
        BFab => "B.Fab".to_owned(),
        Rescue => "Rescue".to_owned(),
        other => {
            let v = other as i32;
            if v > 0 && v < PCB_LAYER_ID_COUNT && (v & 1) == 1 {
                format!("User.{}", (v - User1 as i32) / 2 + 1)
            } else {
                format!("In{}.Cu", (v - In1Cu as i32) / 2 + 1)
            }
        }
    }
}

/// `LayerName( int aLayer )` (`common/layer_id.cpp:31`, 9.0.2) for board
/// layer numbers: `UNDEFINED_LAYER` reads "undefined", named layers use
/// their standard names and any other number falls through to the
/// arithmetic `User.N` (odd) / `InN.Cu` (even) naming, including numbers
/// that are not declared `PCB_LAYER_ID` values (e.g. 64 → "In31.Cu").
/// `None` for values outside the board layer range.
pub fn standard_layer_name_raw(layer: i32) -> Option<String> {
    if layer == -1 {
        return Some("undefined".to_owned());
    }
    if !(0..PCB_LAYER_ID_COUNT).contains(&layer) {
        return None;
    }
    if let Some(l) = PcbLayerId::from_i32(layer) {
        return Some(standard_layer_name(l));
    }
    if layer > 0 && (layer & 1) == 1 {
        Some(format!("User.{}", (layer - PcbLayerId::User1 as i32) / 2 + 1))
    } else {
        Some(format!("In{}.Cu", (layer - PcbLayerId::In1Cu as i32) / 2 + 1))
    }
}

/// The parts of the `PROJECT` a board is associated with (`BOARD::m_project`)
/// that board-level text resolution consults. The data model does not load
/// project files itself; hosts that open a board together with its
/// `.kicad_pro` fill this in (as `LoadBoard` does in KiCad).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardProject {
    /// `PROJECT::GetProjectName()` — the project file name without extension.
    pub name: String,
    /// `PROJECT::GetTextVars()` — the project's `text_variables`.
    pub text_vars: BTreeMap<String, String>,
}

/// `LAYER` (`board.h:201`) — one row of the board layers table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardLayer {
    /// `m_name` — the canonical name. See `LSET::Name`.
    pub name: String,
    /// `m_userName` — the user defined name (empty if none).
    pub user_name: String,
    /// `m_type`.
    pub layer_type: LayerType,
    /// `m_visible`.
    pub visible: bool,
}

impl Default for BoardLayer {
    /// `LAYER::clear()` (`board.h:208`).
    fn default() -> Self {
        BoardLayer {
            name: String::new(),
            user_name: String::new(),
            layer_type: LayerType::Signal,
            visible: true,
        }
    }
}

/// The track container (`TRACKS`, a deque of `PCB_TRACK*` covering tracks,
/// arcs and vias). The via variant is boxed: a PCB_VIA carries a full
/// PADSTACK and dwarfs the other variants.
#[derive(Debug, Clone)]
pub enum TrackItem {
    Track(PcbTrack),
    Arc(PcbArc),
    Via(Box<PcbVia>),
}

/// Board-level drawings (`BOARD::m_drawings`: shapes, texts, text boxes,
/// tables, dimensions, targets, reference images).
#[derive(Debug, Clone)]
pub enum BoardDrawingItem {
    Shape(PcbShape),
    Text(PcbText),
    Textbox(PcbTextbox),
    Table(PcbTable),
    DimAligned(PcbDimAligned),
    DimOrthogonal(PcbDimOrthogonal),
    DimRadial(PcbDimRadial),
    DimLeader(PcbDimLeader),
    DimCenter(PcbDimCenter),
    Target(PcbTarget),
    ReferenceImage(PcbReferenceImage),
    Barcode(PcbBarcode),
    Point(PcbPoint),
}

/// Placeholder for `PCB_MARKER` (DRC markers): the writer never saves them
/// ("they can be regenerated easily"), so only existence is modeled.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PcbMarkerPlaceholder;

/// `BOARD` (`pcbnew/board.h:289`).
#[derive(Debug, Clone)]
pub struct Board {
    /// `m_fileFormatVersionAtLoad`; "we have not loaded a board yet, assume
    /// latest until then" (`board.cpp:118`).
    pub file_format_version_at_load: i32,
    /// `m_generator` — the generator tag from the file.
    pub generator: String,
    /// `m_fileName`.
    pub file_name: String,

    /// General section: board thickness lives in the design settings
    /// (`(general (thickness ...))` ↔ `bds.GetBoardThickness()`); the legacy
    /// flags below are set by the parser for pre-version-20xx files.
    /// `m_LegacyDesignSettingsLoaded`.
    pub legacy_design_settings_loaded: bool,
    /// `m_LegacyCopperEdgeClearanceLoaded`.
    pub legacy_copper_edge_clearance_loaded: bool,
    /// `m_LegacyNetclassesLoaded`.
    pub legacy_netclasses_loaded: bool,
    /// `m_LegacyVisibleLayers` (ctor: only Rescue set).
    pub legacy_visible_layers: Lset,
    /// `m_legacyTeardrops` (in-class default false).
    pub legacy_teardrops: bool,

    /// `m_paper` (ctor `PAGE_INFO( PAGE_SIZE_TYPE::A4 )`).
    pub page_settings: PageInfo,
    /// `m_titles`.
    pub title_block: TitleBlock,
    /// `m_layers` — layers table keyed by layer.
    pub layers: BTreeMap<PcbLayerId, BoardLayer>,
    /// `m_designSettings`.
    pub design_settings: BoardDesignSettings,
    /// `m_properties` — text-variables map.
    pub properties: BTreeMap<String, String>,
    /// `m_variantNames` + descriptions (`(variants ...)` section): variant
    /// name → description.
    pub variants: BTreeMap<String, String>,
    /// `m_NetInfo`.
    pub net_info: NetinfoList,

    /// `m_footprints`.
    pub footprints: Vec<Footprint>,
    /// `m_tracks` (tracks, arcs and vias).
    pub tracks: Vec<TrackItem>,
    /// `m_zones`.
    pub zones: Vec<Zone>,
    /// `m_drawings`.
    pub drawings: Vec<BoardDrawingItem>,
    /// `m_groups`.
    pub groups: Vec<PcbGroup>,
    /// `m_generators`.
    pub generators: Vec<PcbGenerator>,
    /// `m_markers` — never serialized; placeholder.
    pub markers: Vec<PcbMarkerPlaceholder>,

    /// `m_embedFonts` (ctor false) + the `EMBEDDED_FILES` data.
    pub embedded_files: EmbeddedFiles,

    /// `m_outlinesChainingEpsilon` (ctor 0.01 mm).
    pub outlines_chaining_epsilon: i32,
    /// `m_project` — `None` when the board is not associated with a project.
    pub project: Option<BoardProject>,
}

impl Default for Board {
    /// `BOARD::BOARD()` (`board.cpp:92`).
    fn default() -> Self {
        let mut layers = BTreeMap::new();

        for layer in PcbLayerId::board_layers() {
            let layer_type = if layer.is_copper() {
                LayerType::Signal
            } else if (layer as i32) >= (PcbLayerId::User1 as i32) && (layer as i32 & 1) == 1 {
                LayerType::Aux
            } else {
                LayerType::Undefined
            };

            layers.insert(
                layer,
                BoardLayer {
                    name: standard_layer_name(layer),
                    user_name: String::new(),
                    layer_type,
                    visible: true,
                },
            );
        }

        let mut legacy_visible_layers = Lset::new();
        legacy_visible_layers.set(PcbLayerId::Rescue);

        Board {
            file_format_version_at_load: SEXPR_BOARD_FILE_VERSION,
            generator: String::new(),
            file_name: String::new(),
            legacy_design_settings_loaded: false,
            legacy_copper_edge_clearance_loaded: false,
            legacy_netclasses_loaded: false,
            legacy_visible_layers,
            legacy_teardrops: false,
            page_settings: PageInfo::new(PageSizeType::A4, false),
            title_block: TitleBlock::default(),
            layers,
            design_settings: BoardDesignSettings::default(),
            properties: BTreeMap::new(),
            variants: BTreeMap::new(),
            net_info: NetinfoList::new(),
            footprints: Vec::new(),
            tracks: Vec::new(),
            zones: Vec::new(),
            drawings: Vec::new(),
            groups: Vec::new(),
            generators: Vec::new(),
            markers: Vec::new(),
            embedded_files: EmbeddedFiles::default(),
            outlines_chaining_epsilon: kicad_core::base_units::PCB_IU_SCALE
                .mm_to_iu(DEFAULT_CHAINING_EPSILON_MM),
            project: None,
        }
    }
}

impl Board {
    /// `GetCopperLayerCount`.
    pub fn copper_layer_count(&self) -> i32 {
        self.design_settings.copper_layer_count()
    }

    /// `GetEnabledLayers`.
    pub fn enabled_layers(&self) -> Lset {
        self.design_settings.enabled_layers()
    }

    /// `GetLayerName( aLayer )` (`board.cpp`): the user name if set,
    /// otherwise the standard name.
    pub fn layer_name(&self, layer: PcbLayerId) -> String {
        match self.layers.get(&layer) {
            Some(l) if !l.user_name.is_empty() => l.user_name.clone(),
            _ => standard_layer_name(layer),
        }
    }

    /// `GetLayerType( aLayer )`.
    pub fn layer_type(&self, layer: PcbLayerId) -> LayerType {
        self.layers
            .get(&layer)
            .map(|l| l.layer_type)
            .unwrap_or(LayerType::Signal)
    }

    /// `SetLayerName` (false when the layer doesn't exist, like the C++).
    pub fn set_layer_name(&mut self, layer: PcbLayerId, name: impl Into<String>) -> bool {
        match self.layers.get_mut(&layer) {
            Some(l) => {
                l.user_name = name.into();
                true
            }
            None => false,
        }
    }

    /// `GetThickness()` → design settings board thickness.
    pub fn thickness(&self) -> i32 {
        self.design_settings.board_thickness
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `BOARD::BOARD()` defaults (`board.cpp:92`).
    #[test]
    fn defaults_match_cpp() {
        let b = Board::default();
        assert_eq!(b.file_format_version_at_load, 20260603);
        // m_paper( PAGE_SIZE_TYPE::A4 ) — note: not the PAGE_INFO default A3
        assert_eq!(b.page_settings.get_type(), PageSizeType::A4);
        assert!(!b.legacy_design_settings_loaded);
        assert!(!b.legacy_teardrops);
        assert!(b.legacy_visible_layers.test(PcbLayerId::Rescue));
        assert_eq!(b.legacy_visible_layers.count(), 1);
        assert_eq!(b.outlines_chaining_epsilon, 10_000); // 0.01mm
        assert_eq!(b.copper_layer_count(), 2);
        assert_eq!(b.net_info.net_count(), 1); // unconnected net 0
        assert!(!b.embedded_files.embed_fonts);

        // layers table (board.cpp:120): names + types
        assert_eq!(b.layers.len(), 96);
        assert_eq!(b.layer_name(PcbLayerId::FCu), "F.Cu");
        assert_eq!(b.layer_name(PcbLayerId::FSilkS), "F.Silkscreen");
        assert_eq!(b.layer_name(PcbLayerId::DwgsUser), "User.Drawings");
        assert_eq!(b.layer_name(PcbLayerId::In3Cu), "In3.Cu");
        assert_eq!(b.layer_name(PcbLayerId::User7), "User.7");
        assert_eq!(b.layer_type(PcbLayerId::FCu), LayerType::Signal);
        assert_eq!(b.layer_type(PcbLayerId::User1), LayerType::Aux);
        assert_eq!(b.layer_type(PcbLayerId::FSilkS), LayerType::Undefined);

        // user layer name override
        let mut b = b;
        assert!(b.set_layer_name(PcbLayerId::In1Cu, "GND_plane"));
        assert_eq!(b.layer_name(PcbLayerId::In1Cu), "GND_plane");
    }
}
