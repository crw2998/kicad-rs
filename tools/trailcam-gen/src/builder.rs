//! A thin authoring layer over the `kicad-sch` data model + writer.
//!
//! It hides the parts that are fiddly to get right by hand:
//!   * IU scaling (1 mm = 10000 IU on the schematic),
//!   * the placed-symbol contract (a flattened `lib_symbol` for connectivity,
//!     instance `pins` for the writer, and an `instances` block carrying the
//!     reference on every sheet path that reaches the symbol's screen —
//!     derived by `save()`/`finish()`, see `Builder::materialise`),
//!   * computing a pin's absolute connection point from the symbol transform,
//!   * power symbols (global-power lib symbol + `#PWRxx` placement),
//!   * hierarchical sheets: `sheet()` / `sheet_again()` / `sheet_pin()` /
//!     `hier_label()`, with `save()` emitting the whole file SET and deriving
//!     every instance path, page number and `sheet_instances` block.
//!
//! Two connection styles, both first-class:
//!   * **wires** — [`Builder::wire`] emits a real `SchLine` on
//!     `SchLayerId::Wire` and [`Builder::junction`] a real `SchJunction`; both
//!     are consumed by `kicad-sch-conn`'s port of `CONNECTION_GRAPH` exactly
//!     as KiCad consumes them. This is the normal KiCad idiom. Use
//!     [`Builder::tee`] at every branch point: a wire END landing mid-segment
//!     on another wire does not connect on its own, and the junction-only form
//!     connects here and in modern KiCad but not in 9.0.x, so `tee` splits the
//!     trunk and makes the geometry version-independent
//!     (`BLOCK-AUTHOR-GUIDE.md` §"Routing with wires", pinned by
//!     `tests/wires.rs`, worked example in `src/bin/wire_demo.rs`).
//!   * **coincidence** — a net is also formed by placing global labels (same
//!     name) or a power symbol exactly at a pin's connection point, with no
//!     wire between them. That matches how `kicad-sch-conn` resolves pin
//!     positions (`symbol_pin_position` = `pos + transform·lib_pin.position`),
//!     and it is what lets independently-authored blocks meet by net name
//!     alone. It is a style, not a limitation of the writer.

use std::collections::{BTreeMap, HashMap, HashSet};

use kicad_core::base_units::SCH_IU_SCALE;
use kicad_core::kiid::{Kiid, KiidPath};
use kicad_eda::eda_shape::{FillT, ShapeT};
use kicad_eda::{GrTextHAlign, GrTextVAlign, LibId};
use kicad_math::eda_angle::{EdaAngle, ANGLE_0, ANGLE_90};
use kicad_sch::sch_sheet::SchSheetInstance;
use kicad_sch::symbol::symbol_orientation::{
    SYM_MIRROR_X, SYM_MIRROR_Y, SYM_ORIENT_0, SYM_ORIENT_180, SYM_ORIENT_270, SYM_ORIENT_90,
};
use kicad_sch::{
    save_schematic_to_string, save_symbol_lib_to_string, ElectricalPinType, FieldParentKind, FieldT,
    LibSymbol, LibSymbolDrawing, LibSymbolOptions, PinOrientation, SchField, SchGlobalLabel,
    SchHierLabel, SchItem, SchJunction, SchLayerId, SchLine, SchNoConnect, SchPin, SchShape,
    SchSheet, SchSheetPin, SchSymbol, SchSymbolInstance, SchText, SchematicFile, SpinStyle,
    SymbolLibFile, Transform,
};

/// The shape drawn on a hierarchical label or sheet pin (`L_INPUT`,
/// `L_OUTPUT`, `L_BIDI`, `L_TRISTATE`, `L_UNSPECIFIED`). Re-exported so a
/// generator need not depend on `kicad-sch` directly.
pub use kicad_sch::LabelFlagShape;
/// Which edge of a sheet body a sheet pin sits on. Re-exported for
/// [`Builder::sheet_pin`].
pub use kicad_sch::SheetSide;

/// Every point in this API is a `Vector2I` in schematic internal units;
/// re-exported so callers need not depend on `kicad-math` directly.
pub use kicad_math::vector2d::Vector2I;

/// mm → schematic internal units.
pub fn mm(v: f64) -> i32 {
    SCH_IU_SCALE.mm_to_iu(v)
}

/// mm point → IU point, snapped to KiCad's 1.27 mm (50 mil) schematic grid so
/// every connection endpoint lands on-grid (keeps ERC's off-grid check quiet;
/// connectivity is unaffected because all pin/label points are recomputed from
/// the same snapped values).
pub fn at(x: f64, y: f64) -> Vector2I {
    Vector2I::new(snap_iu(mm(x)), snap_iu(mm(y)))
}

fn snap_iu(v: i32) -> i32 {
    const GRID: i32 = 12700; // 1.27 mm
    ((v as f64 / GRID as f64).round() as i32) * GRID
}

/// Which side of the symbol **body** a pin sits on.
///
/// This is the authoring-friendly way to say where a pin is, and it is the
/// opposite of KiCad's [`PinOrientation`], which names the direction the pin
/// line is *drawn* from its connection point towards the body:
///
/// | you want                                   | `Side`        | KiCad `PinOrientation` |
/// |--------------------------------------------|---------------|------------------------|
/// | pin on the LEFT face, stub pointing left    | `Side::Left`  | `Right`                |
/// | pin on the RIGHT face, stub pointing right  | `Side::Right` | `Left`                 |
/// | pin on the TOP face, stub pointing up       | `Side::Top`   | `Down`                 |
/// | pin on the BOTTOM face, stub pointing down  | `Side::Bottom`| `Up`                   |
///
/// Getting this backwards is render-only — connectivity is resolved at the
/// pin's *connection point*, which the side does not move — which is exactly
/// why it is easy to ship: the pin line and its name are drawn on the *far*
/// side of the connection point, i.e. across the body. See
/// `BLOCK-AUTHOR-GUIDE.md` §"Pin sides".
///
/// Local symbol coordinates are **screen coordinates: +Y is DOWN**, so
/// `Side::Top` pins have a negative local `y`. (`.kicad_sym` *files* are Y-up;
/// the reader flips them at load, so everything in this API is Y-down.)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    /// The KiCad pin orientation that puts the pin on this side of the body.
    pub fn orient(self) -> PinOrientation {
        match self {
            // `PinOrientation::Right` = "the pin extends rightwards from the
            // connection point", so the body is to the right and the pin sits
            // on the body's LEFT face (`pin_type.rs`, `SCH_PIN::PlotPinType`).
            Side::Left => PinOrientation::Right,
            Side::Right => PinOrientation::Left,
            // Local Y is screen-down: `PinOrientation::Up` draws towards
            // -Y (up the screen), so the body is above ⇒ bottom face.
            Side::Top => PinOrientation::Down,
            Side::Bottom => PinOrientation::Up,
        }
    }

    /// Unit vector pointing away from the body (the way the stub points), in
    /// local/screen coordinates.
    pub fn outward(self) -> Vector2I {
        match self {
            Side::Left => Vector2I::new(-1, 0),
            Side::Right => Vector2I::new(1, 0),
            Side::Top => Vector2I::new(0, -1),
            Side::Bottom => Vector2I::new(0, 1),
        }
    }
}

/// Raw KiCad pin orientation under its historical (misleading) name.
///
/// `Dir::L` is `PinOrientation::Left`, which means the pin line is drawn
/// *leftwards from its connection point* — the body is on the LEFT and the pin
/// therefore sits on the body's RIGHT face. `BLOCK-AUTHOR-GUIDE.md` used to
/// document the opposite, which is how two independent generators shipped pins
/// rendered on the wrong side of their bodies.
#[deprecated(
    since = "0.1.0",
    note = "`Dir` names the KiCad draw direction, not the body side, and reads backwards. \
            Use `Side::{Left,Right,Top,Bottom}` (body side) with `Pin::new`, or \
            `Pin::new_oriented` for a raw `PinOrientation`."
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    L,
    R,
    U,
    D,
}

#[allow(deprecated)]
impl Dir {
    /// The raw `PinOrientation` this maps to (unchanged from before the
    /// `Side` rename, so existing callers keep their current geometry).
    pub fn orient(self) -> PinOrientation {
        match self {
            Dir::L => PinOrientation::Left,
            Dir::R => PinOrientation::Right,
            Dir::U => PinOrientation::Up,
            Dir::D => PinOrientation::Down,
        }
    }
}

/// One library pin, in the symbol's local coordinates (mm, **+Y down**).
#[derive(Clone)]
pub struct Pin {
    pub num: String,
    pub name: String,
    /// The pin's *connection point* (the free end of the stub).
    pub pos: Vector2I,
    /// Resolved KiCad orientation (see [`Side::orient`]).
    pub orient: PinOrientation,
    pub typ: ElectricalPinType,
    pub len: i32,
}

impl Pin {
    /// `side` is the face of the body the pin sits on — see [`Side`].
    pub fn new(num: &str, name: &str, x: f64, y: f64, side: Side, typ: ElectricalPinType) -> Self {
        Pin::new_oriented(num, name, x, y, side.orient(), typ)
    }

    /// Escape hatch: give the raw KiCad [`PinOrientation`] instead of a body
    /// side (e.g. when porting a symbol straight out of a `.kicad_sym`).
    pub fn new_oriented(
        num: &str,
        name: &str,
        x: f64,
        y: f64,
        orient: PinOrientation,
        typ: ElectricalPinType,
    ) -> Self {
        Pin {
            num: num.to_string(),
            name: name.to_string(),
            pos: at(x, y),
            orient,
            typ,
            len: mm(2.54),
        }
    }

    /// Override the default 2.54 mm pin length (mm).
    pub fn with_len(mut self, len_mm: f64) -> Self {
        self.len = mm(len_mm);
        self
    }
}

/// A rectangle body outline for a library symbol (local mm coords).
pub fn rect(x1: f64, y1: f64, x2: f64, y2: f64) -> LibSymbolDrawing {
    let mut sh = SchShape::new(ShapeT::Rectangle, SchLayerId::Device, mm(0.1524), FillT::NoFill);
    sh.shape.start = at(x1, y1);
    sh.shape.end = at(x2, y2);
    LibSymbolDrawing::Shape(sh)
}

/// A line segment for a library symbol (local mm coords).
///
/// NOTE(kicad parity): built as a **2-point `ShapeT::Poly`**, because that is
/// exactly what re-reading the written file gives you — the `.kicad_sym`
/// parser turns `(polyline (pts (xy …) (xy …)))` into a `Poly`, and there is
/// no `(segment …)` token in the symbol grammar. Keeping the in-memory model
/// equal to the round-tripped model means a `seg()` body compares equal
/// before and after a save.
///
/// History: this used to build a bare `ShapeT::Segment`, which BOTH writers
/// silently dropped ("unreachable from the parser"), so every custom power
/// glyph and `seg()`-drawn body came back as a text-only symbol. The writers
/// now emit a `Segment` as a 2-point polyline (fixed separately); this
/// function builds the `Poly` directly regardless.
pub fn seg(x1: f64, y1: f64, x2: f64, y2: f64) -> LibSymbolDrawing {
    poly(&[(x1, y1), (x2, y2)])
}

/// An open polyline for a library symbol (local mm coords).
pub fn poly(pts: &[(f64, f64)]) -> LibSymbolDrawing {
    let mut sh = SchShape::new(ShapeT::Poly, SchLayerId::Device, mm(0.1524), FillT::NoFill);
    sh.shape.poly.new_outline();
    for &(x, y) in pts {
        sh.shape
            .poly
            .outline_mut(0)
            .append_with_duplication(at(x, y), true);
    }
    LibSymbolDrawing::Shape(sh)
}

/// A placed-symbol handle: resolves any pin number to its absolute connection
/// point on the sheet, **honouring the placement rotation/mirroring**.
///
/// The fields are private on purpose: `pins` must stay in step with the
/// `SchSymbol` that was pushed onto the sheet, and `transform` must stay the
/// one that was actually used to register `pin_dirs`.  Everything a caller
/// needs is exposed read-only ([`Sym::pos`], [`Sym::transform`],
/// [`Sym::local_pins`], [`Sym::reference`]).
pub struct Sym {
    pos: Vector2I,
    transform: Transform,
    /// (number, name, local position) per pin.
    pins: Vec<(String, String, Vector2I)>,
    /// The FINAL reference designator, after collision renumbering.
    reference: String,
}

impl Sym {
    /// The symbol's placement origin on the sheet (IU).
    pub fn pos(&self) -> Vector2I {
        self.pos
    }

    /// The placement transform (rotation/mirror) actually used.
    pub fn transform(&self) -> Transform {
        self.transform
    }

    /// The final reference designator (`unique_ref` may have renumbered the
    /// one you asked for).
    pub fn reference(&self) -> &str {
        &self.reference
    }

    /// Every pin as (number, name, **local** position) — local meaning the
    /// library frame, before the placement transform.
    pub fn local_pins(&self) -> &[(String, String, Vector2I)] {
        &self.pins
    }

    /// Map any point in the symbol's local frame to the sheet.
    pub fn map(&self, local: Vector2I) -> Vector2I {
        self.place_local(local)
    }

    fn place_local(&self, local: Vector2I) -> Vector2I {
        let t = self.transform.transform_coordinate(local);
        Vector2I::new(t.x + self.pos.x, t.y + self.pos.y)
    }

    /// Absolute connection point of pin `num` (panics if undefined — a bug in
    /// the block, surfaced loudly during generation).
    pub fn pin(&self, num: &str) -> Vector2I {
        let local = self
            .pins
            .iter()
            .find(|(n, _, _)| n == num)
            .map(|(_, _, p)| *p)
            .unwrap_or_else(|| panic!("symbol has no pin number {num}"));
        self.place_local(local)
    }

    /// Absolute connection point of the (first) pin whose NAME is `name` — the
    /// robust way to address real library symbols, whose pin numbers are
    /// package-specific but whose names carry the function.
    pub fn pin_by_name(&self, name: &str) -> Vector2I {
        let local = self
            .pins
            .iter()
            .find(|(_, nm, _)| nm == name)
            .map(|(_, _, p)| *p)
            .unwrap_or_else(|| panic!("symbol has no pin named {name}"));
        self.place_local(local)
    }

    /// All connection points whose pin name is `name` (real parts often have
    /// several GND pins).
    pub fn pins_by_name(&self, name: &str) -> Vec<Vector2I> {
        self.pins
            .iter()
            .filter(|(_, nm, _)| nm == name)
            .map(|(_, _, p)| self.place_local(*p))
            .collect()
    }

    /// Every pin as (number, name) — for introspecting a loaded real symbol.
    pub fn pin_list(&self) -> Vec<(String, String)> {
        self.pins.iter().map(|(n, nm, _)| (n.clone(), nm.clone())).collect()
    }
}

/// Symbol rotation, **counter-clockwise on the sheet**.
///
/// The sheet's +Y points DOWN, so `R90` maps a local +X offset to sheet -Y
/// (i.e. a pin that was to the right of the origin ends up above it) and a
/// local +Y offset to sheet +X. The matrices are KiCad's
/// (`SCH_SYMBOL::SetOrientation`, `SYM_ORIENT_*`):
///
/// | rot  | transform (x1,y1,x2,y2) | local (1,0) →  | local (0,1) →  |
/// |------|-------------------------|----------------|----------------|
/// | R0   | ( 1, 0, 0, 1)           | ( 1, 0) right  | ( 0, 1) down   |
/// | R90  | ( 0, 1,-1, 0)           | ( 0,-1) up     | ( 1, 0) right  |
/// | R180 | (-1, 0, 0,-1)           | (-1, 0) left   | ( 0,-1) up     |
/// | R270 | ( 0,-1, 1, 0)           | ( 0, 1) down   | (-1, 0) left   |
///
/// Worked example (the question one agent could only answer by rendering):
/// `Device:D` is drawn horizontally with the anode (pin 1) at local x =
/// -3.81 mm and the cathode (pin 2) at local x = +3.81 mm, so at `R0` the
/// cathode is on the RIGHT. Reading the table: `R90` maps local +X to sheet
/// -Y, so **`R90` puts the cathode on top**; `R270` puts it at the bottom.
/// (Verified by `rot_r90_puts_device_d_cathode_on_top` in
/// `tests/placement.rs`.)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Rot {
    #[default]
    R0,
    R90,
    R180,
    R270,
}

/// Mirroring, applied **after** the rotation (KiCad composition order).
/// `Mirror::Y` flips left↔right (mirrors *about* the Y axis), `Mirror::X`
/// flips top↕bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mirror {
    #[default]
    None,
    X,
    Y,
}

impl Rot {
    fn orient_const(self) -> i32 {
        match self {
            Rot::R0 => SYM_ORIENT_0,
            Rot::R90 => SYM_ORIENT_90,
            Rot::R180 => SYM_ORIENT_180,
            Rot::R270 => SYM_ORIENT_270,
        }
    }
}

/// The `Transform` a (rot, mirror) pair produces — exposed so a generator can
/// pre-compute geometry without placing anything.
pub fn orientation_transform(rot: Rot, mirror: Mirror) -> Transform {
    let mut t = Transform::default();
    kicad_sch::sch_symbol::set_orientation(&mut t, orientation_code(rot, mirror));
    t
}

fn orientation_code(rot: Rot, mirror: Mirror) -> i32 {
    rot.orient_const()
        | match mirror {
            Mirror::None => 0,
            Mirror::X => SYM_MIRROR_X,
            Mirror::Y => SYM_MIRROR_Y,
        }
}

#[derive(Clone)]
enum PartRef {
    Synthetic(String),
    Real(String),
}

/// A placement request: which part, where, at what orientation, and
/// (optionally) where its Reference/Value text goes.
///
/// ```ignore
/// let d1 = b.place_with(
///     Place::real("Device:D", "D1", "1N4148W", "SOD-123", 100.0, 60.0)
///         .rot(Rot::R180)              // cathode up
///         .value_at(4.0, 0.0),         // value to the RIGHT of the part, on the sheet
/// );
/// ```
#[derive(Clone)]
pub struct Place {
    part: PartRef,
    refdes: String,
    value: String,
    footprint: String,
    pos: Vector2I,
    rot: Rot,
    mirror: Mirror,
    ref_at: Option<Vector2I>,
    value_at: Option<Vector2I>,
}

impl Place {
    /// A synthetic part defined with [`Builder::define`].
    pub fn part(name: &str, refdes: &str, value: &str, footprint: &str, x: f64, y: f64) -> Place {
        Place::new(PartRef::Synthetic(name.to_string()), refdes, value, footprint, x, y)
    }

    /// A real library symbol loaded with [`Builder::load_lib`]
    /// (`"nickname:name"`).
    pub fn real(lib_id: &str, refdes: &str, value: &str, footprint: &str, x: f64, y: f64) -> Place {
        Place::new(PartRef::Real(lib_id.to_string()), refdes, value, footprint, x, y)
    }

    fn new(part: PartRef, refdes: &str, value: &str, footprint: &str, x: f64, y: f64) -> Place {
        Place {
            part,
            refdes: refdes.to_string(),
            value: value.to_string(),
            footprint: footprint.to_string(),
            pos: at(x, y),
            rot: Rot::R0,
            mirror: Mirror::None,
            ref_at: None,
            value_at: None,
        }
    }

    pub fn rot(mut self, rot: Rot) -> Self {
        self.rot = rot;
        self
    }

    pub fn mirror(mut self, mirror: Mirror) -> Self {
        self.mirror = mirror;
        self
    }

    /// Put the Reference text centred at (dx, dy) mm **from the symbol origin
    /// in SHEET coordinates** (+x right, +y down, as rendered), reading
    /// horizontally whatever the symbol's orientation.
    ///
    /// Sheet coordinates — not the library frame — because that is what you
    /// are looking at when you decide the text is in the wrong place.
    pub fn ref_at(mut self, dx: f64, dy: f64) -> Self {
        self.ref_at = Some(Vector2I::new(mm(dx), mm(dy)));
        self
    }

    /// As [`Place::ref_at`], for the Value text.
    pub fn value_at(mut self, dx: f64, dy: f64) -> Self {
        self.value_at = Some(Vector2I::new(mm(dx), mm(dy)));
        self
    }

    fn orientation_code(&self) -> i32 {
        orientation_code(self.rot, self.mirror)
    }

    fn explicit(&self, id: FieldT) -> Option<Vector2I> {
        match id {
            FieldT::Reference => self.ref_at,
            FieldT::Value => self.value_at,
            _ => None,
        }
    }
}

const LIB: &str = "trailcam";

/// A sheet body rectangle on the parent sheet, in mm, snapped to the schematic
/// grid like every other point in this API.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SheetRect {
    pub pos: Vector2I,
    pub size: Vector2I,
}

impl SheetRect {
    /// `(x, y)` = the rectangle's top-left corner in mm, `(w, h)` = its size.
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        SheetRect {
            pos: at(x, y),
            size: Vector2I::new(snap_iu(mm(w)), snap_iu(mm(h))),
        }
    }
}

/// A handle to one **placement** of a child sheet on its parent.
///
/// It names both the child *screen* (the `.kicad_sch` file holding the
/// contents, reachable with [`Builder::sheet_body`]) and the `(sheet …)` item
/// that places it (which owns the sheet pins). [`Builder::sheet_again`] makes a
/// second placement of the same screen — that is what a repeated sheet is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SheetHandle {
    screen: usize,
    item: usize,
}

/// One child `.kicad_sch` file: its name on disk and the `Builder` authoring it.
struct ChildScreen {
    filename: String,
    builder: Builder,
}

/// One `(sheet …)` item on this sheet, and the child screen it points at.
struct SheetRec {
    screen: usize,
    sheet: SchSheet,
}

/// Bookkeeping carried down the sheet tree while instance data is attached.
struct HierCtx {
    /// Next page number to hand out (the root sheet is page 1).
    page: u32,
    /// Every reference designator already taken **anywhere in the flattened
    /// design**. Hierarchical annotation is per instance path, and KiCad's
    /// ERC rejects two instances that resolve to the same designator
    /// (`ERCE_DUPLICATE_REFERENCE`, `sch_reference_list.cpp:676-712`).
    used: HashSet<String>,
    project: String,
}

pub struct Builder {
    pub file: SchematicFile,
    parts: HashMap<String, LibSymbol>,
    real_parts: HashMap<String, LibSymbol>,
    /// Reference designators taken **on this sheet**. Annotation namespaces are
    /// per screen while authoring (so two sheets may both author `R1`); the
    /// flat design is made unique per instance path at [`Builder::finish`] /
    /// [`Builder::save`] time.
    used_refs: HashSet<String>,
    /// The designator each placed symbol was authored with, in `file.items`
    /// symbol order — the input to per-instance-path annotation. It must be
    /// kept separately because `SCH_SYMBOL::AddHierarchicalReference` rewrites
    /// the REFERENCE field from the first instance.
    authored_refs: Vec<String>,
    /// Child screens created with [`Builder::sheet`], one per `.kicad_sch`.
    children: Vec<ChildScreen>,
    /// `(sheet …)` items on this sheet, one per placement.
    sheets: Vec<SheetRec>,
    /// The project name written into every `(instances (project …))` clause;
    /// [`Builder::save`] fills it from the root file name.
    project: String,
    /// Connection point → unit OUTWARD direction (away from the symbol body),
    /// so labels/power symbols can be stubbed clear of the pin text instead of
    /// dropped on the pin. Derived from the pin's offset from the symbol origin
    /// (convention-independent, works for both synthetic and real symbols).
    pin_dirs: HashMap<(i32, i32), (i32, i32)>,
    pwr_count: u32,
    /// nickname → absolute path of every library passed to `load_lib`, so a
    /// project `sym-lib-table` can be emitted for them.
    loaded_libs: BTreeMap<String, String>,
}

impl Builder {
    pub fn new(title: &str) -> Self {
        let mut file = SchematicFile {
            uuid: Kiid::new(),
            // KiCad 9.0.2 is the oracle; emit a version it accepts.
            version: 20250114,
            ..Default::default()
        };
        file.title_block.title = title.to_string();
        Builder {
            file,
            parts: HashMap::new(),
            real_parts: HashMap::new(),
            used_refs: HashSet::new(),
            authored_refs: Vec::new(),
            children: Vec::new(),
            sheets: Vec::new(),
            project: String::new(),
            pin_dirs: HashMap::new(),
            pwr_count: 0,
            loaded_libs: BTreeMap::new(),
        }
    }

    /// The project name written into `(instances (project "…"))` clauses.
    /// [`Builder::save`] defaults it to the root schematic's file name, which
    /// is what KiCad itself stores; set it explicitly when the `.kicad_pro`
    /// has a different stem.
    pub fn set_project_name(&mut self, name: &str) {
        self.project = name.to_string();
    }

    /// Define a normal (non-power) library symbol.
    pub fn define(
        &mut self,
        name: &str,
        default_value: &str,
        prefix: &str,
        pins: &[Pin],
        body: Vec<LibSymbolDrawing>,
    ) {
        let mut ls = LibSymbol::new(name);
        ls.lib_id = LibId::new(LIB, name);
        ls.unit_count = 1;
        if let Some(f) = ls.field_mut(FieldT::Reference) {
            f.set_text(prefix);
        }
        if let Some(f) = ls.field_mut(FieldT::Value) {
            f.set_text(default_value);
        }
        for d in body {
            ls.drawings.push(d);
        }
        for p in pins {
            ls.drawings.push(LibSymbolDrawing::Pin(make_lib_pin(p)));
        }
        self.parts.insert(name.to_string(), ls);
    }

    fn define_power(&mut self, kind: &str) {
        let mut ls = LibSymbol::new(kind);
        ls.lib_id = LibId::new("power", kind);
        ls.options = LibSymbolOptions::GlobalPower;
        if let Some(f) = ls.field_mut(FieldT::Reference) {
            f.set_text("#PWR");
            f.text.visible = false;
        }
        if let Some(f) = ls.field_mut(FieldT::Value) {
            f.set_text(kind);
        }
        // Single hidden power-input pin at local origin. The net name is taken
        // from the pin NAME by connectivity, so name it after the rail.
        let mut pin = SchPin::new_lib_pin();
        pin.set_number("1");
        pin.set_name(kind);
        pin.position = Vector2I::new(0, 0);
        pin.pin_type = ElectricalPinType::PowerIn;
        pin.orientation = if kind == "GND" {
            PinOrientation::Down
        } else {
            PinOrientation::Up
        };
        pin.length = Some(0);
        pin.hidden = Some(true);
        ls.drawings.push(LibSymbolDrawing::Pin(pin));
        // Minimal glyph so the symbol is visible on the sheet.
        if kind == "GND" {
            ls.drawings.push(seg(0.0, 0.0, 0.0, 1.27));
            ls.drawings.push(seg(-1.27, 1.27, 1.27, 1.27));
            ls.drawings.push(seg(-0.762, 1.905, 0.762, 1.905));
            ls.drawings.push(seg(-0.254, 2.286, 0.254, 2.286));
        } else {
            ls.drawings.push(seg(0.0, 0.0, 0.0, -1.27));
            ls.drawings.push(seg(0.0, -2.54, -0.762, -1.27));
            ls.drawings.push(seg(0.0, -2.54, 0.762, -1.27));
            ls.drawings.push(seg(0.0, -1.27, 0.0, -2.54));
        }
        self.parts.insert(kind.to_string(), ls);
    }

    /// Place a previously-defined (synthetic) part at (x, y) mm.
    pub fn place(&mut self, name: &str, refdes: &str, value: &str, footprint: &str, x: f64, y: f64) -> Sym {
        self.place_with(Place::part(name, refdes, value, footprint, x, y))
    }

    /// [`Builder::place`] with an orientation. The returned [`Sym`] resolves
    /// pins through the rotation/mirror, and the label/power helpers
    /// ([`Builder::glabel`], [`Builder::power`], [`Builder::pwr_flag`]) stub
    /// from the transformed connection points.
    #[allow(clippy::too_many_arguments)]
    pub fn place_rot(
        &mut self,
        name: &str,
        refdes: &str,
        value: &str,
        footprint: &str,
        x: f64,
        y: f64,
        rot: Rot,
        mirror: Mirror,
    ) -> Sym {
        self.place_with(Place::part(name, refdes, value, footprint, x, y).rot(rot).mirror(mirror))
    }

    /// Place a [`Place`] spec (the full-control form: orientation + explicit
    /// field positions).
    pub fn place_with(&mut self, spec: Place) -> Sym {
        let ls = match &spec.part {
            PartRef::Synthetic(name) => self
                .parts
                .get(name.as_str())
                .unwrap_or_else(|| panic!("part {name} not defined"))
                .clone(),
            PartRef::Real(lib_id) => self
                .real_parts
                .get(lib_id.as_str())
                .unwrap_or_else(|| panic!("real part {lib_id} not loaded"))
                .clone(),
        };
        self.place_libsym(&ls, &spec)
    }

    /// Load a real `.kicad_sym` library under `nickname`; every symbol becomes
    /// placeable by `nickname:name` via [`Builder::place_real`]. `extends`
    /// chains are flattened so derived symbols (e.g. `AMS1117-3.3`) carry the
    /// parent's pins. This exercises the kicad-sch READER on real libraries.
    pub fn load_lib(&mut self, nickname: &str, path: &str) {
        let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
        let lib = kicad_sch::load_symbol_lib(&bytes, path.to_string())
            .unwrap_or_else(|e| panic!("parse {path}: {e}"));
        let all = lib.file.symbols.clone();
        for s in &all {
            let mut flat = flatten(&all, s);
            flat.lib_id = LibId::new(nickname, &s.name);
            self.real_parts.insert(format!("{nickname}:{}", s.name), flat);
        }
        // Remember where the nickname came from so `write_sym_lib_table` can
        // point a project table row at the real file (D5 / ERC noise).
        self.loaded_libs
            .insert(nickname.to_string(), std::fs::canonicalize(path)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|_| path.to_string()));
    }

    /// Place a real library symbol previously loaded via [`Builder::load_lib`],
    /// addressed as `nickname:name`.
    pub fn place_real(&mut self, lib_id: &str, refdes: &str, value: &str, footprint: &str, x: f64, y: f64) -> Sym {
        self.place_with(Place::real(lib_id, refdes, value, footprint, x, y))
    }

    /// [`Builder::place_real`] with an orientation — the entry point rotated
    /// parts need. `rot` turns the symbol **counter-clockwise as seen on the
    /// sheet** (sheet Y is down, so R90 maps local +X to sheet -Y = "up");
    /// `mirror` is applied after the rotation, matching
    /// `SCH_SYMBOL::SetOrientation(SYM_ORIENT_x | SYM_MIRROR_y)`.
    #[allow(clippy::too_many_arguments)]
    pub fn place_real_rot(
        &mut self,
        lib_id: &str,
        refdes: &str,
        value: &str,
        footprint: &str,
        x: f64,
        y: f64,
        rot: Rot,
        mirror: Mirror,
    ) -> Sym {
        self.place_with(Place::real(lib_id, refdes, value, footprint, x, y).rot(rot).mirror(mirror))
    }

    /// Shared placement core: embed the symbol in the file's `lib_symbols`
    /// cache, emit instance pins for the writer, attach the flattened
    /// `lib_symbol` for connectivity, and record the root-sheet instance.
    fn place_libsym(&mut self, ls: &LibSymbol, spec: &Place) -> Sym {
        self.ensure_cached(ls);
        let refdes = self.unique_ref(&spec.refdes);
        let pos = spec.pos;

        let mut s = SchSymbol::new();
        s.lib_id = ls.lib_id.clone();
        s.pos = pos;
        s.prefix = prefix_of(&refdes);
        s.lib_symbol = Some(Box::new(ls.clone()));
        // The ONE place the orientation is applied: everything below (pin
        // points, pin_dirs, field positions) is derived from this transform.
        s.set_orientation(spec.orientation_code());
        let transform = s.symbol.transform;

        // Power symbols (#PWR/#FLG) hide their reference, like real KiCad.
        let show_ref = !ls.is_power();
        place_field(&mut s, ls, FieldT::Reference, &refdes, show_ref, spec, transform);
        place_field(&mut s, ls, FieldT::Value, &spec.value, true, spec, transform);
        set_field(&mut s, FieldT::Footprint, &spec.footprint, pos, false);

        // Instance pins (one per lib pin, matched by number) + (number, name,
        // local position) for the returned handle. Also record each pin's
        // absolute connection point → facing direction, so labels/power
        // symbols can be stubbed outward (clear of the pin text).
        let mut local = Vec::new();
        for d in &ls.drawings {
            if let LibSymbolDrawing::Pin(p) = d {
                s.pins.push(SchPin::new_symbol_pin(&p.number, "", Kiid::new()));
                local.push((p.number.clone(), p.name.clone(), p.position));
                let t = transform.transform_coordinate(p.position);
                let abs = (t.x + pos.x, t.y + pos.y);
                // Outward = which side of the BODY the pin sits outside, taken
                // from the actual body geometry rather than the (sometimes
                // author-inconsistent) pin orientation. Mapped through the
                // placement transform.
                let lo = outward_from_body(&ls.drawings, p.position);
                let to = transform.transform_coordinate(lo);
                self.pin_dirs.insert(abs, (to.x.signum(), to.y.signum()));
            }
        }

        // NOTE(kicad parity): the `(instances …)` block is NOT written here.
        // A symbol's instance key is `SCH_SHEET_PATH::Path()`
        // (`sch_symbol.cpp:886`, `sch_sheet_path.cpp:438`) — the root SHEET's
        // uuid followed by one uuid per `(sheet …)` item down to this screen —
        // and a screen does not know its own paths until the whole tree is
        // assembled. Writing `KiidPath(vec![<this file's uuid>])` here (what
        // this did before) is structurally wrong for every child sheet and
        // silently survives, because `AddHierarchicalReference` copies the
        // first instance's reference into the REFERENCE field and resolution
        // falls back to it. Annotation now happens in `materialise()`.
        self.authored_refs.push(refdes.clone());
        self.file.items.push(SchItem::Symbol(Box::new(s)));
        Sym { pos, transform, pins: local, reference: refdes }
    }

    /// Place a power symbol so its pin sits exactly on `pin_at`, forming/joining
    /// the global rail named `kind` (e.g. "+12V", "+5V", "+3V3", "GND").
    pub fn power(&mut self, kind: &str, pin_at: Vector2I) {
        if !self.parts.contains_key(kind) {
            self.define_power(kind);
        }
        let (q, _) = self.stub(pin_at);
        self.pwr_count += 1;
        let refdes = format!("#PWR{:02}", self.pwr_count);
        let ls = self.parts.get(kind).unwrap().clone();
        self.place_libsym_at(&ls, &refdes, kind, q);
    }

    /// `place_libsym` for an already-computed IU position (power symbols and
    /// flags, which are positioned from a pin point, not from mm).
    fn place_libsym_at(&mut self, ls: &LibSymbol, refdes: &str, value: &str, pos: Vector2I) -> Sym {
        let mut spec = Place::new(PartRef::Synthetic(String::new()), refdes, value, "", 0.0, 0.0);
        spec.pos = pos;
        self.place_libsym(ls, &spec)
    }

    /// Draw a short wire stub from a pin's connection point `p` outward (clear
    /// of the pin text) and return the stub's far end + a matching label spin.
    /// If `p` is not a known pin (e.g. a wire midpoint), returns `p` unchanged.
    fn stub(&mut self, p: Vector2I) -> (Vector2I, SpinStyle) {
        let Some(&(ux, uy)) = self.pin_dirs.get(&(p.x, p.y)) else {
            return (p, SpinStyle::Right);
        };
        if ux == 0 && uy == 0 {
            return (p, SpinStyle::Right);
        }
        // One grid unit: enough to lift the label off the pin text, short
        // enough that stubs from facing pins of adjacent parts don't overlap.
        let len = mm(2.54);
        let q = Vector2I::new(p.x + ux * len, p.y + uy * len);
        self.wire(p, q);
        let spin = if ux > 0 {
            SpinStyle::Right
        } else if ux < 0 {
            SpinStyle::Left
        } else if uy > 0 {
            SpinStyle::Bottom
        } else {
            SpinStyle::Up
        };
        (q, spin)
    }

    fn define_pwr_flag(&mut self, rail: &str) {
        let name = format!("FLG_{rail}");
        let mut ls = LibSymbol::new(&name);
        ls.lib_id = LibId::new("power", &name);
        ls.options = LibSymbolOptions::GlobalPower;
        if let Some(f) = ls.field_mut(FieldT::Reference) {
            f.set_text("#FLG");
            f.text.visible = false;
        }
        if let Some(f) = ls.field_mut(FieldT::Value) {
            f.set_text(rail);
        }
        let mut pin = SchPin::new_lib_pin();
        pin.set_number("1");
        pin.set_name(rail);
        pin.position = Vector2I::new(0, 0);
        pin.pin_type = ElectricalPinType::PowerOut;
        pin.orientation = PinOrientation::Up;
        pin.length = Some(0);
        pin.hidden = Some(true);
        ls.drawings.push(LibSymbolDrawing::Pin(pin));
        self.parts.insert(name, ls);
    }

    /// KiCad PWR_FLAG equivalent: drop a hidden power-OUTPUT source onto `rail`
    /// so ERC sees the rail as driven (use on rails fed only by passive nodes,
    /// e.g. a switching-regulator output).
    pub fn pwr_flag(&mut self, rail: &str, pin_at: Vector2I) {
        let name = format!("FLG_{rail}");
        if !self.parts.contains_key(&name) {
            self.define_pwr_flag(rail);
        }
        let (q, _) = self.stub(pin_at);
        self.pwr_count += 1;
        let refdes = format!("#FLG{:02}", self.pwr_count);
        let ls = self.parts.get(&name).unwrap().clone();
        self.place_libsym_at(&ls, &refdes, rail, q);
    }

    /// Attach JLCPCB/LCSC manufacturing data to an already-placed symbol,
    /// addressed by its FINAL reference designator (after collision
    /// renumbering). Overrides the Footprint field with the JLC footprint name
    /// (a bare `<name>.kicad_mod` basename that lives in some `*.pretty` under
    /// the footprint search path — pcbr resolves it by scanning) and appends a
    /// user `LCSC` field carrying the part number, which JLCPCB assembly reads.
    /// Panics if `refdes` was never placed (a loud BOM-vs-schematic mismatch).
    pub fn set_jlc(&mut self, refdes: &str, lcsc: &str, footprint: &str) {
        let sym = self
            .file
            .items
            .iter_mut()
            .find_map(|it| match it {
                SchItem::Symbol(s)
                    if s.field(FieldT::Reference).map(|f| f.text.text.as_str()) == Some(refdes) =>
                {
                    Some(s)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("set_jlc: no placed symbol with reference {refdes}"));

        // Override the Footprint field text (keeps geometry/visibility).
        if let Some(f) = sym.field_mut(FieldT::Footprint) {
            f.set_text(footprint);
        }

        // Append (or update) a user "LCSC" field with the part number.
        if let Some(f) = sym
            .fields
            .iter_mut()
            .find(|f| f.id == FieldT::User && f.name == "LCSC")
        {
            f.set_text(lcsc);
        } else {
            let ord = sym.next_field_ordinal();
            let mut f = SchField::new(FieldParentKind::Symbol, FieldT::User, "LCSC");
            f.set_ordinal(ord);
            f.set_text(lcsc);
            f.text.pos = Vector2I::new(sym.pos.x, sym.pos.y + mm(6.0));
            f.text.visible = false; // metadata, not drawn on the sheet
            sym.fields.push(f);
        }
    }

    pub fn wire(&mut self, a: Vector2I, b: Vector2I) {
        let mut w = SchLine::new(a, SchLayerId::Wire);
        w.end = b;
        self.file.items.push(SchItem::Line(w));
    }

    pub fn junction(&mut self, p: Vector2I) {
        self.file
            .items
            .push(SchItem::Junction(SchJunction::new(p, 0, SchLayerId::Junction)));
    }

    /// A multi-segment wire run: one wire between each consecutive pair of
    /// points (an L- or Z-route in one call). Repeated points are skipped so a
    /// run never emits a zero-length wire.
    pub fn wires(&mut self, pts: &[Vector2I]) {
        for pair in pts.windows(2) {
            if pair[0] != pair[1] {
                self.wire(pair[0], pair[1]);
            }
        }
    }

    /// **Make `p` a proper tee**: split every already-emitted wire that passes
    /// *through* `p` into two segments meeting there, and drop a junction dot.
    ///
    /// Call it after the wires that cross at `p` exist.
    ///
    /// Why this exists rather than "just add a junction": a branch whose END
    /// lands in the MIDDLE of an unsplit trunk is the one schematic geometry
    /// whose meaning is **version-dependent**.
    ///
    /// * no junction → two nets in every KiCad, and in this port;
    /// * junction, trunk NOT split → **one** net in this port and in KiCad
    ///   master (`CONNECTION_GRAPH::updateItemConnectivity` gained an explicit
    ///   junction-at-wire-midpoint block in commit `6b8479c9`, 2026-03-02,
    ///   "Fix pin connectivity when junction is at wire midpoint", upstream
    ///   issue 23143) — but **two** nets in every 9.0.x, which predates that
    ///   fix. Silently: it changes the netlist, and therefore the board;
    /// * junction, trunk split → one net in every version. That is what this
    ///   does, so the sheet means the same thing wherever it is opened.
    ///
    /// The interactive wire tool always splits, which is why no file the GUI
    /// produced carries the ambiguous form (0 of 350 corpus schematics). Only a
    /// programmatic author can create it — hence this helper.
    pub fn tee(&mut self, p: Vector2I) {
        let mut split = Vec::new();
        for item in &mut self.file.items {
            let SchItem::Line(w) = item else { continue };
            if w.common.layer != SchLayerId::Wire {
                continue;
            }
            if !strictly_inside_segment(w.start, w.end, p) {
                continue;
            }
            // Shorten this segment to end at `p`, and remember the remainder.
            let far = w.end;
            w.end = p;
            split.push(far);
        }
        for far in split {
            self.wire(p, far);
        }
        if !self.file.items.iter().any(
            |it| matches!(it, SchItem::Junction(j) if j.pos == p),
        ) {
            self.junction(p);
        }
    }

    pub fn no_connect(&mut self, p: Vector2I) {
        self.file.items.push(SchItem::NoConnect(SchNoConnect::new(p)));
    }

    /// A single global label connected to pin point `p` via a short stub so the
    /// label text sits clear of the pin.
    pub fn glabel(&mut self, p: Vector2I, name: &str) {
        let (q, spin) = self.stub(p);
        let mut l = SchGlobalLabel::new(q, name);
        l.label.set_spin_style(spin);
        self.file.items.push(SchItem::GlobalLabel(l));
    }

    /// Connect every point in `pts` onto one named net via coincident global
    /// labels.
    pub fn net(&mut self, name: &str, pts: &[Vector2I]) {
        for &p in pts {
            self.glabel(p, name);
        }
    }

    /// Free-standing notes text.
    pub fn text(&mut self, p: Vector2I, s: &str) {
        self.file
            .items
            .push(SchItem::Text(SchText::new(p, s, SchLayerId::Notes)));
    }

    // -----------------------------------------------------------------
    // Hierarchical sheets
    // -----------------------------------------------------------------

    /// Add a child sheet: a `(sheet …)` item on *this* sheet plus a brand-new
    /// child `.kicad_sch` screen to author into with [`Builder::sheet_body`].
    ///
    /// `name` is the sheet's `Sheetname` (it also names the sheet in
    /// hierarchical net names, e.g. `/divider/OUT`); `filename` is the child
    /// file written next to the root by [`Builder::save`] (`.kicad_sch` is
    /// appended if missing). The child inherits every library and synthetic
    /// part this builder has loaded so far.
    ///
    /// Everything the file format needs beyond that — instance paths, the
    /// sheet item's `(instances)` block, page numbers — is derived at
    /// [`Builder::save`] / [`Builder::finish`] time; there is nothing to
    /// bookkeep by hand.
    pub fn sheet(&mut self, name: &str, filename: &str, rect: SheetRect) -> SheetHandle {
        let filename = if filename.ends_with(".kicad_sch") {
            filename.to_string()
        } else {
            format!("{filename}.kicad_sch")
        };
        if self.children.iter().any(|c| c.filename == filename) {
            panic!(
                "sheet {filename:?} already exists on this sheet — use `sheet_again` for a \
                 second placement of the same child screen"
            );
        }

        let mut child = Builder::new(&self.file.title_block.title);
        child.parts = self.parts.clone();
        child.real_parts = self.real_parts.clone();
        child.loaded_libs = self.loaded_libs.clone();

        let screen = self.children.len();
        self.children.push(ChildScreen { filename: filename.clone(), builder: child });
        let item = self.push_sheet_item(screen, name, &filename, rect);
        SheetHandle { screen, item }
    }

    /// Place an **already-created** child screen a second (third, …) time.
    ///
    /// This is a repeated sheet: one `.kicad_sch`, one set of symbols, several
    /// `(sheet …)` items. Each placement is its own instance path, so every
    /// symbol in the shared screen gets one `(path … (reference …))` entry per
    /// placement, and the designators are made unique across the flattened
    /// design automatically.
    pub fn sheet_again(&mut self, base: SheetHandle, name: &str, rect: SheetRect) -> SheetHandle {
        let filename = self.children[base.screen].filename.clone();
        let item = self.push_sheet_item(base.screen, name, &filename, rect);
        SheetHandle { screen: base.screen, item }
    }

    fn push_sheet_item(
        &mut self,
        screen: usize,
        name: &str,
        filename: &str,
        rect: SheetRect,
    ) -> usize {
        let mut sheet = SchSheet::new(rect.pos, rect.size);
        if let Some(f) = sheet.fields.iter_mut().find(|f| f.id == FieldT::SheetName) {
            f.set_text(name);
        }
        if let Some(f) = sheet.fields.iter_mut().find(|f| f.id == FieldT::SheetFilename) {
            f.set_text(filename);
        }
        autoplace_sheet_fields(&mut sheet);
        let item = self.sheets.len();
        self.sheets.push(SheetRec { screen, sheet });
        item
    }

    /// The [`Builder`] authoring the child sheet's own `.kicad_sch`.
    ///
    /// ```ignore
    /// let div = b.sheet("divider", "divider", SheetRect::new(50.0, 40.0, 25.0, 20.0));
    /// let c = b.sheet_body(div);
    /// let r1 = c.place_real("Device:R", "R1", "10k", "", 50.0, 40.0);
    /// ```
    pub fn sheet_body(&mut self, sheet: SheetHandle) -> &mut Builder {
        &mut self.children[sheet.screen].builder
    }

    /// Add a sheet pin to one placement, on `side` of the body, `offset` mm
    /// along that edge from the rectangle's top-left corner. Returns the pin's
    /// **connection point**, ready to wire to.
    ///
    /// The pin connects to the `SchHierLabel` of the same name inside the child
    /// screen — [`Builder::hier_label`] — and that pairing is checked when the
    /// file set is written.
    ///
    /// The side is taken explicitly rather than derived from a position:
    /// `SCH_SHEET_PIN::SetSide` (`sch_sheet_pin.cpp:161`) *moves* the pin to
    /// the named edge, so a pin whose side and position disagree silently
    /// relocates on the next round-trip and takes its net with it.
    pub fn sheet_pin(
        &mut self,
        sheet: SheetHandle,
        name: &str,
        side: SheetSide,
        offset: f64,
    ) -> Vector2I {
        self.sheet_pin_shaped(sheet, name, side, offset, LabelFlagShape::Input)
    }

    /// [`Builder::sheet_pin`] with an explicit label shape (input / output /
    /// bidirectional / tri-state / passive).
    pub fn sheet_pin_shaped(
        &mut self,
        sheet: SheetHandle,
        name: &str,
        side: SheetSide,
        offset: f64,
        shape: LabelFlagShape,
    ) -> Vector2I {
        let rec = &mut self.sheets[sheet.item];
        let (pos, size) = (rec.sheet.pos, rec.sheet.size);
        let off = snap_iu(mm(offset));

        let (p, span) = match side {
            SheetSide::Left => (Vector2I::new(pos.x, pos.y + off), size.y),
            SheetSide::Right => (Vector2I::new(pos.x + size.x, pos.y + off), size.y),
            SheetSide::Top => (Vector2I::new(pos.x + off, pos.y), size.x),
            SheetSide::Bottom => (Vector2I::new(pos.x + off, pos.y + size.y), size.x),
            SheetSide::Undefined => {
                panic!("sheet_pin {name:?}: SheetSide::Undefined is not an edge")
            }
        };
        assert!(
            (0..=span).contains(&off),
            "sheet_pin {name:?}: offset {offset} mm is off the {side:?} edge \
             (0 .. {} mm)",
            span as f64 / 10000.0
        );
        if rec.sheet.pins.iter().any(|q| q.label.text.text.text == name) {
            panic!("sheet_pin {name:?}: this sheet already has a pin with that name");
        }

        // `SchSheetPin::new` DERIVES the edge from the position
        // (`ConstrainOnEdge( pos, true )`), which is ambiguous at a corner and
        // at the midpoint of a square sheet. The side is authored here, so
        // apply it explicitly and then re-apply the along-edge coordinate:
        // `set_side` only snaps the perpendicular one
        // (`sch_sheet_pin.cpp:161`), and `constrain_on_edge(.., false)`
        // re-applies the *current* edge and takes the along-edge coordinate
        // from `p` (`sch_sheet_pin.cpp:205`).
        let mut pin = SchSheetPin::with_default_side(pos, size, p, name);
        pin.label.shape = shape;
        pin.set_side(side, pos, size);
        pin.constrain_on_edge(p, pos, size, false);
        let connection = pin.label.text.text.pos;
        rec.sheet.pins.push(pin);
        connection
    }

    /// A hierarchical label — the child-side terminal that a sheet pin of the
    /// same name connects to. Stubbed clear of a pin exactly like
    /// [`Builder::glabel`] when `p` is a symbol pin point.
    pub fn hier_label(&mut self, p: Vector2I, name: &str, shape: LabelFlagShape) {
        let (q, spin) = self.stub(p);
        let mut l = SchHierLabel::new(q, name);
        l.label.shape = shape;
        // NOTE(kicad parity): `SCH_HIERLABEL::SetSpinStyle` (`sch_label.cpp`)
        // also re-centres vertically, unlike the global-label form.
        l.label.set_spin_style_centered(spin);
        self.file.items.push(SchItem::HierLabel(l));
    }

    /// Reference designators are authored per-block, so blocks collide (two
    /// `U1`s, two `J1`s). Keep the first occurrence; bump the trailing number
    /// on any collision so the whole sheet has unique references (required for
    /// a valid netlist / ERC).
    fn unique_ref(&mut self, refdes: &str) -> String {
        next_free_ref(&mut self.used_refs, refdes)
    }

    fn ensure_cached(&mut self, ls: &LibSymbol) {
        let key = ls.lib_id.format();
        if !self.file.lib_symbols.iter().any(|(k, _)| k == &key) {
            self.file.lib_symbols.push((key, ls.clone()));
        }
    }

    /// Write the schematic **and everything ERC needs to resolve its symbol
    /// libraries**: `<dir>/<name>.kicad_sch`, one `.kicad_sym` per nickname
    /// whose symbols were built here, and a project-local `sym-lib-table`
    /// listing every nickname used on the sheet.
    ///
    /// Why: `lib_symbol_issues` raises one warning *per placed symbol* when a
    /// nickname is not in a symbol-library table ("The current configuration
    /// does not include the symbol library 'Device'"), which is 100 % of the
    /// ERC report on a generated sheet and buries real findings. A
    /// project-local table next to the schematic IS honoured
    /// (`kicad-erc/src/lib_symbol_issues.rs` reads `<schematic dir>/
    /// sym-lib-table`), so emitting one removes the whole class.
    ///
    /// Libraries exported here get a `${KIPRJMOD}/<nick>.kicad_sym` URI — the
    /// form KiCad itself writes, and the form `lib_symbol_issues` resolves
    /// against the schematic's own directory. Libraries brought in with
    /// [`Builder::load_lib`] keep their absolute path (they live outside the
    /// project).
    ///
    /// A hierarchy is written as a **file set**: the root plus one
    /// `.kicad_sch` per child screen created with [`Builder::sheet`], named as
    /// that call named it. Libraries are collected over the whole tree.
    ///
    /// Returns the ROOT schematic's path.
    pub fn save(mut self, dir: &std::path::Path, name: &str) -> std::io::Result<std::path::PathBuf> {
        std::fs::create_dir_all(dir)?;

        if self.project.is_empty() {
            self.project = name.to_string();
        }

        // Group every sheet's lib_symbols by nickname; anything whose nickname
        // was not `load_lib`ed is ours to export. Deduplicated by symbol name
        // because child screens carry their own copy of a shared symbol.
        let mut own: BTreeMap<String, BTreeMap<String, LibSymbol>> = BTreeMap::new();
        let mut used: BTreeMap<String, String> = BTreeMap::new();
        self.collect_libs(&mut own, &mut used);

        for (nick, symbols) in &own {
            let mut lib = SymbolLibFile::default();
            for s in symbols.values() {
                let mut s = s.clone();
                // A library file keeps the bare symbol name; the nickname
                // lives in the table row.
                s.lib_id = LibId::new("", &s.name);
                lib.symbols.push(s);
            }
            let path = dir.join(format!("{nick}.kicad_sym"));
            std::fs::write(&path, save_symbol_lib_to_string(&lib))?;
            used.insert(nick.clone(), format!("${{KIPRJMOD}}/{nick}.kicad_sym"));
        }

        let mut table = String::from("(sym_lib_table\n  (version 7)\n");
        for (nick, uri) in &used {
            // One row per line starting with `(lib ` — kicad-netlist's table
            // reader is line-based.
            table.push_str(&format!(
                "  (lib (name \"{nick}\")(type \"KiCad\")(uri \"{uri}\")(options \"\")(descr \"\"))\n"
            ));
        }
        table.push_str(")\n");
        std::fs::write(dir.join("sym-lib-table"), table)?;

        let files = self.finish_all(name);
        for (file_name, text) in &files {
            std::fs::write(dir.join(file_name), text)?;
        }
        Ok(dir.join(format!("{name}.kicad_sch")))
    }

    fn collect_libs(
        &self,
        own: &mut BTreeMap<String, BTreeMap<String, LibSymbol>>,
        used: &mut BTreeMap<String, String>,
    ) {
        for (_, ls) in &self.file.lib_symbols {
            let nick = ls.lib_id.library_name.clone();
            if nick.is_empty() {
                continue;
            }
            match self.loaded_libs.get(&nick) {
                Some(path) => {
                    used.insert(nick, path.clone());
                }
                None => {
                    own.entry(nick).or_default().insert(ls.name.clone(), ls.clone());
                }
            }
        }
        for c in &self.children {
            c.builder.collect_libs(own, used);
        }
    }

    /// Finalize the whole hierarchy: `(file name, contents)` for every
    /// `.kicad_sch` in the design, **root first**.
    pub fn finish_all(mut self, name: &str) -> Vec<(String, String)> {
        self.materialise();
        let mut out = vec![(
            format!("{name}.kicad_sch"),
            save_schematic_to_string(&self.file),
        )];
        self.emit_children(&mut out);
        out
    }

    fn emit_children(&self, out: &mut Vec<(String, String)>) {
        for c in &self.children {
            out.push((c.filename.clone(), save_schematic_to_string(&c.builder.file)));
            c.builder.emit_children(out);
        }
    }

    /// Finalize and serialize the ROOT sheet to `.kicad_sch` text.
    ///
    /// A hierarchy is a file *set*, so this is only the whole design when there
    /// are no child sheets; use [`Builder::finish_all`] or [`Builder::save`]
    /// otherwise.
    pub fn finish(mut self) -> String {
        self.materialise();
        save_schematic_to_string(&self.file)
    }

    /// Attach all hierarchical instance data to the tree and fold the
    /// `(sheet …)` items into `file.items`.
    ///
    /// NOTE(kicad parity), verified against
    /// `87de73b20bb971b71dcf7f67d54867249acbeb98`:
    ///
    /// * a **symbol**'s instance key is `SCH_SHEET_PATH::Path()`
    ///   (`sch_symbol.cpp:886` `GetRef`, built in `sch_sheet_path.cpp:438`):
    ///   the root SHEET's uuid — which is the root file's `(uuid …)` — then one
    ///   uuid per `(sheet …)` item down to the screen. So a root symbol is
    ///   `/<root>` and a child symbol `/<root>/<sheet item>`;
    /// * a **sheet item**'s instance key is that same path with its own uuid
    ///   popped off, i.e. the path of the sheet that *contains* it
    ///   (`SCH_SHEET_PATH::SetPageNumber`, `sch_sheet_path.cpp:773-792`, and
    ///   `SCH_SHEET_LIST::AddNewSheetInstances`, `:1713`), and it carries the
    ///   page number;
    /// * the trailing `(sheet_instances …)` block holds only the **root**
    ///   instance — `SCH_IO_KICAD_SEXPR::Format` writes it under
    ///   `aSheet->HasRootInstance()`, true only for a zero-length path
    ///   (`sch_io_kicad_sexpr.cpp:616-623`, `sch_sheet.cpp:1766`). A child
    ///   `.kicad_sch` therefore has **no** `sheet_instances` at all, which is
    ///   exactly what `demos/complex_hierarchy/ampli_ht.kicad_sch` shows.
    fn materialise(&mut self) {
        self.check_sheet_pins();

        let root_uuid = self.file.uuid;
        let mut ctx = HierCtx {
            page: 1,
            used: HashSet::new(),
            project: self.project.clone(),
        };
        hier_pass(self, &[root_uuid], &mut ctx);

        self.file.sheet_instances.push(SchSheetInstance {
            path: KiidPath::from_string("/"),
            page_number: "1".to_string(),
            project_name: ctx.project.clone(),
            dnp: false,
            excluded_from_bom: false,
            excluded_from_sim: false,
            excluded_from_board: false,
            excluded_from_pos_files: false,
            variants: Default::default(),
        });

        flush_sheets(self);
    }

    /// Every sheet pin must have a hierarchical label of the same name inside
    /// the child screen, and vice versa.
    ///
    /// A mismatch is silent connectivity loss — the net simply stops at the
    /// sheet boundary — and it is what KiCad's ERC reports as
    /// `ERCE_HIERACIAL_LABEL`. It is far cheaper to fail here, at generation
    /// time, with both names in hand.
    fn check_sheet_pins(&self) {
        for rec in &self.sheets {
            let child = &self.children[rec.screen].builder;
            let labels: HashSet<&str> = child
                .file
                .items
                .iter()
                .filter_map(|it| match it {
                    SchItem::HierLabel(l) => Some(l.label.text.text.text.as_str()),
                    _ => None,
                })
                .collect();
            let pins: HashSet<&str> = rec
                .sheet
                .pins
                .iter()
                .map(|p| p.label.text.text.text.as_str())
                .collect();
            let sheet_name = rec.sheet.name().to_string();
            for p in &pins {
                assert!(
                    labels.contains(p),
                    "sheet {sheet_name:?}: pin {p:?} has no matching hier_label in \
                     {:?} — the net would stop at the sheet boundary",
                    self.children[rec.screen].filename
                );
            }
            for l in &labels {
                assert!(
                    pins.contains(l),
                    "sheet {sheet_name:?}: hier_label {l:?} in {:?} has no matching \
                     sheet_pin — the net would stop at the sheet boundary",
                    self.children[rec.screen].filename
                );
            }
        }
        for c in &self.children {
            c.builder.check_sheet_pins();
        }
    }
}

/// Walk one screen at one instance path: annotate its symbols for that path,
/// then descend into every `(sheet …)` item it places.
///
/// A screen placed more than once is visited once per placement, which is how
/// its symbols acquire one `(path … (reference …))` entry per instance.
fn hier_pass(b: &mut Builder, path: &[Kiid], ctx: &mut HierCtx) {
    let mut nth = 0usize;
    for item in &mut b.file.items {
        let SchItem::Symbol(s) = item else { continue };
        let authored = b
            .authored_refs
            .get(nth)
            .cloned()
            .unwrap_or_else(|| s.field(FieldT::Reference).map_or(String::new(), |f| f.text.text.clone()));
        nth += 1;

        let mut inst = SchSymbolInstance::new();
        inst.path = KiidPath(path.to_vec());
        inst.reference = next_free_ref(&mut ctx.used, &authored);
        inst.unit = 1;
        inst.project_name = ctx.project.clone();
        s.add_hierarchical_reference(inst);
    }

    for i in 0..b.sheets.len() {
        ctx.page += 1;
        let page_number = ctx.page.to_string();
        let sheet_uuid = b.sheets[i].sheet.common.uuid;
        let screen = b.sheets[i].screen;

        b.sheets[i].sheet.instances.push(SchSheetInstance {
            path: KiidPath(path.to_vec()),
            page_number,
            project_name: ctx.project.clone(),
            dnp: false,
            excluded_from_bom: false,
            excluded_from_sim: false,
            excluded_from_board: false,
            excluded_from_pos_files: false,
            variants: Default::default(),
        });

        let mut child_path = path.to_vec();
        child_path.push(sheet_uuid);
        hier_pass(&mut b.children[screen].builder, &child_path, ctx);
    }
}

/// Move each screen's `(sheet …)` items into its `file.items`, once.
fn flush_sheets(b: &mut Builder) {
    for rec in std::mem::take(&mut b.sheets) {
        b.file.items.push(SchItem::Sheet(rec.sheet));
    }
    for c in &mut b.children {
        flush_sheets(&mut c.builder);
    }
}

/// Take `refdes` if free, else bump its trailing number until one is.
/// Zero padding is preserved (`#PWR01` → `#PWR03`, not `#PWR3`).
fn next_free_ref(used: &mut HashSet<String>, refdes: &str) -> String {
    if used.insert(refdes.to_string()) {
        return refdes.to_string();
    }
    let prefix: String = refdes.trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
    let digits = &refdes[prefix.len()..];
    let width = if digits.starts_with('0') { digits.len() } else { 1 };
    let start: u32 = digits.parse().unwrap_or(0);
    let mut n = start;
    loop {
        n += 1;
        let cand = format!("{prefix}{n:0width$}");
        if used.insert(cand.clone()) {
            return cand;
        }
    }
}

/// `SCH_SHEET::AutoplaceFields` (`sch_sheet.cpp:901-941`): the sheet name sits
/// one margin ABOVE the top-left corner, left/bottom justified; the file name
/// one (smaller) margin BELOW the bottom-left corner, left/top justified. The
/// margin is `round(penWidth/2) + 4` IU plus half (name) or 0.4× (file name)
/// the larger text dimension. A sheet taller than it is wide puts both fields
/// down the sides, rotated.
fn autoplace_sheet_fields(sheet: &mut SchSheet) {
    let vertical = sheet.is_vertical_orientation();
    let (pos, size) = (sheet.pos, sheet.size);
    let border = (sheet.border_width as f64 / 2.0).round() as i32 + 4;

    for (id, scale) in [(FieldT::SheetName, 0.5f64), (FieldT::SheetFilename, 0.4f64)] {
        let Some(f) = sheet.fields.iter_mut().find(|f| f.id == id) else {
            continue;
        };
        let ts = f.text.attrs.size;
        let margin = border + (ts.x.max(ts.y) as f64 * scale).round() as i32;
        let name = id == FieldT::SheetName;

        f.text.pos = match (vertical, name) {
            (true, true) => Vector2I::new(pos.x - margin, pos.y + size.y),
            (true, false) => Vector2I::new(pos.x + size.x + margin, pos.y + size.y),
            (false, true) => Vector2I::new(pos.x, pos.y - margin),
            (false, false) => Vector2I::new(pos.x, pos.y + size.y + margin),
        };
        f.text.attrs.angle = if vertical { ANGLE_90 } else { ANGLE_0 };
        f.text.attrs.halign = GrTextHAlign::Left;
        f.text.attrs.valign = if name {
            GrTextVAlign::Bottom
        } else {
            GrTextVAlign::Top
        };
    }
}

fn make_lib_pin(p: &Pin) -> SchPin {
    let mut pin = SchPin::new_lib_pin();
    pin.set_number(&p.num);
    pin.set_name(&p.name);
    pin.position = p.pos;
    pin.orientation = p.orient;
    pin.pin_type = p.typ;
    pin.length = Some(p.len);
    pin
}

fn set_field(s: &mut SchSymbol, id: FieldT, text: &str, pos: Vector2I, visible: bool) {
    if let Some(f) = s.field_mut(id) {
        f.set_text(text);
        f.text.pos = pos;
        f.text.visible = visible;
    }
}

/// Is `p` on segment `a..b`, strictly between the two endpoints?
///
/// Exact in `i64`: collinear (zero cross product) **and** inside the segment's
/// span, with both endpoints excluded — a wire that merely *ends* at `p` is
/// already a coincident endpoint and must not be split.
fn strictly_inside_segment(a: Vector2I, b: Vector2I, p: Vector2I) -> bool {
    if p == a || p == b || a == b {
        return false;
    }
    let (abx, aby) = ((b.x - a.x) as i64, (b.y - a.y) as i64);
    let (apx, apy) = ((p.x - a.x) as i64, (p.y - a.y) as i64);
    if abx * apy - aby * apx != 0 {
        return false;
    }
    let dot = apx * abx + apy * aby;
    let len2 = abx * abx + aby * aby;
    dot > 0 && dot < len2
}

/// `Some(true)` when every pin sits at or below the body (so the free side is
/// ABOVE), `Some(false)` when every pin sits at or above it, `None` when the
/// pins straddle the body (the usual 2-pin passive or IC).
fn pin_free_side(ls: &LibSymbol, transform: Transform) -> Option<bool> {
    let (_, y0, _, y1) = outline_bbox(ls, transform, false)?;
    let mut min_pin = i32::MAX;
    let mut max_pin = i32::MIN;
    for d in &ls.drawings {
        let LibSymbolDrawing::Pin(p) = d else { continue };
        let t = transform.transform_coordinate(p.position);
        min_pin = min_pin.min(t.y);
        max_pin = max_pin.max(t.y);
    }
    if min_pin > max_pin {
        return None; // no pins at all
    }
    if min_pin >= y1 {
        return Some(true);
    }
    if max_pin <= y0 {
        return Some(false);
    }
    None
}

/// The sheet-frame offset a field gets from an explicit override or from the
/// library, or `None` when it would fall back to the bounding-box rule.
fn resolved_offset(
    ls: &LibSymbol,
    spec: &Place,
    id: FieldT,
    transform: Transform,
) -> Option<Vector2I> {
    if let Some(off) = spec.explicit(id) {
        return Some(off);
    }
    let lib_pos = ls.field(id).map(|f| f.text.pos).unwrap_or_default();
    (lib_pos != Vector2I::new(0, 0)).then(|| transform.transform_coordinate(lib_pos))
}

/// Position one mandatory field of a freshly-placed symbol.
///
/// Order of preference:
///  1. an explicit `.ref_at()` / `.value_at()` — sheet-frame offset from the
///     symbol origin, centred, forced to read horizontally;
///  2. the LIBRARY's own field offset, mapped through the placement transform
///     (what eeschema does when you drop a symbol: the C++ keeps the field
///     position in the symbol's *unrotated* frame and applies the transform on
///     read, so the fields rotate with the body and keep the library's
///     justification / text angle);
///  3. if the library gives no offset for that field (both coordinates 0 —
///     true for every `Builder::define`d symbol, and for `Device:R`'s Value),
///     just clear of the body bounding box: Reference above, Value below, in
///     SHEET coordinates and reading horizontally.
///
/// Rendering notes that are easy to get wrong (see
/// `kicad-sch-plot/src/text.rs`, `SCH_FIELD::Plot`):
///   * the plotter flips a field's text angle horizontal↔vertical whenever the
///     symbol transform has `y1 != 0` (i.e. for R90/R270). So a field that
///     must read horizontally on a 90°-rotated symbol has to be STORED with
///     angle 90. [`horizontal_angle`] does that.
///   * the field is plotted centred on its bounding-box centre, and that box
///     is built in the unrotated frame and then transformed — so a non-centred
///     justification flips side under `Mirror::Y` / R180 (a `Right`-aligned
///     field renders left-aligned). Only `Center`/`Center` is orientation
///     independent, which is what branches 1 and 3 use.
fn place_field(
    s: &mut SchSymbol,
    ls: &LibSymbol,
    id: FieldT,
    text: &str,
    visible: bool,
    spec: &Place,
    transform: Transform,
) {
    let pos = spec.pos;

    if let Some(off) = spec.explicit(id) {
        set_field(s, id, text, Vector2I::new(pos.x + off.x, pos.y + off.y), visible);
        if let Some(f) = s.field_mut(id) {
            f.text.attrs.angle = horizontal_angle(transform);
            f.text.attrs.halign = GrTextHAlign::Center;
            f.text.attrs.valign = GrTextVAlign::Center;
        }
        return;
    }

    let lib_field = ls.field(id);
    let lib_pos = lib_field.map(|f| f.text.pos).unwrap_or_default();

    if lib_pos != Vector2I::new(0, 0) {
        let t = transform.transform_coordinate(lib_pos);
        set_field(s, id, text, Vector2I::new(pos.x + t.x, pos.y + t.y), visible);
        if let (Some(src), Some(f)) = (lib_field.cloned(), s.field_mut(id)) {
            f.text.attrs.angle = src.text.attrs.angle;
            f.text.attrs.halign = src.text.attrs.halign;
            f.text.attrs.valign = src.text.attrs.valign;
            f.text.attrs.size = src.text.attrs.size;
        }
        return;
    }

    // Fallback: clear of the (transformed) body-AND-PINS bounding box, so the
    // text cannot land on a pin line, a pin name or a pin number either.
    let gap = mm(1.27); // half a 1.27 mm text height + 0.635 mm of air
    // Reference above / Value below — unless the OTHER mandatory field has a
    // library offset that already puts it on that side, in which case take the
    // opposite one. (`Device:R` at R270 is the case that bites: its Reference
    // offset rotates to 2.03 mm *below* the origin, which is where the Value
    // fallback would otherwise land, and the two texts overprint.)
    let partner = if id == FieldT::Reference {
        FieldT::Value
    } else {
        FieldT::Reference
    };
    let partner_dy = resolved_offset(ls, spec, partner, transform).map(|o| o.y);
    let above = match pin_free_side(ls, transform) {
        // Every pin is on one side of the body (a power symbol's single pin at
        // the origin, say): the text goes on the other side, so it never lands
        // on the wire. Before this, a `+3V3` glyph — which points UP — had its
        // rail name printed DOWN on the stub.
        Some(free_above) => free_above,
        None => match partner_dy {
            Some(dy) if dy > 0 => true,
            Some(dy) if dy < 0 => false,
            _ => id == FieldT::Reference,
        },
    };
    let p = match outline_bbox(ls, transform, true) {
        Some((_, y0, _, y1)) => {
            let y = if above { y0 - gap } else { y1 + gap };
            Vector2I::new(pos.x, pos.y + y)
        }
        // No body graphics at all: keep the historical ±3 mm.
        None => {
            let y = if above { -mm(3.0) } else { mm(3.0) };
            Vector2I::new(pos.x, pos.y + y)
        }
    };
    set_field(s, id, text, p, visible);
    if let Some(f) = s.field_mut(id) {
        f.text.attrs.angle = horizontal_angle(transform);
        f.text.attrs.halign = GrTextHAlign::Center;
        f.text.attrs.valign = GrTextVAlign::Center;
    }
}

/// The field text angle that renders HORIZONTALLY under `transform`.
///
/// `SCH_FIELD::Plot` (`kicad-sch-plot/src/text.rs`): the stored angle is
/// swapped horizontal↔vertical when the symbol transform has `y1 != 0`, which
/// is exactly the R90/R270 cases. So a rotated symbol needs a stored angle of
/// 90 to read horizontally, and an unrotated one needs 0.
pub fn horizontal_angle(transform: Transform) -> EdaAngle {
    if transform.y1 != 0 {
        ANGLE_90
    } else {
        ANGLE_0
    }
}

/// Body bounding box of a library symbol **in sheet coordinates relative to
/// the placement origin** (i.e. transform applied, origin not added).
/// Graphics only — pins and fields excluded. `None` when the symbol has no
/// body graphics (e.g. a bare `PWR_FLAG`).
pub fn body_bbox(ls: &LibSymbol, transform: Transform) -> Option<(i32, i32, i32, i32)> {
    outline_bbox(ls, transform, false)
}

/// [`body_bbox`], optionally including every pin (both its connection point
/// and the body end of its line, which is where KiCad draws the pin number).
pub fn outline_bbox(
    ls: &LibSymbol,
    transform: Transform,
    with_pins: bool,
) -> Option<(i32, i32, i32, i32)> {
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    let mut any = false;
    let mut acc = |p: Vector2I| {
        let t = transform.transform_coordinate(p);
        x0 = x0.min(t.x);
        y0 = y0.min(t.y);
        x1 = x1.max(t.x);
        y1 = y1.max(t.y);
        any = true;
    };
    for p in body_points(&ls.drawings) {
        acc(p);
    }
    if with_pins {
        for d in &ls.drawings {
            let LibSymbolDrawing::Pin(p) = d else { continue };
            let len = p.length.unwrap_or(0);
            acc(p.position);
            // NOTE(kicad parity): `SCH_PIN::PlotPinType` draws `Up` towards
            // -Y and `Down` towards +Y in the (screen-down) symbol frame.
            acc(match p.orientation {
                PinOrientation::Right => Vector2I::new(p.position.x + len, p.position.y),
                PinOrientation::Left => Vector2I::new(p.position.x - len, p.position.y),
                PinOrientation::Up => Vector2I::new(p.position.x, p.position.y - len),
                PinOrientation::Down => Vector2I::new(p.position.x, p.position.y + len),
                PinOrientation::Inherit => p.position,
            });
        }
    }
    any.then_some((x0, y0, x1, y1))
}

/// Every extreme point of a symbol's body graphics, in the library frame.
/// Handles both the `start`/`end` shapes and polyline outlines (which is what
/// [`seg`] and every real `.kicad_sym` line produces).
fn body_points(drawings: &[LibSymbolDrawing]) -> Vec<Vector2I> {
    let mut pts = Vec::new();
    for d in drawings {
        let LibSymbolDrawing::Shape(sh) = d else {
            continue;
        };
        match sh.shape.shape {
            ShapeT::Poly => {
                if sh.shape.poly.outline_count() > 0 {
                    let o = sh.shape.poly.outline(0);
                    for i in 0..o.point_count() {
                        pts.push(o.cpoint(i));
                    }
                }
            }
            ShapeT::Circle => {
                let c = sh.shape.get_center();
                let r = sh.shape.get_radius();
                pts.push(Vector2I::new(c.x - r, c.y - r));
                pts.push(Vector2I::new(c.x + r, c.y + r));
            }
            ShapeT::Arc => {
                pts.push(sh.shape.start);
                pts.push(sh.shape.get_arc_mid());
                pts.push(sh.shape.end);
            }
            _ => {
                pts.push(sh.shape.start);
                pts.push(sh.shape.end);
            }
        }
    }
    pts
}

fn prefix_of(refdes: &str) -> String {
    refdes
        .chars()
        .take_while(|c| c.is_alphabetic() || *c == '#')
        .collect()
}

/// The OUTWARD direction for a pin: which face of the symbol body the pin sits
/// beyond, taken from the body's shape geometry (robust regardless of how the
/// pin's orientation was authored). Falls back to the pin's dominant offset
/// from the origin when there is no body shape (e.g. power symbols).
fn outward_from_body(drawings: &[LibSymbolDrawing], pin: Vector2I) -> Vector2I {
    let (mut minx, mut miny, mut maxx, mut maxy) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    let mut any = false;
    for v in body_points(drawings) {
        minx = minx.min(v.x);
        miny = miny.min(v.y);
        maxx = maxx.max(v.x);
        maxy = maxy.max(v.y);
        any = true;
    }
    if any {
        let left = minx - pin.x;
        let right = pin.x - maxx;
        let up = miny - pin.y;
        let down = pin.y - maxy;
        let m = left.max(right).max(up).max(down);
        if m > 0 {
            if m == left {
                return Vector2I::new(-1, 0);
            }
            if m == right {
                return Vector2I::new(1, 0);
            }
            if m == up {
                return Vector2I::new(0, -1);
            }
            return Vector2I::new(0, 1);
        }
    }
    if pin.x.abs() >= pin.y.abs() {
        Vector2I::new(pin.x.signum(), 0)
    } else {
        Vector2I::new(0, pin.y.signum())
    }
}

/// Resolve a real symbol's `extends` (inheritance) chain so that a derived
/// symbol carries the root ancestor's pins and graphics (`LIB_SYMBOL::Flatten`).
/// Derived symbols override the inherited fields/identity.
fn flatten(all: &[LibSymbol], sym: &LibSymbol) -> LibSymbol {
    if sym.parent_name.is_empty() {
        return sym.clone();
    }
    let Some(parent) = all.iter().find(|s| s.name == sym.parent_name) else {
        return sym.clone();
    };
    let mut base = flatten(all, parent);
    base.name = sym.name.clone();
    base.lib_id = sym.lib_id.clone();
    base.parent_name = String::new();
    base.options = sym.options;
    // Derived fields override inherited ones (matched by canonical id/name).
    for df in &sym.fields {
        if let Some(bf) = base
            .fields
            .iter_mut()
            .find(|f| f.id == df.id && f.name == df.name)
        {
            *bf = df.clone();
        } else {
            base.fields.push(df.clone());
        }
    }
    base
}
