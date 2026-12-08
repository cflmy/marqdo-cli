# ADR-0076 — One actionable diagnostic contract

Status: Accepted for implementation on the pre-stable 3.0 line (2026-12-08).
Owner: CLI architecture review. Implements issue
[marqdo#160](https://github.com/cflmy/marqdo/issues), coordinated with the
protocol-evolution decision in
[ADR-0075](0075-protocol-evolution-stable-core-open-extensions.md).

## Context

CLI, frontend, runtime and host already share one `Diagnostic`/`RuntimeError`
model with stable codes, spans, related locations, hints, frames and cause
chains. However:

- argument-parser failures printed only `clap` prose and exited 2, so the most
  common agent failure (`marqdo call "file.mq.md#fun"`) had no structured
  identity and no corrective command;
- runtime failures rendered only `runtime error[code]: message`; the real
  frames, effect state and retry safety were not projected as guidance;
- semantic diagnostics carried useful facts in prose hints but no typed
  candidates, expected/actual facts or executable next step;
- nothing guaranteed that text and machine output described the same recovery,
  or that a suggested argv was actually parseable.

The protocol-evolution decision added one bounded extension mount point and the
first official non-critical capability, `marqdo.diagnostic.guidance`. The
diagnostic contract needs to define how that capability is produced, projected
and consumed so every component does not invent its own error presentation.

## Decision

1. Keep the one existing `Diagnostic`/`RuntimeError` model. Add
   `extensions` to the public diagnostic object and define
   `marqdo.diagnostic.guidance` (typed reason/expected/actual, at most three
   bounded suggestions, retry safety, offline references, digest-bound source
   edits). `hints` stays a short text projection of the same facts.
2. Produce facts in the responsible layer: the parameter layer owns real usage
   and invocation correction; the frontend owns symbol/signature/reference
   candidates; the runtime/host owns category, frames, cause, permission,
   resource and effect state; components own their domain errors. The shared
   crate only defines data and conservative pure helpers.
3. Parse failures are usage failures: nonzero exit, structured stderr
   diagnostic, no Observation stream and no fake run. `--help`/`--version`
   remain success/zero. Stable `cli.*` codes are added for the common cases,
   including a filesystem-fact-based `call FILE#FUNCTION` correction that never
   splits a legal `#` file name and reports ambiguity instead of choosing.
4. Render one instance into text and machine forms; enforce the budgets in
   `spec/diagnostics.md`, never drop the stable identity or safety facts.
5. Guidance never authorizes or retries automatically. `argv` is a process
   argument array, not a shell program; a source edit is digest-bound; an
   unknown effect is never auto-retried.
6. Add `spec/diagnostics.md` as the one normative projection contract and link
   it from the Analysis/Observation/Tool specs; no second error protocol,
   error registry service or per-component wire format.

## Consequences

- Agents receive the current grammar, real candidates/signatures and a safe
  next step without an `--agent-mode`; humans get the same facts.
- Text and machine output cannot drift: both are projections of one typed
  instance, and the machine extension is the same non-critical capability.
- Components can ignore guidance and still produce the correct failure; adding
  a new optional guidance fact does not change a protocol generation.
- The pre-parse boundary is explicit: machine output starts only after a
  successful parse, so a usage failure is never mistaken for a run.

## Verification

Executed on the candidate tree (Linux x86_64, rustc 1.100.0): `cargo fmt
--check`, `cargo clippy --workspace --all-targets -- -D warnings`,
`cargo test --workspace --locked`, plus the real-binary matrix in
`crates/cli/tests/actionable_diagnostics.rs`. It covers the common CLI misuse,
missing/unknown arguments, symbol candidates, compile-time arity, legal `#`
file names, ambiguity, type/runtime/permission guidance, text/machine
consistency, no fake run stream on parse failure, and budgets. Unrun or
environment-specific cases are recorded as `UNVERIFIED` in the issue.
