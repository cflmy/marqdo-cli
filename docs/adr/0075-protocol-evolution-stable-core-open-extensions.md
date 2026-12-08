# ADR-0075 — Stable core, open extensions: one-time protocol generation switch

Status: **Superseded by [ADR-0077](0077-versionless-public-protocol.md)
(2026-12-09) for the protocol-generation model.** The extension wrapper,
capability identity, criticality, budget and security rules remain current; the
one-time generation numbers and every `schema_version`/`api_revision`/
`generation` member are retired. This ADR is kept as history and must not be
cited as the current evolution mechanism.
Owner: architecture review. Authority for issue
[marqdo#161](https://github.com/cflmy/marqdo/issues). Coordinated with the
actionable-diagnostics principle in
[marqdo#160](https://github.com/cflmy/marqdo/issues); structured
diagnostic guidance is the first official capability under this contract.

## Context

The current tree is correct but tightly closed. `marqdo.analysis` revision 3
(`crates/cli/src/analysis/mod.rs:32` at `master@1001107`), `marqdo.observation`
revision 1 (`crates/cli/src/observation.rs:21`), CLI Tool revision 1
(`crates/cli/src/tool.rs:19`, exact integer `requires`) and the environment
report (`crates/cli/src/environment.rs:383`) each expose a fixed shape. Adding
one optional diagnostic hint, one observation metric or one analysis fact
therefore forces a shape change on every consumer, and the only lever the
pre-stable tree has is a new revision. That is how a product version line turns
into `v4 → v5 → v100`.

[ADR-0068](0068-single-current-public-contracts.md) and the
[convergence policy](../architecture/PROTOCOL_CONVERGENCE_POLICY.md) already
require one current contract per boundary and replace-in-place. They do not yet
distinguish *core semantics that must be understood* from *named extensions that
may be skipped*. Without that distinction, "one current contract" can only be
maintained by breaking every consumer again.

A plain permissive JSON pass-through is not the answer. Proof validity,
authorization, source binding, lifecycle and resource budgets require the
consumer to understand the facts that carry them. Unknown information may be
ignored only when ignoring it keeps the result correct.

Two related facts from the audit:

- `Diagnostic` (`crates/marqdo-value/src/diagnostic.rs`) already carries stable
  codes, severity, span, related locations and text `hints`; `RuntimeError`
  carries category, frames, cause and effect trace. There is one error system to
  extend, not two.
- The environment report already lists protocol generations. It is the right
  offline capability report, but it lists only numbers and no capability
  identities, and Tool manifests require exact integers of it.

## Decision

Keep core semantics frozen and add one bounded extension mechanism plus one
capability-identity model. Perform the incompatible shape change **once**.

### 1. One extension wrapper

On an allow-listed mount point, an optional `extensions` object maps a stable
capability identity to `{ "critical": <bool>, "data": <json> }`. Membership of
the map is the name; the wrapper is exactly two members; `data` is explained
only by the named contract. Missing and empty are equivalent. Rules, mount
points, identity grammar and budgets are normative in
[`spec/protocol-evolution.md`](../../spec/protocol-evolution.md).

Initial mount points: the Analysis document root
(`project.extensions` keeps its own, unrelated static-identity meaning), a
public diagnostic object, an Observation event root, and the shared diagnostic
object projected into CLI machine output. Nothing else is extensible; the AST,
IR, Value Wire and every other core object stay closed.

### 2. Three identities, one generation switch

- Product version: SemVer, unchanged.
- Core generation: the existing protocol revision fields. Bumped **once** now:
  `marqdo.analysis` 3 → **4**, `marqdo.observation` 1 → **2**,
  `marqdo.cli-tool` 1 → **2**, `marqdo.environment` 1 → **2**.
- Capability identity: a stable lowercase dotted name such as
  `marqdo.diagnostic.guidance`. Capabilities are added, removed by new name, or
  retired with a migration; they never renumber a generation.

After this switch, a normal additive capability must not change any generation.
`crates/marqdo-value/src/wire.rs` Value Wire stays v1; the C ABI stays 1.0; the
provider manifest stays v2; the package lock stays v4. A future core break needs
its own ADR proving the extension and capability mechanisms cannot express the
semantics.

### 3. Capability report

`marqdo inspect --environment --json` becomes the one offline capability read.
`protocols` entries are `{generation, features}` objects derived from the
protocol owners (`crates/cli/src/capabilities.rs`), not a hand-maintained table.
It never probes, executes, loads or reaches the network. It is an implementation
fact, never an authorization.

Tool manifests use
`requires: {api_revision, protocols: {<protocol>: {generation, features}}}`:
same generation must match, every listed feature must be provided, feature lists
are canonical (unique, sorted), and malformed or unknown requirements reject
installation with an actionable message. A tool that uses only the baseline core
declares only `api_revision`. Legacy integer `analysis`/`observation` fields are
retired, not dual-read.

### 4. First official capability and downstream order

`marqdo.diagnostic.guidance` (non-critical, bounded, typed suggestions, retry
safety, digest-bound source edits) is the first capability. It is the shared
diagnostic model from marqdo#160 and is mounted on the public diagnostic object.
Diagnostic text `hints` remain a projection of the same facts; they are not a
second authority.

Order of delivery, matching the ecosystem ownership rules: CLI contract,
producer and validator land first in one integration; consumers migrate against
a fixed CLI candidate; the root only promotes a verified combination. No
consumer is required to re-release for a capability it does not use.

### 5. What is deleted, not kept

There is no `v3` reader, no per-revision decode branch, no version-probing
handshake, no "accept both" window and no second diagnostic protocol. Historical
formats stay in Git and release tags. Unsupported input fails with a stable code
and an upgrade action. The same integration updates the independent Python
consumers, JSON Schemas, fixtures, release smoke expectations and docs.

## Consequences

- A baseline consumer built for this generation keeps working when the CLI adds
  a new optional capability; a consumer that needs one new capability declares
  it and rejects before execution when it is absent.
- Adding an optional capability no longer changes `schema_version`,
  `requires.api_revision` or the build/release scope of unrelated components.
- The new `extensions` wrapper is a real parser surface: duplicate keys,
  invalid identities, oversized/deep payloads and unknown critical capabilities
  must be rejected, not ignored.
- Downstream components that pinned revision 3/1 or exact integer requirements
  must migrate in their own repositories. This ADR does not authorize editing
  their private internals from the CLI repository, and it does not make the CLI
  depend on any of them.

## Verification

The change must be evidenced with the real binary, not a design example:

- `cargo test -p marqdo-value` proves identity grammar, duplicate rejection,
  budgets, unknown-critical detection, guidance round-trip and critical-flag
  mismatch.
- `cargo test -p marqdo-cli` proves Analysis 4 determinism and validation,
  Observation 2 extension-event sequencing/lifecycle, capability-report shape,
  Tool requirement acceptance/rejection and the cross-matrix cases A04–A21 of
  the issue.
- `tests/consumers/validate_protocols.py` and the independent Analysis,
  Observation, View/Lint/Knowledge consumers validate real emitted artifacts,
  including duplicate-key and unknown-critical negatives.
- `docs/STATUS.md` and an evidence file record the exact executed commands and
  candidate SHA. Anything not executed is `UNVERIFIED`; no PASS is inferred from
  a plan.
