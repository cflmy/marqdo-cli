# Marqdo Protocol Evolution

Status: **current normative contract**. Owner: CLI architecture review.
Decision: [ADR-0077](../docs/adr/0077-versionless-public-protocol.md), which
supersedes the generation model of
[ADR-0075](../docs/adr/0075-protocol-evolution-stable-core-open-extensions.md).
Implements [marqdo#161](https://github.com/cflmy/marqdo/issues) and shares
its diagnostic model with
[marqdo#160](https://github.com/cflmy/marqdo/issues).

This document is the single long-term rule for every public Marqdo protocol
boundary. It does not replace the per-boundary specifications
(`analysis.md`, `observation.md`, `cli-tool.md`, `environment.md`, …); those
define the core of their boundary and link here for extension and evolution
rules.

## 1. One current contract, no version numbers

A public boundary has exactly one current contract, one identity, one producer
and one validator. The contract is named by a stable identity string:

| Boundary | Identity |
|---|---|
| Analysis | `marqdo.analysis` |
| Observation | `marqdo.observation` |
| CLI Tool | `marqdo.cli-tool` |
| Environment report | `marqdo.environment` |
| Diagnostic object | `marqdo.diagnostic` |

There is **no protocol version, revision, generation or capability counter**.
Public artifacts carry their identity (`schema` and, for objects that need it,
the enclosing key) and never a `schema_version`, `api_revision`, `generation`
or equivalent member. The current contract is identified by that identity and
by strict validation of its shape — not by a number.

Consequences:

- A consumer never negotiates, probes, guesses or falls back by version. It
  validates the one current contract and checks the named capabilities it
  actually requires.
- Growth of a boundary happens by adding a named capability, not by changing
  the identity or a number. The existing identity keeps all already-published
  core semantics.
- The retired versioned artifacts (Analysis/Observation/Tool/Environment
  documents that still carry a version member) are invalid under the current
  contract. They are rejected with an actionable diagnostic that names the
  retired member and tells the producer to regenerate with the current CLI.
  There is no dual reader, migration probe or legacy decoder.
- Product SemVer (`3.1.1-beta.2`, …) remains the release and dependency-lock
  identity. It is not a protocol version and never selects a parser.
- Binary and package formats that have their own layout contracts keep those
  contracts unchanged: Value Wire, Plugin C ABI major/minor, Provider manifest,
  package lock and the Markdown profile identity. They are not protocol
  evolution counters and are not inferred from, or used to negotiate, this
  model.

A boundary may change its core only when an approved ADR proves that a named
capability cannot express the required semantics. The ADR must still keep this
model: one current contract, replaced in one integration, with old inputs
rejected by the current validator. It must not introduce a version member, a
second live parser or a numbered protocol family.

## 2. Extension wrapper

On an allow-listed mount point an object MAY carry an optional `extensions`
member. Missing and `{}` have identical meaning.

```json
{
  "extensions": {
    "marqdo.diagnostic.guidance": {
      "critical": false,
      "data": {
        "reason": "`call` takes FILE and FUNCTION as separate arguments",
        "suggestions": [
          {
            "kind": "inspect",
            "applicability": "exact",
            "message": "inspect the real signature",
            "argv": ["marqdo", "inspect", "demo.mq.md", "--signature"]
          }
        ],
        "retry": "conditional"
      }
    }
  }
}
```

Rules:

- A map key is a capability identity (§3) and therefore unique. A document that
  repeats an identity is invalid; it is never "last value wins". The shared
  decoder rejects duplicate capability identities directly. A boundary that
  decodes untrusted raw JSON must additionally reject duplicate object keys at
  every depth before interpreting any `data`.
- A value is exactly an object with `critical` (JSON boolean) and `data`
  (the capability payload). Extra members are invalid.
- `data` is opaque to every layer except the capability owner. It is not a
  place for arbitrary extra core fields.
- Known capability: validate `data` against the owning contract and enforce its
  `critical` value. Unknown capability: validate the wrapper, identity, budget
  and mount point; if `critical` is `false`, skip the semantics; if `true`,
  reject the affected operation.
- A missing capability that a consumer *requires* rejects the operation before
  execution. Absence of a non-required capability never changes core success or
  failure.
- An extension cannot replace a core field, change authorization, hide a
  failure, alter a sequence or terminal state, replace a source digest, bypass a
  lock or induce execution. Conflicting core semantics are rejected, never
  resolved by "last one wins".
- Extension content is data, never instructions: no dynamic code loading, no
  remote schema URL, no model/plugin download and no automatic execution of a
  suggestion.

### 2.1 Mount points

| Mount point | Shape | Notes |
|---|---|---|
| Analysis root | `analysis.extensions` | independent of `project.extensions`, which remains the static extension-identity list |
| Analysis diagnostic | `diagnostics[].extensions` | same diagnostic object as CLI machine output |
| Observation event | `events[].extensions` | on any event; the `extension` event kind is described in `observation.md` |
| CLI diagnostic object | `diagnostics[].extensions` in `check`/`run`/`call` machine output | the single shared diagnostic contract |

No other object is extensible. In particular the Markdown AST, analysis
modules/units/functions/calls, Value Wire values, Observation snapshot metadata,
ABI structs and lock/manifest core fields are closed. A future mount point
requires the ADR procedure in §8.

### 2.2 Budgets

Budgets apply **before** a consumer allocates or decodes an untrusted payload.
They are ceilings, not extra allowance; a larger message/stream limit still
wins.

| Limit | Value |
|---|---|
| Extensions per mount point | 64 |
| Capability identity bytes | 128 |
| One identity segment bytes | 64 |
| `data` JSON nesting depth | 32 |
| One `data` payload encoded bytes | 256 KiB |
| Whole `extensions` object encoded bytes | 1 MiB |

A producer that reaches an observation budget stops adding optional data and
reports the real truncation/limit state. A consumer that receives an over-budget
artifact rejects it; it does not silently drop entries and claim completeness.

## 3. Capability identities and ownership

Grammar: 1–128 ASCII bytes, at least two dot-separated segments, each segment
1–64 bytes matching `^[a-z][a-z0-9_-]*$`. Empty segments, uppercase, paths,
URIs, wildcards, version-like suffixes such as `-v2` and trailing dots are
invalid.

- `marqdo.` is reserved for official contracts owned by the CLI project.
- Other owners use a reverse-domain prefix (for example
  `com.example.metrics`) that they control, or a domain owner recorded by the
  responsible aggregate repository.
- The same identity has one meaning and one owner. It may be mounted at several
  boundaries only when each allowed context, absence semantics and permission
  rule is specified by that capability contract.
- An incompatible replacement uses a **new semantic identity**, never a
  numbered suffix of the old one. Record the old identity's lifecycle and usage
  impact; do not keep two implementations of the same capability as "current".
- Existing stable identities are reused rather than renamed for consistency.

Each official capability is declared in the owning repository's current
specification with: identity, owner, mount points, `data` schema, criticality,
existence conditions, dependencies, absence behavior, resource limits,
positive and negative examples and real consumers. The CLI can derive a real
capability report from its implementation; the root may derive a governance
index from repositories, but no index is a runtime prerequisite.

## 4. Criticality

`critical` is the minimum a receiver must honour. It is not a permission grant
and a producer cannot make a security-relevant fact optional by setting it to
`false`.

| Situation | Consumer behavior |
|---|---|
| Known, non-critical, valid | may use the data; not using it does not change the core result |
| Unknown, non-critical, wrapper/budget valid | ignore the semantics; keep the core result and the raw bytes where the contract requires fidelity |
| Known, critical, dependencies satisfied | consume and validate per contract |
| Unknown, critical | reject the affected operation and name the capability and a next step |
| Known flag contradicts the contract | reject; never reclassify a required capability as optional |
| Invalid wrapper, duplicate identity, over budget | reject explicitly; do not delete and retry |
| Core needs the complete fact set (proof, audit, authorization) | verify the required capabilities first; a `false` flag does not make an incomplete audit complete |

Unknown-critical scope is explicit: an Analysis document is rejected as
authoritative analysis; an Observation stream stops authoritative interpretation
and must not be reported as a complete success (keep the received evidence and
attempt a safe termination or wait for the real terminal state; do not assume
the process stopped); a request payload is rejected before a side effect; an
optional domain UI feature may be independently unavailable without failing
unrelated tasks. Never automatically replay an operation that may have had a
side effect.

## 5. Field-level compatibility

- Extension payloads declare required fields and allowed optional fields, and
  define the absence meaning when they are introduced. Do not make an unknown
  optional field break a correct old consumer, and do not ignore unknown
  required content.
- A new sub-capability with independent meaning is a new capability identity,
  not an implicit version branch inside one payload.
- Optional field defaults come from the contract. Do not guess a value from
  `null`, `0` or `false`.
- Core enums stay stable. Open domain identifiers (extension names, component
  ids) are strings, not exhaustive enums.
- Unknown core kinds/fields are rejected. "Unknown fields are allowed" is never
  a general rule.

## 6. Change classification

| Change | Handling |
|---|---|
| New capability following §2–§3 | same identity and core; new named contract + tests |
| Optional payload field inside a capability with defined absence | compatible within that capability |
| New diagnostic code with existing failure semantics | same identity; unknown codes are never assumed retryable |
| Better diagnostic wording | same identity; machines never depend on wording |
| Changed core field type, meaning, identity or requiredness | incompatible: prove that a capability cannot express it, then a core ADR. Replace the contract in one integration; never add a version member |
| New condition affecting permission/correctness/proof validity | must be understood as a capability or a core break; never silently downgrade |
| Deleting or redefining a promised capability | affects consumers that require it; incompatible. Keep semantics, or add a new identity with an explicit migration/exit |
| New Value Wire type or ABI layout | decided by that boundary's contract; never ignored as an unknown value |

Do not add a version number to avoid designing extensions, and do not keep an
identity constant by silently deleting fields, redefining semantics or
ignoring unknown critical content. Long-term stability means the core changes
almost never, not that every future change is compatible.

## 7. Capability report and Tool requirements

`marqdo inspect --environment --json` is the single offline capability read.
Its `protocols` member maps a protocol identity to `{features}`:

```json
{
  "protocols": {
    "marqdo.analysis": {
      "features": [
        "marqdo.analysis.call_bindings",
        "marqdo.analysis.document_ast",
        "marqdo.analysis.extensions",
        "marqdo.analysis.function_signature",
        "marqdo.diagnostic.guidance"
      ]
    }
  }
}
```

`features` lists the independently consumable capability identities this build
provides, in canonical lexicographic order. The report is derived from the
protocol owners and current build facts; it never executes a document, loads a
plugin, opens a session or reaches the network. It never leaks credentials,
source content or absolute host paths. Environment or artifact change
invalidates a cached report; `--version` is not a capability probe.

Tool manifests declare only protocol identities and the exact capabilities they
actually use:

```json
{
  "schema": "marqdo.cli-tool",
  "requires": {
    "protocols": {
      "marqdo.analysis": {
        "features": ["marqdo.analysis.document_ast"]
      }
    }
  }
}
```

- An empty `requires` declares no protocol dependency.
- A protocol entry with an empty object (`"marqdo.analysis": {}`) requires the
  protocol core without naming optional capabilities.
- Every listed feature must be provided by this build and the list must be
  unique and sorted. Only protocols the CLI reports as requirable may appear.
- A missing protocol or capability is reported by stable identity with a real
  next step and rejects dispatch before the tool starts.
- The retired `api_revision`, `generation`, top-level `schema_version` and
  exact-integer `analysis`/`observation` members are rejected with
  `tool.manifest_retired_version`; they are not dual-read.
- Installation validates the manifest and the installed artifact digest; a
  capability declaration is a requirement, not an authorization.

## 8. Procedure for a public change

In one integration:

1. **Locate first.** Check whether an existing capability already expresses the
   semantics and whether the change is additive, a capability replacement or a
   core break.
2. **Classify.** Fill the change record (§9). Additive capability changes use a
   new identity and do not touch the core contract or any number.
3. **Contract.** Update the current spec in place and the JSON Schema if one
   exists; add positive and negative fixtures produced by the real producer.
4. **Producer and validator.** Implement one producer path and one validator;
   delete replaced paths in the same integration. No fallback, migration or
   version probing.
5. **Consumers.** Update the consumers that actually use the changed contract.
   A consumer that does not use it must not be forced to change, rebuild or
   re-release.
6. **Evidence.** Run the fixed baseline matrix (§10) and record the exact
   command, source SHA, platform, artifact digest and exit code. Unrun checks
   are `UNVERIFIED`, never PASS.
7. **Persistence.** Put durable rules in the current spec and the owning
   repository's `AGENTS.md`; keep progress in the Issue/PR, not as a second
   specification.

A core-breaking change additionally needs an ADR that answers: which real task
cannot be expressed; why extension/capability/security-rejection mechanisms are
insufficient; which real consumers and published artifacts/locks/ABIs/authorities
are affected; which core invariant is replaced; how one current implementation
and a correct migration are guaranteed; and how an independent consumer test
proves the result. The ADR may not introduce a protocol version member.

## 9. Change record (minimum, for public changes)

```text
Boundary / owner:
Actual consumer(s):
Change: internal-only | compatible-extension | capability-contract-change | core-breaking
Core semantics unchanged? Evidence:
Capability ID / mount point / criticality / absence semantics:
Affected components / why others unaffected:
Contract and test links:
Baseline producer/consumer SHA + artifact digest:
Negative tests (unknown critical, budget, duplicate, permission, binding, retired version member):
Protocol identity: unchanged OR approved core ADR + one-contract replacement:
Independent release / integration scope:
```

## 10. Baseline compatibility matrix

The matrix is run against frozen artifacts, never by editing the baseline
consumer first. `B` is the current-contract baseline producer/consumer.

| Producer | Consumer | Expected result |
|---|---|---|
| B CLI | B consumer | original core task succeeds |
| B + new non-critical capability | unchanged B consumer | original task succeeds; unknown extension safely skipped |
| B + new non-critical observation event | unchanged B observation consumer | sequence and terminal valid; original task succeeds |
| B CLI without new capability | new consumer that uses it optionally | core task succeeds; capability shown unavailable |
| B CLI without new capability | new consumer that requires it | rejected before execution with the real identity and next step |
| Producer with unknown critical extension | B consumer | affected consumption rejected; never reported as success |
| Producer carrying a retired version member | current consumer | explicit rejection naming the retired member; no probe or legacy decode |
| New capability added | unrelated consumer | no manifest change, rebuild or re-release required |

The test must prove at least the three boundaries named in the issue:
diagnostics guidance (one non-critical capability), an Analysis capability
(one optional top-level extension) and an Observation extension event. A
test-only capability injected through the real extension mechanism may be used;
a fictional production capability must not be added to the official list.

## 11. Security and resource rules (never relaxed for compatibility)

| Risk | Requirement |
|---|---|
| Duplicate keys / ambiguity / type confusion | reject before or during decode; never rely on last-value-wins |
| Deep or huge extensions | apply the §2.2 budget before allocation/decoding; respect smaller message/stream limits |
| Malicious unknown non-critical data | inert data only; never becomes a permission, path, command, dynamic code, template or secret output |
| Downgrade attack | no version negotiation at all; required capabilities checked explicitly; unknown critical rejected; no legacy protocol attempt |
| Identity spoofing | verified artifact identity/source and namespace ownership; self-description is not authorization |
| Prompt injection | documents, plugin or remote error content is untrusted data; fixed guidance text is separated from dynamic values; suggestions are not executed and secrets are not echoed |
| Retry duplicating effects | distinguish not-started, started and unknown outcome; never auto-retry after missing capability or interrupted observation |
| Digest substitution | keep original bytes and current binding; a projection with extensions removed is not the original digest |
| Loss of integrity | lifecycle, terminal, proof and audit facts are required content; unknown is not success |
| Budget exhaustion | report the real limited/rejected state; never drop critical data to claim a complete artifact |

Any diagnostic or capability report must not contain API keys, environment
secrets, absolute internal paths or unauthorized source/runtime data.

## 12. What this contract does not do

It does not add a network protocol, RPC framework, service discovery, plugin
marketplace, cross-repository registry service, global protocol DSL, second
language IR or mandatory SDK. It does not wrap every boundary in one JSON
envelope, change `marqdo call FILE FUNCTION`, integrate a model into the CLI, or
promise that retired versioned artifacts are readable by current parsers. It
does not create a second current specification beside `spec/`.

## 13. Enforcement

| Enforcement | Artifact |
|---|---|
| Long-term protocol rules | this specification |
| Decision | [ADR-0077](../docs/adr/0077-versionless-public-protocol.md) |
| Superseded generation model | [ADR-0075](../docs/adr/0075-protocol-evolution-stable-core-open-extensions.md) (history only) |
| One current contract per boundary | [ADR-0068](../docs/adr/0068-single-current-public-contracts.md), [convergence policy](../docs/architecture/PROTOCOL_CONVERGENCE_POLICY.md) |
| Shared extension/guidance model | `crates/marqdo-value/src/extension.rs`, `crates/marqdo-value/src/guidance.rs` |
| Capability report | `crates/cli/src/capabilities.rs`, `spec/environment.md` |
| Boundary schemas and validators | `spec/schemas/`, `tests/consumers/` |
| Baseline matrix | `crates/cli/tests/protocol_evolution.rs` |
| Root governance | root `AGENTS.md`, `docs/ARCHITECTURE.md`, `docs/DEVELOPMENT.md`, `docs/REPOSITORY-CONVENTIONS.md` |
