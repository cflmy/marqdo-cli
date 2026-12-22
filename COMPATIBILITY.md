# Compatibility and support matrix

Snapshot: product version **`3.1.1-beta.5`** (candidate). The matrix below records the published baseline.

Published baseline: **`3.1.1-beta.4`** (public Beta, tag
`v3.1.1-beta.4` on public source commit
`e726b6f64ab9174526dd202ba178bb4fa4efb09c`). The previous published public Beta
was `3.1.1-beta.3` (tag `v3.1.1-beta.3` on public source commit
`92d7829e23001acdae9e6896f95cdc9101db55f5`, published 2026-12-11). The earlier
public Beta was `3.1.1-beta.2` (tag `v3.1.1-beta.2` on public source commit
`97fc603da8cb0fa4bd62a161ba7e869331c89102`). The release before that was
`3.1.1-beta.1` (the historical generation-switch shape), and `3.0.0-rc.7` at
source SHA `63562d8ff5b40334366761ff4d3644d0dd5b458d` before it; its evidence
remains in its release assets and CLI issue #22. This file records what was
actually verified and separates it from what is only implemented. The supported
release platform is **Linux x86_64 (glibc 2.39)**; Windows x86_64 and macOS arm64
have native build-verified archives without a product support claim. Executed
status and SHA-bound evidence are in [`docs/STATUS.md`](docs/STATUS.md) and
`docs/evidence/`.

The `3.1.1-beta.4` release keeps the same standalone CLI/Worker contract as
`3.1.1-beta.3`: platform archives are built and installed-archive-smoke-tested
by GitHub Actions, with a separately installed stdlib Bundle (marqdo#126);
only the declared supported platform scope is claimed. See the
[release contract](docs/releasing.md) and the platform matrix below. Older
candidate verification remains in the tagged release notes and evidence; do not
copy a SHA or a platform claim from an earlier cycle.

This page describes the **current published release**. The development tree may
be ahead of that release; a later release must use a new product version and tag.
The next release after `3.1.1-beta.4` must use a new product version and tag,
never a reuse of the published tag, source SHA or assets. This release keeps the
stable versionless identities that replaced the retired protocol generation
numbers, plus named capabilities (ADR-0077) and the actionable-diagnostics
capability.

## Language source syntax (breaking change)

**The `.mq.md` source language is a breaking change.** The current contract is
[RFC-LANG-0002](docs/architecture/RFC-LANG-0002-unified-semantics.md)
(accepted by [ADR-0052](docs/adr/0052-unified-markdown-semantics.md)), with the
normative summaries in [`spec/mapping.md`](spec/mapping.md) and
[`spec/expression.ebnf`](spec/expression.ebnf):

- H1–H6 headings declare `@exec`/`@knowledge` modes; unmarked headings inherit
  the nearest ancestor's mode and the document root is Knowledge.
- Only an Exec H2 is a callable function. H2 Knowledge is inert and H3–H6 are
  non-callable sections.
- In an Exec scope, `Strong`, `Emph` and inline `Code` are interchangeable
  carriers of one statement; the original emphasis role is gone.
- Control flow comes from keywords in the payload (`if`/`else`/`while`/`end`/
  `return`/`params(...)`). Ordered lists, bullet lists and block quotes are
  inert presentation containers.
- There is no version selector, `--legacy` path or fallback mapper.

Consequences for compatibility:

- **Old pre-RFC `.mq.md` source is not executable.** A file that relied on
  `Strong` = execute, `Emph` = return, ordered list = branch, bullet list =
  loop, block quote = call or a first code-span signature must be rewritten by
  AST role (see `docs/migration/README.md`). A parse failure is a hard
  diagnostic, never a fallback to prose.
- The Markdown parser profile stays `marqdo.md.v1`; only the Markdown→program
  mapping changed. Rendering of otherwise-ordinary Markdown is unaffected.
- **Implementation state:** RFC-LANG-0002 is implemented by the frontend,
  expression parser, IR lowering and runtime, and exercised by the conformance
  suite and the resolved stdlib Bundle. The executed gate counts for the
  current snapshot are recorded in [`docs/STATUS.md`](docs/STATUS.md); this
  matrix states platform scope, not test counts.

## Post-`3.0.0-beta.1` boundary changes (RFC-EXT-0003)

These landed after the beta tag and **are included in the `3.0.0-rc.6` candidate**; they are
intentional beta-line incompatibilities. Frozen decisions: ADR-0060..0063; executed
evidence: `docs/evidence/2026-11-22-rfc-ext-0003-core-hardcoding.md`.

| Change | Compatibility rule |
|---|---|
| `math.parse/eval/substitute/simplify/differentiate` removed from the core | **Breaking.** A call is a static `symbol.unknown`; there is no old-name parser, no `math.unsupported` runtime fallback and no ABI/Builtin shim. `Formula` stays an inert Markdown resource. Migrate to a pure `.mq.md` package or an explicitly selected ABI backend; `spec/math.md`. The `math` import namespace is released (no builtin conflict). |
| Sibling heading mode inheritance corrected (H-06) | **Behaviour fix.** Unmarked headings inherit the nearest ancestor, never the previous sibling. Documents that relied on the buggy sibling leak change: a former accidental Exec sibling can become inert Knowledge (or vice versa). Covered by conformance/black-box/`check --emit` tests; no syntax/version change. |
| Release archives are standalone; the stdlib Bundle is an independent release | **Delivery requirement (marqdo#126).** CLI archives contain the CLI and the same-target Provider Worker and no stdlib source tree. `RELEASE_INFO.json` records source SHA, target, toolchain and binary hashes; the stdlib Bundle is installed next to the binary or supplied with `MARQDO_STDLIB_DIR` and is verified by tree/alias digest. Removing, mixing or tampering with either input fails closed. |
| Core resource kinds enforced on every registration path (H-04) | Provider name or declared kind equal to `stdio/file/tcp/tls/udp/tcp-listener` is rejected with `ext.manifest_invalid` (CLI) / `ResourceUnsupported` (host) before registration. No provider may shadow a core kind. |
| `resource_request` operation ownership (H-03) | New domain/business operations are forbidden in the core: ship a pure `.mq.md` package, ABI export or Provider. The exact reviewed allowlist is pinned by `architecture_boundaries.rs`; see `docs/architecture/resource-operations.md`. |
| Heading Annotations v1 (H-05/H-07) | **Proposed, not implemented.** This build still rejects unknown `@foo` with `sem.invalid_mode_marker`; no annotation manifest, `annotation.unknown` or heading annotations projection exists yet. Target `3.1.x`; ADR-0060 and `spec/heading-annotations-v1.md`. |
| Foreign removal F-B (H-02) | **Deferred, not claimed.** The one-shot permission-gated `foreign.*` primitive remains (F-A); its grants/digest/timeout/wire/output negatives are unchanged and must not be skipped. ADR-0063 and `spec/foreign.md` §8. |

## Structured control flow (RFC-CTRL-0005, RC.2 and later)

The RC.2 and RC.3 candidates reserve `break` and `continue` only as complete
payloads. An existing standalone identifier read can be written as
`(break)` or `(continue)`. Calls, bindings, fields and identifiers within
expressions retain their meaning. Two separate carriers containing `else` and
`if` still require two closing `end` statements.

Parameter inference ignores reads after a definite transfer. When upgrading
a caller that passed an argument inferred solely from unreachable code,
remove the argument or keep it through an explicit `params(...)` declaration.

The current Analysis contract has no version member for any project. An
external tool that still expects `schema_version` (the beta.1 shape, or older
Analysis v2) must be updated to the versionless contract before it can consume
this candidate's `check --emit` output; the old artifacts are rejected, not
auto-converted.

## Public protocol versions

| Surface | Version | Compatibility rule |
|---|---|---|
| Markdown profile | `marqdo.md.v1` | Frozen parser/options. The RFC-LANG-0002 mapping rewrite keeps this profile; the source-language break is tracked above, not by a new profile id. |
| Language / CLI | `3.0.0-rc.7` (candidate) | SemVer prerelease: breaking changes inside the 3.0 beta line are allowed and announced in the changelog. The `.mq.md` source language changed incompatibly (RFC-LANG-0002); there is no old-syntax execution path or downgrade. CLI flags may change with a changelog note; `strict` refusal is contractual. |
| `marqdo.lock` | v4 | v3 is rejected with an explicit `marqdo lock` migration error; v1/v2 are rejected with a relock instruction; `run`/`call`/`check` never rewrite or fetch the lock. `extensions:` records manifest/artifact identity (integrity, not publisher auth). |
| Analysis | `marqdo.analysis` (no version) | One writer and one current contract for every project, including projects without loop transfers. Artifacts carrying the retired `schema_version` are rejected (ADR-0068, ADR-0077). Bounded named extensions grow without changing the identity. |
| Observation | `marqdo.observation` (no version) | One `run_id`/`seq` event sequence per execution, delivered as JSONL, JSON snapshot or file snapshot from the same run. Values are opt-in and bounded; the stable `extension` event carries named optional data; consumers reject retired version members and other identifiers (spec/observation.md). |
| CLI Tool | `marqdo.cli-tool` (no version) | Optional `requires.protocols` entries name each consumed protocol identity and the exact sorted capability `features`; an empty entry requires the core. Version members, version arrays and intersection negotiation are rejected with a reinstall instruction. |
| Plugin ABI | v1 | Struct layout/version negotiation frozen; `--trust-native-plugin` is required for in-process loading. The static manifest signature is authoritative; `run` reconciles loaded exports/signatures/owners/artifact digests exactly (`ext.plugin_binding_mismatch`); ABI v1 defaults are rejected. |
| Resource Provider manifest | v2 | `schema_version: 2`, `abi: c-abi-1`, `transport: worker`; v1 is rejected (`ext.unsupported_provider_schema`), no silent migration. CLI `--provider`/`--allow-provider`; trusted worker, not an OS sandbox. The six core kinds come from one `marqdo_host::CORE_RESOURCE_KINDS` registry and are rejected as a provider name or kind (ADR-0062). |
| Callable resolution | ADR-0054 | One registry + one binding pass; `check` and `run` bind the same `CallSiteKey`; no runtime name fallback. Import aliases colliding with builtin/plugin dotted namespaces are rejected. The `math` namespace is no longer a builtin namespace (ADR-0061). |
| Analysis `calls[].state/target` | current projection | Projected from the unique binding; official stdlib aliases appear as `function`. The private binding table is not serialized. |
| Extension selection | lock v4 | `marqdo.yaml.extensions` only `./path` or `@alias/path`; declaration is not a grant; declared identity must match the lock (`ext.extension_lock_mismatch`). |
| Foreign wire | v1 | One-shot request envelope; provider descriptors are explicit. |
| Environment report | `marqdo.environment` (no version) | `inspect --environment --json`. It is the single offline capability report: `protocols` maps identities to `{features}`. It never projects paths, credentials or source (spec/environment.md). |

## Release platform matrix (3.1.0-beta.1)

Status vocabulary (marqdo-cli#26): **supported** = built, smoke-tested on a
native runner and inside the release support scope; **build-verified** = native
build and installed-archive smoke passed, no product support claim;
**experimental** = disposable artifact without a verification claim;
**unsupported** = deliberately not claimed and requests fail closed;
**not-applicable** = no artifact for that target.

| Platform | Target triple | Archive | Status | Evidence |
|---|---|---|---|---|
| Linux x86_64 | `x86_64-unknown-linux-gnu` | `.tar.gz` | **supported** (glibc 2.39 baseline) | GitHub Actions release run `47286438474`, job `144884178207`: build + installed-archive smoke PASS; independently re-downloaded, digest-checked and cold-installed (Linux x86_64 host) |
| Windows x86_64 | `x86_64-pc-windows-msvc` | `.zip` | **build-verified** (no product support claim) | run `47286438474`, job `144884178049` on `windows-2022`: native build + installed-archive smoke PASS; C ABI, provider worker and Worker ABI remain **unsupported** |
| macOS arm64 | `aarch64-apple-darwin` | `.tar.gz` | **build-verified** (no product support claim) | run `47286438474`, job `144884178125` on `macos-15`: native build + installed-archive smoke PASS; macOS provider worker transport is **not claimed** |
| macOS x86_64 | — | — | **not-applicable** (not built) | no release artifact |
| Linux aarch64 | — | — | **not-applicable** (not built) | no release artifact |

All three archives carry the same public source SHA `5c3a327f…` in
`RELEASE_INFO.json`, a per-asset `.sha256` and the three published SHA-256
values are repeated in the ecosystem `release-manifest.json`,
`COMPONENT-SHA256SUMS` and `SHA256SUMS`. The Gitee mirror serves the same bytes.
A native build/smoke PASS is **not** a full support claim: the Linux column
below is the supported feature lane; Windows/macOS feature rows stay
`UNVERIFIED` unless a native lane actually ran the feature.

## Platform / feature evidence

Legend: **PASS** = executed on this snapshot with logs; **UNVERIFIED** = code is
portable/tested locally but the native platform lane has not run here;
**UNSUPPORTED** = deliberately not claimed; **FAIL-CLOSED** = request is refused.

| Feature | Ubuntu Linux x86_64 | macOS arm64 | Windows x86_64 |
|---|---|---|---|
| Native release build + installed-archive smoke | PASS | PASS (native `macos-15` smoke) | PASS (native `windows-2022` smoke) |
| Markdown profile / AST goldens (160) | PASS | UNVERIFIED (cfg fix + CRLF fix) | UNVERIFIED (cfg fix + CRLF fix) |
| Rust interpreter / unified semantics (73) | PASS | UNVERIFIED | UNVERIFIED |
| Addressable `Memory` P1 (ADR-0022) | PASS | UNVERIFIED | UNVERIFIED |
| Resource streams CM-A06 (ADR-0025/0026: stdout + project file read/write) | PASS | UNVERIFIED | **FAIL-CLOSED** (`strict` refuses resource opens) |
| `run` / `call` / `check` / `inspect` / `fmt` | PASS | UNVERIFIED | UNVERIFIED |
| lock v4 path/Git graph + sync + tamper | PASS | UNVERIFIED | UNVERIFIED |
| Extension selection/lock v4 (`extensions:`, identities, `inspect --extensions`) | PASS | UNVERIFIED | UNVERIFIED |
| Callable single binding + `ext.import_namespace_conflict`/`symbol.unknown`/plugin reconciliation | PASS | UNVERIFIED | UNVERIFIED |
| Official stdlib public aliases (print de-magic; byte-identical output) | PASS | UNVERIFIED | UNVERIFIED |
| Resource Provider v2 CLI (`--provider`/`--allow-provider`, worker helper) | PASS (linux/x86_64; real C sensor + helper) | **FAIL-CLOSED** (`ext.platform_unsupported`) | **UNSUPPORTED** |
| Capability handler registry (`fs.read` handler, audit, unavailable) | PASS | UNVERIFIED | UNVERIFIED |
| External conformance repository (`marqdo-extension-conformance`, frozen CLI) | PASS (7/7 categories against the published archive, fixture repo `015ff8ac…`; see the rc.3 evidence bundle) | UNVERIFIED | UNVERIFIED |
| Versionless Analysis + Observation + Python consumers | PASS (same-SHA CI contract lane and archive smoke; independent consumers) | UNVERIFIED | UNVERIFIED |
| Versionless CLI Tool + independent consumers | PASS | UNVERIFIED | UNVERIFIED |
| Environment report (`inspect --environment`, embedded source SHA, Bundle identity) | PASS (workspace tests + CI build identity embedding) | UNVERIFIED | UNVERIFIED |
| Native ABI (`plugin inspect`, trusted call) | PASS (C fixture) | UNVERIFIED (host-native fixture) | **UNSUPPORTED** |
| Worker ABI + `fs.read` bridge | PASS (Unix) | UNVERIFIED | **UNSUPPORTED** (Unix-gated) |
| Foreign Python/Node | PASS (system `python3`/`node`) | UNVERIFIED | UNVERIFIED |
| Foreign pinned environment binding | PASS | UNVERIFIED | UNVERIFIED |
| `strict` Linux L1 (pure Marqdo + Math) | PASS, probe-gated, 7/7 VM lane | **FAIL-CLOSED** | **FAIL-CLOSED** |
| `strict` L2 (Worker/Foreign/native) | **UNSUPPORTED** (flags refused) | **UNSUPPORTED** | **UNSUPPORTED** |

Lanes marked PASS in the Linux column were executed on the release commit (or
an explicitly identified earlier candidate where the row says so): the GitHub
Actions governed plan (fmt/clippy on the component lane, workspace tests with
`--locked`, release build of both binaries), the release-archive
installed-archive smoke, the frozen external conformance suite and the
disposable-VM strict lane. GitHub Actions is the only CI authority
(marqdo#119 / marqdo#120). The macOS/Windows feature rows are implementation
notes, not support claims; their native archive build + smoke PASS is recorded
above. The Windows C ABI/provider paths remain fail-closed.

## Strict L1 scope (ADR-0021)

- Enabled only when the runtime Bubblewrap probe succeeds. Probe failure or a
  probe→launch race exits non-zero with a diagnostic and **never** falls back
  to `project`.
- Inside the sandbox: user/mount/PID/net/UTS/IPC namespaces, no-new-privs,
  empty capabilities, read-only `/project`, private `/proc`/`/dev`/`/tmp`,
  rlimits and wall-clock/output supervision; the child verifies `PID 1`,
  `NoNewPrivs`, `CapEff=0`, a non-initial uid map and no non-loopback network.
- Refused before launch: `--allow-read`, `--allow-write`, `--allow-foreign`,
  `--allow-plugin`, `--plugin`, `--trust-native-plugin`, `--kernel`;
  `--output jsonl` and `--observation-file` are refused because the supervisor
  owns the output channel.
- Strict L2 (letting Worker/Foreign/native plugin run inside the sandbox) is
  not implemented and must not be inferred from L1 passing.

## Minimum environment

- Rust 1.89+ (locked minimum; verified with 1.100.0).
- Linux/macOS: a C compiler for Native ABI fixtures; Python/Node only for
  Foreign kernels; `git` for Git dependencies.
- `strict` additionally requires Bubblewrap and a kernel/environment that
  permits user, mount, PID and network namespaces. See
  [`docs/security-gate.md`](docs/security-gate.md) and ADR-0021.

## RFC-EXT-0001 platform statements

* Provider worker transport: linux/x86_64 only; macOS/Windows return
  `ext.platform_unsupported` (fail-closed). The macOS/Windows archives ship the
  same-target worker binary for layout parity, but the provider transport is
  **not claimed** on those platforms.
* Windows Native/Worker ABI remains **UNSUPPORTED**; a native build/smoke PASS
  does not substitute for an ABI claim.
* `strict` L1 continues to refuse plugins/providers/foreign kernels; strict L2
  is not implemented. A worker is a trusted process, not an OS sandbox.
* The external conformance suite is a mandatory **additional** release gate
  (`docs/releasing.md` §7); it does not replace G3/G4/native lanes.

## Explicitly unsupported in this prerelease

- Pre-RFC `.mq.md` source syntax (Strong-execute / Emph-return / ordered-list
  branch / bullet-list loop / block-quote call / first code-span signature).
  Old sources are a rewrite task, not a compatibility mode: there is no
  `--legacy`, `marqdo_semantics` selector or second mapper.
- OS-level strict isolation on macOS/Windows (Linux only, probe-gated).
- Strict L2: Worker/Foreign execution inside strict (refused in L1).
- Windows Native/Worker ABI runtime support.
- Automatic uv/npm/venv provisioning; only an explicitly provisioned, pinned
  directory is verified (and must contain a regular-file executable).
- Registry/package publishing, JIT, Knowledge/Proof/View built-ins,
  sessions, and general-purpose CAS. The three `sample-*` tools are test
  fixtures for the generic Tool protocol, not product features.
- Full product support on Windows/macOS: the Beta publishes native
  `x86_64-pc-windows-msvc` and `aarch64-apple-darwin` archives and verifies
  their native build + installed-archive smoke (`build-verified`), but does not
  claim product support, the plugin/provider C ABI or the provider-worker
  transport on those platforms. macOS x86_64 and Linux aarch64 archives are not
  built.

## Release decision

**`3.1.0-beta.1` public Beta — three native platform archives, Linux supported.**
The Beta profile in
[`docs/MARQDO_3_0_PRERELEASE_PLAN.md`](docs/MARQDO_3_0_PRERELEASE_PLAN.md) §3 was
used: independent component releases are built, packaged and
installed-archive-smoke-tested on `ubuntu-24.04`, `windows-2022` and `macos-15`
by the root-governed GitHub Actions release lane, then aggregated by the root
ecosystem release with a machine-readable manifest and checksums. The supported
release platform remains Linux x86_64; Windows/macOS are `build-verified` only.
`strict` is recorded as `unsupported` with fail-closed behavior; no isolation
PASS is claimed. A Beta does not imply stable or LTS: a stable/LTS release still
requires every declared platform gate PASS (including a same-SHA disposable-VM
strict PASS), fixed-node performance PASS and the frozen external conformance
suite, recorded by `tools/ci/release_evidence.py --profile stable`.
