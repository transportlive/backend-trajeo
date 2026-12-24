//! Words of the protocol.

use serde_json::Value;

/// Requests that stand alone, with their version in each of them.
pub const MODERN: &str = "2026-07-28";
/// Versions that begin with `initialize`, the preferred one first.
pub const LEGACY: [&str; 2] = ["2025-11-25", "2025-06-18"];
pub const SUPPORTED: [&str; 3] = [MODERN, LEGACY[0], LEGACY[1]];

pub const PARSE_ERROR: i32 = -32700;
pub const INVALID_REQUEST: i32 = -32600;
pub const METHOD_NOT_FOUND: i32 = -32601;
pub const INVALID_PARAMS: i32 = -32602;
pub const HEADER_MISMATCH: i32 = -32020;
pub const UNSUPPORTED_VERSION: i32 = -32022;

/// How a request must be answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Era {
    Modern,
    Legacy,
}

/// A request that is not carried out, as the protocol tells it.
#[derive(Clone, Debug, PartialEq)]
pub struct Fault {
    /// HTTP status.
    pub status: u16,
    pub code: i32,
    pub message: String,
    pub data: Option<Value>,
}

impl Fault {
    pub fn new(status: u16, code: i32, message: impl Into<String>) -> Self {
        Self { status, code, message: message.into(), data: None }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(400, INVALID_REQUEST, message)
    }

    pub fn mismatch(message: impl Into<String>) -> Self {
        Self::new(400, HEADER_MISMATCH, message)
    }

    /// Not a 400: older clients would take it for a server of another version.
    pub fn parameters(message: impl Into<String>) -> Self {
        Self::new(200, INVALID_PARAMS, message)
    }
}

/// A tool that could not answer. The model reads it, and can try again.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolError(pub String);

pub type ToolResult = Result<Value, ToolError>;

/// Units of a call, that of the request included.
pub struct Tool {
    pub name: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub units: u32,
    pub schema: fn() -> Value,
}
