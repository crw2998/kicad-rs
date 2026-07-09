//! `tsify` data-transfer objects crossing the JS boundary.
//!
//! These are narrow, typed summaries (NOT type-erased `Any` payloads, see
//! `docs/wasm-api-design.md` §3). Coordinate fields are `i32` nanometers — the
//! KiCad model is i32-nm internally, so JS `number` is exact and ergonomic; a
//! genuinely >i32 value would use `bigint` (none cross the boundary in v1).
//!
//! All types derive `Tsify` so wasm-bindgen emits a matching `.d.ts` interface
//! from a single source of truth.

use serde::{Deserialize, Serialize};
use tsify::Tsify;

/// Document type discriminant. Mirrors kiapi `DocumentType` (subset we support).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
#[serde(rename_all = "snake_case")]
pub enum DocType {
    Board,
    Schematic,
}

/// Summary of an open document (kiapi `GetOpenDocuments` / `DocumentSpecifier`).
#[derive(Debug, Clone, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub struct DocInfo {
    pub handle: u32,
    pub doc_type: DocType,
    /// VFS-relative path the document was opened from (empty if from a string).
    pub path: String,
}

/// Item-type filter discriminant for queries. Mirrors kiapi `KiCadObjectType`
/// (board subset for v1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
#[serde(rename_all = "snake_case")]
pub enum ItemType {
    Footprint,
    Pad,
    Track,
    Via,
    Arc,
    Zone,
    Drawing,
    Group,
    Net,
}

/// A lightweight reference to an item within a document (kiapi: an item `Any`
/// reduced to identity + type). Geometry-bearing queries return richer DTOs.
#[derive(Debug, Clone, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub struct ItemRef {
    /// The item's KIID (kiapi `KIID.value`), if it carries one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kiid: Option<String>,
    pub item_type: ItemType,
    /// Net code, when the item belongs to a net.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub net: Option<i32>,
}

/// A net summary (kiapi `GetNets` / `Net`).
#[derive(Debug, Clone, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub struct NetInfo {
    pub code: i32,
    pub name: String,
}

/// A 2D point in nanometers (kiapi `Vector2`).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub struct PointNm {
    pub x_nm: i32,
    pub y_nm: i32,
}

/// An axis-aligned bounding box in nanometers (kiapi `Box2`).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub struct BoundingBox {
    pub x_nm: i32,
    pub y_nm: i32,
    pub w_nm: i32,
    pub h_nm: i32,
}

/// Bounding-box mode (kiapi `BoundingBoxMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
#[serde(rename_all = "snake_case")]
pub enum BBoxMode {
    ItemOnly,
    ItemAndChildText,
}

/// Severity of a rule-check violation (kiapi `RuleSeverity`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
    Ignore,
    Exclusion,
}

/// One DRC/ERC violation (kiapi `RuleCheckerMarker`).
#[derive(Debug, Clone, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub struct Violation {
    /// Stable rule code (e.g. `clearance`, `unconnected_items`).
    pub code: String,
    pub severity: Severity,
    pub message: String,
    /// Position of the marker, when one applies.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<PointNm>,
    /// KIIDs of the affected items.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<String>,
}

/// Result of a DRC run.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub struct DrcReport {
    pub violations: Vec<Violation>,
    pub unconnected: Vec<Violation>,
    pub parity: Vec<Violation>,
}

/// Result of an ERC run.
#[derive(Debug, Clone, Default, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub struct ErcReport {
    pub violations: Vec<Violation>,
}

/// One produced output file (plot/fab/netlist), with its bytes (kiapi job
/// outputs are written to disk; here we hand the bytes back for the JS side to
/// stage into the VFS or download).
#[derive(Debug, Clone, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub struct OutputFile {
    /// Suggested file name (no directory).
    pub file_name: String,
    /// File contents.
    #[tsify(type = "Uint8Array")]
    #[serde(with = "serde_bytes")]
    pub bytes: Vec<u8>,
}

/// A rendered canvas frame from the view module: straight-alpha RGBA8,
/// row-major, `width*height*4` bytes (M3 view API). The `rgba` field crosses
/// the boundary as a `Uint8Array` and is listed as a transferable by the worker
/// (zero-copy move to the main thread for `putImageData`).
#[derive(Debug, Clone, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub struct RenderFrame {
    pub width: u32,
    pub height: u32,
    #[tsify(type = "Uint8Array")]
    #[serde(with = "serde_bytes")]
    pub rgba: Vec<u8>,
}

/// One board layer for the viewer's layers panel: GAL layer id, display name,
/// and current visibility (M3 view API).
#[derive(Debug, Clone, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub struct LayerInfo {
    pub id: i32,
    pub name: String,
    pub visible: bool,
}

/// The raw rig files a scenario render needs (the M3 byte-identity path). The
/// browser fetches these over HTTP / the harness reads them off disk and hands
/// their raw text to the viewer, which resolves them with the *same Rust logic*
/// as native `pcbui render` (see `view::scenario`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
#[serde(rename_all = "camelCase")]
pub struct ScenarioInputs {
    /// `config-template/9.0/pcbnew.json`
    pub pcbnew_template: String,
    /// `config-template/9.0/kicad_common.json`
    pub kicad_common_template: String,
    /// `config-template/prl-template.json`
    pub prl_template: String,
    /// `rig-config.json`
    pub rig_config: String,
    /// `scenarios/<family>/<name>.json`
    pub scenario: String,
    /// Theme JSON for a non-builtin theme (`None` ⇒ builtin selected by stem).
    #[tsify(optional)]
    pub theme_json: Option<String>,
    /// The board's `.kicad_pro`, if any.
    #[tsify(optional)]
    pub project_json: Option<String>,
}

/// Supported PCB plot formats (kiapi `RunBoardJobExport*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
#[serde(rename_all = "snake_case")]
pub enum PlotFormat {
    Gerber,
    Svg,
    Pdf,
    Dxf,
    Postscript,
}

/// Supported schematic plot formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
#[serde(rename_all = "snake_case")]
pub enum SchPlotFormat {
    Svg,
    Pdf,
}

/// Supported netlist export formats (kiapi `GetSchematicNetlist` + flavors).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
#[serde(rename_all = "snake_case")]
pub enum NetlistFormat {
    KicadSexpr,
    KicadXml,
    OrcadPcb2,
    Cadstar,
    Pads,
    Allegro,
}

/// Supported fabrication-output kinds (kiapi `RunBoardJobExportDrill/Position/…`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
#[serde(rename_all = "snake_case")]
pub enum FabOutput {
    DrillExcellon,
    DrillGerber,
    Position,
    IpcD356,
    Gencad,
}

/// A filesystem-node kind for the VFS-mount seam (mirrors `web/src/protocol.ts`
/// `SnapshotEntry.kind` and `kicad_vfs::FileKind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    File,
    Dir,
}

/// One node staged into the in-memory VFS at mount time (IndexedDB/Node tier).
/// Mirrors `web/src/protocol.ts` `SnapshotEntry` and `kicad_vfs::SnapshotEntry`.
#[derive(Debug, Clone, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotEntry {
    pub path: String,
    pub kind: NodeKind,
    #[tsify(optional, type = "Uint8Array")]
    #[serde(default, skip_serializing_if = "Option::is_none", with = "opt_bytes")]
    pub data: Option<Vec<u8>>,
    #[tsify(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mtime_ms: Option<u64>,
}

/// One change drained from the in-memory VFS after a call (write-behind flush).
/// Mirrors `web/src/protocol.ts` `DirtyChange` and `kicad_vfs::DirtyEntry`,
/// with file bytes attached so the flusher needs no second round-trip.
#[derive(Debug, Clone, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
#[serde(rename_all = "camelCase")]
pub struct DirtyChange {
    pub path: String,
    /// `put-file` | `put-dir` | `delete`.
    pub kind: String,
    #[tsify(optional, type = "Uint8Array")]
    #[serde(default, skip_serializing_if = "Option::is_none", with = "opt_bytes")]
    pub data: Option<Vec<u8>>,
    #[tsify(optional)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mtime_ms: Option<u64>,
}

/// `Option<Vec<u8>>` <-> JS `Uint8Array | undefined` (serde-wasm-bindgen).
mod opt_bytes {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &Option<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
        match bytes {
            Some(b) => s.serialize_bytes(b),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<u8>>, D::Error> {
        Option::<Vec<u8>>::deserialize(d)
    }
}

// Re-export `serde_bytes`-style helper without pulling the crate: a tiny inline
// module so `OutputFile.bytes` serializes as a JS `Uint8Array` via
// serde-wasm-bindgen (which maps `&[u8]`/`Vec<u8>` to typed arrays).
mod serde_bytes {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bytes(bytes)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        // serde-wasm-bindgen yields a Vec<u8> for Uint8Array inputs.
        Vec::<u8>::deserialize(d)
    }
}
