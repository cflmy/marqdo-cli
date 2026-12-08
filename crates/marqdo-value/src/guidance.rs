//! Typed, bounded guidance attached to a public diagnostic.
//!
//! Guidance is the first official non-critical extension capability,
//! `marqdo.diagnostic.guidance` (see `spec/protocol-evolution.md`). It carries
//! the facts a caller needs to recover: a provable reason, optional typed
//! expected/actual facts, a small number of bounded suggestions, the safety of
//! retrying and references to offline-available help. It never replaces the
//! stable code, severity or failure state, and it never authorizes an action.
//!
//! This crate defines the shared data contract only. The responsible layer
//! produces the facts (argument parser, frontend, runtime, host or domain
//! component), the projection layer renders the same instance as text and as
//! the extension payload, and consumers decide whether to act. An `argv`
//! suggestion is a process-argument array, not a shell program; applying an
//! `edit` requires re-validating its source digest first.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::extension::{ExtensionError, ExtensionValue, Extensions};

/// Official capability identity for structured guidance.
pub const GUIDANCE_CAPABILITY: &str = "marqdo.diagnostic.guidance";

/// Guidance is always non-critical: a consumer that ignores it still sees the
/// correct failure identity and message.
pub const GUIDANCE_CRITICAL: bool = false;

/// Maximum suggestions in one guidance payload.
pub const MAX_SUGGESTIONS: usize = 3;
/// Maximum candidates in one suggestion.
pub const MAX_CANDIDATES: usize = 5;
/// Maximum encoded size of one guidance payload.
pub const MAX_GUIDANCE_BYTES: usize = 16 * 1024;
/// Maximum UTF-8 byte length of one human sentence in guidance.
pub const MAX_GUIDANCE_TEXT_BYTES: usize = 1024;

/// How applicable a suggestion is to the observed failure.
///
/// `exact` means the current facts allow one mechanical correction; it is not a
/// promise that the corrected invocation will succeed. `likely` needs caller
/// confirmation. `ambiguous` lists real alternatives and never preselects one.
/// `unknown` states that no repair is known and points at a supported query.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Applicability {
    /// The current facts determine one mechanical correction.
    Exact,
    /// One probable correction with supporting evidence.
    Likely,
    /// Several legal candidates; the caller must disambiguate.
    Ambiguous,
    /// Not enough evidence to suggest a repair.
    #[default]
    Unknown,
}

impl Applicability {
    /// Lowercase JSON name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Applicability::Exact => "exact",
            Applicability::Likely => "likely",
            Applicability::Ambiguous => "ambiguous",
            Applicability::Unknown => "unknown",
        }
    }
}

/// Whether repeating the failed operation is safe.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetrySafety {
    /// Repeating the same operation cannot duplicate an effect.
    Safe,
    /// Repeating is safe only after the stated precondition is checked.
    Conditional,
    /// Repeating may duplicate an effect and must not be automatic.
    Unsafe,
    /// No evidence about side effects; never retry automatically.
    #[default]
    Unknown,
}

impl RetrySafety {
    /// Lowercase JSON name.
    pub const fn as_str(self) -> &'static str {
        match self {
            RetrySafety::Safe => "safe",
            RetrySafety::Conditional => "conditional",
            RetrySafety::Unsafe => "unsafe",
            RetrySafety::Unknown => "unknown",
        }
    }
}

/// One real candidate that helps the caller disambiguate a name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    /// Stable identity of the candidate (for example a canonical function id).
    pub id: String,
    /// Real declared signature, when the producer knows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    /// Additional factual detail (module, arity, owner) used to tell candidates apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl Candidate {
    /// Build a candidate with its stable identity.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            signature: None,
            detail: None,
        }
    }

    /// Attach the real signature.
    pub fn with_signature(mut self, signature: impl Into<String>) -> Self {
        self.signature = Some(signature.into());
        self
    }

    /// Attach a factual detail.
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
}

/// One source edit suggestion.
///
/// The range is a half-open UTF-8 byte range in the document identified by
/// `document`, and `digest` is `sha256:` + 64 lowercase hex characters of the
/// exact source bytes. A consumer must re-check the digest and range before
/// writing anything.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceEdit {
    /// Project-relative document identity.
    pub document: String,
    /// `sha256:<64 lowercase hex>` of the current source bytes.
    pub digest: String,
    /// Inclusive UTF-8 byte offset of the start of the replacement.
    pub start: u64,
    /// Exclusive UTF-8 byte offset of the end of the replacement.
    pub end: u64,
    /// Exact replacement text.
    pub replacement: String,
}

/// One actionable suggestion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Suggestion {
    /// Run a real, supported read-only inspection command.
    Inspect {
        /// How applicable the suggestion is.
        applicability: Applicability,
        /// What the command tells the caller.
        message: String,
        /// Complete process argument vector, when it is known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        argv: Option<Vec<String>>,
    },
    /// Replace the invocation with a corrected argument vector.
    ReplaceInvocation {
        /// How applicable the suggestion is.
        applicability: Applicability,
        /// What changed and why.
        message: String,
        /// Complete process argument vector, when it is known.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        argv: Option<Vec<String>>,
    },
    /// Choose one of the real visible candidates.
    ChooseCandidate {
        /// How applicable the suggestion is.
        applicability: Applicability,
        /// How to disambiguate.
        message: String,
        /// Real candidates; never a fuzzy match bound as an exact object.
        candidates: Vec<Candidate>,
    },
    /// Apply a digest-bound source edit.
    EditSource {
        /// How applicable the suggestion is.
        applicability: Applicability,
        /// What the edit does.
        message: String,
        /// Digest-bound edit.
        edit: SourceEdit,
    },
    /// Resolve a declared dependency or install a declared component.
    ResolveDependency {
        /// How applicable the suggestion is.
        applicability: Applicability,
        /// The real missing identity and the supported resolution path.
        message: String,
    },
    /// Request the minimal capability the operation needs.
    RequestAuthorization {
        /// How applicable the suggestion is.
        applicability: Applicability,
        /// The exact denied capability and the supported authorization path.
        message: String,
    },
    /// Report a defect with a safe, reproducible description.
    Report {
        /// How applicable the suggestion is.
        applicability: Applicability,
        /// What to include and where to report it.
        message: String,
    },
}

impl Suggestion {
    /// How applicable this suggestion is.
    pub fn applicability(&self) -> Applicability {
        match self {
            Suggestion::Inspect { applicability, .. }
            | Suggestion::ReplaceInvocation { applicability, .. }
            | Suggestion::ChooseCandidate { applicability, .. }
            | Suggestion::EditSource { applicability, .. }
            | Suggestion::ResolveDependency { applicability, .. }
            | Suggestion::RequestAuthorization { applicability, .. }
            | Suggestion::Report { applicability, .. } => *applicability,
        }
    }

    /// The human sentence describing the suggestion.
    pub fn message(&self) -> &str {
        match self {
            Suggestion::Inspect { message, .. }
            | Suggestion::ReplaceInvocation { message, .. }
            | Suggestion::ChooseCandidate { message, .. }
            | Suggestion::EditSource { message, .. }
            | Suggestion::ResolveDependency { message, .. }
            | Suggestion::RequestAuthorization { message, .. }
            | Suggestion::Report { message, .. } => message,
        }
    }

    /// The real candidates, when this suggestion is a disambiguation.
    pub fn candidates(&self) -> &[Candidate] {
        match self {
            Suggestion::ChooseCandidate { candidates, .. } => candidates,
            _ => &[],
        }
    }

    /// The complete argv, when this suggestion carries one.
    pub fn argv(&self) -> Option<&[String]> {
        match self {
            Suggestion::Inspect { argv, .. } | Suggestion::ReplaceInvocation { argv, .. } => {
                argv.as_deref()
            }
            _ => None,
        }
    }
}

/// One offline-available reference (spec section, help entry, runbook).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reference {
    /// Human readable title.
    pub title: String,
    /// Offline locator such as `spec/analysis.md#4-diagnostics`.
    pub target: String,
}

/// Structured, bounded guidance for one diagnostic.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Guidance {
    /// The provable failure reason; a restated generic message is not enough.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Typed, redacted expected fact.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected: Option<Value>,
    /// Typed, redacted observed fact.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual: Option<Value>,
    /// Bounded, ordered suggestions.
    pub suggestions: Vec<Suggestion>,
    /// Whether repeating the operation is safe.
    pub retry: RetrySafety,
    /// Offline-available references.
    pub references: Vec<Reference>,
}

impl Guidance {
    /// Start guidance with a provable reason.
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: Some(reason.into()),
            ..Self::default()
        }
    }

    /// Attach typed expected and observed facts.
    pub fn with_facts(mut self, expected: Value, actual: Value) -> Self {
        self.expected = Some(expected);
        self.actual = Some(actual);
        self
    }

    /// Attach the retry safety of the failed operation.
    pub fn with_retry(mut self, retry: RetrySafety) -> Self {
        self.retry = retry;
        self
    }

    /// Append one suggestion.
    pub fn with_suggestion(mut self, suggestion: Suggestion) -> Self {
        self.suggestions.push(suggestion);
        self
    }

    /// Append one offline reference.
    pub fn with_reference(mut self, title: impl Into<String>, target: impl Into<String>) -> Self {
        self.references.push(Reference {
            title: title.into(),
            target: target.into(),
        });
        self
    }

    /// Validate text bounds, suggestion shape, candidates, edits and size.
    pub fn validate(&self) -> Result<(), GuidanceError> {
        if let Some(reason) = &self.reason {
            check_text("reason", reason)?;
        }
        if self.suggestions.len() > MAX_SUGGESTIONS {
            return Err(GuidanceError::TooManySuggestions {
                actual: self.suggestions.len(),
                max: MAX_SUGGESTIONS,
            });
        }
        for suggestion in &self.suggestions {
            check_text("suggestion message", suggestion.message())?;
            match suggestion {
                Suggestion::Inspect { argv, .. } | Suggestion::ReplaceInvocation { argv, .. } => {
                    if let Some(argv) = argv {
                        validate_argv(argv)?;
                    }
                }
                Suggestion::ChooseCandidate {
                    applicability,
                    candidates,
                    ..
                } => {
                    if candidates.len() > MAX_CANDIDATES {
                        return Err(GuidanceError::TooManyCandidates {
                            actual: candidates.len(),
                            max: MAX_CANDIDATES,
                        });
                    }
                    if *applicability == Applicability::Ambiguous && candidates.is_empty() {
                        return Err(GuidanceError::MissingCandidates);
                    }
                    for candidate in candidates {
                        check_text("candidate id", &candidate.id)?;
                        if let Some(signature) = &candidate.signature {
                            check_text("candidate signature", signature)?;
                        }
                        if let Some(detail) = &candidate.detail {
                            check_text("candidate detail", detail)?;
                        }
                    }
                }
                Suggestion::EditSource { edit, .. } => {
                    check_text("edit document", &edit.document)?;
                    if !is_source_digest(&edit.digest) {
                        return Err(GuidanceError::InvalidEditDigest(edit.digest.clone()));
                    }
                    if edit.start > edit.end {
                        return Err(GuidanceError::InvalidEditRange {
                            start: edit.start,
                            end: edit.end,
                        });
                    }
                }
                _ => {}
            }
        }
        for reference in &self.references {
            check_text("reference title", &reference.title)?;
            check_text("reference target", &reference.target)?;
        }
        let encoded = serde_json::to_vec(self)
            .map_err(|error| GuidanceError::Unencodable(error.to_string()))?;
        if encoded.len() > MAX_GUIDANCE_BYTES {
            return Err(GuidanceError::TooLarge {
                bytes: encoded.len(),
                max: MAX_GUIDANCE_BYTES,
            });
        }
        Ok(())
    }

    /// Validate and wrap this guidance as the non-critical extension entry.
    pub fn to_extension(&self) -> Result<ExtensionValue, GuidanceError> {
        self.validate()?;
        let data = serde_json::to_value(self)
            .map_err(|error| GuidanceError::Unencodable(error.to_string()))?;
        Ok(ExtensionValue {
            critical: GUIDANCE_CRITICAL,
            data,
        })
    }

    /// Read guidance from an extension map.
    ///
    /// Returns `Ok(None)` when the capability is absent. A known capability
    /// whose wrapper contradicts the authoritative contract (for example a
    /// `critical: true` flag or an unparsable payload) is an error, never a
    /// silently ignored extension.
    pub fn from_extensions(extensions: &Extensions) -> Result<Option<Self>, GuidanceError> {
        let Some(entry) = extensions.get(GUIDANCE_CAPABILITY) else {
            return Ok(None);
        };
        if entry.critical != GUIDANCE_CRITICAL {
            return Err(GuidanceError::CriticalMismatch);
        }
        let guidance: Guidance = serde_json::from_value(entry.data.clone())
            .map_err(|error| GuidanceError::InvalidPayload(error.to_string()))?;
        guidance.validate()?;
        Ok(Some(guidance))
    }

    /// Validate and insert this guidance into an extension map.
    pub fn insert_into(&self, extensions: &mut Extensions) -> Result<(), GuidanceError> {
        let entry = self.to_extension()?;
        extensions
            .insert(GUIDANCE_CAPABILITY, entry)
            .map_err(GuidanceError::Extension)
    }
}

/// Why a guidance payload is invalid.
#[derive(Debug)]
pub enum GuidanceError {
    /// A text field is empty, too long or contains a NUL byte.
    InvalidText {
        /// Which field.
        field: &'static str,
        /// Why it is invalid.
        reason: &'static str,
    },
    /// An argv contains a NUL byte or is empty.
    InvalidArgv(&'static str),
    /// More than [`MAX_SUGGESTIONS`] suggestions.
    TooManySuggestions {
        /// Actual count.
        actual: usize,
        /// Contract maximum.
        max: usize,
    },
    /// More than [`MAX_CANDIDATES`] candidates.
    TooManyCandidates {
        /// Actual count.
        actual: usize,
        /// Contract maximum.
        max: usize,
    },
    /// An ambiguous suggestion listed no real candidates.
    MissingCandidates,
    /// An edit suggestion uses an invalid source digest.
    InvalidEditDigest(String),
    /// An edit suggestion has a reversed byte range.
    InvalidEditRange {
        /// Inclusive start.
        start: u64,
        /// Exclusive end.
        end: u64,
    },
    /// The encoded guidance exceeds [`MAX_GUIDANCE_BYTES`].
    TooLarge {
        /// Actual bytes.
        bytes: usize,
        /// Contract maximum.
        max: usize,
    },
    /// The payload could not be encoded as JSON.
    Unencodable(String),
    /// A known extension's `critical` flag contradicts the contract.
    CriticalMismatch,
    /// The `data` payload of a known capability is not valid.
    InvalidPayload(String),
    /// The extension map rejected the entry.
    Extension(ExtensionError),
}

impl fmt::Display for GuidanceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GuidanceError::InvalidText { field, reason } => {
                write!(f, "invalid guidance {field}: {reason}")
            }
            GuidanceError::InvalidArgv(reason) => write!(f, "invalid suggested argv: {reason}"),
            GuidanceError::TooManySuggestions { actual, max } => write!(
                f,
                "guidance has {actual} suggestions; at most {max} are allowed"
            ),
            GuidanceError::TooManyCandidates { actual, max } => write!(
                f,
                "guidance lists {actual} candidates; at most {max} are allowed"
            ),
            GuidanceError::MissingCandidates => {
                write!(
                    f,
                    "ambiguous guidance must list at least one real candidate"
                )
            }
            GuidanceError::InvalidEditDigest(digest) => write!(
                f,
                "source edit digest `{digest}` must be `sha256:` plus 64 lowercase hex characters"
            ),
            GuidanceError::InvalidEditRange { start, end } => {
                write!(f, "source edit range {start}..{end} is reversed")
            }
            GuidanceError::TooLarge { bytes, max } => {
                write!(f, "guidance is {bytes} bytes; the limit is {max} bytes")
            }
            GuidanceError::Unencodable(error) => write!(f, "cannot encode guidance: {error}"),
            GuidanceError::CriticalMismatch => write!(
                f,
                "`{GUIDANCE_CAPABILITY}` is non-critical by contract; a critical wrapper is invalid"
            ),
            GuidanceError::InvalidPayload(error) => {
                write!(f, "`{GUIDANCE_CAPABILITY}` payload is invalid: {error}")
            }
            GuidanceError::Extension(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for GuidanceError {}

fn check_text(field: &'static str, text: &str) -> Result<(), GuidanceError> {
    if text.contains('\0') {
        return Err(GuidanceError::InvalidText {
            field,
            reason: "must not contain NUL bytes",
        });
    }
    if text.is_empty() {
        return Err(GuidanceError::InvalidText {
            field,
            reason: "must not be empty",
        });
    }
    if text.len() > MAX_GUIDANCE_TEXT_BYTES {
        return Err(GuidanceError::InvalidText {
            field,
            reason: "is longer than the guidance text limit",
        });
    }
    Ok(())
}

fn validate_argv(argv: &[String]) -> Result<(), GuidanceError> {
    if argv.is_empty() {
        return Err(GuidanceError::InvalidArgv("must not be empty"));
    }
    for argument in argv {
        if argument.contains('\0') {
            return Err(GuidanceError::InvalidArgv("arguments must not contain NUL"));
        }
        if argument.len() > MAX_GUIDANCE_TEXT_BYTES {
            return Err(GuidanceError::InvalidArgv("an argument is too long"));
        }
    }
    Ok(())
}

fn is_source_digest(digest: &str) -> bool {
    let Some(hex) = digest.strip_prefix("sha256:") else {
        return false;
    };
    hex.len() == 64
        && hex
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn guidance_round_trips_through_the_extension_map() {
        let guidance = Guidance::new("function `求和` requires two arguments")
            .with_retry(RetrySafety::Conditional)
            .with_suggestion(Suggestion::Inspect {
                applicability: Applicability::Exact,
                message: "inspect the real signature".into(),
                argv: Some(vec![
                    "marqdo".into(),
                    "inspect".into(),
                    "index.mq.md".into(),
                    "--signature".into(),
                ]),
            })
            .with_reference("Analysis diagnostics", "spec/analysis.md#4-diagnostics");
        let mut extensions = Extensions::new();
        guidance.insert_into(&mut extensions).unwrap();
        let entry = extensions.get(GUIDANCE_CAPABILITY).unwrap();
        assert!(!entry.critical);

        let decoded = Guidance::from_extensions(&extensions).unwrap().unwrap();
        assert_eq!(decoded, guidance);
    }

    #[test]
    fn empty_guidance_is_absent_and_missing_extension_is_none() {
        let extensions = Extensions::new();
        assert!(Guidance::from_extensions(&extensions).unwrap().is_none());
    }

    #[test]
    fn a_critical_guidance_wrapper_is_rejected() {
        let mut extensions = Extensions::new();
        extensions
            .insert(
                GUIDANCE_CAPABILITY,
                ExtensionValue::critical(json!({"reason": "x"})),
            )
            .unwrap();
        assert!(matches!(
            Guidance::from_extensions(&extensions),
            Err(GuidanceError::CriticalMismatch)
        ));
    }

    #[test]
    fn ambiguous_guidance_requires_real_candidates() {
        let guidance =
            Guidance::new("ambiguous function").with_suggestion(Suggestion::ChooseCandidate {
                applicability: Applicability::Ambiguous,
                message: "choose a visible function".into(),
                candidates: Vec::new(),
            });
        assert!(matches!(
            guidance.validate(),
            Err(GuidanceError::MissingCandidates)
        ));
    }

    #[test]
    fn suggestions_are_bounded_and_argv_is_not_shell_text() {
        let mut guidance = Guidance::new("too much");
        for _ in 0..MAX_SUGGESTIONS + 1 {
            guidance = guidance.with_suggestion(Suggestion::Report {
                applicability: Applicability::Unknown,
                message: "report".into(),
            });
        }
        assert!(matches!(
            guidance.validate(),
            Err(GuidanceError::TooManySuggestions { .. })
        ));

        let guidance = Guidance::new("nul").with_suggestion(Suggestion::Inspect {
            applicability: Applicability::Exact,
            message: "inspect".into(),
            argv: Some(vec!["marqdo".into(), "a\0b".into()]),
        });
        assert!(matches!(
            guidance.validate(),
            Err(GuidanceError::InvalidArgv(_))
        ));
    }

    #[test]
    fn source_edits_are_digest_bound_and_ordered() {
        let edit = SourceEdit {
            document: "index.mq.md".into(),
            digest: "sha256:".to_string() + &"a".repeat(64),
            start: 10,
            end: 5,
            replacement: "x".into(),
        };
        let guidance = Guidance::new("edit").with_suggestion(Suggestion::EditSource {
            applicability: Applicability::Exact,
            message: "replace".into(),
            edit,
        });
        assert!(matches!(
            guidance.validate(),
            Err(GuidanceError::InvalidEditRange { .. })
        ));
    }

    #[test]
    fn retry_never_defaults_to_safe() {
        assert_eq!(Guidance::default().retry, RetrySafety::Unknown);
        assert_eq!(Applicability::default(), Applicability::Unknown);
    }
}
