//! Structured error model for the JS boundary.
//!
//! Every fallible API method returns `Result<T, JsValue>` where the error is a
//! [`ApiError`] serialized to a structured JS object (NOT a thrown string and
//! NEVER a Rust panic). The worker RPC layer re-wraps the thrown value as
//! `{ err: ApiError }`, so JS callers can branch on `e.kind`.
//!
//! See `docs/wasm-api-design.md` §5.

use serde::{Deserialize, Serialize};
use tsify::Tsify;
use wasm_bindgen::JsValue;

/// Stable, string-discriminated error kinds. Mirrors the role of kiapi's
/// per-call status enums (`ItemRequestStatus`, `CommandStatus`,
/// `ItemStatusCode`) unified into one shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
#[serde(rename_all = "snake_case")]
pub enum ApiErrorKind {
    /// The document handle does not exist in this session.
    BadHandle,
    /// The handle exists but refers to a different document type than expected.
    WrongDocType,
    /// A named item / net / path was not found within a document.
    NotFound,
    /// A VFS read/write failed.
    Io,
    /// A file failed to parse.
    Parse,
    /// Caller-supplied arguments were invalid.
    Validation,
    /// An engine (DRC/ERC/zone-fill/plot/fab) failed to run.
    EngineFailure,
    /// The operation is recognized but not implemented in this build.
    Unimplemented,
    /// An unexpected internal condition (should be rare; not part of contract).
    Internal,
}

/// Structured error crossing the JS boundary.
#[derive(Debug, Clone, Serialize, Deserialize, Tsify)]
#[tsify(into_wasm_abi, from_wasm_abi)]
pub struct ApiError {
    pub kind: ApiErrorKind,
    pub message: String,
    /// Extra context: a parser line, a missing-capability note, etc.
    #[tsify(optional)]
    pub detail: Option<String>,
}

impl ApiError {
    pub fn new(kind: ApiErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into(), detail: None }
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn bad_handle(handle: u32) -> Self {
        Self::new(ApiErrorKind::BadHandle, format!("no document with handle {handle}"))
    }

    pub fn wrong_doc_type(expected: &str) -> Self {
        Self::new(ApiErrorKind::WrongDocType, format!("expected a {expected} document"))
    }

    pub fn not_found(what: impl Into<String>) -> Self {
        Self::new(ApiErrorKind::NotFound, what)
    }

    pub fn io(message: impl Into<String>) -> Self {
        Self::new(ApiErrorKind::Io, message)
    }

    pub fn parse(message: impl Into<String>) -> Self {
        Self::new(ApiErrorKind::Parse, message)
    }

    pub fn validation(message: impl Into<String>) -> Self {
        Self::new(ApiErrorKind::Validation, message)
    }

    pub fn engine(message: impl Into<String>) -> Self {
        Self::new(ApiErrorKind::EngineFailure, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ApiErrorKind::Internal, message)
    }

    /// The canonical "not yet wired by agent 4" return. `method` is the API
    /// method name; `needs` optionally names the blocking dependency.
    pub fn unimplemented(method: &str) -> Self {
        Self::new(ApiErrorKind::Unimplemented, format!("`{method}` is not implemented in this build"))
    }

    /// Convert to the `JsValue` that wasm-bindgen throws. Serializes the full
    /// structured object so JS sees `{kind, message, detail}`.
    ///
    /// Named `to_js_value` (not `into_js`) to avoid shadowing the `into_js`
    /// method tsify's `IntoWasmAbi` impl expects.
    pub fn to_js_value(self) -> JsValue {
        serde_wasm_bindgen::to_value(&self)
            // If serialization itself fails (should be impossible for this
            // plain struct), degrade to a string rather than panic.
            .unwrap_or_else(|_| JsValue::from_str("kicad-wasm: error serialization failed"))
    }
}

// NOTE: `#[tsify(into_wasm_abi)]` already provides the `ApiError -> JsValue`
// conversion path; we do not add a manual `impl From<ApiError> for JsValue`
// (it would conflict). The explicit `into_js()` above is the canonical path
// used by the boundary `out()` helper in `session.rs`.

/// Crate-internal result alias. Public methods translate `ApiResult<T>` to
/// `Result<T, JsValue>` at the boundary via `?`/`.map_err(ApiError::to_js_value)`.
pub type ApiResult<T> = Result<T, ApiError>;
