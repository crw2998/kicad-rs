//! `SCH_SHEET` (`eeschema/sch_sheet.h`, `eeschema/sch_sheet.cpp`) and
//! `SCH_SHEET_INSTANCE` (`eeschema/sch_sheet_path.h:157`).

use kicad_core::base_units::SCH_IU_SCALE;
use kicad_core::kiid::KiidPath;
use kicad_eda::{Color4d, COLOR4D_UNSPECIFIED};
use kicad_math::vector2d::Vector2I;

use crate::layer_ids::SchLayerId;
use crate::sch_field::{next_field_ordinal, FieldParentKind, SchField};
use crate::sch_item::{AutoplaceAlgo, SchItemCommon};
use crate::sch_sheet_pin::SchSheetPin;
use crate::template_fieldnames::FieldT;

/// `MIN_SHEET_WIDTH` (`sch_sheet.h:40`) — mils.
pub const MIN_SHEET_WIDTH: i32 = 500;
/// `MIN_SHEET_HEIGHT` (`sch_sheet.h:41`) — mils.
pub const MIN_SHEET_HEIGHT: i32 = 150;

/// `SCH_SHEET_INSTANCE` (`sch_sheet_path.h:157`) — per-sheet-path page
/// number and flags.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SchSheetInstance {
    /// `m_Path`.
    pub path: KiidPath,
    /// `m_PageNumber`.
    pub page_number: String,
    /// `m_ProjectName`.
    pub project_name: String,
    /// `m_DNP` (default false).
    pub dnp: bool,
    /// `m_ExcludedFromBOM` (default false).
    pub excluded_from_bom: bool,
    /// `m_ExcludedFromSim` (default false).
    pub excluded_from_sim: bool,
    /// `m_ExcludedFromBoard` (default false).
    pub excluded_from_board: bool,
    /// `m_ExcludedFromPosFiles` (default false).
    pub excluded_from_pos_files: bool,
    /// `m_Variants` — sheet variants by name (file version 20250922+).
    pub variants: std::collections::BTreeMap<String, crate::sch_symbol::SchVariant>,
}

/// `SCH_SHEET` — hierarchical sheet.
///
/// The C++ keeps a `SCH_SCREEN*` to the sheet's contents; in the data model
/// the screen association is resolved by filename at a higher level.
#[derive(Debug, Clone, PartialEq)]
pub struct SchSheet {
    /// Flattened `SCH_ITEM` state (layer `LAYER_SHEET`; fields autoplaced
    /// `AUTOPLACE_AUTO` by the ctor, `sch_sheet.cpp:74`).
    pub common: SchItemCommon,
    /// `m_pins` — the sheet connection points.
    pub pins: Vec<SchSheetPin>,
    /// `m_fields` — `SHEET_NAME` + `SHEET_FILENAME` then user fields.
    pub fields: Vec<SchField>,
    /// `m_excludedFromSim` (ctor default false).
    pub excluded_from_sim: bool,
    /// `m_excludedFromBOM` (ctor default false).
    pub excluded_from_bom: bool,
    /// `m_excludedFromBoard` (ctor default false).
    pub excluded_from_board: bool,
    /// `m_DNP` (ctor default false).
    pub dnp: bool,
    /// `m_pos`.
    pub pos: Vector2I,
    /// `m_size` (ctor default 500x150 mils, `sch_sheet.h:51`).
    pub size: Vector2I,
    /// `m_borderWidth` (ctor default 0).
    pub border_width: i32,
    /// `m_borderColor` (ctor default UNSPECIFIED).
    pub border_color: Color4d,
    /// `m_backgroundColor` (ctor default UNSPECIFIED).
    pub background_color: Color4d,
    /// `m_instances`.
    pub instances: Vec<SchSheetInstance>,
}

impl Default for SchSheet {
    fn default() -> Self {
        SchSheet::new(
            Vector2I::new(0, 0),
            Vector2I::new(
                SCH_IU_SCALE.mils_to_iu(MIN_SHEET_WIDTH),
                SCH_IU_SCALE.mils_to_iu(MIN_SHEET_HEIGHT),
            ),
        )
    }
}

impl SchSheet {
    /// `SCH_SHEET::SCH_SHEET( EDA_ITEM*, const VECTOR2I&, VECTOR2I aSize )`
    /// (`sch_sheet.cpp:59`): layer `LAYER_SHEET`, border width 0, colors
    /// UNSPECIFIED, fields autoplacement AUTO, and the two mandatory fields
    /// (`Sheetname`, `Sheetfile`).
    pub fn new(pos: Vector2I, size: Vector2I) -> Self {
        let mut common = SchItemCommon::new(SchLayerId::Sheet);
        common.fields_autoplaced = AutoplaceAlgo::Auto;

        let fields = vec![
            SchField::new(FieldParentKind::Sheet, FieldT::SheetName, ""),
            SchField::new(FieldParentKind::Sheet, FieldT::SheetFilename, ""),
        ];

        SchSheet {
            common,
            pins: Vec::new(),
            fields,
            excluded_from_sim: false,
            excluded_from_bom: false,
            excluded_from_board: false,
            dnp: false,
            pos,
            size,
            border_width: 0,
            border_color: COLOR4D_UNSPECIFIED,
            background_color: COLOR4D_UNSPECIFIED,
            instances: Vec::new(),
        }
    }

    /// `SCH_SHEET::GetNextFieldOrdinal()`.
    pub fn next_field_ordinal(&self) -> i32 {
        next_field_ordinal(&self.fields)
    }

    /// Field lookup by id (`FindField`).
    pub fn field(&self, id: FieldT) -> Option<&SchField> {
        self.fields.iter().find(|f| f.id == id)
    }

    /// `SCH_SHEET::GetName()` — the `SHEET_NAME` field text.
    pub fn name(&self) -> &str {
        self.field(FieldT::SheetName)
            .map_or("", |f| f.text.text.as_str())
    }

    /// The `SHEET_FILENAME` field text (`GetFileName`).
    pub fn file_name(&self) -> &str {
        self.field(FieldT::SheetFilename)
            .map_or("", |f| f.text.text.as_str())
    }

    /// `SCH_SHEET::SetFields( const std::vector<SCH_FIELD>& )`
    /// (`sch_sheet.cpp:549`): replaces the fields and re-normalizes the file
    /// name to unix separators (`SetFileName`, `sch_sheet.h:380`).
    ///
    /// NOTE(kicad parity): the C++ `GetField( FIELD_T )` lazily *creates* a
    /// missing mandatory field (`sch_sheet.cpp:515`), so a sheet without a
    /// `Sheetfile` property silently grows an empty one here — which makes
    /// the parser's "Missing sheet file property" check unreachable.
    pub fn set_fields(&mut self, fields: Vec<SchField>) {
        self.fields = fields;

        if self.field(FieldT::SheetFilename).is_none() {
            self.fields
                .push(SchField::new(FieldParentKind::Sheet, FieldT::SheetFilename, ""));
        }

        let file_name = self.file_name().replace('\\', "/");

        if let Some(field) = self
            .fields
            .iter_mut()
            .find(|f| f.id == FieldT::SheetFilename)
        {
            field.set_text(&file_name);
        }
    }

    /// `SCH_SHEET::IsVerticalOrientation()` — true when the sheet is taller
    /// than wide.
    pub fn is_vertical_orientation(&self) -> bool {
        self.size.y > self.size.x
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layer_ids::SchLayerId;

    #[test]
    fn sheet_defaults() {
        // sch_sheet.cpp:59-83
        let s = SchSheet::default();
        assert_eq!(s.common.layer, SchLayerId::Sheet);
        assert_eq!(s.common.fields_autoplaced, AutoplaceAlgo::Auto);
        assert_eq!(
            s.size,
            Vector2I::new(SCH_IU_SCALE.mils_to_iu(500), SCH_IU_SCALE.mils_to_iu(150))
        );
        assert_eq!(s.border_width, 0);
        assert_eq!(s.border_color, COLOR4D_UNSPECIFIED);
        assert_eq!(s.background_color, COLOR4D_UNSPECIFIED);
        assert!(!s.excluded_from_sim);
        assert!(!s.excluded_from_bom);
        assert!(!s.excluded_from_board);
        assert!(!s.dnp);

        // Mandatory fields.
        assert_eq!(s.fields.len(), 2);
        assert_eq!(s.fields[0].id, FieldT::SheetName);
        assert_eq!(s.fields[0].common.layer, SchLayerId::SheetName);
        assert_eq!(s.fields[1].id, FieldT::SheetFilename);
        assert_eq!(s.fields[1].common.layer, SchLayerId::SheetFilename);

        assert!(!s.is_vertical_orientation());
    }

    #[test]
    fn instance_defaults() {
        // sch_sheet_path.h:157
        let i = SchSheetInstance::default();
        assert!(i.page_number.is_empty());
        assert!(!i.dnp);
        assert!(!i.excluded_from_board);
    }
}
