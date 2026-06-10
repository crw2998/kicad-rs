//! Shared helpers for the writer (`PCB_IO_KICAD_SEXPR` save path)
//! verification suite: corpus collection, parse/save wrappers, the
//! model-equality normalization rules and a field-localizing deep-diff.
//!
//! Not a test target itself; included with `mod save_util;` from the
//! integration tests (each binary uses a subset of the helpers).
#![allow(dead_code)]

use std::fmt::Debug;
use std::path::{Path, PathBuf};

use kicad_pcb::board::{Board, SEXPR_BOARD_FILE_VERSION};
use kicad_pcb::footprint::Footprint;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::lset::Lset;
use kicad_pcb::netinfo::NetinfoItem;
use kicad_pcb::pcb_io_kicad_sexpr_parser::{ParsedItem, PcbIoKicadSexprParser};

pub const ROOTS: [&str; 2] = ["/root/workspace/kicad/qa/data", "/root/workspace/kicad/demos"];

/// The ~85 MB jetson board, handled by its own (memory-heavy) test, as in
/// `corpus_parse.rs`.
pub const BIG_BOARD: &str = "jetson-agx-thor-baseboard/jetson-agx-thor-baseboard.kicad_pcb";

/// `qa/data/pcbnew/plugins/fakeboard.kicad_pcb` is deliberately not a board
/// (an IO-manager `CanReadBoard` fixture); the C++ parser rejects it too.
pub const FAKE_BOARD: &str = "plugins/fakeboard.kicad_pcb";

pub fn collect(root: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, ext, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some(ext) {
            out.push(path);
        }
    }
}

pub fn collect_corpus(ext: &str) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for root in ROOTS {
        collect(Path::new(root), ext, &mut files);
    }
    files.sort();
    files
}

pub fn parse_bytes(data: &[u8], name: &str) -> Result<ParsedItem, String> {
    let mut parser = PcbIoKicadSexprParser::new(data, name.to_string());
    parser.parse().map_err(|e| e.to_string())
}

pub fn parse_board_bytes(data: &[u8], name: &str) -> Result<Box<Board>, String> {
    match parse_bytes(data, name)? {
        ParsedItem::Board(board) => Ok(board),
        ParsedItem::Footprint(_) => Err(format!("{name}: parsed as footprint")),
    }
}

pub fn parse_footprint_bytes(data: &[u8], name: &str) -> Result<Box<Footprint>, String> {
    match parse_bytes(data, name)? {
        ParsedItem::Footprint(fp) => Ok(fp),
        ParsedItem::Board(_) => Err(format!("{name}: parsed as board")),
    }
}

/// Extract the `(version N)` stamp from the file header without parsing the
/// whole document.
pub fn file_version(data: &[u8]) -> Option<i32> {
    let head = &data[..data.len().min(400)];
    let head = String::from_utf8_lossy(head);
    let idx = head.find("(version")?;
    let rest = &head[idx + "(version".len()..];
    let digits: String = rest
        .chars()
        .skip_while(|c| c.is_whitespace())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

// -------------------------------------------------------------------------
// Model-equality normalization
// -------------------------------------------------------------------------

/// Visit every serialized net-code reference on the board.
fn for_each_net_ref(b: &mut Board, mut f: impl FnMut(&mut i32)) {
    use kicad_pcb::board::TrackItem;
    use kicad_pcb::footprint::FootprintGraphicItem;

    for fp in &mut b.footprints {
        for pad in &mut fp.pads {
            f(&mut pad.connected.net_code);
        }
        for z in &mut fp.zones {
            f(&mut z.connected.net_code);
        }
        for d in &mut fp.drawings {
            if let FootprintGraphicItem::Shape(s) = d {
                f(&mut s.connected.net_code);
            }
        }
    }

    for t in &mut b.tracks {
        match t {
            TrackItem::Track(t) => f(&mut t.connected.net_code),
            TrackItem::Arc(a) => f(&mut a.track.connected.net_code),
            TrackItem::Via(v) => f(&mut v.track.connected.net_code),
        }
    }

    for z in &mut b.zones {
        f(&mut z.connected.net_code);
    }

    for d in &mut b.drawings {
        if let kicad_pcb::board::BoardDrawingItem::Shape(s) = d {
            f(&mut s.connected.net_code);
        }
    }
}

/// Canonicalize net codes. Since the "Don't save netcodes to files" change,
/// board files carry no `(net N "name")` table: items reference nets *by
/// name* and the loader assigns codes in first-encounter order
/// (`FindNet`-or-create, `pcb_io_kicad_sexpr_parser.cpp:331`). Net codes
/// therefore do not survive a save/load cycle in C++ either; for equality
/// both sides are remapped to a canonical name-ordered numbering. This also
/// mirrors the save-induced net-list changes:
///
/// - nets referenced by no item (and carrying no net-chain data) are not
///   mentioned anywhere in the resave and disappear;
/// - several legacy codes with the same name collapse to one net;
/// - empty-named / dangling codes collapse to the unconnected net 0;
/// - `NETINFO_ITEM::m_Uuid` is never serialized (random per load) and is
///   nilled out.
pub fn canonicalize_nets(b: &mut Board) {
    use std::collections::{BTreeMap, BTreeSet};

    let mut referenced: BTreeSet<i32> = BTreeSet::new();
    for_each_net_ref(b, |code| {
        referenced.insert(*code);
    });

    let mut survivors: Vec<NetinfoItem> = b
        .net_info
        .iter()
        .filter(|n| {
            n.net_code > 0
                && !n.net_name.is_empty()
                && (referenced.contains(&n.net_code)
                    || !n.net_chain.is_empty()
                    || n.terminal_pad_uuids.iter().any(|p| p.is_some()))
        })
        .cloned()
        .collect();
    survivors.sort_by(|a, b| a.net_name.cmp(&b.net_name));

    let mut map: BTreeMap<i32, i32> = BTreeMap::new();
    let mut by_name: BTreeMap<String, i32> = BTreeMap::new();
    let mut kept: Vec<NetinfoItem> = Vec::new();

    for mut net in survivors {
        if let Some(&code) = by_name.get(&net.net_name) {
            map.insert(net.net_code, code); // duplicate name collapses
            continue;
        }
        let new_code = kept.len() as i32 + 1;
        map.insert(net.net_code, new_code);
        by_name.insert(net.net_name.clone(), new_code);
        net.net_code = new_code;
        net.uuid = kicad_core::kiid::Kiid::nil();
        kept.push(net);
    }

    b.net_info.clear();
    if let Some(zero) = b.net_info.net_by_code_mut(0) {
        zero.uuid = kicad_core::kiid::Kiid::nil();
    }
    for net in kept {
        b.net_info.append_net(net);
    }

    for_each_net_ref(b, |code| {
        *code = map.get(code).copied().unwrap_or(0);
    });
}

/// Teardrop zones are saved without `(uuid ...)` (and without `(name ...)`),
/// so the C++ mints a fresh random KIID for them on every load — making the
/// zone *save order* (uuid tie-break) genuinely nondeterministic per load,
/// in C++ too. For the byte-fixpoint check the uuids are pinned right after
/// each parse to tiny sequential uuids in *parse order*: within a sort-tie
/// group the relative parse order is preserved, so once the writer has
/// ordered them the order is reproduced on every subsequent cycle.
pub fn pin_nonserialized_zone_uuids(b: &mut Board) {
    let mut counter = 0u64;
    let mut pin = |z: &mut kicad_pcb::zone::Zone| {
        if !z.is_teardrop_area() {
            return;
        }
        let uuid = format!("00000000-0000-4000-8000-{counter:012x}");
        counter += 1;
        z.item.uuid = kicad_core::kiid::Kiid::from_string(&uuid);
    };

    for z in &mut b.zones {
        pin(z);
    }
    for fp in &mut b.footprints {
        for z in &mut fp.zones {
            pin(z);
        }
    }
}

/// `(layers ...)` table canonicalization, mirroring what one save/load cycle
/// does to the rows (C++ identical):
///
/// - only enabled layers are written; disabled rows revert to the `BOARD()`
///   constructor defaults on reload;
/// - the canonical token (`LSET::Name`) becomes the row name; the *display*
///   name (`BOARD::GetLayerName` = user name, else the standard/translated
///   name e.g. "F.Silkscreen") is written as the user name whenever it
///   differs from the canonical token — so even boards saved without user
///   names gain them on resave;
/// - the type qualifier is written as "user" for non-copper rows (except
///   front/back-typed `User_*` layers), which parses back to `LT_UNDEFINED`;
/// - per-row `hide` visibility is no longer serialized.
pub fn normalize_layers(b: &mut Board) {
    use kicad_pcb::board::standard_layer_name;
    use kicad_pcb::layer_ids::LayerType;

    let enabled = b.enabled_layers();
    let ids: Vec<PcbLayerId> = b.layers.keys().copied().collect();

    for id in ids {
        let canonical = Lset::name(id);
        let display = b.layer_name(id);
        let lt = b.layer_type(id);

        let layer = b.layers.get_mut(&id).unwrap();

        if !enabled.test(id) {
            // Not serialized: reload leaves the constructor defaults.
            let default_type = if id.is_copper() {
                LayerType::Signal
            } else if (id as i32) >= (PcbLayerId::User1 as i32) && (id as i32 & 1) == 1 {
                LayerType::Aux
            } else {
                LayerType::Undefined
            };
            layer.name = standard_layer_name(id);
            layer.user_name = String::new();
            layer.layer_type = default_type;
            layer.visible = true;
            continue;
        }

        let written_type = if id.is_copper() {
            lt.show_type()
        } else {
            let user_layer = (id as i32) >= (PcbLayerId::User1 as i32);
            if user_layer && (id.is_copper() || matches!(lt, LayerType::Front | LayerType::Back)) {
                lt.show_type()
            } else {
                "user"
            }
        };

        layer.name = canonical.clone();
        layer.user_name = if display == canonical { String::new() } else { display };
        layer.layer_type = LayerType::parse_type(written_type);
        layer.visible = true;
    }
}

/// Reset the load-only metadata a resave legitimately changes, so that
/// `parse(save(parse(F)))` can be compared with `parse(F)` for deep
/// equality. Every excluded field records *how the file was read*, not
/// board data:
///
/// - `file_format_version_at_load` (board and per-footprint): a resave is
///   always stamped `SEXPR_BOARD_FILE_VERSION`.
/// - `generator`: the resave writes "pcbnew" regardless of the original tag.
/// - `file_name`: the path handed to the parser.
/// - `legacy_*` flags / `legacy_visible_layers`: set by the parser only for
///   pre-2009x files; the resave is a current-format file.
///
/// Additionally, the save path itself canonicalizes container order (the
/// C++ writer iterates `std::set`s with the `cmp_*` comparators) and a few
/// other things; the same canonicalization is applied here through the
/// writer's own (public) comparator module so the *data* can be compared:
///
/// - footprints / drawings / tracks / zones / groups / generators are
///   sorted with the writer's save order; duplicate board drawings are
///   dropped (`BOARD::cmp_drawings` has no tie-break, so the C++ `std::set`
///   silently drops later duplicates);
/// - group member lists are written sorted by UUID string, and groups with
///   no members are not written at all;
/// - footprint embedded files are consolidated into the board-level
///   `(embedded_files)` section (first name wins), which is written sorted
///   by file name.
pub fn normalize_board(b: &mut Board) {
    b.file_format_version_at_load = SEXPR_BOARD_FILE_VERSION;
    b.generator = String::new();
    b.file_name = String::new();
    b.legacy_design_settings_loaded = false;
    b.legacy_copper_edge_clearance_loaded = false;
    b.legacy_netclasses_loaded = false;
    b.legacy_visible_layers = {
        let mut l = Lset::new();
        l.set(PcbLayerId::Rescue);
        l
    };
    b.legacy_teardrops = false;

    // Parse-only legacy plot option (`viasonmask`), never re-serialized.
    b.design_settings.plot_options.legacy_plot_via_on_mask_layer = None;

    // Legacy vias with UNDEFINED_DRILL_DIAMETER (-1, "use the netclass
    // drill"): the writer resolves them through `PCB_VIA::GetDrillValue`'s
    // legacy-netclass fallback, so a reload stores the concrete value
    // (C++ identical). Must run before the legacy netclass data is cleared
    // below.
    {
        use kicad_pcb::board::TrackItem;
        const DEFAULT_VIA_DRILL: i32 = 300_000; // 0.3 mm

        let bds = &b.design_settings;
        let patterns = bds.legacy_netclass_patterns.clone();
        let classes = bds.legacy_netclasses.clone();
        let default_drill = bds.legacy_default_netclass.via_drill;
        let net_name = |code: i32, b: &Board| -> String {
            b.net_info.net_by_code(code).map(|n| n.net_name.clone()).unwrap_or_default()
        };

        let names: Vec<Option<String>> = b
            .tracks
            .iter()
            .map(|t| match t {
                TrackItem::Via(v)
                    if v.padstack.drill.size.x == kicad_pcb::pcb_track::UNDEFINED_DRILL_DIAMETER =>
                {
                    Some(net_name(v.track.connected.net_code, b))
                }
                _ => None,
            })
            .collect();

        for (t, name) in b.tracks.iter_mut().zip(names) {
            let (TrackItem::Via(v), Some(name)) = (t, name) else {
                continue;
            };
            let class_drill = patterns
                .iter()
                .find(|(_, net)| *net == name)
                .and_then(|(class, _)| classes.iter().find(|nc| nc.name == *class))
                .and_then(|nc| nc.via_drill);
            let drill = class_drill.or(default_drill).unwrap_or(DEFAULT_VIA_DRILL);
            v.padstack.drill.size = kicad_math::vector2d::Vector2I::new(drill, drill);
        }
    }

    // Legacy `(setup)` data (user track/via/diff-pair lists, embedded
    // netclasses, DRC minimums / `rules.*`, layer-class text defaults,
    // dimension defaults, max_error) now lives in the project file; parsed
    // for old boards, never re-serialized — a reload reverts to the
    // BOARD_DESIGN_SETTINGS constructor defaults.
    {
        let def = kicad_pcb::board_design_settings::BoardDesignSettings::default();
        let bds = &mut b.design_settings;
        bds.track_width_list.clear();
        bds.vias_dimensions_list.clear();
        bds.diff_pair_dimensions_list.clear();
        bds.legacy_netclasses.clear();
        bds.legacy_netclass_patterns.clear();
        bds.legacy_default_netclass = def.legacy_default_netclass.clone();
        bds.min_clearance = def.min_clearance;
        bds.min_groove_width = def.min_groove_width;
        bds.min_conn = def.min_conn;
        bds.track_min_width = def.track_min_width;
        bds.vias_min_annular_width = def.vias_min_annular_width;
        bds.vias_min_size = def.vias_min_size;
        bds.min_through_drill = def.min_through_drill;
        bds.micro_vias_min_size = def.micro_vias_min_size;
        bds.micro_vias_min_drill = def.micro_vias_min_drill;
        bds.copper_edge_clearance = def.copper_edge_clearance;
        bds.hole_to_hole_min = def.hole_to_hole_min;
        bds.max_error = def.max_error;
        bds.line_thickness = def.line_thickness;
        bds.text_size = def.text_size;
        bds.text_thickness = def.text_thickness;
        bds.text_italic = def.text_italic;
        bds.text_upright = def.text_upright;
        bds.dimension_units_mode = def.dimension_units_mode;
        bds.dimension_precision = def.dimension_precision;
        // Default zone settings: only `(zone_defaults (property ...))` is
        // serialized, and C++ master writes it from m_ZoneLayerProperties
        // while the parser loads into m_defaultZoneSettings.m_LayerProperties
        // — i.e. zone defaults do not survive a C++ save/load cycle at all
        // (mirrored bug-for-bug); the rest (legacy zone_clearance etc.) is
        // parse-only legacy data.
        bds.default_zone_settings = def.default_zone_settings.clone();
        bds.zone_layer_properties.clear();
    }

    // Enabled-layer emulation: only the layers actually written to the
    // `(layers ...)` table survive a save/load cycle (Rescue and the
    // undefined raw ids the BOARD ctor enables are silently dropped, as in
    // C++); the parser then re-applies SetEnabledLayers' mandatory-layer
    // forcing.
    {
        let enabled = b.enabled_layers();
        let mut written = Lset::new();
        for id in enabled.cu_stack() {
            written.set(id);
        }
        for id in enabled.tech_and_user_ui_order() {
            written.set(id);
        }
        b.design_settings.set_enabled_layers(written);
    }

    // One save/load cycle is not idempotent on the user-name column (an
    // empty user name becomes the standard display name); apply the
    // emulation twice to reach the fixpoint both sides converge to.
    normalize_layers(b);
    normalize_layers(b);

    // The parser synthesizes the default stackup at the end of `(setup)`
    // when no `(stackup)` is present; a board parsed from a file *without*
    // a setup section gains it on the first resave (the resave always
    // emits one).
    if !b.design_settings.has_stackup {
        let copper_count = b.copper_layer_count();
        let enabled = b.enabled_layers();
        let thickness = b.design_settings.board_thickness;
        let bds = &mut b.design_settings;
        bds.stackup.list.clear();
        bds.stackup
            .build_default_stackup_list(Some((enabled, copper_count, thickness)), copper_count);
    }

    // Net codes must be canonical before sorting (cmp_tracks sorts by code)
    // and drawings before sorting (the comparators read arc centers).
    canonicalize_nets(b);
    for d in &mut b.drawings {
        normalize_board_drawing(d);
    }

    apply_writer_order_board(b);

    let cu_board_mask = Lset::all_cu_mask(b.copper_layer_count());
    let enabled_for_pads = b.enabled_layers();

    for fp in &mut b.footprints {
        fp.file_format_version_at_load = 0;
        // Legacy `(tedit ...)` token: parsed from pre-20211123 files, no
        // longer serialized by the C++ writer.
        fp.last_edit_time = 0;
        apply_writer_order_footprint(fp, enabled_for_pads, cu_board_mask);
        normalize_pads(fp, cu_board_mask, Some(enabled_for_pads));
        clear_footprint_ends_swapped(fp);
    }

    // Teardrop zones: uuid and name are never serialized (the uuid is
    // random per load); the writer order tie-breaks on uuid, so re-sort by
    // content for a stable comparison order.
    for z in &mut b.zones {
        normalize_zone(z, enabled_for_pads, cu_board_mask);
    }
    b.zones.sort_by_cached_key(|z| format!("{z:?}"));

    let board_enabled = b.enabled_layers();
    let copper_count = b.copper_layer_count();

    for t in &mut b.tracks {
        if let kicad_pcb::board::TrackItem::Via(via) = t {
            for props in via.padstack.copper_props.values_mut() {
                for shape in &mut props.custom_shapes {
                    shape.item.uuid = kicad_core::kiid::Kiid::nil();
                    canonicalize_shape(&mut shape.shape);
                }
            }

            // Same `(zone_layer_connections)` write/read emulation as for
            // pads (see normalize_pads), with the via's copper span as the
            // FORCE_NO_CONNECTION base.
            use kicad_pcb::padstack::UnconnectedLayerMode;
            use kicad_pcb::pcb_track::ZoneLayerOverride;

            if via.padstack.unconnected_layer_mode != UnconnectedLayerMode::KeepAll {
                let flashed: Vec<PcbLayerId> = board_enabled
                    .cu_stack()
                    .into_iter()
                    .filter(|l| {
                        via.zone_layer_overrides.get(l) == Some(&ZoneLayerOverride::ForceFlashed)
                    })
                    .collect();

                via.zone_layer_overrides.clear();
                let base = kicad_pcb::pcb_io_kicad_sexpr_parser::tracks::via_copper_layer_set(
                    via,
                    copper_count,
                ) & Lset::all_cu();
                for layer in base.iter() {
                    via.zone_layer_overrides
                        .insert(layer, ZoneLayerOverride::ForceNoZoneConnection);
                }
                for layer in flashed {
                    via.zone_layer_overrides.insert(layer, ZoneLayerOverride::ForceFlashed);
                }
            } else {
                via.zone_layer_overrides.clear();
            }
        }
    }

    // Embedded-file consolidation (board files carry the data once, at
    // board level; the per-footprint sections are name+type references).
    let mut files = std::mem::take(&mut b.embedded_files.files);
    for fp in &mut b.footprints {
        for f in fp_embedded_take(fp) {
            if !files.iter().any(|x| x.name == f.name) {
                files.push(f);
            }
        }
    }
    files.sort_by(|a, b| a.name.cmp(&b.name));
    b.embedded_files.files = files;
}

fn fp_embedded_take(fp: &mut Footprint) -> Vec<kicad_eda::embedded_files::EmbeddedFile> {
    std::mem::take(&mut fp.embedded_files.files)
}

/// Teardrop-zone load-only state: uuid and name are not serialized for
/// teardrop areas (`format(ZONE)` skips both). `min_island_area` is only
/// serialized when `island_removal_mode == AREA`; for other modes a reload
/// gets the `ZONE_SETTINGS` ctor default of 10 mm² (C++ identical).
/// `enabled` is the board's enabled-layer set (all bits for the library
/// path, where the writer has no board to intersect with).
fn normalize_zone(z: &mut kicad_pcb::zone::Zone, enabled: Lset, cu_board_mask: Lset) {
    if z.is_teardrop_area() {
        z.item.uuid = kicad_core::kiid::Kiid::nil();
        z.zone_name.clear();
    }
    if z.island_removal_mode != kicad_pcb::zone_settings::IslandRemovalMode::Area {
        z.min_island_area = 10_000_000_000_000;
    }

    // `format(ZONE)` intersects the layer set with the enabled layers and,
    // for single-layer zones / non-copper zones, goes through the
    // wildcard (non-enumerated) spelling; emulate one write/read cycle
    // (C++ identical).
    let inter = z.layer_set & enabled;
    z.layer_set = if inter.count() > 1 {
        if z.is_on_copper_layer() {
            inter // enumerated layer-by-layer
        } else {
            let cu_all = Lset::all_cu();
            let fr_bk = Lset::from_layers(&[PcbLayerId::BCu, PcbLayerId::FCu]);
            let mut rest = inter;
            let mut out = Lset::new();
            if (inter & cu_board_mask) == cu_board_mask {
                out |= cu_all;
                rest &= !cu_all;
            } else if (inter & cu_board_mask) == fr_bk {
                // zones spell this "F&B.Cu", which re-expands to F+B only
                out |= fr_bk;
                rest &= !fr_bk;
            }
            out | rest
        }
    } else {
        // Single layer: GetFirstLayer() of the *unintersected* set.
        let first = z
            .layer_set
            .ui_order()
            .first()
            .copied()
            .or_else(|| z.layer_set.iter().next())
            .unwrap_or(PcbLayerId::UndefinedLayer);
        Lset::from_layers(&[first])
    };
}

/// Embedded `PCB_TEXT`s of dimensions and barcodes have their own
/// `EDA_ITEM::m_Uuid` in the model, but only the parent's uuid is
/// serialized; the inner one is random per load. Shapes get the arc/cache
/// canonicalization.
fn normalize_board_drawing(d: &mut kicad_pcb::board::BoardDrawingItem) {
    use kicad_pcb::board::BoardDrawingItem as D;
    let nil = kicad_core::kiid::Kiid::nil();
    match d {
        D::Shape(s) => canonicalize_shape(&mut s.shape),
        D::DimAligned(x) => x.dim.text.item.uuid = nil,
        D::DimOrthogonal(x) => x.aligned.dim.text.item.uuid = nil,
        D::DimRadial(x) => x.dim.text.item.uuid = nil,
        D::DimLeader(x) => x.dim.text.item.uuid = nil,
        D::DimCenter(x) => x.dim.text.item.uuid = nil,
        D::Barcode(x) => x.text.item.uuid = nil,
        _ => {}
    }
}

fn normalize_fp_drawing(d: &mut kicad_pcb::footprint::FootprintGraphicItem) {
    use kicad_pcb::footprint::FootprintGraphicItem as D;
    let nil = kicad_core::kiid::Kiid::nil();
    match d {
        D::Shape(s) => canonicalize_shape(&mut s.shape),
        D::DimAligned(x) => x.dim.text.item.uuid = nil,
        D::DimOrthogonal(x) => x.aligned.dim.text.item.uuid = nil,
        D::DimRadial(x) => x.dim.text.item.uuid = nil,
        D::DimLeader(x) => x.dim.text.item.uuid = nil,
        D::DimCenter(x) => x.dim.text.item.uuid = nil,
        D::Barcode(x) => x.text.item.uuid = nil,
        _ => {}
    }
}

/// Reorder a board's containers exactly as the writer serializes them.
pub fn apply_writer_order_board(b: &mut Board) {
    use kicad_pcb::board::{BoardDrawingItem, TrackItem};
    use kicad_pcb::pcb_io_kicad_sexpr::cmp;
    use kicad_pcb::pcb_generator::PcbGenerator;
    use kicad_pcb::pcb_group::PcbGroup;
    use kicad_pcb::zone::Zone;

    let fps: Vec<Footprint> = cmp::sorted_footprints(b).into_iter().cloned().collect();
    b.footprints = fps;

    let drawings: Vec<BoardDrawingItem> = {
        let split = cmp::sorted_board_drawings(b);
        split
            .drawings
            .into_iter()
            .cloned()
            .chain(split.points.into_iter().map(|p| BoardDrawingItem::Point(p.clone())))
            .collect()
    };
    b.drawings = drawings;

    let tracks: Vec<TrackItem> = cmp::sorted_tracks(b).into_iter().cloned().collect();
    b.tracks = tracks;

    let zones: Vec<Zone> = cmp::sorted_board_zones(&b.zones).into_iter().cloned().collect();
    b.zones = zones;

    let index = cmp::board_layer_set_index(b);

    let mut groups: Vec<PcbGroup> =
        cmp::sorted_groups_with_index(&b.groups, &index).into_iter().cloned().collect();
    groups.retain(|g| !g.members.is_empty());
    for g in &mut groups {
        g.members.sort_by_key(|m| m.as_string());
    }
    b.groups = groups;

    let mut generators: Vec<PcbGenerator> = b.generators.clone();
    generators.sort_by(|a, b| {
        let sa = cmp::group_layer_set(&a.group, &index);
        let sb = cmp::group_layer_set(&b.group, &index);
        let ka: Vec<i32> = sa.iter().map(|l| l as i32).collect();
        let kb: Vec<i32> = sb.iter().map(|l| l as i32).collect();
        ka.cmp(&kb).then_with(|| a.group.item.uuid.cmp(&b.group.item.uuid))
    });
    b.generators = generators;
}

/// The copper-layer set a pad's `(layers ...)` list parses back to after a
/// save, mirroring `PCB_IO_KICAD_SEXPR::formatLayers` (non-zone, non
/// enumerated path) + the parser's wildcard expansion. Notably a pad on
/// exactly F.Cu+B.Cu is written as `"*.Cu"` (the `F&B.Cu` spelling is
/// zone-only in the C++ writer) and re-expands to *all 32* copper layers —
/// C++ behaves identically, so this is save-induced data change, not a
/// porting deviation.
pub fn pad_layers_after_resave(ls: Lset, cu_board_mask: Lset) -> Lset {
    let cu_all = Lset::all_cu();
    let fr_bk = Lset::from_layers(&[PcbLayerId::BCu, PcbLayerId::FCu]);

    let mut rest = ls;
    let mut out = Lset::new();

    if (ls & cu_board_mask) == cu_board_mask {
        // "*.Cu" written; *all* copper bits cleared (extra internal copper
        // layers beyond the board mask are silently dropped — also C++).
        out |= cu_all;
        rest &= !cu_all;
    } else if (ls & cu_board_mask) == fr_bk {
        // "*.Cu" written for pads (see above); only F/B cleared.
        out |= cu_all;
        rest &= !fr_bk;
    }

    // Non-copper wildcard pairs and individual layer names re-expand to the
    // identical bits.
    out | rest
}

/// Clear pad state that cannot round-trip through the file format:
/// custom-shape primitive uuids (no `(uuid ...)` token exists for them; the
/// C++ KIID is freshly random on every load), primitive arc `ends_swapped`
/// (load-derived), and the wildcard copper-layer collapse described at
/// [`pad_layers_after_resave`].
/// `board_enabled` is `Some(enabled layer set)` in board context, `None`
/// for the library save path (which omits `(zone_layer_connections)`
/// entirely — `m_board` is null there).
pub fn normalize_pads(fp: &mut Footprint, cu_board_mask: Lset, board_enabled: Option<Lset>) {
    use kicad_pcb::padstack::UnconnectedLayerMode;
    use kicad_pcb::pcb_track::ZoneLayerOverride;

    for pad in &mut fp.pads {
        pad.padstack.layer_set = pad_layers_after_resave(pad.padstack.layer_set, cu_board_mask);

        // `(zone_layer_connections)` is written whenever unused-layer
        // removal is on (board context only); the parser re-expands it to
        // FORCE_NO_CONNECTION over the pad's copper layers + FORCE_FLASHED
        // for the listed ones. C++ identical — emulate one write/read.
        match board_enabled {
            Some(enabled)
                if pad.padstack.unconnected_layer_mode != UnconnectedLayerMode::KeepAll =>
            {
                let flashed: Vec<PcbLayerId> = enabled
                    .cu_stack()
                    .into_iter()
                    .filter(|l| {
                        pad.zone_layer_overrides.get(l) == Some(&ZoneLayerOverride::ForceFlashed)
                    })
                    .collect();

                pad.zone_layer_overrides.clear();
                for layer in (pad.padstack.layer_set & Lset::all_cu()).iter() {
                    pad.zone_layer_overrides
                        .insert(layer, ZoneLayerOverride::ForceNoZoneConnection);
                }
                for layer in flashed {
                    pad.zone_layer_overrides.insert(layer, ZoneLayerOverride::ForceFlashed);
                }
            }
            _ => pad.zone_layer_overrides.clear(),
        }

        for props in pad.padstack.copper_props.values_mut() {
            for shape in &mut props.custom_shapes {
                shape.item.uuid = kicad_core::kiid::Kiid::nil();
                canonicalize_shape(&mut shape.shape);
                // Proxy items (gr_bbox / number boxes) never serialize a
                // width; a reload gets the 0.1 mm PCB_SHAPE ctor default.
                if shape.shape.proxy_item {
                    shape.shape.stroke.width = 100_000;
                }
            }
        }
    }
}

/// Canonicalize an arc to its post-resave state: the writer emits
/// `(start … ) (mid GetArcMid()) (end …)` and the parser rebuilds the
/// center/caches with `SetArcGeometry`. Legacy `(angle …)`-format arcs (and
/// arcs whose mid cache is stale) re-derive a center that may be off by
/// 1 nm — C++ behaves identically on resave, so equality is taken modulo
/// this transform (applied to both sides; idempotent on the reparsed side).
/// `m_endsSwapped` is similarly load-derived and never serialized.
pub fn canonicalize_shape(s: &mut kicad_eda::eda_shape::EdaShape) {
    if s.shape == kicad_eda::eda_shape::ShapeT::Arc {
        let (start, mid, end) = (s.start, s.get_arc_mid(), s.end);
        s.set_arc_geometry(start, mid, end);
    }
    s.ends_swapped = false;
}

pub fn clear_footprint_ends_swapped(fp: &mut Footprint) {
    use kicad_pcb::footprint::FootprintGraphicItem;
    for d in &mut fp.drawings {
        if let FootprintGraphicItem::Shape(s) = d {
            canonicalize_shape(&mut s.shape);
        }
    }

    // 3D model transforms are serialized with `FormatDouble2Str` (%.10g for
    // normal-magnitude values), so doubles with more than 10 significant
    // digits (legacy scale conversions) lose precision on every C++ save
    // too; push both sides through the same formatter.
    for m in &mut fp.models_3d {
        let g10 = |v: &mut f64| {
            *v = kicad_sexpr::format_double_2_str(*v).parse().unwrap_or(*v);
        };
        g10(&mut m.offset.x);
        g10(&mut m.offset.y);
        g10(&mut m.offset.z);
        g10(&mut m.scale.x);
        g10(&mut m.scale.y);
        g10(&mut m.scale.z);
        g10(&mut m.rotation.x);
        g10(&mut m.rotation.y);
        g10(&mut m.rotation.z);
    }
}

/// Reorder a footprint's children exactly as the writer serializes them.
/// `enabled`/`cu_board_mask` parameterize the zone layer emulation (all
/// bits / all coppers in the board-less library path).
pub fn apply_writer_order_footprint(fp: &mut Footprint, enabled: Lset, cu_board_mask: Lset) {
    use kicad_pcb::footprint::FootprintGraphicItem;
    use kicad_pcb::pad::Pad;
    use kicad_pcb::pcb_io_kicad_sexpr::cmp;
    use kicad_pcb::pcb_group::PcbGroup;
    use kicad_pcb::zone::Zone;

    let pads: Vec<Pad> = cmp::sorted_pads(fp).into_iter().cloned().collect();
    fp.pads = pads;

    // Canonicalize before sorting: the drawing comparators read arc centers.
    for d in &mut fp.drawings {
        normalize_fp_drawing(d);
    }

    let drawings: Vec<FootprintGraphicItem> = {
        let split = cmp::sorted_fp_drawings(fp);
        split
            .drawings
            .into_iter()
            .cloned()
            .chain(split.points.into_iter().map(|p| FootprintGraphicItem::Point(p.clone())))
            .collect()
    };
    fp.drawings = drawings;

    let mut zones: Vec<Zone> = cmp::sorted_fp_zones(&fp.zones).into_iter().cloned().collect();
    for z in &mut zones {
        normalize_zone(z, enabled, cu_board_mask);
    }
    zones.sort_by_cached_key(|z| format!("{z:?}"));
    fp.zones = zones;

    let index = cmp::footprint_layer_set_index(fp);
    let mut groups: Vec<PcbGroup> =
        cmp::sorted_groups_with_index(&fp.groups, &index).into_iter().cloned().collect();
    groups.retain(|g| !g.members.is_empty());
    for g in &mut groups {
        g.members.sort_by_key(|m| m.as_string());
    }
    fp.groups = groups;
}

/// Library-footprint counterpart of [`normalize_board`]. `FP_CACHE::Save`
/// writes with `CTL_FOR_LIBRARY`, which by design drops fields that are
/// meaningless in a library:
///
/// - `file_format_version_at_load`: resave stamp, as for boards.
/// - the footprint's own `uuid` (`CTL_OMIT_UUIDS`): never stored in a
///   `.kicad_mod`; the parser mints a fresh random KIID per load.
/// - `pos` / `orientation` (`CTL_OMIT_AT`).
/// - `path` / `sheetname` / `sheetfile` (`CTL_OMIT_PATH`).
/// - pad/shape/zone net codes (`CTL_OMIT_PAD_NETS`): nets are board data.
pub fn normalize_footprint_lib(f: &mut Footprint) {
    use kicad_pcb::footprint::FootprintGraphicItem;

    // Library footprints have no board: no enabled-layer intersection,
    // `MAX_CU_LAYERS` copper mask, no zone_layer_connections.
    apply_writer_order_footprint(f, Lset::all_layers_mask(), Lset::all_cu());
    normalize_pads(f, Lset::all_cu(), None);
    clear_footprint_ends_swapped(f);

    f.file_format_version_at_load = 0;
    // Legacy `(tedit ...)`: parsed, never re-serialized.
    f.last_edit_time = 0;
    f.item.uuid = kicad_core::kiid::Kiid::nil();
    f.pos = kicad_math::vector2d::Vector2I::new(0, 0);
    f.orientation = kicad_math::eda_angle::EdaAngle::default();
    f.path = Default::default();
    f.sheetname = String::new();
    f.sheetfile = String::new();

    for pad in &mut f.pads {
        pad.connected.net_code = kicad_pcb::netinfo::UNCONNECTED;
    }
    for zone in &mut f.zones {
        zone.connected.net_code = kicad_pcb::netinfo::UNCONNECTED;
    }
    for d in &mut f.drawings {
        if let FootprintGraphicItem::Shape(s) = d {
            s.connected.net_code = kicad_pcb::netinfo::UNCONNECTED;
        }
    }
}

// -------------------------------------------------------------------------
// Deep model diff (Debug-derived structural equality with localization)
// -------------------------------------------------------------------------

/// Compare two values through their derived `Debug` representation —
/// structural deep equality over every field — and, on mismatch, localize
/// the first differing pretty-printed line.
pub fn diff_named<T: Debug>(name: &str, a: &T, b: &T) -> Option<String> {
    let da = format!("{a:?}");
    let db = format!("{b:?}");
    if da == db {
        return None;
    }

    let pa = format!("{a:#?}");
    let pb = format!("{b:#?}");
    let la: Vec<&str> = pa.lines().collect();
    let lb: Vec<&str> = pb.lines().collect();
    let mut k = 0usize;
    while k < la.len() && k < lb.len() && la[k] == lb[k] {
        k += 1;
    }
    let ctx = &la[k.saturating_sub(6)..k];
    Some(format!(
        "{name}: first differing line:\n  context:\n{}\n  original: {}\n  resaved:  {}",
        ctx.iter().map(|l| format!("    {l}")).collect::<Vec<_>>().join("\n"),
        la.get(k).unwrap_or(&"<end>"),
        lb.get(k).unwrap_or(&"<end>")
    ))
}

pub fn diff_slice<T: Debug>(name: &str, a: &[T], b: &[T]) -> Option<String> {
    if a.len() != b.len() {
        return Some(format!("{name}: length {} vs {}", a.len(), b.len()));
    }
    for (i, (x, y)) in a.iter().zip(b.iter()).enumerate() {
        if let Some(d) = diff_named(&format!("{name}[{i}]"), x, y) {
            return Some(d);
        }
    }
    None
}

/// Debug-representation comparison tolerating ±1 internal unit (1 nm) on
/// integer tokens. Footprint children are serialized in footprint-local
/// coordinates: writing rotates them by -orientation and loading rotates
/// back, each with integer rounding, so children of footprints at
/// non-cardinal angles drift by up to 1 nm per save/load cycle — in C++
/// exactly the same way. Used only as the fallback for such footprints.
pub fn debug_eq_1nm<T: Debug>(a: &T, b: &T) -> bool {
    let da = format!("{a:?}");
    let db = format!("{b:?}");
    if da == db {
        return true;
    }

    // `ShapePolySet` caches a content checksum (`hash:`); 1 nm geometry
    // drift changes it wildly. It is derived state, not file data — scrub.
    let scrub = |s: &str| -> String {
        let mut out = String::with_capacity(s.len());
        let mut rest = s;
        while let Some(idx) = rest.find("hash: ") {
            let after = idx + "hash: ".len();
            out.push_str(&rest[..after]);
            let tail = &rest[after..];
            let n = tail.chars().take_while(|c| c.is_ascii_digit()).count();
            if n > 0 {
                out.push('0');
            }
            rest = &tail[n..];
        }
        out.push_str(rest);
        out
    };
    let da = scrub(&da);
    let db = scrub(&db);
    if da == db {
        return true;
    }

    let split = |s: &str| -> Vec<String> {
        s.split(|c: char| !(c.is_ascii_digit() || c == '-' || c == '.'))
            .map(|t| t.to_string())
            .collect()
    };
    // Compare non-numeric structure first: replace every numeric token
    // with a placeholder and require identical skeletons.
    let skel = |s: &str| -> String {
        let mut out = String::with_capacity(s.len());
        let mut in_num = false;
        for c in s.chars() {
            if c.is_ascii_digit() || c == '-' || c == '.' {
                if !in_num {
                    out.push('#');
                    in_num = true;
                }
            } else {
                in_num = false;
                out.push(c);
            }
        }
        out
    };
    if skel(&da) != skel(&db) {
        return false;
    }

    let ta = split(&da);
    let tb = split(&db);
    if ta.len() != tb.len() {
        return false;
    }
    for (x, y) in ta.iter().zip(tb.iter()) {
        if x == y || x.is_empty() {
            continue;
        }
        match (x.parse::<i64>(), y.parse::<i64>()) {
            (Ok(ix), Ok(iy)) => {
                if (ix - iy).abs() > 1 {
                    return false;
                }
            }
            _ => match (x.parse::<f64>(), y.parse::<f64>()) {
                (Ok(fx), Ok(fy)) => {
                    if (fx - fy).abs() > 1e-9 * fx.abs().max(fy.abs()).max(1.0) {
                        return false;
                    }
                }
                _ => return false,
            },
        }
    }
    true
}

/// Deep model equality between two (already [`normalize_board`]ed) boards.
/// Every `BOARD` field is compared; `net_info` is compared as the
/// code-sorted net list (the writer emits nets sorted by code, and the
/// list's internal free-code counter is allocator state, not file data).
pub fn board_model_diff(a: &Board, b: &Board) -> Option<String> {
    macro_rules! d {
        ($f:ident) => {
            if let Some(x) = diff_named(stringify!($f), &a.$f, &b.$f) {
                return Some(x);
            }
        };
    }
    macro_rules! dv {
        ($f:ident) => {
            if let Some(x) = diff_slice(stringify!($f), &a.$f, &b.$f) {
                return Some(x);
            }
        };
    }

    d!(file_format_version_at_load);
    d!(generator);
    d!(file_name);
    d!(legacy_design_settings_loaded);
    d!(legacy_copper_edge_clearance_loaded);
    d!(legacy_netclasses_loaded);
    d!(legacy_visible_layers);
    d!(legacy_teardrops);
    d!(page_settings);
    d!(title_block);
    d!(layers);
    d!(design_settings);
    d!(properties);
    d!(variants);

    let mut na: Vec<&NetinfoItem> = a.net_info.iter().collect();
    let mut nb: Vec<&NetinfoItem> = b.net_info.iter().collect();
    na.sort_by_key(|n| n.net_code);
    nb.sort_by_key(|n| n.net_code);
    if let Some(x) = diff_slice("net_info", &na, &nb) {
        return Some(x);
    }

    // Footprints at non-cardinal angles legitimately drift by 1 nm per
    // save/load cycle (see debug_eq_1nm); exact equality elsewhere.
    if a.footprints.len() != b.footprints.len() {
        return Some(format!(
            "footprints: length {} vs {}",
            a.footprints.len(),
            b.footprints.len()
        ));
    }
    for (i, (x, y)) in a.footprints.iter().zip(b.footprints.iter()).enumerate() {
        let deg = x.orientation.as_degrees();
        let cardinal = (deg % 90.0).abs() < 1e-9;
        if cardinal {
            if let Some(d) = diff_named(&format!("footprints[{i}]"), x, y) {
                return Some(d);
            }
        } else if !debug_eq_1nm(x, y) {
            return Some(
                diff_named(&format!("footprints[{i}] (1nm-tolerant)"), x, y)
                    .unwrap_or_else(|| format!("footprints[{i}]: tolerant compare failed")),
            );
        }
    }

    dv!(tracks);
    dv!(zones);
    dv!(drawings);
    dv!(groups);
    dv!(generators);
    d!(markers);
    d!(embedded_files);
    d!(outlines_chaining_epsilon);

    None
}
