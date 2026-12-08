//! Structured runtime errors with source spans and call frames.

use crate::codes;
use crate::diagnostic::Diagnostic;
use crate::extension::Extensions;
use crate::guidance::{Applicability, Guidance, RetrySafety, Suggestion, GUIDANCE_CAPABILITY};
use marqdo_span::Span;

/// Category of a runtime failure. Each category maps to a stable diagnostic
/// code so that CI and agents can branch on codes instead of message wording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCategory {
    /// A value had the wrong type for the operation.
    Type,
    /// A call supplied the wrong number of arguments.
    Arity,
    /// A name is not bound in any reachable scope.
    UnknownSymbol,
    /// A name is bound but may be read before assignment.
    Uninitialized,
    /// Division or modulo by zero.
    DivisionByZero,
    /// A value was used as a function but is not callable.
    NotCallable,
    /// A map key or record field does not exist.
    UnknownField,
    /// A list/map/memory index is out of bounds.
    IndexOutOfBounds,
    /// An addressable-memory operation failed for a reason other than a plain
    /// out-of-bounds read: invalid page counts, an unknown/stale handle, or an
    /// arithmetic overflow in an address.
    MemoryFault,
    /// A resource handle is forged, cross-run or stale.
    ResourceFault,
    /// A resource operation used an already-closed handle (recoverable as a
    /// `Result` by the builtin).
    ResourceClosed,
    /// The requested resource kind/descriptor/rights are not implemented.
    ResourceUnsupported,
    /// A resource budget was exhausted (fuel, stack, output size).
    ResourceExhausted,
    /// A capability check denied the operation.
    PermissionDenied,
    /// A foreign language kernel is unavailable.
    KernelUnavailable,
    /// The requested math operation is unsupported.
    MathUnsupported,
    /// Plugin ABI negotiation failed.
    PluginAbi,
    /// A resource reference matches more than one resource (S-07: never pick
    /// the first silently).
    RefAmbiguous,
    /// A plugin reported an execution failure.
    PluginFailure,
    /// A foreign kernel failed (non-zero exit, protocol violation).
    ForeignFailure,
    /// A host operation failed for an environmental reason.
    HostError,
    /// The observation event transport failed (broken pipe/write error).
    ///
    /// This aborts the run rather than letting a program with side effects
    /// continue after its event channel died (RFC-OBS-0001 §5.3).
    Observation,
    /// Internal invariant violation.
    Internal,
}

impl ErrorCategory {
    /// Stable diagnostic code for this category.
    pub const fn code(self) -> &'static str {
        match self {
            ErrorCategory::Type => codes::RUNTIME_TYPE,
            ErrorCategory::Arity => codes::CALL_ARITY,
            ErrorCategory::UnknownSymbol => codes::SYMBOL_UNKNOWN,
            ErrorCategory::Uninitialized => codes::SYMBOL_UNINITIALIZED,
            ErrorCategory::DivisionByZero => "runtime.division_by_zero",
            ErrorCategory::NotCallable => "call.not_callable",
            ErrorCategory::UnknownField => "runtime.unknown_field",
            ErrorCategory::IndexOutOfBounds => codes::RUNTIME_INDEX,
            ErrorCategory::MemoryFault => "runtime.memory",
            ErrorCategory::ResourceFault => "runtime.resource",
            ErrorCategory::ResourceClosed => "resource.closed",
            ErrorCategory::ResourceUnsupported => "resource.unsupported",
            ErrorCategory::ResourceExhausted => codes::RESOURCE_EXHAUSTED,
            ErrorCategory::PermissionDenied => codes::PERMISSION_DENIED,
            ErrorCategory::KernelUnavailable => codes::KERNEL_UNAVAILABLE,
            ErrorCategory::MathUnsupported => codes::MATH_UNSUPPORTED,
            ErrorCategory::PluginAbi => codes::PLUGIN_ABI_MISMATCH,
            ErrorCategory::RefAmbiguous => "ref.ambiguous",
            ErrorCategory::PluginFailure => "plugin.failure",
            ErrorCategory::ForeignFailure => "foreign.failure",
            ErrorCategory::HostError => "host.error",
            ErrorCategory::Observation => "observe.transport_failed",
            ErrorCategory::Internal => codes::INTERNAL,
        }
    }
}

/// Whether an error location points at Marqdo source or a host/plugin
/// callsite with no trustworthy internal stack.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorOrigin {
    /// The error points at the Marqdo module and span.
    #[default]
    Source,
    /// The error occurred at the Marqdo callsite of a host/plugin/foreign
    /// operation; the callee's internal stack is unavailable.
    Callsite,
}

/// One entry of the Marqdo call stack.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CallFrame {
    /// Canonical function name (or `<main>` for the entry function).
    pub function: String,
    /// Logical module containing the call site.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub module_id: Option<Box<str>>,
    /// Source location of the call site in the caller.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub span: Option<Span>,
}

/// A structured runtime failure.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RuntimeError {
    /// Failure category.
    pub category: ErrorCategory,
    /// Logical module containing [`Self::span`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub module_id: Option<Box<str>>,
    /// Location in the source that caused the failure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub span: Option<Span>,
    /// Whether the location is Marqdo source or a callsite.
    #[serde(default)]
    pub origin: ErrorOrigin,
    /// Human readable message.
    pub message: Box<str>,
    /// Call frames from innermost to outermost.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frames: Vec<CallFrame>,
    /// Underlying cause (e.g. a host or foreign kernel error).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cause: Option<Box<RuntimeError>>,
    /// Effect trace recorded by the host, when available.
    ///
    /// Boxed so the public error stays cheap to move through `Result`; use
    /// [`RuntimeError::push_effect`] and [`RuntimeError::effect_trace`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect_trace: Option<Box<Vec<String>>>,
    /// Named, bounded capability payloads attached to this error.
    ///
    /// The public projection ([`RuntimeError::to_diagnostic`]) copies them, so
    /// the same facts drive text, machine output and Observation. Internal
    /// errors may carry guidance; consumers see only what the projection emits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extensions: Option<Box<Extensions>>,
}

impl RuntimeError {
    /// Create a new runtime error.
    pub fn new(category: ErrorCategory, span: Option<Span>, message: impl Into<String>) -> Self {
        Self {
            category,
            module_id: None,
            span,
            origin: ErrorOrigin::Source,
            message: message.into().into_boxed_str(),
            frames: Vec::new(),
            cause: None,
            effect_trace: None,
            extensions: None,
        }
    }

    /// Convenience constructor for type errors.
    pub fn type_error(span: Option<Span>, message: impl Into<String>) -> Self {
        Self::new(ErrorCategory::Type, span, message)
    }

    /// Attach a module identity if the error does not have one yet.
    pub fn attribute_module(&mut self, module_id: impl Into<String>) {
        if self.module_id.is_none() {
            self.module_id = Some(module_id.into().into_boxed_str());
        }
    }

    /// Mark this error as occurring at a host/plugin/foreign callsite.
    pub fn mark_callsite(&mut self) {
        self.origin = ErrorOrigin::Callsite;
    }

    /// Record a call frame (called while unwinding).
    pub fn push_frame(
        &mut self,
        function: impl Into<String>,
        span: Option<Span>,
        module_id: Option<String>,
    ) {
        self.frames.push(CallFrame {
            function: function.into(),
            module_id: module_id.map(String::into_boxed_str),
            span,
        });
    }

    /// Record one host effect fact.
    pub fn push_effect(&mut self, effect: impl Into<String>) {
        self.effect_trace
            .get_or_insert_with(|| Box::new(Vec::new()))
            .push(effect.into());
    }

    /// Recorded host effect facts, empty when none were recorded.
    pub fn effect_trace(&self) -> &[String] {
        self.effect_trace
            .as_deref()
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Attach structured guidance as the official non-critical extension.
    ///
    /// The projection copies it onto the public diagnostic; the core failure
    /// identity and state are unchanged. Invalid producer-side guidance never
    /// rewrites the failure: debug builds assert and release builds keep the
    /// correct error without the optional payload.
    pub fn with_guidance(mut self, guidance: Guidance) -> Self {
        if let Ok(entry) = guidance.to_extension() {
            let extensions = self
                .extensions
                .get_or_insert_with(|| Box::new(Extensions::new()));
            if extensions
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

    /// Read the structured guidance attached to this error, if any.
    pub fn guidance(&self) -> Option<Guidance> {
        Guidance::from_extensions(self.extensions.as_deref()?)
            .ok()
            .flatten()
    }

    /// Add a cause.
    pub fn with_cause(mut self, cause: RuntimeError) -> Self {
        self.cause = Some(Box::new(cause));
        self
    }

    /// The stable diagnostic code for this failure.
    pub fn code(&self) -> &'static str {
        self.category.code()
    }

    /// Render as a user facing diagnostic.
    ///
    /// The public projection keeps the stable code, source location, call
    /// frames and cause chain. When the producing layer attached structured
    /// guidance it is copied unchanged; otherwise this method derives the
    /// conservative category guidance below. Either way the diagnostic stays a
    /// failure: guidance never turns it into success.
    pub fn to_diagnostic(&self) -> Diagnostic {
        let mut diag = Diagnostic::error(self.code(), self.span, self.message.clone());
        for frame in &self.frames {
            diag = diag.with_related(frame.span, format!("in function `{}`", frame.function));
        }
        if let Some(cause) = &self.cause {
            diag = diag.with_related(cause.span, format!("caused by: {}", cause.message));
        }
        if let Some(extensions) = &self.extensions {
            diag.extensions = (**extensions).clone();
        } else if let Some(guidance) = self.category_guidance() {
            diag = diag.with_guidance(guidance);
        }
        diag
    }

    /// Conservative recovery guidance the runtime layer can prove from the
    /// category and message alone. Domain layers should attach more specific
    /// guidance when they know real signatures, candidates or effect state.
    fn category_guidance(&self) -> Option<Guidance> {
        use ErrorCategory::*;
        let reason = self.message.to_string();
        let guidance = match self.category {
            Arity => Guidance::new(reason)
                .with_retry(RetrySafety::Conditional)
                .with_suggestion(Suggestion::Inspect {
                    applicability: Applicability::Likely,
 message: "query the real signature with `marqdo inspect FILE --signature` and pass exactly the declared parameters"
                        .to_string(),
                    argv: None,
                }),
            Type | UnknownField | IndexOutOfBounds | DivisionByZero => {
                Guidance::new(reason)
                    .with_retry(RetrySafety::Conditional)
                    .with_suggestion(Suggestion::Inspect {
                        applicability: Applicability::Likely,
 message: "check the operation's input and type with a supported `marqdo inspect`/`check` query before re-running"
                            .to_string(),
                        argv: None,
                    })
            }
            UnknownSymbol | Uninitialized | NotCallable | RefAmbiguous => {
                Guidance::new(reason)
                    .with_retry(RetrySafety::Conditional)
                    .with_suggestion(Suggestion::Inspect {
                        applicability: Applicability::Likely,
 message: "query the real visible definitions or signature; do not guess a name"
                            .to_string(),
                        argv: None,
                    })
            }
            PermissionDenied => Guidance::new(reason)
                .with_retry(RetrySafety::Unknown)
                .with_suggestion(Suggestion::RequestAuthorization {
                    applicability: Applicability::Exact,
 message: "the operation was denied; request only the named capability through the supported grant path, or use a no-privilege alternative. Do not disable isolation to retry."
                        .to_string(),
                }),
            ResourceExhausted => Guidance::new(reason)
                .with_retry(RetrySafety::Unsafe)
                .with_suggestion(Suggestion::Report {
                    applicability: Applicability::Likely,
 message: "reduce the workload or adjust the specific documented budget through its supported option; do not disable the limit or assume the operation had no effects."
                        .to_string(),
                }),
            KernelUnavailable | PluginAbi | PluginFailure | ForeignFailure => {
                Guidance::new(reason)
                    .with_retry(RetrySafety::Unknown)
                    .with_suggestion(Suggestion::ResolveDependency {
                        applicability: Applicability::Likely,
 message: "verify the installed component identity/ABI and the actual platform; do not relax integrity, ABI or platform checks to retry"
                            .to_string(),
                    })
            }
            Observation | HostError => Guidance::new(reason)
                .with_retry(RetrySafety::Unsafe)
                .with_suggestion(Suggestion::Report {
                    applicability: Applicability::Unknown,
 message: "the execution outcome or side effects may be unknown; inspect the real state before any retry and report the failure with the product version and stderr."
                        .to_string(),
                }),
            Internal | MathUnsupported | ResourceUnsupported | ResourceFault
            | ResourceClosed | MemoryFault => Guidance::new(reason)
                .with_retry(RetrySafety::Unknown)
                .with_suggestion(Suggestion::Report {
                    applicability: Applicability::Unknown,
 message: "stop safely and report this failure with the product version, platform and a minimal reproduction; do not retry blindly."
                        .to_string(),
                }),
        };
        Some(guidance)
    }
}

impl std::fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code(), self.message)
    }
}

impl std::error::Error for RuntimeError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_rendered_as_related_diagnostics() {
        let mut err = RuntimeError::type_error(Some(Span::new(1, 2)), "expected Bool");
        err.push_frame("阶乘", None, None);
        let diag = err.to_diagnostic();
        assert_eq!(diag.code, "runtime.type");
        assert_eq!(diag.related.len(), 1);
        assert_eq!(diag.related[0].message, "in function `阶乘`");
    }
}
