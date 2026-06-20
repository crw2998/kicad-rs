//! A thin authoring layer over the `kicad-sch` data model + writer.
//!
//! It hides the parts that are fiddly to get right by hand:
//!   * IU scaling (1 mm = 10000 IU on the schematic),
//!   * the placed-symbol contract (a flattened `lib_symbol` for connectivity,
//!     instance `pins` for the writer, and an `instances` block carrying the
//!     reference on the root sheet path),
//!   * computing a pin's absolute connection point from the symbol transform,
//!   * power symbols (global-power lib symbol + `#PWRxx` placement).
//!
//! Connectivity here is intentionally by *coincidence*: a net is formed by
//! placing global labels (same name) or a power symbol exactly at each pin's
//! connection point. That matches how `kicad-sch-conn` resolves nets
//! (`symbol_pin_position` = `pos + transform·lib_pin.position`), so no wire
//! routing geometry is required for the netlist to connect.

use std::collections::{HashMap, HashSet};

use kicad_core::base_units::SCH_IU_SCALE;
use kicad_core::kiid::{Kiid, KiidPath};
use kicad_eda::eda_shape::{FillT, ShapeT};
use kicad_eda::LibId;
use kicad_math::vector2d::Vector2I;
use kicad_sch::{
    save_schematic_to_string, ElectricalPinType, FieldParentKind, FieldT, LibSymbol,
    LibSymbolDrawing, LibSymbolOptions, PinOrientation, SchField, SchGlobalLabel, SchItem,
    SchJunction, SchLayerId, SchLine, SchNoConnect, SchPin, SchShape, SchSymbol, SchSymbolInstance,
    SchText, SchematicFile, SpinStyle, Transform,
};
use kicad_sch::sch_sheet::SchSheetInstance;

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

/// Pin facing direction (the way the pin stub points away from the body).
#[derive(Clone, Copy)]
pub enum Dir {
    L,
    R,
    U,
    D,
}

impl Dir {
    fn orient(self) -> PinOrientation {
        match self {
            Dir::L => PinOrientation::Left,
            Dir::R => PinOrientation::Right,
            Dir::U => PinOrientation::Up,
            Dir::D => PinOrientation::Down,
        }
    }
}

/// One library pin, in the symbol's local coordinates (mm).
#[derive(Clone)]
pub struct Pin {
    pub num: String,
    pub name: String,
    pub pos: Vector2I,
    pub dir: Dir,
    pub typ: ElectricalPinType,
    pub len: i32,
}

impl Pin {
    pub fn new(num: &str, name: &str, x: f64, y: f64, dir: Dir, typ: ElectricalPinType) -> Self {
        Pin {
            num: num.to_string(),
            name: name.to_string(),
            pos: at(x, y),
            dir,
            typ,
            len: mm(2.54),
        }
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
pub fn seg(x1: f64, y1: f64, x2: f64, y2: f64) -> LibSymbolDrawing {
    let mut sh = SchShape::new(ShapeT::Segment, SchLayerId::Device, mm(0.1524), FillT::NoFill);
    sh.shape.start = at(x1, y1);
    sh.shape.end = at(x2, y2);
    LibSymbolDrawing::Shape(sh)
}

/// A placed-symbol handle: resolves any pin number to its absolute connection
/// point on the sheet.
pub struct Sym {
    pos: Vector2I,
    transform: Transform,
    /// (number, name, local position) per pin.
    pins: Vec<(String, String, Vector2I)>,
}

impl Sym {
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

const LIB: &str = "trailcam";

pub struct Builder {
    pub file: SchematicFile,
    root: Kiid,
    parts: HashMap<String, LibSymbol>,
    real_parts: HashMap<String, LibSymbol>,
    used_refs: HashSet<String>,
    /// Connection point → unit OUTWARD direction (away from the symbol body),
    /// so labels/power symbols can be stubbed clear of the pin text instead of
    /// dropped on the pin. Derived from the pin's offset from the symbol origin
    /// (convention-independent, works for both synthetic and real symbols).
    pin_dirs: HashMap<(i32, i32), (i32, i32)>,
    pwr_count: u32,
}

impl Builder {
    pub fn new(title: &str) -> Self {
        let mut file = SchematicFile::default();
        file.uuid = Kiid::new();
        // KiCad 9.0.2 is the oracle; emit a version it accepts.
        file.version = 20250114;
        file.title_block.title = title.to_string();
        let root = file.uuid;
        Builder {
            file,
            root,
            parts: HashMap::new(),
            real_parts: HashMap::new(),
            used_refs: HashSet::new(),
            pin_dirs: HashMap::new(),
            pwr_count: 0,
        }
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
        let ls = self
            .parts
            .get(name)
            .unwrap_or_else(|| panic!("part {name} not defined"))
            .clone();
        self.place_libsym(&ls, refdes, value, footprint, at(x, y))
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
    }

    /// Place a real library symbol previously loaded via [`Builder::load_lib`],
    /// addressed as `nickname:name`.
    pub fn place_real(&mut self, lib_id: &str, refdes: &str, value: &str, footprint: &str, x: f64, y: f64) -> Sym {
        let ls = self
            .real_parts
            .get(lib_id)
            .unwrap_or_else(|| panic!("real part {lib_id} not loaded"))
            .clone();
        self.place_libsym(&ls, refdes, value, footprint, at(x, y))
    }

    /// Shared placement core: embed the symbol in the file's `lib_symbols`
    /// cache, emit instance pins for the writer, attach the flattened
    /// `lib_symbol` for connectivity, and record the root-sheet instance.
    fn place_libsym(&mut self, ls: &LibSymbol, refdes: &str, value: &str, footprint: &str, pos: Vector2I) -> Sym {
        self.ensure_cached(ls);
        let refdes = self.unique_ref(refdes);

        let mut s = SchSymbol::new();
        s.lib_id = ls.lib_id.clone();
        s.pos = pos;
        s.prefix = prefix_of(&refdes);
        s.lib_symbol = Some(Box::new(ls.clone()));

        // Power symbols (#PWR/#FLG) hide their reference, like real KiCad.
        let show_ref = !ls.is_power();
        set_field(&mut s, FieldT::Reference, &refdes, Vector2I::new(pos.x, pos.y - mm(3.0)), show_ref);
        set_field(&mut s, FieldT::Value, value, Vector2I::new(pos.x, pos.y + mm(3.0)), true);
        set_field(&mut s, FieldT::Footprint, footprint, pos, false);

        // Instance pins (one per lib pin, matched by number) + (number, name,
        // local position) for the returned handle. Also record each pin's
        // absolute connection point → facing direction, so labels/power
        // symbols can be stubbed outward (clear of the pin text).
        let transform = s.symbol.transform;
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

        let mut inst = SchSymbolInstance::new();
        inst.path = KiidPath(vec![self.root]);
        inst.reference = refdes.clone();
        inst.unit = 1;
        inst.project_name = String::new();
        s.add_hierarchical_reference(inst);

        self.file.items.push(SchItem::Symbol(Box::new(s)));
        Sym { pos, transform, pins: local }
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
        self.place_libsym(&ls, &refdes, kind, "", q);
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
        self.place_libsym(&ls, &refdes, rail, "", q);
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

    /// Reference designators are authored per-block, so blocks collide (two
    /// `U1`s, two `J1`s). Keep the first occurrence; bump the trailing number
    /// on any collision so the whole sheet has unique references (required for
    /// a valid netlist / ERC).
    fn unique_ref(&mut self, refdes: &str) -> String {
        if self.used_refs.insert(refdes.to_string()) {
            return refdes.to_string();
        }
        let prefix: String = refdes.trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
        let start: u32 = refdes[prefix.len()..].parse().unwrap_or(0);
        let mut n = start;
        loop {
            n += 1;
            let cand = format!("{prefix}{n}");
            if self.used_refs.insert(cand.clone()) {
                return cand;
            }
        }
    }

    fn ensure_cached(&mut self, ls: &LibSymbol) {
        let key = ls.lib_id.format();
        if !self.file.lib_symbols.iter().any(|(k, _)| k == &key) {
            self.file.lib_symbols.push((key, ls.clone()));
        }
    }

    /// Finalize: add the root sheet instance and serialize to `.kicad_sch` text.
    pub fn finish(mut self) -> String {
        self.file.sheet_instances.push(SchSheetInstance {
            path: KiidPath::from_string("/"),
            page_number: "1".to_string(),
            project_name: String::new(),
            dnp: false,
            excluded_from_bom: false,
            excluded_from_sim: false,
            excluded_from_board: false,
            excluded_from_pos_files: false,
            variants: Default::default(),
        });
        save_schematic_to_string(&self.file)
    }
}

fn make_lib_pin(p: &Pin) -> SchPin {
    let mut pin = SchPin::new_lib_pin();
    pin.set_number(&p.num);
    pin.set_name(&p.name);
    pin.position = p.pos;
    pin.orientation = p.dir.orient();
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
    for d in drawings {
        if let LibSymbolDrawing::Shape(sh) = d {
            for v in [sh.shape.start, sh.shape.end] {
                minx = minx.min(v.x);
                miny = miny.min(v.y);
                maxx = maxx.max(v.x);
                maxy = maxy.max(v.y);
                any = true;
            }
        }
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
