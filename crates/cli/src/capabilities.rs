//! Stable capability identities and the offline capability report (ADR-0075).
//!
//! A protocol *generation* identifies an incompatible core contract. A
//! *capability identity* names one independently consumable semantic. Ordinary
//! capability growth adds identities and never changes a generation. This
//! module is the single in-tree list the CLI reports from
//! `inspect --environment` and validates Tool requirements against; it derives
//! the current generations from the protocol owners instead of keeping a
//! second hand-written version table.
//!
//! The report describes this build only. It is not an authorization: grants,
//! installed dependencies and runtime budgets are still checked at the call.

use serde_json::{json, Value};

/// Protocol that carries the static Analysis document.
pub const ANALYSIS_PROTOCOL: &str = "marqdo.analysis";
/// Protocol that carries execution observation events and snapshots.
pub const OBSERVATION_PROTOCOL: &str = "marqdo.observation";
/// Protocol that carries CLI Tool manifests and dispatch.
pub const CLI_TOOL_PROTOCOL: &str = "marqdo.cli-tool";
/// Shared diagnostic object contract projected into machine output.
pub const DIAGNOSTIC_PROTOCOL: &str = "marqdo.diagnostic";

/// Independently consumable capability identities.
pub mod feature {
    /// Analysis exposes the public Markdown document AST with exact spans.
    pub const ANALYSIS_DOCUMENT_AST: &str = "marqdo.analysis.document_ast";
    /// Analysis exposes declared and inferred function signatures.
    pub const ANALYSIS_FUNCTION_SIGNATURE: &str = "marqdo.analysis.function_signature";
    /// Analysis exposes static call bindings.
    pub const ANALYSIS_CALL_BINDINGS: &str = "marqdo.analysis.call_bindings";
    /// Analysis documents accept the bounded top-level extension mount point.
    pub const ANALYSIS_EXTENSIONS: &str = "marqdo.analysis.extensions";
    /// Observation has the stable lifecycle and single terminal event.
    pub const OBSERVATION_LIFECYCLE: &str = "marqdo.observation.lifecycle";
    /// Observation supports explicitly selected value capture.
    pub const OBSERVATION_VALUE_SELECTION: &str = "marqdo.observation.value_selection";
    /// Observation has the stable `extension` event carrier.
    pub const OBSERVATION_EXTENSION_EVENTS: &str = "marqdo.observation.extension_events";
    /// Diagnostics carry bounded structured guidance.
    pub const DIAGNOSTIC_GUIDANCE: &str = "marqdo.diagnostic.guidance";
    /// CLI Tool manifests require a generation plus capabilities.
    pub const TOOL_REQUIRES_CAPABILITIES: &str = "marqdo.tool.requires_capabilities";
}

/// Analysis capabilities, lexicographically sorted (the canonical order).
pub const ANALYSIS_FEATURES: &[&str] = &[
    feature::ANALYSIS_CALL_BINDINGS,
    feature::ANALYSIS_DOCUMENT_AST,
    feature::ANALYSIS_EXTENSIONS,
    feature::ANALYSIS_FUNCTION_SIGNATURE,
    feature::DIAGNOSTIC_GUIDANCE,
];

/// Observation capabilities, lexicographically sorted.
pub const OBSERVATION_FEATURES: &[&str] = &[
    feature::DIAGNOSTIC_GUIDANCE,
    feature::OBSERVATION_EXTENSION_EVENTS,
    feature::OBSERVATION_LIFECYCLE,
    feature::OBSERVATION_VALUE_SELECTION,
];

/// CLI Tool capabilities, lexicographically sorted.
pub const CLI_TOOL_FEATURES: &[&str] = &[feature::TOOL_REQUIRES_CAPABILITIES];

/// Diagnostic object capabilities, lexicographically sorted.
pub const DIAGNOSTIC_FEATURES: &[&str] = &[feature::DIAGNOSTIC_GUIDANCE];

/// Protocols a Tool manifest may require.
pub const REQUIRABLE_PROTOCOLS: &[&str] =
    &[ANALYSIS_PROTOCOL, OBSERVATION_PROTOCOL, DIAGNOSTIC_PROTOCOL];

/// Current generation of one protocol, or `None` if the CLI has no such
/// protocol.
pub fn protocol_generation(protocol: &str) -> Option<u32> {
    match protocol {
        ANALYSIS_PROTOCOL => Some(crate::analysis::SCHEMA_VERSION),
        OBSERVATION_PROTOCOL => Some(crate::observation::SCHEMA_VERSION),
        DIAGNOSTIC_PROTOCOL => Some(DIAGNOSTIC_GENERATION),
        CLI_TOOL_PROTOCOL => Some(crate::tool::PROTOCOL_VERSION),
        _ => None,
    }
}

/// Capabilities this build provides for one protocol, or `None` if the CLI has
/// no such protocol.
pub fn protocol_features(protocol: &str) -> Option<&'static [&'static str]> {
    match protocol {
        ANALYSIS_PROTOCOL => Some(ANALYSIS_FEATURES),
        OBSERVATION_PROTOCOL => Some(OBSERVATION_FEATURES),
        DIAGNOSTIC_PROTOCOL => Some(DIAGNOSTIC_FEATURES),
        CLI_TOOL_PROTOCOL => Some(CLI_TOOL_FEATURES),
        _ => None,
    }
}

/// Generation of the shared diagnostic object contract.
///
/// The diagnostic object is projected into Analysis, Observation and CLI
/// machine output; it has no separate document schema of its own. Generation 1
/// is the first generation that permits bounded extension mount points.
pub const DIAGNOSTIC_GENERATION: u32 = 1;

/// The offline `protocols` object of the environment report.
pub fn protocols_json() -> Value {
    json!({
        "markdown_profile": crate::analysis::MARKDOWN_PROFILE,
        ANALYSIS_PROTOCOL: {
            "generation": crate::analysis::SCHEMA_VERSION,
            "features": ANALYSIS_FEATURES,
        },
        OBSERVATION_PROTOCOL: {
            "generation": crate::observation::SCHEMA_VERSION,
            "features": OBSERVATION_FEATURES,
        },
        CLI_TOOL_PROTOCOL: {
            "generation": crate::tool::PROTOCOL_VERSION,
            "api_revision": crate::tool::API_REVISION,
            "features": CLI_TOOL_FEATURES,
        },
        DIAGNOSTIC_PROTOCOL: {
            "generation": DIAGNOSTIC_GENERATION,
            "features": DIAGNOSTIC_FEATURES,
        },
        "plugin_abi": {
            "version": marqdo_plugin_abi::ABI_VERSION_STRING,
            "major": marqdo_plugin_abi::ABI_MAJOR,
            "minor": marqdo_plugin_abi::ABI_MINOR,
        },
        "provider_manifest": crate::provider_manifest::PROVIDER_SCHEMA_VERSION,
        "package_lock": marqdo_package::LOCK_VERSION,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_lists_are_canonical_and_unique() {
        for features in [
            ANALYSIS_FEATURES,
            OBSERVATION_FEATURES,
            CLI_TOOL_FEATURES,
            DIAGNOSTIC_FEATURES,
        ] {
            let mut sorted = features.to_vec();
            sorted.sort_unstable();
            sorted.dedup();
            assert_eq!(
                sorted, features,
                "capability lists must be sorted and unique"
            );
            for feature in features {
                assert!(
                    marqdo_value::is_valid_extension_id(feature),
                    "invalid capability id `{feature}`"
                );
            }
        }
    }

    #[test]
    fn report_matches_the_current_protocol_owners() {
        let report = protocols_json();
        assert_eq!(
            report[ANALYSIS_PROTOCOL]["generation"],
            crate::analysis::SCHEMA_VERSION
        );
        assert_eq!(
            report[OBSERVATION_PROTOCOL]["generation"],
            crate::observation::SCHEMA_VERSION
        );
        assert_eq!(
            report[CLI_TOOL_PROTOCOL]["generation"],
            crate::tool::PROTOCOL_VERSION
        );
        assert_eq!(
            report[DIAGNOSTIC_PROTOCOL]["generation"],
            DIAGNOSTIC_GENERATION
        );
        assert!(report[ANALYSIS_PROTOCOL]["features"]
            .as_array()
            .unwrap()
            .iter()
            .any(|feature| feature == feature::ANALYSIS_EXTENSIONS));
    }

    #[test]
    fn every_requirable_protocol_has_a_generation_and_features() {
        for protocol in REQUIRABLE_PROTOCOLS {
            assert!(protocol_generation(protocol).is_some(), "{protocol}");
            assert!(protocol_features(protocol).is_some(), "{protocol}");
        }
        assert_eq!(protocol_generation("marqdo.unknown"), None);
    }
}
