# Marqdo Diagnostic Contract

Status: **current public contract**. Owner: CLI architecture review. Decision:
[ADR-0076](../docs/adr/0076-actionable-diagnostic-contract.md). This is the one
shared semantics for failures across the CLI and the public projections
(Analysis diagnostics, Observation `run.failed`, CLI machine output). It is
part of the extension/capability model in
[protocol-evolution.md](protocol-evolution.md); it does not add a second error
system, an error registry service or a versioned error catalogue.

## 1. One diagnostic object

`Diagnostic` keeps the existing stable fields and may carry the bounded
`extensions` mount point:

```json
{
  "code": "symbol.unknown",
  "severity": "error",
  "span": {"start": 31, "end": 37},
  "message": "unknown variable `加书` in @exec function `演示.求和`",
  "related": [],
  "hints": ["declare it in `params(...)` or assign it before this read"],
  "extensions": {
    "marqdo.diagnostic.guidance": {
      "critical": false,
      "data": {
        "reason": "`加书` is not bound in any reachable scope at this point",
        "expected": {"expected": "a bound variable or parameter"},
        "actual": {"actual": "加书"},
        "suggestions": [
          {
            "kind": "choose_candidate",
            "applicability": "likely",
            "message": "these names are actually bound and visible; choose one",
            "candidates": [{"id": "加数"}]
          }
        ],
        "retry": "conditional",
        "references": []
      }
    }
  }
}
```

Rules:

- `code`, `severity`, `span`, `message`, `related`, `hints` keep their current
  meaning. `hints` is a short human text projection; it is never a second
  machine contract and never carries facts absent from the structured data.
- `extensions` follows [protocol-evolution.md](protocol-evolution.md)
  (§2 wrapper, §2.2 budgets, §4 criticality). The one official capability is
  `marqdo.diagnostic.guidance`; it is **non-critical**. Unknown non-critical
  extensions may be skipped after wrapper/budget/identity validation; an
  unknown critical extension rejects the affected consumption.
- A known extension whose payload violates its contract (for example a
  `critical: true` guidance wrapper, an over-budget payload or a non-JSON
  value) rejects the affected consumption. It is never silently dropped and
  the core diagnostic is still not reported as success.
- Codes are stable identities (CI and agents branch on them). The message text
  is not a compatibility contract and machines must not parse it for meaning.

## 2. Guidance payload (`marqdo.diagnostic.guidance`)

| Field | Meaning |
|---|---|
| `reason` | Provable failure reason; restating the message is not enough |
| `expected` / `actual` | Optional typed, redacted facts; never secrets or user data |
| `suggestions[]` | At most 3 bounded actions, each with `kind`, `applicability`, `message` and only the fields its kind allows |
| `retry` | `safe` / `conditional` / `unsafe` / `unknown`; default `unknown` |
| `references[]` | Optional offline help entry; no remote URL requirement |

Suggestion kinds and their payloads:

| `kind` | Extra fields |
|---|---|
| `inspect` | optional `argv` |
| `replace_invocation` | optional `argv` |
| `choose_candidate` | real `candidates[]` (`id`, optional `signature`/`detail`), at most 5 |
| `edit_source` | digest-bound `edit` (`document`, `sha256:<64 hex>`, half-open byte `start`/`end`, `replacement`) |
| `resolve_dependency` | message only |
| `request_authorization` | message only |
| `report` | message only |

`applicability` is `exact` (one mechanical correction known from the current
facts; not a success guarantee), `likely` (needs caller confirmation),
`ambiguous` (several real candidates; never choose one automatically) or
`unknown` (no repair known; provide a real query/report entry).

Semantics:

- `argv` is a complete process-argument array, not a shell program. It is only
  present when the producer can express the complete command; placeholder
  templates are not marked executable.
- `edit_source` must be re-validated against the current source digest and byte
  range before any write; a stale digest rejects the edit.
- `retry` never defaults to `safe`. A confirmed pre-execution rejection may be
  retried after fixing the invocation; an interrupted run, unknown side effect
  or missing terminal state is `unsafe`/`unknown` and is never auto-retried.
- Guidance never authorizes: grants, budgets, isolation and locks are still
  checked by the normal paths. Suggestions are data, not instructions.

## 3. Text and machine projections

Text (stderr/stdout as the existing command defines):

- one primary error line `severity[code]: message` (+ location when known),
  then the most useful recovery facts; hints and guidance are rendered from the
  same instance;
- at most 3 suggestions, 5 candidates and 2 KiB of guidance text per
  diagnostic; truncation is explicit and never drops the error identity,
  primary location or the most important safety warning;
- control characters, ANSI and secrets are never echoed raw; dynamic values
  are separated from fixed guidance text.

Machine output:

- `check`/`inspect`/`tool` JSON diagnostics add `extensions` when non-empty;
- File diagnostics expose `related` when there are related notes. Each note
  carries a `message`, an optional half-open byte `span` in the primary
  diagnostic's source and its derived one-based `line` and `column`. The
  three location fields are null for a note without a source range.
- `run`/`call` `run.failed.payload.error` carries the same `extensions`;
- Analysis `diagnostics[].extensions` carries the same data in the emitted
  artifact (and is part of the exact `analysis_digest` bytes);
- text and machine projections derive from one instance; they never disagree
  about code, severity, location, candidates, argv or retry safety.

## 4. Early usage failures

Argument parsing happens before a project is opened and before output mode is
negotiated. Therefore:

- a parser failure is a usage failure: nonzero exit (2), a structured
  `Diagnostic` on stderr, and **no Observation stream and no `run.*` event**;
  it never fakes a run identity or a terminal event;
- `--help` and `--version` keep their normal stdout and zero exit; a missing
  subcommand is a usage failure;
- stable codes: `cli.call.invalid_target`, `cli.missing_argument`,
  `cli.unknown_option`, `cli.invalid_argument`, `cli.unknown_command`,
  `cli.usage`;
- the current parameter declaration is the authority for usage text; a
  suggested `inspect FILE --signature` or `<command> --help` argv is complete
  and must parse;
- `call FILE#FUNCTION` is handled only from real filesystem facts: it is split
  only when the document path exists; if the literal `#` path and the split
  path both exist, both real candidates are listed as ambiguous and nothing is
  chosen; a legal `#` file name is never split (D03/D04);
- because output mode is negotiated by the parsed command, an early usage
  failure does not emit a machine protocol document. Machine consumers must
  treat exit 2 as usage and not expect a stream. A command that parsed
  successfully and failed later uses its normal machine boundary.

## 5. Ownership and dependency direction

| Layer | Owns |
|---|---|
| `marqdo-value` | `Diagnostic`, `RuntimeError`, bounded extension/guidance types, validation, category-level conservative guidance |
| CLI parameter layer | real usage, argv correction, unknown command/option candidates |
| Frontend/loader | AST/scope/symbol/signature/reference facts and their guidance |
| Runtime/Host/Worker | real failure category, frames, cause, capability denial, resource state, effect state |
| Components | own domain errors/codes and their recovery, through existing public boundaries |
| Apps | presentation, input binding, authorization interaction, bounded recovery |

CLI foundational diagnostics never depend on Std/Ext/Tool/App, a model API, the
network or a database. Components reuse the shared model and their existing
error/Result boundaries; they do not copy the CLI grammar or invent a second
wire format.

## 6. Security and budgets

- Source text, file names, user input, external responses and plugin errors are
  untrusted data: escape them, separate fixed guidance from dynamic values, and
  never turn them into executable instructions.
- No secret, Authorization header, environment value, model/private data or
  private absolute path in message/hint/argv/cause/logs.
- Candidates come from the authorized/local facts the current operation has;
  guidance does not scan private directories, reach the network, load plugins
  or execute documents.
- One guidance payload is at most 16 KiB encoded, one extension data value at
  most 256 KiB, and the whole extension map at most 1 MiB
  ([protocol-evolution.md](protocol-evolution.md) §2.2); text projection is at
  most 2 KiB. The error budget never removes the stable identity or safety
  facts.

## 7. Compatibility and change rules

- Codes are stable; adding a code with existing failure semantics is compatible
  under the current identity. Renaming/removing a code is a contract change.
- Adding an optional guidance field inside this capability is allowed when its
  absence semantics are defined here; a new independently consumable semantic
  (for example a different recovery taxonomy) is a new capability identity, not
  an implicit version branch.
- The capability is projected in the shared `marqdo.diagnostic` object and is
  advertised as `marqdo.diagnostic.guidance` in the offline capability report.
  Ordinary diagnostics changes never add a protocol version or change
  Analysis/Observation/Tool identities.
- Every new/changed public failure needs a real positive/negative fixture and
  an "after applying the guidance" success test; an unexecuted check is
  `UNVERIFIED`, never PASS.

## 8. Consumers

A consumer may ignore unknown non-critical guidance and still report the
correct failure; it must not report success. Branch on `code` and typed
guidance, never on message wording. A consumer that ignores guidance still
shows the correct error identity and location. An agent/application recovering
from a failure must verify the source, check the state, obtain real
authorization, and stop on ambiguity or unknown side effects; it must not
execute suggestions implicitly.
