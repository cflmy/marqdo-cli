//! Stable capability identities and the offline capability report (ADR-0077,
//! superseding the generation model of ADR-0075).
//!
//! A public boundary is identified by its stable protocol name only
//! (`marqdo.analysis`, `marqdo.observation`, `marqdo.cli-tool`,
//! `marqdo.diagnostic`). There is no protocol revision, generation or version
//! counter: one current contract, one producer and one validator. Growth
//! happens by adding a named capability identity under that same contract.
//! This module is the single in-tree list the CLI reports from
//! `inspect --environment` and validates Tool requirements against.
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
    /// CLI Tool manifests require only the capabilities they actually consume.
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

/// The offline `protocols` object of the environment report.
///
/// Each entry is `{features}`. A protocol identity is not a version: it names
/// the one current contract, and the capability list is this build's real
/// implementation fact.
pub fn protocols_json() -> Value {
    json!({
        "markdown_profile": crate::analysis::MARKDOWN_PROFILE,
        ANALYSIS_PROTOCOL: {
            "features": ANALYSIS_FEATURES,
        },
        OBSERVATION_PROTOCOL: {
            "features": OBSERVATION_FEATURES,
        },
        CLI_TOOL_PROTOCOL: {
            "features": CLI_TOOL_FEATURES,
        },
        DIAGNOSTIC_PROTOCOL: {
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
    fn report_is_versionless_and_lists_real_capabilities() {
        let report = protocols_json();
        for protocol in [
            ANALYSIS_PROTOCOL,
            OBSERVATION_PROTOCOL,
            CLI_TOOL_PROTOCOL,
            DIAGNOSTIC_PROTOCOL,
        ] {
            let entry = report[protocol].as_object().unwrap();
            assert_eq!(entry.keys().collect::<Vec<_>>(), vec!["features"]);
            assert!(!entry.contains_key("generation"), "{protocol}");
            assert!(!entry.contains_key("api_revision"), "{protocol}");
        }
        assert!(report[ANALYSIS_PROTOCOL]["features"]
            .as_array()
            .unwrap()
            .iter()
            .any(|feature| feature == feature::ANALYSIS_EXTENSIONS));
    }

    #[test]
    fn every_requirable_protocol_has_features() {
        for protocol in REQUIRABLE_PROTOCOLS {
            assert!(protocol_features(protocol).is_some(), "{protocol}");
        }
        assert_eq!(protocol_features("marqdo.unknown"), None);
    }
}
