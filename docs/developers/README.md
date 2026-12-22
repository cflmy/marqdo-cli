# Marqdo developer entry point

Everything a third party needs starts here. The rule behind this page: depend
only on the **released CLI and public protocols**, never on Marqdo's private
Rust structures, `marqdo-ir` internals, `inspect --ir`, relative paths into the
core checkout, or host memory layout. Adding a new domain function must not
require a core commit.

Product version for these docs: **`3.1.1-beta.5`** (release candidate;
the last published public Beta is `3.1.1-beta.4`). Linux x86_64 is the declared
supported platform; Windows x86_64/macOS arm64 archives are build-verified only
when a release publishes them. Current protocol contracts are versionless
identities: `marqdo.analysis`, `marqdo.observation`, `marqdo.cli-tool`,
`marqdo.environment` and `marqdo.diagnostic`, each with named capabilities.
Plugin ABI v1, Foreign wire v1, Provider manifest v2, lock v4 and markdown
profile `marqdo.md.v1` keep their own format identities. Product, protocol and
package versions are independent; see [compatibility.md](compatibility.md).

## Pick your entry point

| Goal | Use | Deliverable |
|---|---|---|
| AI/math/data/quantum/SKILL libraries, pure algorithms | `.mq.md` package | `index.mq.md`, `marqdo.yaml`, README, tests |
| Knowledge/Proof/View/IDE/lint/analysis tools | CLI Tool protocol | standalone executable + `tool.json` + Analysis/Observation consumer |
| High-performance native callable functions | Callable Plugin ABI v1 | `plugin.yaml`, host-targeted library, SDK/header |
| New foreign language backend (R/Python/Julia/…) | Foreign Kernel | `kernel.json`, executable provider, pinned environment |
| Hardware/device/external-stream resources | Resource Provider v2 | `provider.json`, C ABI library, worker helper |
| Change `@exec` semantics, add keywords/types | **not** a third-party extension | core language RFC + migration + full conformance |

## Recommended reading order

0. [Current architecture](../architecture/CURRENT.md) and
   [ADR-0071](../adr/0071-engine-host-contract-boundary.md) — the Engine /
   Host Contract / Native Host / CLI responsibility map and dependency rules.
   Read this before touching a crate boundary; the historical plans are not
   current requirements.
1. [quickstart.md](quickstart.md) — install the archive and run the first
   project.
2. [libraries.md](libraries.md) — publish a pure `.mq.md` library and consume
   it through a pinned Git dependency.
3. [tools.md](tools.md) — build an external Tool that consumes the current
   Analysis and Observation contracts.
4. [extensions.md](extensions.md) — plugins, foreign kernels, resource
   providers, extension selection and lock v4.
5. [analysis-observation.md](analysis-observation.md) — the public static/dynamic data
   contracts and digest binding.
6. [document-structure.md](../../spec/document-structure.md) — heading modes,
   units/anchors/spans, `index.mq.md` entry meaning and the link≠import≠call
   separation (single author/tool overview).
7. [document-access.md](../../spec/document-access.md) — runtime
   `document.outline`/`document.read`/`document.table`/`document.caller` over
   the prepared snapshot: exact units, AST-extracted tables, spans, source
   digests and structured failure codes (ADR-0074, ADR-0081).
8. [compatibility.md](compatibility.md) — version axes, platform matrix and the
   prerelease policy.
9. [release-limits.md](release-limits.md) — the honest beta limitations (this
   file ships in the archive as `KNOWN_LIMITATIONS.md`).

The full worked handbook is
[`../MARQDO_THIRD_PARTY_INTEGRATION_GUIDE.md`](../MARQDO_THIRD_PARTY_INTEGRATION_GUIDE.md)
(beta-era integration handbook, kept as a historical record; the current
contracts are the pages above and `spec/`).
Normative contracts live in [`../../spec/`](../../spec/); this directory is a
task-oriented map, not a second specification.

## Internal boundary changes

This page is for third-party consumers. If you change Marqdo CLI itself, the
internal boundary rules are in [ADR-0071](../adr/0071-engine-host-contract-boundary.md)
and [CURRENT.md](../architecture/CURRENT.md) §7. In short: the engine depends
only on `marqdo-host-contract`; the native host implements it; the plugin ABI
crate is a contract (no loader/worker); the CLI is the only assembly point.
Run `python3 tools/ci/check_dependency_boundaries.py`,
`python3 tools/ci/check_engine_boundary.py` and
`python3 tools/ci/check_plugin_sdk.py` with the Rust suits. Do not create an
empty candidate repository for a boundary; a split needs the evidence and a new
ADR.

## Baseline repository

The current implementation and release entry point is
[`github.com/marqdo-cli`](https://github.com/cflmy/marqdo-cli). The
earlier `cflmy/marqdo` repository is a different, incompatible language/product
line; it is not a source of current protocol or syntax truth. See the parent
repository README for the repository split.

## Testing against a frozen binary

Any external repository should be testable without rebuilding the CLI:

```bash
export MARQDO_BIN=/absolute/path/to/marqdo
# Put marqdo-provider-worker next to it for provider tests, exactly as the
# release archive does.
$MARQDO_BIN --version
$MARQDO_BIN inspect --environment --json   # version, embedded source SHA, Bundle, protocols
```

The environment report is the supported way to record which CLI/Bundle a
consumer tested against; see [`../../spec/environment.md`](../../spec/environment.md).
It reads only installed identity and prints no host paths or credentials.

Compute the binary SHA-256 before and after your suite; it must not move. The
reference implementation of this gate is
[`marqdo-extension-conformance`](https://github.com/cflmy/marqdo-tool)
and `tools/ci/verify_extension_contracts.py` in the core repository.
