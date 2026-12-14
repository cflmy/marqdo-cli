# ADR-0079 — Signature diagnostic locations

Status: Implemented in the development candidate. Related to
[ADR-0076](0076-actionable-diagnostic-contract.md) and the
[current mapping](../../spec/mapping.md#6-functions-signatures-and-calls).

An inline code span in an Exec paragraph counts as a payload. An author can
therefore see `sem.signature_position` at a declaration even when the cause is
several lines earlier, including in another heading segment. The frontend
keeps the first executable payload's source location while mapping each
function. A late declaration reports that location as a related note. A
duplicate reports the accepted declaration. A bounded preview can display a
short decimal literal, such as `0`. Other payloads use a location without
echoing their contents. Guidance explains how to move the declaration, keep a
single signature or put inert examples in a Knowledge section.

The frontend parses parameter entries and default expressions in payload bytes
and maps their ranges back to the original UTF-8 source. This accounts for
CommonMark code-span padding removal and line-ending normalization. If the
source slice and parsed literal cannot be aligned exactly, retain the
enclosing source segment as the location.

The diagnostic code, primary error span, exit status and language mapping
retain their existing semantics. CLI text and JSON use the existing diagnostic
notes and guidance. The CLI JSON file diagnostic projects existing related
locations when present. The Analysis contract continues to require valid
original UTF-8 byte ranges and supports Unicode parameter identifiers.

The real CLI authoring tests cover a literal blocking the declaration across
a heading boundary, a successful repositioning, a duplicate declaration and
Analysis ranges for Unicode names and a default expression. Existing
Analysis consumers can read the resulting artifacts through the current schema.
