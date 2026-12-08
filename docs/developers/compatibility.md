# Compatibility, versioning and support

This page summarizes the public support policy. The authoritative matrix is
[`../../COMPATIBILITY.md`](../../COMPATIBILITY.md); the beta policy is
[`../MARQDO_3_0_PRERELEASE_PLAN.md`](../MARQDO_3_0_PRERELEASE_PLAN.md).

## Version axes (do not conflate)

| Axis | `3.1.1-beta.1` candidate | Change rule |
|---|---|---|
| Product / CLI | `3.1.1-beta.2` (next candidate; last published public Beta is `3.1.1-beta.1`) | SemVer prerelease. Each release/candidate gets its own version, tag, source SHA and gates. See `CHANGELOG.md` for changes from the previous tag. |
| Analysis | `marqdo.analysis` (no version) | One writer and one current contract for every project. Growth adds named capabilities; a core change needs a core ADR and one-contract replacement, never a version member. Consumers reject retired version members and may skip named non-critical extensions. |
| Observation | `marqdo.observation` (no version) | One `run_id`/`seq` event sequence per execution; JSONL, JSON snapshot and file snapshot come from the same run. The stable `extension` event carries named optional data. |
| CLI Tool | `marqdo.cli-tool` (no version) | Optional `requires.protocols` entries with exact sorted capability `features`; an empty entry requires the core. No version members, version arrays or negotiation. |
| Plugin ABI | v1 (`1.0`) | Frozen C layout and version negotiation. |
| Foreign wire | v1 | One-shot request envelope. |
| Provider manifest | v2 | `schema_version: 2`, `abi: c-abi-1`, `transport: worker`. |
| Lock | v4 | v3 requires an explicit `marqdo lock` migration; no silent reinterpretation. |
| Markdown profile | `marqdo.md.v1` | Frozen parser/options; the RFC-LANG-0002 mapping rewrite did not change the profile id. |
| Stdlib Bundle | `3.1.0-beta.1` (`marqdo-stdlib`) | Independent release/package version; installed next to the CLI or via `MARQDO_STDLIB_DIR`, not the product version. |
| Plugin/tool/example packages | their own | Independent SemVer. |

`project.marqdo` is an **enforced product range**; a tool declares its exact
current protocol requirements in `requires`. Prerelease cores require a prerelease range such as
`>=3.1.1-beta.1,<4.0.0`; `>=3.0.0,<4.0.0` does not match the RC.

## Release platform scope

Status vocabulary: **supported**, **build-verified**, **experimental**,
**unsupported**, **not-applicable** (see `../../COMPATIBILITY.md`).

| Platform | Release status | Notes |
|---|---|---|
| Linux x86_64 (glibc 2.39 baseline) | **supported** | Release archive: CLI + provider worker, same target triple; native build and installed-archive smoke. |
| Windows x86_64 | **build-verified** | Native `x86_64-pc-windows-msvc` archive exists; native build + installed-archive smoke passed. No product support claim; C ABI/plugin/provider/worker remain unsupported/fail-closed. |
| macOS arm64 | **build-verified** | Native `aarch64-apple-darwin` archive exists; native build + installed-archive smoke passed. No provider-worker transport or product support claim. |
| macOS x86_64, Linux aarch64 | **not-applicable** | Not built; no release artifact. |

Strict is Linux-only and probe-gated. Plugin/provider worker transports are not
OS sandboxes. `pure`/`project` are execution modes, not security boundaries.
The current Observation protocol is a live observation contract: it is not a
capability grant, values are off by default, and `--mode strict` refuses
`--output jsonl` and `--observation-file` explicitly (no downgrade).

## Language compatibility

`3.1.1-beta.1` implements RFC-LANG-0002 only. Pre-RFC `.mq.md` source
(Strong-execute / Emph-return / ordered-list branch / bullet-list loop /
block-quote call / first code-span signature) is **not executable**; there is no
`--legacy`, syntax switch or downgrade path. Migration is a rewrite task
documented in [`../migration/README.md`](../migration/README.md).

The earlier `cflmy/marqdo` product line is a different architecture; its source
syntax, package format and plugin ABI v2 are not compatible and no hidden
compatibility layer is provided.

## Release policy

- See [release gates](../releasing.md) for the current Beta/RC/stable gate
  mapping.
- [Known limitations](release-limits.md) ship with the archive.
- Every archive records its checksum, source SHA, target triple and toolchain;
  the ecosystem release records the same asset digests.
