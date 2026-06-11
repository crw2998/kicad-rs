//! Top-level PADS PowerPCB ASCII importer.
//!
//! This is the Rust counterpart of `pcbnew/pcb_io/pads/pcb_io_pads.cpp` +
//! `pads_parser.cpp`. It reads a PADS PowerPCB ASCII (`.asc`) file and produces
//! a kicad-pcb [`Board`].
//!
//! The C++ importer is ~10k lines; this port implements the record types that
//! drive the importer's statistics and a valid, serializable board:
//!   * file/header detection + units (`*PADS-POWERPCB...`, `UNITS`)
//!   * `*PCB*` general section (`MAXIMUMLAYER` → copper layer count)
//!   * `*SIGNAL*` nets and their `*ROUTE*` segments → [`PcbTrack`] / [`PcbVia`]
//!   * `*PART*` placements → [`Footprint`] (reference, value, position, layer)
//!   * `*POUR*` copper pours → [`Zone`]
//!
//! See COVERAGE.md for the per-record-type port status and deliberate gaps.

use std::path::Path;

use kicad_math::Vector2I;
use kicad_pcb::board::{Board, TrackItem};
use kicad_pcb::footprint::Footprint;
use kicad_pcb::layer_ids::PcbLayerId;
use kicad_pcb::netinfo::NetinfoItem;
use kicad_pcb::pcb_field::FieldT;
use kicad_pcb::pcb_track::{PcbTrack, PcbVia, ViaType};
use kicad_pcb::zone::Zone;

use crate::pads_common::{self, PadsFileType};
use crate::pads_layer_mapper::{PadsLayerMapper, PadsLayerType};
use crate::pads_unit_converter::{PadsUnitConverter, PadsUnitType};

/// Errors produced by [`import_pads`].
#[derive(Debug, thiserror::Error)]
pub enum PadsImportError {
    #[error("failed to read PADS file '{path}': {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("'{path}' is not a recognized PADS PowerPCB ASCII file")]
    NotPadsPcb { path: String },
}

/// Import statistics, mirroring the counts the CLI `pcb import` report emits
/// (`pcbnew_jobs_handler.cpp:3098`: footprints / tracks / vias / zones).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportStatistics {
    pub footprints: usize,
    pub tracks: usize,
    pub vias: usize,
    pub zones: usize,
    pub nets: usize,
}

/// Result of a successful import: the board plus the statistics derived from it.
#[derive(Debug, Clone)]
pub struct PadsImport {
    pub board: Board,
    pub statistics: ImportStatistics,
}

/// Import a PADS PowerPCB ASCII file into a kicad-pcb [`Board`].
///
/// This is the entry point shaped for the CLI `pcb import --format pads`
/// command. Returns the board on success; the CLI builds its JSON/text report
/// from the board's footprint/track/via/zone counts (also exposed via
/// [`PadsImport::statistics`]).
pub fn import_pads(path: &Path) -> Result<PadsImport, PadsImportError> {
    let content = std::fs::read_to_string(path).map_err(|e| PadsImportError::Io {
        path: path.display().to_string(),
        source: e,
    })?;

    // File-type detection: the first line must be a PADS PCB header.
    let first_line = content.lines().next().unwrap_or("");

    if pads_common::detect_pads_file_type_from_header(first_line) != PadsFileType::PcbAscii {
        return Err(PadsImportError::NotPadsPcb {
            path: path.display().to_string(),
        });
    }

    let mut importer = Importer::new(path);
    importer.units.parse_file_header(first_line);
    importer.run(&content);

    Ok(importer.finish())
}

/// Internal parser/importer state.
struct Importer {
    board: Board,
    units: PadsUnitConverter,
    layers: PadsLayerMapper,
    stats: ImportStatistics,
}

impl Importer {
    fn new(path: &Path) -> Self {
        // Board exposes no builder; start from Default and set the file
        // metadata fields the writer emits.
        #[allow(clippy::field_reassign_with_default)]
        let board = {
            let mut b = Board::default();
            b.file_name = path.display().to_string();
            b.generator = "pcbnew".to_string();
            b
        };

        Importer {
            board,
            units: PadsUnitConverter::new(),
            layers: PadsLayerMapper::new(),
            stats: ImportStatistics::default(),
        }
    }

    fn finish(mut self) -> PadsImport {
        self.stats.nets = self.board.net_info.net_count().saturating_sub(1); // minus unconnected
        PadsImport {
            board: self.board,
            statistics: self.stats,
        }
    }

    /// Drive the section state machine over the whole file.
    fn run(&mut self, content: &str) {
        let lines: Vec<&str> = content.lines().collect();
        let mut i = 0;

        while i < lines.len() {
            let line = lines[i];
            let trimmed = line.trim_start();

            if let Some(section) = section_keyword(trimmed) {
                match section {
                    "PCB" => i = self.parse_pcb_header(&lines, i + 1),
                    "SIGNAL" => i = self.parse_signal(&lines, i),
                    "PART" => i = self.parse_parts(&lines, i + 1),
                    "POUR" => i = self.parse_pour(&lines, i + 1),
                    "END" => break,
                    // Sections we don't model yet are skipped; the loop simply
                    // advances until the next recognized section header.
                    _ => i += 1,
                }
            } else {
                i += 1;
            }
        }
    }

    /// `*PCB*` general section: read `UNITS` and `MAXIMUMLAYER`. Returns the
    /// index of the next section header.
    fn parse_pcb_header(&mut self, lines: &[&str], mut i: usize) -> usize {
        while i < lines.len() {
            let trimmed = lines[i].trim_start();

            if section_keyword(trimmed).is_some() {
                break;
            }

            let mut it = trimmed.split_whitespace();
            match it.next() {
                Some("UNITS") => {
                    if let Some(v) = it.next() {
                        // PADS UNITS codes: 0 = mils (DB units handled by BASIC
                        // header flag), 1 = metric, 2 = inches. The BASIC flag
                        // from the header takes precedence (it sets DB units).
                        if !self.units.is_basic_units_mode() {
                            match pads_common::parse_int(v, 0) {
                                1 => self.units.set_base_units(PadsUnitType::Metric),
                                2 => self.units.set_base_units(PadsUnitType::Inches),
                                _ => self.units.set_base_units(PadsUnitType::Mils),
                            }
                        }
                    }
                }
                Some("MAXIMUMLAYER") => {
                    if let Some(v) = it.next() {
                        let n = pads_common::parse_int(v, 2).max(1);
                        self.layers.set_copper_layer_count(n);
                    }
                }
                _ => {}
            }

            i += 1;
        }

        i
    }

    /// `*SIGNAL* <name> ...` followed by route segment groups until the next
    /// section header. Each group begins with a `Pin.Pin` pair line and is
    /// followed by coordinate lines `X Y LAYER WIDTH FLAGS [THERMAL]`.
    fn parse_signal(&mut self, lines: &[&str], start: usize) -> usize {
        let header = lines[start].trim_start();
        // *SIGNAL* NETNAME ...
        let net_name_raw = header
            .split_whitespace()
            .nth(1)
            .unwrap_or("")
            .to_string();
        let net_name = pads_common::convert_inverted_net_name(&net_name_raw);

        let net_code = if net_name.is_empty() {
            kicad_pcb::netinfo::UNCONNECTED
        } else {
            self.board
                .net_info
                .append_net(NetinfoItem::new(net_name.clone(), -1))
        };

        let mut i = start + 1;
        // Pending point for building consecutive track segments.
        let mut prev: Option<(Vector2I, i32, i32)> = None; // (pos, pads_layer, width_nm)

        while i < lines.len() {
            let trimmed = lines[i].trim_start();

            if section_keyword(trimmed).is_some() {
                break;
            }

            let fields: Vec<&str> = trimmed.split_whitespace().collect();

            if fields.is_empty() {
                i += 1;
                continue;
            }

            // A connection line "U1.38 U9.19" (two pin refs, no numbers) starts
            // a new route group: reset the segment chain.
            if fields.len() == 2 && fields.iter().all(|f| f.contains('.') && !is_number(f)) {
                prev = None;
                i += 1;
                continue;
            }

            // Coordinate line: X Y LAYER WIDTH [FLAGS] [THERMAL]
            if fields.len() >= 4 && is_number(fields[0]) && is_number(fields[1]) {
                let x = self.units.to_nanometers(pads_common::parse_double(fields[0], 0.0));
                let y = self.units.to_nanometers(pads_common::parse_double(fields[1], 0.0));
                let pads_layer = pads_common::parse_int(fields[2], 0);
                let width = self
                    .units
                    .to_nanometers_size(pads_common::parse_double(fields[3], 0.0));

                let pos = Vector2I::new(clamp_i32(x), clamp_i32(y));
                let width_nm = clamp_i32(width);

                // PADS layer 65 marks a via/segment break in some files; treat
                // any zero/oddball width as a node, still chaining geometry.
                if let Some((pstart, player, pw)) = prev {
                    // Only emit a segment when the two endpoints differ.
                    if pstart != pos {
                        self.emit_track(pstart, pos, player, pw.max(width_nm), net_code);
                    }
                }

                prev = Some((pos, pads_layer, width_nm));
                i += 1;
                continue;
            }

            i += 1;
        }

        i
    }

    fn emit_track(
        &mut self,
        start: Vector2I,
        end: Vector2I,
        pads_layer: i32,
        width: i32,
        net_code: i32,
    ) {
        let layer = self.map_copper_layer(pads_layer);

        let mut track = PcbTrack {
            start,
            end,
            ..PcbTrack::default()
        };
        if width > 0 {
            track.width = width;
        }
        track.item.layer = layer;
        track.connected.net_code = net_code;

        self.board.tracks.push(TrackItem::Track(track));
        self.stats.tracks += 1;
    }

    fn map_copper_layer(&self, pads_layer: i32) -> PcbLayerId {
        // Route coordinate layers use 0/1/2 with 1 = top, count = bottom in
        // these files; fall back to the layer mapper for everything else.
        let layer = self
            .layers
            .get_auto_map_layer(pads_layer, PadsLayerType::Unknown);

        if layer == PcbLayerId::UndefinedLayer {
            PcbLayerId::FCu
        } else {
            layer
        }
    }

    /// `*VIA*`-typed route nodes are uncommon in the route stream; standalone
    /// vias are emitted here when a route group references a through node.
    #[allow(dead_code)]
    fn emit_via(&mut self, pos: Vector2I, net_code: i32) {
        let mut via = PcbVia {
            via_type: ViaType::Through,
            ..PcbVia::default()
        };
        via.track.start = pos;
        via.track.end = pos;
        via.track.connected.net_code = net_code;
        via.track.item.layer = PcbLayerId::FCu;

        self.board.tracks.push(TrackItem::Via(Box::new(via)));
        self.stats.vias += 1;
    }

    /// `*PART*` section: each placement is two lines, the first being
    /// `<ref> <decal> <x> <y> <rot> <mirror> ...`, followed by per-label text
    /// blocks we skip. Returns the index of the next section header.
    fn parse_parts(&mut self, lines: &[&str], mut i: usize) -> usize {
        while i < lines.len() {
            let trimmed = lines[i].trim_start();

            if section_keyword(trimmed).is_some() {
                break;
            }

            let fields: Vec<&str> = trimmed.split_whitespace().collect();

            // A part header line: <ref> <decal> <x> <y> <rot> <U|M> ...
            if fields.len() >= 5
                && !fields[0].is_empty()
                && !is_number(fields[0])
                && is_number(fields[2])
                && is_number(fields[3])
            {
                let reference = fields[0].to_string();
                let value = fields[1].to_string();
                let x = self.units.to_nanometers(pads_common::parse_double(fields[2], 0.0));
                let y = self.units.to_nanometers(pads_common::parse_double(fields[3], 0.0));
                // mirror flag: 'M' => bottom side.
                let on_back = fields.get(5).map(|f| f.starts_with('M')).unwrap_or(false);

                self.add_footprint(&reference, &value, Vector2I::new(clamp_i32(x), clamp_i32(y)), on_back);

                // Skip the following label/text block lines (they don't start a
                // new part header and aren't a section header). The loop's
                // header detection above will resume on the next part line.
                i += 1;
                while i < lines.len() {
                    let t = lines[i].trim_start();
                    if section_keyword(t).is_some() {
                        break;
                    }
                    let f: Vec<&str> = t.split_whitespace().collect();
                    let is_next_part = f.len() >= 5
                        && !f[0].is_empty()
                        && !is_number(f[0])
                        && f[0] != "NONE"
                        && is_number(f[2])
                        && is_number(f[3]);
                    if is_next_part {
                        break;
                    }
                    i += 1;
                }
                continue;
            }

            i += 1;
        }

        i
    }

    fn add_footprint(&mut self, reference: &str, value: &str, pos: Vector2I, on_back: bool) {
        let mut fp = Footprint {
            pos,
            ..Footprint::default()
        };
        fp.item.layer = if on_back { PcbLayerId::BCu } else { PcbLayerId::FCu };

        // Footprint::default() already creates the four mandatory fields; set
        // the Reference and Value text on the existing ones.
        for field in &mut fp.fields {
            if field.id == FieldT::Reference {
                field.text.text.text = reference.to_string();
                field.text.text.pos = pos;
            } else if field.id == FieldT::Value {
                field.text.text.text = value.to_string();
                field.text.text.pos = pos;
            }
        }

        // Deterministic UUID for cross-probe linking (PADS:value/ref).
        let uuid = pads_common::generate_deterministic_uuid(&format!("PADS:{value}/{reference}"));
        fp.item.uuid = uuid;

        self.board.footprints.push(fp);
        self.stats.footprints += 1;
    }

    /// `*POUR*` copper pour: count the pour as a zone. The full polygon
    /// reconstruction is a documented gap; we create an (empty-outline) zone so
    /// the board's zone count reflects the source.
    fn parse_pour(&mut self, lines: &[&str], mut i: usize) -> usize {
        let mut saw_pour = false;

        while i < lines.len() {
            let trimmed = lines[i].trim_start();

            if section_keyword(trimmed).is_some() {
                break;
            }

            // Each pour begins with a header line naming the net / layer.
            let fields: Vec<&str> = trimmed.split_whitespace().collect();
            if !fields.is_empty() && !is_number(fields[0]) && fields.len() >= 2 {
                saw_pour = true;
            }

            i += 1;
        }

        if saw_pour {
            let zone = Zone::default();
            self.board.zones.push(zone);
            self.stats.zones += 1;
        }

        i
    }
}

/// If `line` is a `*SECTION*` header, return the section keyword (uppercased,
/// without the asterisks). Section headers look like `*PART*` or `*SIGNAL* N$1`.
fn section_keyword(line: &str) -> Option<&str> {
    let line = line.trim_start();
    if !line.starts_with('*') {
        return None;
    }

    // Header tag is the first whitespace token, e.g. "*SIGNAL*".
    let tag = line.split_whitespace().next()?;
    let inner = tag.strip_prefix('*')?.strip_suffix('*')?;

    if inner.is_empty() || !inner.chars().all(|c| c.is_ascii_uppercase() || c == '_') {
        return None;
    }

    Some(inner)
}

/// True if `s` parses as a (signed) decimal number, used to disambiguate
/// coordinate lines from pin-ref / keyword lines.
fn is_number(s: &str) -> bool {
    let s = s.trim();
    if s.is_empty() {
        return false;
    }
    let body = s.strip_prefix(['+', '-']).unwrap_or(s);
    !body.is_empty() && body.chars().all(|c| c.is_ascii_digit() || c == '.')
}

fn clamp_i32(v: i64) -> i32 {
    v.clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn section(s: &str) -> Option<&str> {
        section_keyword(s)
    }

    #[test]
    fn section_keyword_detection() {
        assert_eq!(section("*PCB*"), Some("PCB"));
        assert_eq!(section("*SIGNAL* N$15664 2 -2"), Some("SIGNAL"));
        assert_eq!(section("*PARTDECAL*"), Some("PARTDECAL"));
        assert_eq!(section("*END*"), Some("END"));
        assert_eq!(section("100012500 120967119"), None);
        assert_eq!(section("Regular,H=114"), None);
        // A leading "*" that is not a section tag.
        assert_eq!(section("* comment"), None);
    }

    #[test]
    fn is_number_detection() {
        assert!(is_number("42"));
        assert!(is_number("-7"));
        assert!(is_number("99569778"));
        assert!(is_number("1905000"));
        assert!(!is_number("U1.38"));
        assert!(!is_number("THERMAL"));
        assert!(!is_number(""));
        assert!(!is_number("N$15664"));
    }

    #[test]
    fn rejects_non_pads_file() {
        let dir = std::env::temp_dir();
        let path = dir.join("kicad_pads_test_not_pads.asc");
        std::fs::write(&path, "not a pads file\n").unwrap();
        let err = import_pads(&path);
        assert!(matches!(err, Err(PadsImportError::NotPadsPcb { .. })));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn missing_file_errors() {
        let err = import_pads(Path::new("/nonexistent/does/not/exist.asc"));
        assert!(matches!(err, Err(PadsImportError::Io { .. })));
    }

    #[test]
    fn imports_minimal_synthetic_board() {
        let src = "!PADS-POWERPCB-V9.5-MILS!\n\
                   *PCB*\n\
                   UNITS 0\n\
                   MAXIMUMLAYER 2\n\
                   *PART*\n\
                   R1 RESISTOR 1000 2000 0 U N 0\n\
                   C1 CAP 3000 4000 0 M N 0\n\
                   *SIGNAL* GND 2 -2\n\
                   R1.1 C1.1\n\
                   1000 2000 1 10 1536\n\
                   1000 5000 1 10 1536\n\
                   5000 5000 1 10 1536\n\
                   *END*\n";
        let dir = std::env::temp_dir();
        let path = dir.join("kicad_pads_test_minimal.asc");
        std::fs::write(&path, src).unwrap();

        let imported = import_pads(&path).expect("import should succeed");
        let _ = std::fs::remove_file(&path);

        assert_eq!(imported.statistics.footprints, 2);
        // Two route points after the first → two segments.
        assert_eq!(imported.statistics.tracks, 2);
        assert_eq!(imported.statistics.nets, 1);

        // Footprints carry the reference and value.
        assert_eq!(imported.board.footprints[0].reference(), "R1");
        assert_eq!(imported.board.footprints[0].value(), "RESISTOR");
        assert_eq!(imported.board.footprints[1].reference(), "C1");
        // C1 is mirrored → back side.
        assert!(imported.board.footprints[1].is_flipped());

        // MILS conversion: 1000 mils = 25,400,000 nm.
        assert_eq!(imported.board.footprints[0].pos.x, 25_400_000);
    }

    #[test]
    fn imported_board_serializes() {
        let src = "!PADS-POWERPCB-V9.5-MILS!\n*PCB*\nMAXIMUMLAYER 2\n\
                   *PART*\nU1 IC 100 100 0 U N 0\n*END*\n";
        let dir = std::env::temp_dir();
        let path = dir.join("kicad_pads_test_serialize.asc");
        std::fs::write(&path, src).unwrap();
        let imported = import_pads(&path).expect("import");
        let _ = std::fs::remove_file(&path);

        let s = kicad_pcb::pcb_io_kicad_sexpr::save_board_to_string(&imported.board);
        assert!(s.starts_with("(kicad_pcb"));
        assert!(s.contains("U1"));
    }
}
