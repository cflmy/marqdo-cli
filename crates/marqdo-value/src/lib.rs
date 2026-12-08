//! Marqdo language values, diagnostics and errors.
//!
//! This crate is the shared data contract between the frontend, the IR, the
//! runtime and the host boundary. It has no dependency on Markdown parsing,
//! process execution or the CLI so that every layer can agree on values and
//! structured failures without creating dependency cycles.

pub mod diagnostic;
pub mod error;
pub mod extension;
pub mod guidance;
pub mod value;
pub mod wire;

pub use diagnostic::{codes, Diagnostic, Related, Severity};
pub use error::{CallFrame, ErrorCategory, ErrorOrigin, RuntimeError};
pub use extension::{
    is_official_extension_id, is_valid_extension_id, ExtensionDecodeError, ExtensionError,
    ExtensionValue, Extensions, MAX_EXTENSIONS, MAX_EXTENSION_DATA_BYTES, MAX_EXTENSION_DATA_DEPTH,
    MAX_EXTENSION_ID_BYTES, MAX_EXTENSION_TOTAL_BYTES,
};
pub use guidance::{
    Applicability, Candidate, Guidance, GuidanceError, Reference, RetrySafety, SourceEdit,
    Suggestion, GUIDANCE_CAPABILITY, GUIDANCE_CRITICAL, MAX_CANDIDATES, MAX_GUIDANCE_BYTES,
    MAX_SUGGESTIONS,
};
pub use marqdo_span::{LineCol, Span};
pub use value::{
    bigint_to_exact_f64, float_to_bigint, format_float, CodeValue, FormulaValue, FunctionRef,
    MemoryHandle, PluginHandle, ResourceHandle, Table, Value,
};
pub use wire::{from_wire, to_wire, WireError, WIRE_VERSION};
