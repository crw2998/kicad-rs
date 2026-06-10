//! `EMBEDDED_FILES` data model (`include/embedded_files.h`,
//! `common/embedded_files.cpp`).
//!
//! The round-trip state plus `DecompressAndDecode` (base64 + zstd decode) are
//! ported; parsers keep the compressed/base64 text verbatim so files re-save
//! identically. `CompressAndEncode` (zstd *compression*) and the checksum
//! algorithms (MMH3 / legacy SHA-256 validation) are NOT ported — see
//! COVERAGE.md.

use base64::Engine as _;

/// `EMBEDDED_FILES::EMBEDDED_FILE::FILE_TYPE` (`embedded_files.h:45`),
/// with the s-expression tokens used by `WriteEmbeddedFiles`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum EmbeddedFileType {
    Font,
    Model,
    Worksheet,
    Datasheet,
    #[default]
    Other,
}

impl EmbeddedFileType {
    /// Token written by `EMBEDDED_FILES::WriteEmbeddedFiles`.
    pub fn token(self) -> &'static str {
        match self {
            EmbeddedFileType::Font => "font",
            EmbeddedFileType::Model => "model",
            EmbeddedFileType::Worksheet => "worksheet",
            EmbeddedFileType::Datasheet => "datasheet",
            EmbeddedFileType::Other => "other",
        }
    }

    pub fn from_token(token: &str) -> Option<EmbeddedFileType> {
        match token {
            "font" => Some(EmbeddedFileType::Font),
            "model" => Some(EmbeddedFileType::Model),
            "worksheet" => Some(EmbeddedFileType::Worksheet),
            "datasheet" => Some(EmbeddedFileType::Datasheet),
            "other" => Some(EmbeddedFileType::Other),
            _ => None,
        }
    }
}

/// `EMBEDDED_FILES::EMBEDDED_FILE` (`embedded_files.h:43`).
///
/// `decompressedData` is not stored: it is derived from
/// `compressedEncodedData`, and decompression is deferred.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmbeddedFile {
    /// `name`.
    pub name: String,
    /// `type`.
    pub file_type: EmbeddedFileType,
    /// `is_valid` — constructor default `false`; set when the checksum
    /// matches after decompression.
    pub is_valid: bool,
    /// `compressedEncodedData` — ZSTD-compressed, base64-encoded text exactly
    /// as it appears between `(data ...)` lines in the file.
    pub compressed_encoded_data: String,
    /// `data_hash` — checksum string from the `(checksum "...")` token.
    pub data_hash: String,
}

/// Errors from [`EmbeddedFile::decompress_and_decode`] — the C++
/// `EMBEDDED_FILES::RETURN_CODE` failure cases that apply to decoding.
#[derive(Debug, thiserror::Error)]
pub enum EmbeddedFileError {
    /// Base64 decode failed (C++ `wxBase64Decode` failure paths).
    #[error("invalid base64 data in embedded file: {0}")]
    Base64(#[from] base64::DecodeError),
    /// ZSTD decompression failed (C++ `ZSTD_isError` path).
    #[error("zstd decompression failed: {0}")]
    Zstd(String),
    /// Decompressed size over the 1 GB limit (`embedded_files.cpp:303`).
    #[error("embedded file too large")]
    TooLarge,
}

/// `embedded_files.cpp:303`: decompressed size is limited to 1 GB.
const MAX_DECOMPRESSED_SIZE: u64 = 1_000_000_000;

impl EmbeddedFile {
    /// `EMBEDDED_FILES::DecompressAndDecode` (`common/embedded_files.cpp:279`):
    /// base64-decode `compressed_encoded_data`, then zstd-decompress, returning
    /// the original file bytes.
    ///
    /// NOTE(kicad parity): the C++ also verifies the MMH3 (or legacy SHA-256)
    /// checksum and refreshes `data_hash`; checksum verification is deferred
    /// (see COVERAGE.md), so `data_hash` is left untouched for verbatim
    /// re-serialization.
    pub fn decompress_and_decode(&self) -> Result<Vec<u8>, EmbeddedFileError> {
        use std::io::Read;

        // wxBase64Decode is forgiving about embedded whitespace/newlines; the
        // stored text may contain the line breaks from the `(data ...)` block.
        let cleaned: String = self
            .compressed_encoded_data
            .chars()
            .filter(|c| !c.is_ascii_whitespace() && *c != '|')
            .collect();

        let compressed = base64::engine::general_purpose::STANDARD.decode(cleaned.as_bytes())?;

        let mut decoder =
            ruzstd::decoding::StreamingDecoder::new(std::io::Cursor::new(&compressed[..]))
                .map_err(|e| EmbeddedFileError::Zstd(e.to_string()))?;

        let mut out = Vec::new();
        (&mut decoder)
            .take(MAX_DECOMPRESSED_SIZE + 1)
            .read_to_end(&mut out)
            .map_err(|e| EmbeddedFileError::Zstd(e.to_string()))?;

        if out.len() as u64 > MAX_DECOMPRESSED_SIZE {
            return Err(EmbeddedFileError::TooLarge);
        }

        Ok(out)
    }
}

/// `EMBEDDED_FILES` container (`embedded_files.h:40`).
///
/// The C++ uses a `std::map<wxString, EMBEDDED_FILE*>`; ordering in the file
/// is map order (sorted by name), so a sorted-on-write `Vec` round-trips.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmbeddedFiles {
    pub files: Vec<EmbeddedFile>,
    /// `m_embedFonts` — `(embedded_fonts yes/no)`; default `false`.
    pub embed_fonts: bool,
}

impl EmbeddedFiles {
    /// `HasFile`.
    pub fn has_file(&self, name: &str) -> bool {
        self.files.iter().any(|f| f.name == name)
    }

    /// `GetEmbeddedFile`.
    pub fn get(&self, name: &str) -> Option<&EmbeddedFile> {
        self.files.iter().find(|f| f.name == name)
    }

    /// `IsEmpty`.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// `EMBEDDED_FILES::WriteEmbeddedFiles( OUTPUTFORMATTER&, bool )`
    /// (`common/embedded_files.cpp:183`).
    ///
    /// Files are written in name order (the C++ container is a
    /// `std::map<wxString, EMBEDDED_FILE*>`).
    pub fn write_embedded_files(
        &self,
        out: &mut dyn kicad_sexpr::richio::OutputFormatter,
        write_data: bool,
    ) {
        const MIME_BASE64_LENGTH: usize = 76;

        out.write_str("(embedded_files ");

        let mut sorted: Vec<&EmbeddedFile> = self.files.iter().collect();
        sorted.sort_by(|a, b| a.name.cmp(&b.name));

        for file in sorted {
            // Skip empty files.
            if file.compressed_encoded_data.is_empty() {
                continue;
            }

            out.write_str("(file ");
            out.write_str(&format!("(name {})", out.quotes(&file.name)));
            out.write_str(&format!("(type {})", file.file_type.token()));

            if write_data {
                out.write_str("(data");

                let data = file.compressed_encoded_data.as_bytes();
                let mut first = 0usize;

                while first < data.len() {
                    let remaining = data.len() - first;
                    let length = remaining.min(MIME_BASE64_LENGTH);

                    // C++: Print( "\n%1s%.*s%s\n", first ? "" : "|", ... );
                    // NOTE(kicad parity): printf "%1s" of "" pads to one
                    // space, so continuation chunks start with a space (the
                    // prettify pass normalizes the whitespace anyway).
                    let prefix = if first == 0 { "|" } else { " " };
                    let suffix = if remaining == length { "|" } else { "" };
                    let chunk =
                        std::str::from_utf8(&data[first..first + length]).unwrap_or_default();

                    out.write_str(&format!("\n{prefix}{chunk}{suffix}\n"));
                    first += MIME_BASE64_LENGTH;
                }

                out.write_str(")"); // Close data
            }

            out.write_str(&format!("(checksum {})", out.quotes(&file.data_hash)));
            out.write_str(")"); // Close file
        }

        out.write_str(")"); // Close embedded_files
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Decode the embedded worksheet from the real corpus board
    /// `qa/data/pcbnew/issue22102.kicad_pcb` (zstd + base64, as written by
    /// `EMBEDDED_FILES::CompressAndEncode`).
    #[test]
    fn decode_corpus_embedded_file() {
        let path = "/root/workspace/kicad/qa/data/pcbnew/issue22102.kicad_pcb";
        let Ok(text) = std::fs::read_to_string(path) else {
            // corpus not present in this environment; nothing to check
            return;
        };

        // Extract the base64 between "(data" and the closing paren; the data
        // is written as |...| chunks across multiple lines.
        let start = text.find("(data").expect("file has embedded data");
        let after = &text[start + 5..];
        let end = after.find("(checksum").expect("data block has checksum");
        let mut data = String::new();
        for line in after[..end].lines() {
            data.push_str(line.trim().trim_matches(')').trim_matches('|'));
        }

        let file = EmbeddedFile {
            name: "SchematicTemplate.kicad_wks".into(),
            file_type: EmbeddedFileType::Worksheet,
            is_valid: false,
            compressed_encoded_data: data,
            data_hash: String::new(),
        };

        let decoded = file.decompress_and_decode().expect("decode ok");
        let decoded_text = String::from_utf8_lossy(&decoded);
        assert!(
            decoded_text.contains("kicad_wks"),
            "decoded worksheet should be a kicad_wks document"
        );
    }

    #[test]
    fn decode_garbage_fails() {
        let file = EmbeddedFile {
            compressed_encoded_data: "!!!not base64!!!".into(),
            ..EmbeddedFile::default()
        };
        assert!(matches!(
            file.decompress_and_decode(),
            Err(EmbeddedFileError::Base64(_))
        ));

        // valid base64 but not a zstd frame
        let file = EmbeddedFile {
            compressed_encoded_data: "aGVsbG8gd29ybGQ=".into(),
            ..EmbeddedFile::default()
        };
        assert!(matches!(
            file.decompress_and_decode(),
            Err(EmbeddedFileError::Zstd(_))
        ));
    }
}
