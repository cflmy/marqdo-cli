# ADR-0077 — Versionless public protocols: stable identity plus named capabilities

Status: Accepted (2026-12-09). Supersedes the generation-number model of
[ADR-0075](0075-protocol-evolution-stable-core-open-extensions.md); the
extension wrapper, capability identity, criticality and budget rules of
ADR-0075 remain in force.
Owner: architecture review. Authority for issue
[marqdo#161](https://github.com/cflmy/marqdo/issues).

## Context

ADR-0075 kept the existing numeric core revisions and performed a one-time
generation switch (`marqdo.analysis` 3 → 4, `marqdo.observation` 1 → 2,
`marqdo.cli-tool` 1 → 2, `marqdo.environment` 1 → 2). The issue explicitly
allowed that migration, but the intended long-term protocol is not a numbered
family of contracts. Keeping a revision member makes every future change look
like a choice between "bump the number" and "silently break the same number".
It also invites consumers to probe versions instead of declaring the
capabilities they actually use.

The project ruling on marqdo#161 is explicit: the long-term protocol discards
protocol version numbers. A stable contract identity plus named capabilities is
the model; a generation counter is not.

## Decision

### 1. Identity, not version

Each public boundary has one current contract with a stable identity:
`marqdo.analysis`, `marqdo.observation`, `marqdo.cli-tool`,
`marqdo.environment` and `marqdo.diagnostic`. Public artifacts carry that
identity and **no** `schema_version`, `api_revision`, `generation`, revision
range or capability counter.

The current contract is identified by its identity and strict shape
validation, not by a number. Every core field is required, unknown fields and
unknown core kinds are rejected, and the retired versioned shapes therefore
fail closed. There is no probe, dual reader, legacy decoder or fallback.

Product SemVer remains the release and dependency-lock identity. It is not a
protocol version. Binary/package format identities that have their own layout
contracts — Value Wire, Plugin C ABI major/minor, Provider manifest, package
lock, Markdown profile — stay unchanged and are not protocol evolution
counters.

### 2. Growth is a capability, always

A boundary grows by adding a named capability at an allow-listed mount point.
The identity and core stay the same. Unknown non-critical capabilities may be
skipped; unknown critical capabilities reject the affected operation. Adding a
capability never requires an unrelated component to change, rebuild or
re-release.

The capability report (`inspect --environment --json`) reports
`protocols: {ID: {features}}` with no version member. Tool manifests declare
`requires.protocols: {ID: {features}}`; an empty object requires the protocol
core, and an empty `requires` declares no protocol dependency. The retired
`schema_version`, `requires.api_revision` and per-protocol `generation` members
are rejected with `tool.manifest_retired_version`.

### 3. A core change is exceptional and never numbered

If a real task cannot be expressed by a capability, an ADR must prove that the
extension, capability and security-rejection mechanisms are insufficient. The
approved change replaces the one current contract in a single integration and
deletes the old path. It may not add a version member, a numbered protocol
family or a second live parser. Strict validation plus the ADR's migration
proof are what protect consumers, not a counter.

### 4. No silent break under a constant identity

Removing a field, changing its type/meaning/requiredness, changing lifecycle,
permission or proof semantics, or reclassifying required content as optional is
not made compatible by keeping the identity. It requires the exceptional core
ADR above. A capability is never a place to hide a core semantic change.

## Consequences

- The one-time shape migration from ADR-0075 (bounded extension mount points,
  the `extension` observation event and the capability-based Tool requirements)
  remains, but it is no longer labelled with a generation number.
- Legacy artifacts produced by the beta.1 line still carry `schema_version`;
  current validators reject them with an actionable diagnostic. Downstream
  consumers must regenerate with the current CLI and migrate their readers to
  the versionless shape.
- Release metadata names protocol identities, not versions. Release and
  capability smoke checks verify the identities, required features and the
  absence of version members.
- The retention of ABI/lock/provider-manifest numbers is deliberate: they
  describe independent binary or package layouts, not protocol evolution.

## Alternatives considered

- **Keep generation fields frozen forever.** Rejected: it is still a version
  design, keeps version probing attractive, and contradicts the explicit
  long-term ruling.
- **Allow arbitrary unknown fields instead of capabilities.** Rejected: it
  cannot preserve proof, authorization, lifecycle or source-binding
  correctness.
- **A global protocol version service or negotiation.** Rejected: it adds a
  runtime registry, creates release coupling and replaces one number with a
  worse dependency.

## Enforcement

- Normative rules: [`spec/protocol-evolution.md`](../../spec/protocol-evolution.md).
- Per-boundary contracts: `spec/analysis.md`, `spec/observation.md`,
  `spec/cli-tool.md`, `spec/environment.md`.
- Schemas: `spec/schemas/`; independent consumers: `tests/consumers/`.
- Baseline matrix: `crates/cli/tests/protocol_evolution.rs`.
- Root governance: `AGENTS.md`, `docs/ARCHITECTURE.md`,
  `docs/DEVELOPMENT.md`, `docs/REPOSITORY-CONVENTIONS.md`.
