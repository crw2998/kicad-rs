//! `SCH_SHEET_PIN` + `SHEET_SIDE` (`eeschema/sch_sheet_pin.h`,
//! `eeschema/sch_sheet_pin.cpp`).

use kicad_math::vector2d::Vector2I;

use crate::layer_ids::SchLayerId;
use crate::sch_label::{LabelFlagShape, SchLabelBase};

/// `SHEET_SIDE` (`sch_sheet_pin.h:46`) — which edge of the sheet the pin
/// sits on.  Values are part of the legacy file format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum SheetSide {
    Left = 0,
    Right = 1,
    Top = 2,
    Bottom = 3,
    Undefined = 4,
}

impl SheetSide {
    /// `SCH_SHEET_PIN::GetOppositeSide( SHEET_SIDE )`
    /// (`sch_sheet_pin.h:97`).
    pub fn opposite(self) -> SheetSide {
        match self {
            SheetSide::Top => SheetSide::Bottom,
            SheetSide::Bottom => SheetSide::Top,
            SheetSide::Left => SheetSide::Right,
            SheetSide::Right => SheetSide::Left,
            SheetSide::Undefined => SheetSide::Undefined,
        }
    }

    /// `getSheetPinAngle( SHEET_SIDE )`
    /// (`sch_io_kicad_sexpr_common.cpp:187`) — the angle the file format
    /// stores for each side.
    pub fn angle_degrees(self) -> f64 {
        match self {
            SheetSide::Undefined | SheetSide::Left => 180.0,
            SheetSide::Right => 0.0,
            SheetSide::Top => 90.0,
            SheetSide::Bottom => 270.0,
        }
    }
}

/// `SCH_SHEET_PIN` — a hierarchical label attached to a sheet edge
/// (subclass of `SCH_HIERLABEL`).
#[derive(Debug, Clone, PartialEq)]
pub struct SchSheetPin {
    /// The `SCH_HIERLABEL` base (text + shape; layer `LAYER_SHEETLABEL`).
    pub label: SchLabelBase,
    /// `m_edge` — sheet side.
    pub side: SheetSide,
    /// `m_number` — legacy label number; numbering begins at 2 (ctor
    /// default 2; not stored in the s-expression format).
    pub number: i32,
}

impl Default for SchSheetPin {
    fn default() -> Self {
        SchSheetPin::new(Vector2I::new(0, 0), "")
    }
}

impl SchSheetPin {
    /// `SCH_SHEET_PIN::SCH_SHEET_PIN( SCH_SHEET*, const VECTOR2I&, const
    /// wxString& )` (`sch_sheet_pin.cpp:46`): layer `LAYER_SHEETLABEL`,
    /// shape `L_INPUT`, number 2.
    ///
    /// NOTE(kicad parity): the C++ chooses side LEFT or TOP based on the
    /// parent sheet's orientation; without a parent the data model uses
    /// LEFT (the non-vertical default).
    pub fn new(pos: Vector2I, text: &str) -> Self {
        let mut label = SchLabelBase::new(pos, text);
        label.text.common.layer = SchLayerId::SheetLabel;
        label.shape = LabelFlagShape::Input;

        SchSheetPin {
            label,
            side: SheetSide::Left,
            number: 2,
        }
    }

    /// `SCH_SHEET_PIN::SetSide( SHEET_SIDE )` (`sch_sheet_pin.cpp:161`):
    /// snaps the pin's text position to the parent sheet's edge and applies
    /// the side's spin style (via `SCH_HIERLABEL::SetSpinStyle`, which also
    /// re-centers vertically).  The parent sheet's position/size are passed
    /// in because the data model has no parent pointer.
    pub fn set_side(&mut self, side: SheetSide, sheet_pos: Vector2I, sheet_size: Vector2I) {
        use crate::sch_label::SpinStyle;

        match side {
            SheetSide::Left => {
                self.side = side;
                self.label.text.text.pos.x = sheet_pos.x;
                self.label.set_spin_style_centered(SpinStyle::Right);
            }
            SheetSide::Right => {
                self.side = side;
                self.label.text.text.pos.x = sheet_pos.x + sheet_size.x;
                self.label.set_spin_style_centered(SpinStyle::Left);
            }
            SheetSide::Top => {
                self.side = side;
                self.label.text.text.pos.y = sheet_pos.y;
                self.label.set_spin_style_centered(SpinStyle::Bottom);
            }
            SheetSide::Bottom => {
                self.side = side;
                self.label.text.text.pos.y = sheet_pos.y + sheet_size.y;
                self.label.set_spin_style_centered(SpinStyle::Up);
            }
            // "use SHEET_UNDEFINED_SIDE to adjust text orientation without
            // changing edge" — the default branch does nothing.
            SheetSide::Undefined => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheet_pin_defaults() {
        // sch_sheet_pin.cpp:46-64
        let p = SchSheetPin::default();
        assert_eq!(p.label.text.common.layer, SchLayerId::SheetLabel);
        assert_eq!(p.label.shape, LabelFlagShape::Input);
        assert_eq!(p.side, SheetSide::Left);
        assert_eq!(p.number, 2);
    }

    #[test]
    fn opposite_sides() {
        // sch_sheet_pin.h:97
        assert_eq!(SheetSide::Top.opposite(), SheetSide::Bottom);
        assert_eq!(SheetSide::Bottom.opposite(), SheetSide::Top);
        assert_eq!(SheetSide::Left.opposite(), SheetSide::Right);
        assert_eq!(SheetSide::Right.opposite(), SheetSide::Left);
        assert_eq!(SheetSide::Undefined.opposite(), SheetSide::Undefined);
    }

    #[test]
    fn side_angles() {
        // sch_io_kicad_sexpr_common.cpp:187
        assert_eq!(SheetSide::Left.angle_degrees(), 180.0);
        assert_eq!(SheetSide::Undefined.angle_degrees(), 180.0);
        assert_eq!(SheetSide::Right.angle_degrees(), 0.0);
        assert_eq!(SheetSide::Top.angle_degrees(), 90.0);
        assert_eq!(SheetSide::Bottom.angle_degrees(), 270.0);
    }
}
