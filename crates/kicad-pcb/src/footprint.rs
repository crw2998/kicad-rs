//! `FOOTPRINT` (`pcbnew/footprint.h`, `footprint.cpp`) + `FP_3DMODEL`.
//!
//! Data model only: courtyard caches, component-class resolution, netlist
//! update and autoplacement are not ported. The variant map
//! (`FOOTPRINT_VARIANT`) is modeled as plain data.

use std::collections::BTreeMap;

use kicad_core::kiid::{Kiid, KiidPath};
use kicad_eda::embedded_files::EmbeddedFiles;
use kicad_eda::lib_id::LibId;
use kicad_math::eda_angle::{EdaAngle, ANGLE_0};
use kicad_math::vector3::Vector3D;
use kicad_math::vector2d::Vector2I;

use crate::board_item::BoardItemCommon;
use crate::layer_ids::PcbLayerId;
use crate::lset::Lset;
use crate::pad::Pad;
use crate::pcb_dimension::{
    PcbDimAligned, PcbDimCenter, PcbDimLeader, PcbDimOrthogonal, PcbDimRadial,
};
use crate::pcb_field::{FieldT, PcbField};
use crate::pcb_group::PcbGroup;
use crate::pcb_reference_image::PcbReferenceImage;
use crate::pcb_shape::PcbShape;
use crate::pcb_table::PcbTable;
use crate::pcb_text::PcbText;
use crate::pcb_textbox::PcbTextbox;
use crate::zone::Zone;
use crate::zones::ZoneConnection;

/// `FOOTPRINT_ATTR_T` (`footprint.h:77`, KiCad 9.0.2) — bits in
/// `FOOTPRINT::m_attributes`. KiCad 9 keeps the solder-mask-bridge and
/// missing-courtyard permissions in this bit set and puts `FP_DNP` at 0x100
/// (the values the pcbnew Python API reports from `GetAttributes()`).
pub const FP_THROUGH_HOLE: i32 = 0x0001;
pub const FP_SMD: i32 = 0x0002;
pub const FP_EXCLUDE_FROM_POS_FILES: i32 = 0x0004;
pub const FP_EXCLUDE_FROM_BOM: i32 = 0x0008;
/// Footprint has no corresponding symbol.
pub const FP_BOARD_ONLY: i32 = 0x0010;
/// Footprint just added by netlist update.
pub const FP_JUST_ADDED: i32 = 0x0020;
pub const FP_ALLOW_SOLDERMASK_BRIDGES: i32 = 0x0040;
pub const FP_ALLOW_MISSING_COURTYARD: i32 = 0x0080;
pub const FP_DNP: i32 = 0x0100;

/// `m_fpStatus` flags (`footprint.h:616`).
pub const FP_IS_LOCKED: i32 = 0x01;
pub const FP_IS_PLACED: i32 = 0x02;
pub const FP_PADS_ARE_LOCKED: i32 = 0x08;

/// `FOOTPRINT_STACKUP` (`footprint.h:144`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum FootprintStackup {
    /// Single inner layer (In1); rule areas expand to all inner layers.
    #[default]
    ExpandInnerLayers,
    /// Any number of copper layers, mapped to matching host layers.
    CustomLayers,
}

/// `FP_3DMODEL` (`footprint.h:160`).
#[derive(Debug, Clone, PartialEq)]
pub struct Fp3dModel {
    /// `m_Scale` — scaling factor (dimensionless).
    pub scale: Vector3D,
    /// `m_Rotation` — degrees.
    pub rotation: Vector3D,
    /// `m_Offset` — mm.
    pub offset: Vector3D,
    /// `m_Opacity`.
    pub opacity: f64,
    /// `m_Filename` — the 3D shape filename in the 3D library.
    pub filename: String,
    /// `m_Show` — include model in rendering.
    pub show: bool,
}

impl Default for Fp3dModel {
    /// `FP_3DMODEL::FP_3DMODEL` (`footprint.h:162`).
    fn default() -> Self {
        Fp3dModel {
            scale: Vector3D::new(1.0, 1.0, 1.0),
            rotation: Vector3D::new(0.0, 0.0, 0.0),
            offset: Vector3D::new(0.0, 0.0, 0.0),
            opacity: 1.0,
            filename: String::new(),
            show: true,
        }
    }
}

/// `FOOTPRINT_VARIANT` (`footprint.h:225`) — assembly variant overrides.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FootprintVariant {
    /// `m_name`.
    pub name: String,
    /// `m_dnp`.
    pub dnp: bool,
    /// `m_excludedFromBOM`.
    pub excluded_from_bom: bool,
    /// `m_excludedFromPosFiles`.
    pub excluded_from_pos_files: bool,
    /// `m_fields` — per-variant field overrides.
    pub fields: BTreeMap<String, String>,
}

/// Graphical children of a footprint (`m_drawings`, a deque of
/// `BOARD_ITEM*`). The C++ stores heterogeneous pointers; the Rust model
/// uses a closed enum of the item types the footprint format accepts.
#[derive(Debug, Clone)]
pub enum FootprintGraphicItem {
    Shape(PcbShape),
    Text(PcbText),
    Textbox(PcbTextbox),
    Table(PcbTable),
    DimAligned(PcbDimAligned),
    DimOrthogonal(PcbDimOrthogonal),
    DimRadial(PcbDimRadial),
    DimLeader(PcbDimLeader),
    DimCenter(PcbDimCenter),
    ReferenceImage(PcbReferenceImage),
    Barcode(crate::pcb_barcode::PcbBarcode),
    Point(crate::pcb_point::PcbPoint),
}

/// `FOOTPRINT::FP_UNIT_INFO` (`footprint.h`) — multi-unit footprint info,
/// serialized as `(units (unit (name ...) (pins ...)) ...)`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FpUnitInfo {
    /// `m_unitName`.
    pub unit_name: String,
    /// `m_pins`.
    pub pins: Vec<String>,
}

/// `FOOTPRINT` (`footprint.h:271`).
#[derive(Debug, Clone)]
pub struct Footprint {
    pub item: BoardItemCommon,
    /// `m_fields` (always contains the mandatory four).
    pub fields: Vec<PcbField>,
    /// `m_drawings`.
    pub drawings: Vec<FootprintGraphicItem>,
    /// `m_pads`.
    pub pads: Vec<Pad>,
    /// `m_zones` — rule area zones.
    pub zones: Vec<Zone>,
    /// `m_groups`.
    pub groups: Vec<PcbGroup>,
    /// `m_orient` (ctor 0).
    pub orientation: EdaAngle,
    /// `m_pos`.
    pub pos: Vector2I,
    /// `m_fpid` — the LIB_ID of the footprint.
    pub fpid: LibId,
    /// `m_attributes` — FOOTPRINT_ATTR_T bits (ctor 0).
    pub attributes: i32,
    /// `m_fpStatus` (ctor `FP_PADS_are_LOCKED`).
    pub fp_status: i32,
    /// `m_fileFormatVersionAtLoad` (ctor 0).
    pub file_format_version_at_load: i32,
    /// `m_variants` keyed by variant name (case-insensitive in C++).
    pub variants: BTreeMap<String, FootprintVariant>,
    /// `m_netTiePadGroups` — comma-separated pad-number lists.
    pub net_tie_pad_groups: Vec<String>,
    /// `m_jumperPadGroups`.
    pub jumper_pad_groups: Vec<Vec<String>>,
    /// `m_duplicatePadNumbersAreJumpers` (ctor false).
    pub duplicate_pad_numbers_are_jumpers: bool,
    /// `m_zoneConnection` (ctor INHERITED).
    pub zone_connection: ZoneConnection,
    /// `m_clearance`.
    pub clearance: Option<i32>,
    /// `m_solderMaskMargin`.
    pub solder_mask_margin: Option<i32>,
    /// `m_solderPasteMargin`.
    pub solder_paste_margin: Option<i32>,
    /// `m_solderPasteMarginRatio`.
    pub solder_paste_margin_ratio: Option<f64>,
    /// `m_stackupLayers` (ctor `{F_Cu, In1_Cu, B_Cu}`).
    pub stackup_layers: Lset,
    /// `m_stackupMode` (ctor EXPAND_INNER_LAYERS).
    pub stackup_mode: FootprintStackup,
    /// `m_privateLayers`.
    pub private_layers: Lset,
    /// `m_libDescription`.
    pub lib_description: String,
    /// `m_keywords`.
    pub keywords: String,
    /// `m_path` — KIID path to the associated symbol.
    pub path: KiidPath,
    /// `m_sheetname`.
    pub sheetname: String,
    /// `m_sheetfile`.
    pub sheetfile: String,
    /// `m_filters` — footprint filters from the symbol.
    pub filters: String,
    /// `m_lastEditTime` (ctor 0; no longer serialized).
    pub last_edit_time: i64,
    /// `m_link` — temporary logical link used during editing.
    pub link: Kiid,
    /// `m_3D_Drawings`.
    pub models_3d: Vec<Fp3dModel>,
    /// `m_unitInfos` — multi-unit info (`(units ...)`).
    pub unit_infos: Vec<FpUnitInfo>,
    /// `EMBEDDED_FILES` base (`m_embedFonts` ctor false).
    pub embedded_files: EmbeddedFiles,
}

impl Default for Footprint {
    /// `FOOTPRINT::FOOTPRINT( BOARD* )` (`footprint.cpp:81`): layer F_Cu,
    /// the four mandatory fields (Reference on F.SilkS visible, Value on
    /// F.Fab visible, Datasheet/Description on F.Fab hidden), pads locked
    /// status flag, INHERITED zone connection, stackup {F, In1, B}.
    fn default() -> Self {
        let make_field = |id: FieldT, layer: PcbLayerId, visible: bool| {
            let mut f = PcbField::new(id, "");
            f.text.item.layer = layer;
            f.text.text.visible = visible;
            f
        };

        let fields = vec![
            make_field(FieldT::Reference, PcbLayerId::FSilkS, true),
            make_field(FieldT::Value, PcbLayerId::FFab, true),
            make_field(FieldT::Datasheet, PcbLayerId::FFab, false),
            make_field(FieldT::Description, PcbLayerId::FFab, false),
        ];

        Footprint {
            item: BoardItemCommon::new(PcbLayerId::FCu),
            fields,
            drawings: Vec::new(),
            pads: Vec::new(),
            zones: Vec::new(),
            groups: Vec::new(),
            orientation: ANGLE_0,
            pos: Vector2I::new(0, 0),
            fpid: LibId::default(),
            attributes: 0,
            fp_status: FP_PADS_ARE_LOCKED,
            file_format_version_at_load: 0,
            variants: BTreeMap::new(),
            net_tie_pad_groups: Vec::new(),
            jumper_pad_groups: Vec::new(),
            duplicate_pad_numbers_are_jumpers: false,
            zone_connection: ZoneConnection::Inherited,
            clearance: None,
            solder_mask_margin: None,
            solder_paste_margin: None,
            solder_paste_margin_ratio: None,
            stackup_layers: Lset::from_layers(&[
                PcbLayerId::FCu,
                PcbLayerId::In1Cu,
                PcbLayerId::BCu,
            ]),
            stackup_mode: FootprintStackup::ExpandInnerLayers,
            private_layers: Lset::new(),
            lib_description: String::new(),
            keywords: String::new(),
            path: KiidPath::default(),
            sheetname: String::new(),
            sheetfile: String::new(),
            filters: String::new(),
            last_edit_time: 0,
            link: Kiid::nil(),
            models_3d: Vec::new(),
            unit_infos: Vec::new(),
            embedded_files: EmbeddedFiles::default(),
        }
    }
}

impl Footprint {
    /// `Reference()` / `Value()` accessors (`footprint.h`).
    pub fn reference_field(&self) -> Option<&PcbField> {
        self.fields.iter().find(|f| f.is_reference())
    }

    pub fn value_field(&self) -> Option<&PcbField> {
        self.fields.iter().find(|f| f.is_value())
    }

    /// `GetReference` — the reference designator text.
    pub fn reference(&self) -> &str {
        self.reference_field().map(|f| f.text.text.text.as_str()).unwrap_or("")
    }

    /// `GetValue`.
    pub fn value(&self) -> &str {
        self.value_field().map(|f| f.text.text.text.as_str()).unwrap_or("")
    }

    /// `IsLocked` (`footprint.h:622`).
    pub fn is_locked(&self) -> bool {
        self.fp_status & FP_IS_LOCKED != 0
    }

    /// `SetLocked` (`footprint.h:631`).
    pub fn set_locked(&mut self, locked: bool) {
        if locked {
            self.fp_status |= FP_IS_LOCKED;
        } else {
            self.fp_status &= !FP_IS_LOCKED;
        }
    }

    /// `LegacyPadsLocked` (`footprint.h:663`).
    pub fn legacy_pads_locked(&self) -> bool {
        self.fp_status & FP_PADS_ARE_LOCKED != 0
    }

    /// `IsFlipped` (`footprint.h`): the footprint is on the back side.
    pub fn is_flipped(&self) -> bool {
        self.item.layer == PcbLayerId::BCu
    }

    /// `GetDNP` / attribute-bit helpers.
    pub fn is_dnp(&self) -> bool {
        self.attributes & FP_DNP != 0
    }

    pub fn is_excluded_from_bom(&self) -> bool {
        self.attributes & FP_EXCLUDE_FROM_BOM != 0
    }

    pub fn is_excluded_from_pos_files(&self) -> bool {
        self.attributes & FP_EXCLUDE_FROM_POS_FILES != 0
    }

    pub fn is_board_only(&self) -> bool {
        self.attributes & FP_BOARD_ONLY != 0
    }

    /// `AllowMissingCourtyard` (`FP_ALLOW_MISSING_COURTYARD` bit).
    pub fn allow_missing_courtyard(&self) -> bool {
        self.attributes & FP_ALLOW_MISSING_COURTYARD != 0
    }

    pub fn set_allow_missing_courtyard(&mut self, allow: bool) {
        self.set_attribute_bit(FP_ALLOW_MISSING_COURTYARD, allow);
    }

    /// `AllowSolderMaskBridges` (`FP_ALLOW_SOLDERMASK_BRIDGES` bit).
    pub fn allow_solder_mask_bridges(&self) -> bool {
        self.attributes & FP_ALLOW_SOLDERMASK_BRIDGES != 0
    }

    pub fn set_allow_solder_mask_bridges(&mut self, allow: bool) {
        self.set_attribute_bit(FP_ALLOW_SOLDERMASK_BRIDGES, allow);
    }

    fn set_attribute_bit(&mut self, bit: i32, on: bool) {
        if on {
            self.attributes |= bit;
        } else {
            self.attributes &= !bit;
        }
    }

    /// `FindPadByNumber`-style lookup.
    pub fn find_pad_by_number(&self, number: &str) -> Option<&Pad> {
        self.pads.iter().find(|p| p.number == number)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `footprint.cpp:81` ctor defaults.
    #[test]
    fn defaults_match_cpp() {
        let fp = Footprint::default();
        assert_eq!(fp.item.layer, PcbLayerId::FCu);
        assert_eq!(fp.orientation, ANGLE_0);
        assert_eq!(fp.attributes, 0);
        assert_eq!(fp.fp_status, FP_PADS_ARE_LOCKED);
        assert!(fp.legacy_pads_locked());
        assert!(!fp.is_locked());
        assert_eq!(fp.zone_connection, ZoneConnection::Inherited);
        assert_eq!(fp.stackup_mode, FootprintStackup::ExpandInnerLayers);
        assert_eq!(
            fp.stackup_layers,
            Lset::from_layers(&[PcbLayerId::FCu, PcbLayerId::In1Cu, PcbLayerId::BCu])
        );
        assert!(!fp.duplicate_pad_numbers_are_jumpers);
        assert!(!fp.allow_missing_courtyard() && !fp.allow_solder_mask_bridges());
        assert!(!fp.embedded_files.embed_fonts);

        // four mandatory fields with the C++ layers/visibility
        assert_eq!(fp.fields.len(), 4);
        let r = fp.reference_field().unwrap();
        assert_eq!(r.text.item.layer, PcbLayerId::FSilkS);
        assert!(r.text.text.visible);
        let v = fp.value_field().unwrap();
        assert_eq!(v.text.item.layer, PcbLayerId::FFab);
        assert!(v.text.text.visible);
        let ds = fp.fields.iter().find(|f| f.is_datasheet()).unwrap();
        assert_eq!(ds.text.item.layer, PcbLayerId::FFab);
        assert!(!ds.text.text.visible);
        // footprint texts default keep_upright (pcb_text.cpp:55)
        assert!(r.text.text.attrs.keep_upright);
    }

    /// `FP_3DMODEL` defaults (`footprint.h:162`).
    #[test]
    fn fp_3dmodel_defaults() {
        let m = Fp3dModel::default();
        assert_eq!(m.scale, Vector3D::new(1.0, 1.0, 1.0));
        assert_eq!(m.opacity, 1.0);
        assert!(m.show);
    }
}
