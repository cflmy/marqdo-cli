//! Bounded, identity-named extension payloads.
//!
//! This module implements the one extension wrapper defined by
//! `spec/protocol-evolution.md`:
//!
//! ```json
//! "extensions": {
//!   "marqdo.diagnostic.guidance": {
//!     "critical": false,
//!     "data": {"reason": "..."}
//!   }
//! }
//! ```
//!
//! The wrapper has exactly two members. `critical` is a JSON boolean that
//! states the minimum a consumer must honour; it never grants authority.
//! `data` is explained only by the named capability contract. Membership of
//! the map is the capability identity: a consumer that does not know an entry
//! may skip its `data` when `critical` is `false`, but it must still validate
//! the wrapper, the identity, the resource budget and the mount point.
//!
//! The types here are pure data and validation. They must stay free of file,
//! network, process and CLI dependencies so one model can be shared by the
//! frontend, runtime, host and CLI projection layers.

use std::collections::BTreeMap;
use std::fmt;

use serde::de::{self, Deserializer, MapAccess, Visitor};
use serde::ser::Serializer;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Maximum number of extensions on one mount point.
pub const MAX_EXTENSIONS: usize = 64;
/// Maximum UTF-8 byte length of one capability identity.
pub const MAX_EXTENSION_ID_BYTES: usize = 128;
/// Maximum length of one dot-separated capability identity segment.
pub const MAX_EXTENSION_SEGMENT_BYTES: usize = 64;
/// Maximum JSON nesting depth of one extension `data` value.
pub const MAX_EXTENSION_DATA_DEPTH: usize = 32;
/// Maximum encoded byte size of one extension `data` value.
pub const MAX_EXTENSION_DATA_BYTES: usize = 256 * 1024;
/// Maximum encoded byte size of one complete extension map.
pub const MAX_EXTENSION_TOTAL_BYTES: usize = 1024 * 1024;

/// One extension entry.
///
/// `critical` is required and must be a JSON boolean. `data` is the payload
/// described by the capability contract named by the map key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExtensionValue {
    /// Whether a consumer that does not understand this capability must reject
    /// the affected operation instead of ignoring the entry.
    pub critical: bool,
    /// Capability-specific payload. Interpreted only by the capability owner.
    pub data: Value,
}

impl ExtensionValue {
    /// Build a non-critical extension entry.
    pub fn non_critical(data: Value) -> Self {
        Self {
            critical: false,
            data,
        }
    }

    /// Build a critical extension entry.
    pub fn critical(data: Value) -> Self {
        Self {
            critical: true,
            data,
        }
    }
}

/// Why an extension map or identity is invalid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtensionError {
    /// A capability identity does not follow the stable naming rule.
    InvalidId(String),
    /// More than [`MAX_EXTENSIONS`] entries were supplied.
    TooMany {
        /// Actual number of entries.
        actual: usize,
        /// Contract maximum.
        max: usize,
    },
    /// One `data` payload is larger than the per-entry budget.
    DataTooLarge {
        /// Capability identity.
        id: String,
        /// Actual encoded bytes.
        bytes: usize,
        /// Contract maximum.
        max: usize,
    },
    /// One `data` payload nests deeper than the per-entry budget.
    DataTooDeep {
        /// Capability identity.
        id: String,
        /// Actual nesting depth.
        depth: usize,
        /// Contract maximum.
        max: usize,
    },
    /// The complete map is larger than the total budget.
    TotalTooLarge {
        /// Actual encoded bytes.
        bytes: usize,
        /// Contract maximum.
        max: usize,
    },
    /// A duplicate capability identity was supplied by the same document.
    DuplicateId(String),
    /// The extension could not be encoded as JSON.
    Unencodable(String),
}

impl fmt::Display for ExtensionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExtensionError::InvalidId(id) => write!(
                f,
                "invalid extension capability id `{id}`; use lowercase ASCII dotted segments \
                 such as `marqdo.diagnostic.guidance`"
            ),
            ExtensionError::TooMany { actual, max } => write!(
                f,
                "too many extensions: {actual} supplied, at most {max} are allowed on one mount point"
            ),
            ExtensionError::DataTooLarge { id, bytes, max } => write!(
                f,
                "extension `{id}` data is {bytes} bytes; the per-extension limit is {max} bytes"
            ),
            ExtensionError::DataTooDeep { id, depth, max } => write!(
                f,
                "extension `{id}` data nests {depth} levels; the per-extension limit is {max}"
            ),
            ExtensionError::TotalTooLarge { bytes, max } => write!(
                f,
                "extensions are {bytes} bytes; the per-mount-point limit is {max} bytes"
            ),
            ExtensionError::DuplicateId(id) => write!(
                f,
                "duplicate extension capability id `{id}`; a document may not repeat an extension"
            ),
            ExtensionError::Unencodable(error) => {
                write!(f, "cannot encode extension data: {error}")
            }
        }
    }
}

impl std::error::Error for ExtensionError {}

/// Whether a capability identity follows the stable namespace rule.
///
/// An identity is 1..=128 ASCII bytes of 2..=n dot-separated segments. Every
/// segment is 1..=64 bytes, starts with a lowercase ASCII letter and continues
/// with lowercase letters, digits, `_` or `-`. Paths, URIs, wildcards,
/// uppercase and empty segments are rejected. Ownership (`marqdo.` is reserved for official
/// contracts; other owners use a reverse-domain prefix) is a policy checked by
/// the producing contract, not by this syntax helper.
pub fn is_valid_extension_id(id: &str) -> bool {
    if id.is_empty() || id.len() > MAX_EXTENSION_ID_BYTES || !id.is_ascii() {
        return false;
    }
    let mut segments = 0usize;
    for segment in id.split('.') {
        segments += 1;
        let bytes = segment.as_bytes();
        if bytes.is_empty() || bytes.len() > MAX_EXTENSION_SEGMENT_BYTES {
            return false;
        }
        if !bytes[0].is_ascii_lowercase() {
            return false;
        }
        if !bytes.iter().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-' || *byte == b'_'
        }) {
            return false;
        }
    }
    segments >= 2
}

/// Whether `id` is in the reserved official `marqdo.` namespace.
pub fn is_official_extension_id(id: &str) -> bool {
    id.starts_with("marqdo.") && is_valid_extension_id(id)
}

/// A validated extension map.
///
/// The map is ordered by capability identity so the same logical extensions
/// always encode to the same bytes. Construction and deserialization validate
/// identity syntax, item count, payload depth/size and the total budget; a
/// duplicate identity is an error rather than a last-value-wins overwrite.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Extensions(BTreeMap<String, ExtensionValue>);

impl Extensions {
    /// An empty extension map. Absent and empty have the same meaning.
    pub fn new() -> Self {
        Self(BTreeMap::new())
    }

    /// Whether no extension is present.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Number of extensions.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Look up one entry.
    pub fn get(&self, id: &str) -> Option<&ExtensionValue> {
        self.0.get(id)
    }

    /// Look up the `data` payload of one entry.
    pub fn data(&self, id: &str) -> Option<&Value> {
        self.0.get(id).map(|entry| &entry.data)
    }

    /// Iterate entries in capability-identity order.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &ExtensionValue)> {
        self.0.iter()
    }

    /// Borrow the underlying map.
    pub fn as_map(&self) -> &BTreeMap<String, ExtensionValue> {
        &self.0
    }

    /// Insert one validated entry.
    ///
    /// Returns [`ExtensionError::DuplicateId`] when the identity already
    /// exists; the map is not modified in that case.
    pub fn insert(
        &mut self,
        id: impl Into<String>,
        value: ExtensionValue,
    ) -> Result<(), ExtensionError> {
        let id = id.into();
        validate_id(&id)?;
        if self.0.contains_key(&id) {
            return Err(ExtensionError::DuplicateId(id));
        }
        if self.0.len() >= MAX_EXTENSIONS {
            return Err(ExtensionError::TooMany {
                actual: self.0.len() + 1,
                max: MAX_EXTENSIONS,
            });
        }
        validate_value(&id, &value.data)?;
        self.0.insert(id, value);
        self.validate_total()
    }

    /// Insert an entry, replacing an existing one, after validation.
    /// Only producers that own the mount point should need this.
    pub fn insert_replace(
        &mut self,
        id: impl Into<String>,
        value: ExtensionValue,
    ) -> Result<(), ExtensionError> {
        let id = id.into();
        validate_id(&id)?;
        if !self.0.contains_key(&id) && self.0.len() >= MAX_EXTENSIONS {
            return Err(ExtensionError::TooMany {
                actual: self.0.len() + 1,
                max: MAX_EXTENSIONS,
            });
        }
        validate_value(&id, &value.data)?;
        self.0.insert(id, value);
        self.validate_total()
    }

    /// Remove one entry.
    pub fn remove(&mut self, id: &str) -> Option<ExtensionValue> {
        self.0.remove(id)
    }

    /// Validate the complete map, including identities and budgets.
    pub fn validate(&self) -> Result<(), ExtensionError> {
        if self.0.len() > MAX_EXTENSIONS {
            return Err(ExtensionError::TooMany {
                actual: self.0.len(),
                max: MAX_EXTENSIONS,
            });
        }
        for (id, entry) in &self.0 {
            validate_id(id)?;
            validate_value(id, &entry.data)?;
        }
        self.validate_total()
    }

    /// The first entry that is `critical: true` but not in `known`.
    ///
    /// A consumer that understands only `known` capability identities must
    /// reject the affected operation when this returns `Some`. Unknown
    /// non-critical entries are data the consumer can skip after wrapper and
    /// budget validation.
    pub fn first_unknown_critical(&self, known: &[&str]) -> Option<&str> {
        self.0
            .iter()
            .find(|(id, entry)| entry.critical && !known.contains(&id.as_str()))
            .map(|(id, _)| id.as_str())
    }

    /// Parse and validate an extension map from raw JSON bytes.
    ///
    /// Unlike a plain map decode, duplicate capability identities are rejected
    /// instead of silently keeping the last value.
    pub fn from_json_slice(bytes: &[u8]) -> Result<Self, ExtensionDecodeError> {
        // Decode directly through this type's `Deserialize`: going through a
        // plain `serde_json::Value` first would silently keep only the last
        // duplicate member before the duplicate check could run.
        let extensions: Self =
            serde_json::from_slice(bytes).map_err(ExtensionDecodeError::InvalidJson)?;
        extensions
            .validate()
            .map_err(ExtensionDecodeError::InvalidExtension)?;
        Ok(extensions)
    }

    /// Validate an already parsed JSON value as an extension map.
    ///
    /// A parsed `Value` has already collapsed duplicate object members, so this
    /// path can only reject duplicate capability identities that survive in the
    /// parsed map. A boundary that reads untrusted bytes must use
    /// [`Extensions::from_json_slice`] (capability-map duplicates) plus a strict
    /// decoder that rejects duplicate object keys at every depth.
    pub fn from_json_value(value: Value) -> Result<Self, ExtensionDecodeError> {
        let extensions: Self =
            serde_json::from_value(value).map_err(ExtensionDecodeError::InvalidJson)?;
        extensions
            .validate()
            .map_err(ExtensionDecodeError::InvalidExtension)?;
        Ok(extensions)
    }

    fn validate_total(&self) -> Result<(), ExtensionError> {
        let encoded = serde_json::to_vec(&self.0).map_err(|error| {
            ExtensionError::Unencodable(format!("cannot encode extensions: {error}"))
        })?;
        if encoded.len() > MAX_EXTENSION_TOTAL_BYTES {
            return Err(ExtensionError::TotalTooLarge {
                bytes: encoded.len(),
                max: MAX_EXTENSION_TOTAL_BYTES,
            });
        }
        Ok(())
    }
}

/// Failure to decode an extension map from JSON.
#[derive(Debug)]
pub enum ExtensionDecodeError {
    /// The bytes are not a valid JSON extension map with unique members.
    InvalidJson(serde_json::Error),
    /// The decoded map violates an extension invariant.
    InvalidExtension(ExtensionError),
}

impl fmt::Display for ExtensionDecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ExtensionDecodeError::InvalidJson(error) => {
                write!(f, "invalid extension JSON: {error}")
            }
            ExtensionDecodeError::InvalidExtension(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for ExtensionDecodeError {}

impl Serialize for Extensions {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Extensions {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ExtensionsVisitor;

        impl<'de> Visitor<'de> for ExtensionsVisitor {
            type Value = Extensions;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a map from capability id to {critical, data}")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut access: A) -> Result<Self::Value, A::Error> {
                let mut extensions = Extensions::new();
                while let Some((id, value)) = access.next_entry::<String, ExtensionValue>()? {
                    let id = id.trim();
                    if extensions.0.contains_key(id) {
                        return Err(de::Error::custom(ExtensionError::DuplicateId(
                            id.to_string(),
                        )));
                    }
                    extensions
                        .insert(id.to_string(), value)
                        .map_err(de::Error::custom)?;
                }
                extensions.validate().map_err(de::Error::custom)?;
                Ok(extensions)
            }
        }

        deserializer.deserialize_map(ExtensionsVisitor)
    }
}

fn validate_id(id: &str) -> Result<(), ExtensionError> {
    if is_valid_extension_id(id) {
        Ok(())
    } else {
        Err(ExtensionError::InvalidId(id.to_string()))
    }
}

fn validate_value(id: &str, data: &Value) -> Result<(), ExtensionError> {
    let encoded = serde_json::to_vec(data).map_err(|error| {
        ExtensionError::Unencodable(format!("cannot encode extension `{id}`: {error}"))
    })?;
    if encoded.len() > MAX_EXTENSION_DATA_BYTES {
        return Err(ExtensionError::DataTooLarge {
            id: id.to_string(),
            bytes: encoded.len(),
            max: MAX_EXTENSION_DATA_BYTES,
        });
    }
    let depth = json_depth(data);
    if depth > MAX_EXTENSION_DATA_DEPTH {
        return Err(ExtensionError::DataTooDeep {
            id: id.to_string(),
            depth,
            max: MAX_EXTENSION_DATA_DEPTH,
        });
    }
    Ok(())
}

/// Nesting depth of a JSON value; scalars are depth 0, one container is 1.
fn json_depth(value: &Value) -> usize {
    let mut max = 0usize;
    let mut stack: Vec<(&Value, usize)> = vec![(value, 0)];
    while let Some((value, depth)) = stack.pop() {
        max = max.max(depth);
        if max > MAX_EXTENSION_DATA_DEPTH {
            return max;
        }
        match value {
            Value::Array(items) => {
                stack.extend(items.iter().map(|item| (item, depth + 1)));
            }
            Value::Object(map) => {
                stack.extend(map.values().map(|item| (item, depth + 1)));
            }
            _ => {}
        }
    }
    max
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn accepts_well_formed_extension_maps() {
        let mut extensions = Extensions::new();
        extensions
            .insert(
                "marqdo.diagnostic.guidance",
                ExtensionValue::non_critical(json!({"reason": "missing argument"})),
            )
            .unwrap();
        extensions
            .insert(
                "com.example.metrics",
                ExtensionValue::critical(json!({"sample": 1})),
            )
            .unwrap();
        assert_eq!(extensions.len(), 2);
        assert_eq!(
            extensions.data("marqdo.diagnostic.guidance"),
            Some(&json!({"reason": "missing argument"}))
        );
        let encoded = serde_json::to_string(&extensions).unwrap();
        let decoded: Extensions = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, extensions);
        // `guidance` is non-critical and `com.example.metrics` is known, so
        // nothing blocks the baseline consumer.
        assert_eq!(
            decoded.first_unknown_critical(&["com.example.metrics"]),
            None
        );
    }

    #[test]
    fn rejects_invalid_capability_identities() {
        for id in [
            "",
            "guidance",
            ".marqdo",
            "marqdo.",
            "marqdo..guidance",
            "Marqdo.diagnostic",
            "marqdo.diagnostic.guidance!",
            "marqdo.diagnostic:guidance",
            "1marqdo.diagnostic",
            "marqdo.diagnostic.guidance/extra",
            "marqdo.diagnostic.guidance#x",
        ] {
            assert!(!is_valid_extension_id(id), "accepted `{id}`");
            let mut extensions = Extensions::new();
            assert!(extensions
                .insert(id, ExtensionValue::non_critical(json!(null)))
                .is_err());
        }
        assert!(is_valid_extension_id("marqdo.diagnostic.guidance"));
        assert!(is_valid_extension_id("com.example.tool-1.metrics"));
    }

    #[test]
    fn rejects_duplicate_ids_instead_of_overwriting() {
        let text = r#"{"marqdo.a.one":{"critical":false,"data":1},"marqdo.a.one":{"critical":true,"data":2}}"#;
        let error = Extensions::from_json_slice(text.as_bytes()).unwrap_err();
        assert!(error.to_string().contains("duplicate"), "{error}");

        let mut extensions = Extensions::new();
        extensions
            .insert("marqdo.a.one", ExtensionValue::non_critical(json!(1)))
            .unwrap();
        assert!(matches!(
            extensions.insert("marqdo.a.one", ExtensionValue::non_critical(json!(2))),
            Err(ExtensionError::DuplicateId(_))
        ));
    }

    #[test]
    fn enforces_per_entry_and_total_budgets() {
        let mut extensions = Extensions::new();
        let big = "x".repeat(MAX_EXTENSION_DATA_BYTES + 1);
        assert!(matches!(
            extensions.insert("marqdo.a.big", ExtensionValue::non_critical(json!(big))),
            Err(ExtensionError::DataTooLarge { .. })
        ));

        let deep = nested(MAX_EXTENSION_DATA_DEPTH + 2);
        assert!(matches!(
            extensions.insert("marqdo.a.deep", ExtensionValue::non_critical(deep)),
            Err(ExtensionError::DataTooDeep { .. })
        ));

        let mut many = Extensions::new();
        for index in 0..=MAX_EXTENSIONS {
            let result = many.insert(
                format!("marqdo.bulk.item-{index}"),
                ExtensionValue::non_critical(json!(0)),
            );
            if index == MAX_EXTENSIONS {
                assert!(matches!(result, Err(ExtensionError::TooMany { .. })));
            } else {
                result.unwrap();
            }
        }
    }

    #[test]
    fn unknown_critical_is_reported_and_non_critical_is_skippable() {
        let mut extensions = Extensions::new();
        extensions
            .insert("marqdo.a.known", ExtensionValue::non_critical(json!(1)))
            .unwrap();
        extensions
            .insert("marqdo.a.unknown", ExtensionValue::non_critical(json!(2)))
            .unwrap();
        assert_eq!(extensions.first_unknown_critical(&["marqdo.a.known"]), None);

        extensions
            .insert("marqdo.a.required", ExtensionValue::critical(json!(3)))
            .unwrap();
        assert_eq!(
            extensions.first_unknown_critical(&["marqdo.a.known"]),
            Some("marqdo.a.required")
        );
    }

    fn nested(depth: usize) -> Value {
        let mut value = json!(null);
        for _ in 0..depth {
            value = json!([value]);
        }
        value
    }
}
