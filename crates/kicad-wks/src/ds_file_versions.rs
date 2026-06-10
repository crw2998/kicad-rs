//! Port of `include/drawing_sheet/ds_file_versions.h`.

/// `SEXPR_WORKSHEET_FILE_VERSION`.
///
/// History (from the C++ header):
/// - `20210606`: initial version.
/// - `20220228`: font support.
/// - `20230607`: save images as base64.
/// - `20231118`: generator version; V8 file format cleanup.
pub const SEXPR_WORKSHEET_FILE_VERSION: i32 = 20231118;
