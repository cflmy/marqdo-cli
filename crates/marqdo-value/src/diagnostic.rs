//! Machine readable diagnostics shared by `check`, `inspect` and `run`.

use marqdo_span::Span;
use serde::{Deserialize, Serialize};

use crate::extension::Extensions;
use crate::guidance::{Guidance, GUIDANCE_CAPABILITY};

/// Stable diagnostic codes. CI may depend on these strings; they must not be
/// renamed without an ADR because they are part of the CLI contract.
pub mod codes {
    /// Retired by RFC-LANG-0002: executable payload shapes are reported as
    /// `sem.*` instead. Kept only for decoding historical Analysis/Trace JSON.
    pub const MARKDOWN_INVALID_CONSTRUCT: &str = "markdown.invalid_construct";
    /// Retired by RFC-LANG-0002: a payload with no owning Exec H2 is
    /// `sem.exec_without_function`, and Knowledge content is inert without a
    /// warning. Kept only for decoding historical Analysis/Trace JSON.
    pub const MARKDOWN_INERT_EXECUTABLE: &str = "markdown.inert_executable";
    /// Front matter is malformed or appears somewhere other than the document start.
    pub const FRONTMATTER_INVALID: &str = "frontmatter.invalid";
    /// A heading uses an invalid `@exec`/`@knowledge` mode marker.
    pub const SEM_INVALID_MODE_MARKER: &str = "sem.invalid_mode_marker";
    /// A mode declaration has no semantic heading name.
    pub const SEM_EMPTY_UNIT_NAME: &str = "sem.empty_unit_name";
    /// Duplicate canonical heading/unit name in one scope.
    pub const SEM_DUPLICATE_UNIT_NAME: &str = "sem.duplicate_unit_name";
    /// Executable payload appears under no Exec H2 function.
    pub const SEM_EXEC_WITHOUT_FUNCTION: &str = "sem.exec_without_function";
    /// A payload carrier contains a nested inline structure.
    pub const SEM_PAYLOAD_NESTED: &str = "sem.payload_nested";
    /// A payload carrier is empty in an Exec scope.
    pub const SEM_EMPTY_PAYLOAD: &str = "sem.empty_payload";
    /// A payload failed semantic statement validation.
    pub const SEM_SYNTAX: &str = "sem.syntax";
    /// `else` does not bind an open `if`.
    pub const SEM_UNMATCHED_ELSE: &str = "sem.unmatched_else";
    /// `else if` has no matching open `if`.
    pub const SEM_UNMATCHED_ELSE_IF: &str = "sem.unmatched_else_if";
    /// `else if` follows the final `else`.
    pub const SEM_ELSE_IF_AFTER_ELSE: &str = "sem.else_if_after_else";
    /// A `break` appears outside a loop in its heading segment.
    pub const SEM_BREAK_OUTSIDE_LOOP: &str = "sem.break_outside_loop";
    /// A `continue` appears outside a loop in its heading segment.
    pub const SEM_CONTINUE_OUTSIDE_LOOP: &str = "sem.continue_outside_loop";
    /// A second `else` appears for one `if`.
    pub const SEM_DUPLICATE_ELSE: &str = "sem.duplicate_else";
    /// `end` closes no open frame.
    pub const SEM_UNMATCHED_END: &str = "sem.unmatched_end";
    /// A control frame is not closed before the heading ends.
    pub const SEM_UNCLOSED_CONTROL: &str = "sem.unclosed_control";
    /// `params(...)` is not the first direct Exec H2 payload.
    pub const SEM_SIGNATURE_POSITION: &str = "sem.signature_position";
    /// A version directive such as `marqdo_semantics` is forbidden.
    pub const SEM_UNSUPPORTED_VERSION_DIRECTIVE: &str = "sem.unsupported_version_directive";
    /// `run` found no callable entry function.
    pub const SEM_NO_ENTRY_FUNCTION: &str = "sem.no_entry_function";
    /// A signature was inferred rather than declared.
    pub const SEM_INFERRED_SIGNATURE: &str = "sem.inferred_signature";
    /// A canonical identity would be ambiguous (a separator appears inside a
    /// component), so no injective public identity can be produced.
    pub const SEM_AMBIGUOUS_IDENTITY: &str = "sem.ambiguous_identity";
    /// An executable payload failed to parse as an expression or statement.
    pub const EXPR_PARSE: &str = "expr.parse";
    /// A function name is referenced but no such function exists.
    pub const SYMBOL_UNKNOWN: &str = "symbol.unknown";
    /// A variable is read before any binding is guaranteed to exist.
    pub const SYMBOL_UNINITIALIZED: &str = "symbol.uninitialized";
    /// A call supplies the wrong number of arguments.
    pub const CALL_ARITY: &str = "call.arity";
    /// A call supplies an argument of the wrong type.
    pub const CALL_TYPE: &str = "call.type";
    /// An imported module cannot be resolved or loaded.
    pub const MODULE_UNRESOLVED: &str = "module.unresolved";
    /// A module import cycle was detected.
    pub const MODULE_CYCLE: &str = "module.cycle";
    /// A Markdown reference or link target cannot be resolved.
    pub const REF_UNRESOLVED: &str = "ref.unresolved";
    /// A Markdown reference has several exact canonical-name candidates.
    pub const REF_AMBIGUOUS: &str = "ref.ambiguous";
    /// A Markdown reference is malformed or outside the allowed scope.
    pub const REF_INVALID: &str = "ref.invalid";
    /// A Markdown reference target was not verified by the current catalog.
    pub const REF_NOT_LOADED: &str = "ref.not_loaded";
    /// The installed stdlib Bundle cannot be read (`inspect --environment`).
    pub const ENV_STDLIB_UNREADABLE: &str = "env.stdlib_unreadable";
    /// The installed stdlib Bundle is not a current verified Bundle.
    pub const ENV_STDLIB_INVALID: &str = "env.stdlib_invalid";
    /// The installed stdlib Bundle does not match its declared digest.
    pub const ENV_STDLIB_DIGEST_MISMATCH: &str = "env.stdlib_digest_mismatch";
    /// The adjacent provider worker did not report its build identity.
    pub const ENV_WORKER_INFO_UNAVAILABLE: &str = "env.worker_info_unavailable";
    /// The requested math operation is outside the supported subset.
    pub const MATH_UNSUPPORTED: &str = "math.unsupported";
    /// A foreign language kernel is not available on this machine.
    pub const KERNEL_UNAVAILABLE: &str = "kernel.unavailable";
    /// A capability check rejected the requested operation.
    pub const PERMISSION_DENIED: &str = "permission.denied";
    /// A plugin artifact does not match the supported ABI version.
    pub const PLUGIN_ABI_MISMATCH: &str = "plugin.abi_mismatch";
    /// A resource budget (fuel, stack, memory, time) was exhausted.
    pub const RESOURCE_EXHAUSTED: &str = "resource.exhausted";
    /// A runtime type error that is not better described by a more specific code.
    pub const RUNTIME_TYPE: &str = "runtime.type";
    /// A runtime index or key error.
    pub const RUNTIME_INDEX: &str = "runtime.index";
    /// The CLI could not recognize the requested top-level command.
    pub const CLI_UNKNOWN_COMMAND: &str = "cli.unknown_command";
    /// The CLI received an option that the selected command does not define.
    pub const CLI_UNKNOWN_OPTION: &str = "cli.unknown_option";
    /// A required CLI argument was not supplied.
    pub const CLI_MISSING_ARGUMENT: &str = "cli.missing_argument";
    /// A CLI argument value is syntactically invalid for its declared type.
    pub const CLI_INVALID_ARGUMENT: &str = "cli.invalid_argument";
    /// `call` received a single argument that joins FILE and FUNCTION.
    pub const CLI_CALL_INVALID_TARGET: &str = "cli.call.invalid_target";
    /// Generic CLI usage failure with a machine-readable explanation.
    pub const CLI_USAGE: &str = "cli.usage";
    /// Invalid project manifest.
    pub const PROJECT_MANIFEST: &str = "project.manifest";
    /// Invalid project lockfile.
    pub const PROJECT_LOCK: &str = "project.lock";
    /// Dependency resolution failed.
    pub const PROJECT_DEPENDENCY: &str = "project.dependency";
    /// A statically visible callable export is declared more than once
    /// (RFC-EXT-0001 §16.1).
    pub const EXT_DUPLICATE_CALLABLE: &str = "ext.duplicate_callable";
    /// An import alias collides with a builtin or plugin dotted namespace.
    pub const EXT_IMPORT_NAMESPACE_CONFLICT: &str = "ext.import_namespace_conflict";
    /// A loaded plugin's exports/signature/owner/artifact digest do not exactly
    /// match the statically prepared descriptors.
    pub const EXT_PLUGIN_BINDING_MISMATCH: &str = "ext.plugin_binding_mismatch";
    /// Two resource providers try to register the same non-reserved kind.
    pub const EXT_DUPLICATE_PROVIDER_KIND: &str = "ext.duplicate_provider_kind";
    /// A legacy/future provider manifest is passed to the v2-only CLI entry.
    pub const EXT_UNSUPPORTED_PROVIDER_SCHEMA: &str = "ext.unsupported_provider_schema";
    /// No provider artifact matches the current host target triple.
    pub const EXT_NO_MATCHING_ARTIFACT: &str = "ext.no_matching_artifact";
    /// A provider artifact differs from its declared sha256, escapes its
    /// bundle, is not a regular file or is an unallowed symlink.
    pub const EXT_ARTIFACT_INTEGRITY: &str = "ext.artifact_integrity";
    /// The matching provider worker/helper program is missing or cannot start.
    pub const EXT_WORKER_UNAVAILABLE: &str = "ext.worker_unavailable";
    /// The current platform explicitly does not support the requested
    /// extension transport.
    pub const EXT_PLATFORM_UNSUPPORTED: &str = "ext.platform_unsupported";
    /// A locked extension identity does not match the actual manifest or
    /// artifact on disk.
    pub const EXT_EXTENSION_LOCK_MISMATCH: &str = "ext.extension_lock_mismatch";
    /// An extension is explicitly selected but is not part of the project lock
    /// (development-only use; release mode rejects it).
    pub const EXT_UNLOCKED_EXTENSION: &str = "ext.unlocked_extension";
    /// Internal invariant violation; never expected in normal operation.
    pub const INTERNAL: &str = "internal.error";
}

/// Severity level of a [`Diagnostic`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// The input is invalid and execution/checking cannot proceed.
    Error,
    /// The input is valid but suspicious or potentially non-portable.
    Warning,
    /// Informational note attached to another diagnostic.
    Info,
}

impl Severity {
    /// Lowercase name used in JSON output.
    pub const fn as_str(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
        }
    }
}

impl std::fmt::Display for Severity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Secondary source location attached to a diagnostic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Related {
    /// Optional span of the related location.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub span: Option<Span>,
    /// Why this location is relevant.
    pub message: String,
}

/// A structured, machine readable diagnostic.
///
/// The JSON shape is part of the CLI contract:
/// `{ code, severity, span, message, related, hints, extensions }`.
/// `hints` remain a short human text projection; structured guidance is the
/// non-critical `marqdo.diagnostic.guidance` extension and both must be derived
/// from the same facts. Extensions are omitted when empty.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Diagnostic {
    /// Stable code from [`codes`].
    pub code: String,
    /// Severity of the diagnostic.
    pub severity: Severity,
    /// Source span (byte offsets into the file), if known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub span: Option<Span>,
    /// Human readable message. Not part of the compatibility contract.
    pub message: String,
    /// Related locations, e.g. a conflicting declaration.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related: Vec<Related>,
    /// Suggested fixes or authoring hints.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hints: Vec<String>,
    /// Named, bounded capability payloads attached to this diagnostic.
    #[serde(default, skip_serializing_if = "Extensions::is_empty")]
    pub extensions: Extensions,
}

impl Diagnostic {
    /// Create an error diagnostic.
    pub fn error(code: impl Into<String>, span: Option<Span>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            severity: Severity::Error,
            span,
            message: message.into(),
            related: Vec::new(),
            hints: Vec::new(),
            extensions: Extensions::new(),
        }
    }

    /// Create a warning diagnostic.
    pub fn warning(
        code: impl Into<String>,
        span: Option<Span>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            severity: Severity::Warning,
            ..Self::error(code, span, message)
        }
    }

    /// Add an authoring hint.
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hints.push(hint.into());
        self
    }

    /// Add a related source location.
    pub fn with_related(mut self, span: Option<Span>, message: impl Into<String>) -> Self {
        self.related.push(Related {
            span,
            message: message.into(),
        });
        self
    }

    /// Add a related span that is a suitable fix location.
    pub fn with_help_span(self, span: Span, message: impl Into<String>) -> Self {
        self.with_related(Some(span), message)
    }

    /// Attach structured guidance as the official non-critical extension.
    ///
    /// Typed guidance is built from real facts by the responsible layer. A
    /// payload that violates the guidance budget is never silently rewritten:
    /// debug builds assert, and release builds keep the correct core
    /// diagnostic without the structured payload. Machine-output boundaries
    /// validate the final artifact again.
    pub fn with_guidance(mut self, guidance: Guidance) -> Self {
        if let Ok(entry) = guidance.to_extension() {
            if self
                .extensions
                .insert_replace(GUIDANCE_CAPABILITY, entry)
                .is_ok()
            {
                return self;
            }
        }
        debug_assert!(
            false,
            "guidance violates the {GUIDANCE_CAPABILITY} contract"
        );
        self
    }

    /// Read the structured guidance attached to this diagnostic, if any.
    pub fn guidance(&self) -> Option<Guidance> {
        Guidance::from_extensions(&self.extensions).ok().flatten()
    }

    /// Whether this diagnostic carries a non-critical extension with `critical: true`,
    /// which would contradict its authoritative contract.
    pub fn has_invalid_critical_extension(&self, known_non_critical: &[&str]) -> bool {
        self.extensions
            .iter()
            .any(|(id, entry)| entry.critical && known_non_critical.contains(&id.as_str()))
    }

    /// Whether this diagnostic is fatal.
    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_json_shape_is_stable() {
        let diag = Diagnostic::error(codes::EXPR_PARSE, Some(Span::new(3, 9)), "bad expression")
            .with_hint("use a code span")
            .with_related(None, "declared here");
        let json = serde_json::to_value(&diag).unwrap();
        assert_eq!(json["code"], "expr.parse");
        assert_eq!(json["severity"], "error");
        assert_eq!(json["span"]["start"], 3);
        assert_eq!(json["hints"][0], "use a code span");
        assert_eq!(json["related"][0]["message"], "declared here");
        // Absent optional fields are omitted rather than null.
        let minimal = Diagnostic::error(codes::INTERNAL, None, "oops");
        let json = serde_json::to_value(&minimal).unwrap();
        assert!(json.get("span").is_none());
        assert!(json.get("related").is_none());
        assert!(json.get("extensions").is_none());
    }

    #[test]
    fn guidance_is_attached_as_a_non_critical_extension() {
        use crate::guidance::{Applicability, Guidance, RetrySafety, Suggestion};
        let guidance = Guidance::new("`call` needs FILE and FUNCTION separately")
            .with_retry(RetrySafety::Conditional)
            .with_suggestion(Suggestion::Inspect {
                applicability: Applicability::Exact,
                message: "inspect the real signature".into(),
                argv: Some(vec![
                    "marqdo".into(),
                    "inspect".into(),
                    "demo.mq.md".into(),
                    "--signature".into(),
                ]),
            });
        let diagnostic = Diagnostic::error(codes::CLI_CALL_INVALID_TARGET, None, "bad call")
            .with_guidance(guidance.clone());
        let json = serde_json::to_value(&diagnostic).unwrap();
        let entry = &json["extensions"][GUIDANCE_CAPABILITY];
        assert_eq!(entry["critical"], false);
        assert_eq!(entry["data"]["retry"], "conditional");
        assert_eq!(
            entry["data"]["suggestions"][0]["argv"][0],
            serde_json::json!("marqdo")
        );
        assert_eq!(diagnostic.guidance(), Some(guidance));
    }
}
