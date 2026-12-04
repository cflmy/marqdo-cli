# Releasing Marqdo CLI (`3.0.0-beta.1` and later)

This document is the release-candidate procedure. It does **not** grant
permission to tag or publish: a tag requires the gates below to be green on the
exact commit and an explicit maintainer sign-off recorded in the release notes.

Three profiles apply (see
[`MARQDO_3_0_PRERELEASE_PLAN.md`](MARQDO_3_0_PRERELEASE_PLAN.md) §3):

* **beta** — a prerelease (`-beta.N`) on the platform(s) the project can really
  test and fix. Known non-security gaps are allowed only when explicitly
  recorded. `3.0.0-beta.1` claims **Linux x86_64 (glibc)** only.
* **rc** — `-rc.N`. The current target is Linux x86_64 (glibc).
  Record Windows and macOS as UNSUPPORTED for this scope. Require same-SHA
  Linux CI, frozen extensions, clean install, version compatibility, strict
  VM PASS. Performance requires fixed-node PASS or the specific shared-node
  exception documented below.
* **stable** — `3.0.0`/LTS. Not covered by beta exceptions; see
  [`STABLE_RELEASE_IMPLEMENTATION.md`](STABLE_RELEASE_IMPLEMENTATION.md)
  (historical roadmap input) and the public support matrix.

Release builds and publication run only in **GitHub Actions**. Per
[marqdo#126](https://github.com/cflmy/marqdo/issues), the CLI is a
standalone release unit: it builds, tests, packages and publishes its own
platform assets without any stdlib Bundle, other Marqdo component or root
approval. Package with `tools/release/package.py --standalone`; the declared
scope is the platforms actually built and smoke-tested for this asset, and a
platform may be published without waiting for the others. A stdlib Bundle is
only an optional input of the separate base-installation combination, never a
CLI build or release prerequisite. Gitee mirrors the published bytes and is not
a release precondition.

## 1. Beta preconditions (non-waivable)

Freeze one **release SHA** first; any later source change creates a new SHA and
requires re-running every gate. On that SHA:

1. `git status --porcelain` is clean; `Cargo.lock` is committed; all builds use
   `--locked`.
2. `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D
   warnings`, `cargo test --workspace --locked` PASS.
3. `cargo build --release --locked -p marqdo-cli -p marqdo-provider-worker`
   PASS; both binaries carry the same target triple and source SHA.
4. The same-SHA GitHub Actions CLI pipeline PASS (fmt, clippy, tests, Windows
   cross-target compile gate, release build); no other Marqdo repository is a
   prerequisite.
5. **Frozen-binary external conformance:** build the release binary first, then
   run the independent fixtures from
   [`marqdo-extension-conformance`](https://github.com/cflmy/marqdo-ext)
   against it and write
   `docs/evidence/extension/<40-hex-release-sha>/manifest.json` with
   `tools/ci/verify_extension_contracts.py`. The CLI binary hash must not move
   during the suite. All seven mandatory result categories PASS.
6. **Strict policy (beta gate 5):** either same-SHA `strict-evidence.json` from
   the disposable VM (`outcome: PASS`, non-root uid) for Linux strict L1, or an
   explicitly tested **fail-closed `strict: unsupported`** policy in the
   release notes. A local root/container-only PASS is never promoted to a
   remote claim; if the evidence is local-VM-only, say exactly that.
7. **G4 performance (beta gate 6):** correctness-verified `MEASURED` report on
   the fixed Woodpecker agent. If the fixed node is still a shared/powersave
   host, the maintainer may approve a **Beta-only WARN** and must publish the
   environment and limits; the 9 correctness workloads must still pass. Never
   report TCG/QEMU or development-container timings as G4.
8. `README`, `CHANGELOG`, `COMPATIBILITY`, `docs/STATUS`, this file,
   `spec/cli-tool.md`, `spec/plugin-abi.md` and the developer docs are on the
   same fact baseline. No "implemented but says Proposed", no "released but
   says DO NOT RELEASE", no product/protocol/package version confusion.
9. Every shipped binary was actually built and smoke-tested on its claimed
   platform. The archive records SHA256, `SOURCE_SHA`, toolchain and known
   limitations; checksums are integrity, not publisher authentication.

Windows/macOS native lanes, strict L2, uv/npm environment creation, registry,
JIT and built-in Knowledge/Proof/View are **not** beta gates; they are listed as
unsupported/experimental in
[`developers/release-limits.md`](developers/release-limits.md).

### Linux RC preconditions

Use the frozen-SHA build and archive checks above. Additionally:

- Report strict L1 as `PASS` only with same-SHA evidence from a disposable VM
  running as a non-root user. An RC may report `strict: unsupported` with
  maintainer approval and a same-SHA archive smoke log which confirms strict
  execution fails closed on the distribution test environment. A skipped
  test or an observed isolation defect blocks publication. Stable and LTS
  require the disposable-VM PASS.
- Measure the packaged CLI with 5 warmups and 20 samples or more for each of
  the nine workloads, or for the changed boundary's representative fixture when
  the gate is scoped by an accepted ADR. Compare against a correctness-verified
  baseline on the same node, CPU affinity, governor, kernel and toolchain.
  Record investigation and resolution for any p50 increase of at least 15% or
  median peak RSS increase of at least 20%.
  **RC candidates may use a shared node.** The maintainer approves the shared
  node for that named RC, the environment/load/limits and the comparison are
  recorded in the release notes, and the result stays a `WARN`; it is never
  promoted to a dedicated-node PASS. A final stable/LTS release requires a
  dedicated fixed node with the full paired-run protocol; the shared-node
  exception does not carry over to it. Verify correctness before timing and do
  not accept results from an unmeasured or unexplained environment.
- Version compatibility covers the locked Rust minimum, CLI and Analysis
  product identity, Tool/project prerelease ranges, and beta migration.
- Use Ubuntu 24.04 (glibc 2.39) for the independent archive-only runtime
  check. Task/Channel, Resource Control and native macOS/Windows remain
  outside this candidate's support scope.

## 2. Build and local gate

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
cargo build --release --locked -p marqdo-cli -p marqdo-provider-worker
```

Record the toolchain (`rustc -vV`, `cargo --version`), the release SHA and the
binary SHA256 values; `tools/release/package.py` writes them into
`RELEASE_INFO.json`.

## 3. Release archive

The archive is built deterministically from a clean tree at `SOURCE_SHA`:

```bash
version="$(cargo metadata --no-deps --format-version 1 --offline \
  | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="marqdo-cli"))')"
sha="$(git rev-parse HEAD)"
python3 tools/release/package.py --version "$version" --source-sha "$sha" \
  --stdlib-dir target/ecosystem-stdlib --bundle-pin tools/stdlib/bundle-pin.json
# dist/marqdo-<version>-x86_64-unknown-linux-gnu.tar.gz(+.sha256)
```

Contents: `marqdo` **and** `marqdo-provider-worker` in the same directory,
the **complete verified `stdlib/` bundle** (`stdlib.json`, every `.mq.md` module
and self-test), `LICENSE-APACHE`, `README.md`, `CHANGELOG.md`, `COMPATIBILITY.md`,
`RELEASE_INFO.json`, `SOURCE_SHA`, `KNOWN_LIMITATIONS.md`, `spec/`,
`docs/developers/`, `examples/` (with host-built plugin/provider/math-backend
artifacts so the examples run without a compiler) and `tests/consumers/`.

`RELEASE_INFO.json` records the stdlib `name`, `version`, `tree_digest`,
`aliases_digest`, `file_count` and `files`, plus `stdlib.source` (kind,
repository, commit, path) when `--bundle-pin` is given. `--stdlib-dir` is a
required build input and names the unpacked Bundle root; `package.py` verifies
its manifest and recomputes both digests with the same canonical algorithm as
the runtime, and fails on a missing directory, a missing `stdlib.json`, a
tree/alias digest mismatch or a pin mismatch before it stages anything
(ADR-0070, RFC-EXT-0003 H-08 / T-PKG-04). The pin itself is resolved and
verified by `python3 tools/stdlib/bundle.py`; tests, the performance runner and
release CI use the same resolver instead of an implicit checkout path.
The `protocols.analysis` field identifies the default Analysis major.
`protocols.analysis_versions` lists all majors the archive can emit.
The archive smoke exercises a published example and a consumer for each major. The bundled stdlib is a
runtime requirement, not a build-machine side effect: a release binary must never
fall back to the compile-time source path.

Do not publish an archive with only the CLI, with a mismatched worker target, or
with a checksum that does not match the bytes.

## 4. Clean-install smoke (from the archive only)

Run outside the source tree. The script below extracts the archive into a fresh
directory and exercises only the shipped binaries:

```bash
python3 tools/release/smoke.py \
  --archive dist/marqdo-*.tar.gz
```

It verifies the `.sha256`, `RELEASE_INFO.json`/`SOURCE_SHA`, both stdlib
digests against `stdlib/stdlib.json` and the staged tree, offline
`--version`/`--help`, `check`/`run`/`call`, lock/sync, Analysis and Observation
consumers, Tool install/dispatch, native + worker plugin transports, a foreign
kernel, Resource Provider v2 through the shipped worker (positive,
unauthorized and missing-helper fail-closed), the pure math package and optional
math ABI backend, the removed `math.*` → `symbol.unknown` path, and strict mode
when the host actually supports it.

It also moves the bundled `stdlib/` aside and requires `run examples/hello.mq.md`
to fail closed with an explicit stdlib/print/symbol diagnostic: passing with a
compile-machine source fallback is a release blocker (T-PKG-03).

### Independent runtime container (required, T-PKG-01/02)

The cold-install gate must run in a container that receives **only the archive
bytes** — no source directory, no `/build`, no Cargo — and extracts them itself:

```bash
bash tools/release/cold-install.sh dist/marqdo-*.tar.gz "$(git rev-parse HEAD)"
```

Run this on the same Linux x86_64 glibc baseline as the release support
matrix. If the binary needs a newer GLIBC than the runtime image, that is a real
release defect, not a stdlib failure; do not report the ABI error as a stdlib PASS.

## 5. Release evidence manifest

```bash
sha="$(git rev-parse HEAD)"
python3 tools/ci/release_evidence.py --profile beta --target-sha "$sha" \
  --gate linux=PASS:$sha:<woodpecker-pipeline-url> \
  --gate strict_vm=PASS:$sha:docs/evidence/<strict-doc> \
  --gate extension=PASS:$sha:docs/evidence/extension/$sha/manifest.json \
  --gate clean_install=PASS:$sha:docs/evidence/<smoke-doc> \
  --gate version_compat=PASS:$sha:<version-test-log-or-pipeline> \
  --gate windows=UNSUPPORTED:$sha:linux-only-beta-support-matrix \
  --gate macos=UNSUPPORTED:$sha:linux-only-beta-support-matrix \
  --gate performance=WARN:$sha:docs/evidence/<g4-doc> \
  --out "docs/evidence/ci/$sha/manifest.json"
```

`BETA_RELEASE_CANDIDATE` is the only acceptable decision for a beta tag. A
missing, skipped, failed or SHA-mismatched gate is `DO_NOT_RELEASE`; never
hand-edit a manifest to PASS. For a Linux RC, use
`--profile rc --require-release` and declare both excluded platforms. If
strict is unavailable, supply `strict_vm=UNSUPPORTED:<candidate-sha>:<smoke-log>`
and `--rc-strict-unsupported-approval <release-notes-reference>`. The smoke
log must show strict mode's explicit refusal from the packaged binary. If the
shared-node exception applies, pass
`--rc-shared-performance-approval <release-notes-reference>` and supply
`performance=WARN:<candidate-sha>:<comparison-evidence>`. Use the generated
`RC_RELEASE_CANDIDATE` decision before running the tagging commands.
Stable releases use `--profile stable --require-release` and require native
Windows and macOS PASS in addition to the Linux and contract gates.

### 5.1 Environment identity binding

Release builds must embed the release commit in both binaries:

```bash
export MARQDO_BUILD_SOURCE_SHA="$(git rev-parse HEAD)"
cargo build --release --locked -p marqdo-cli -p marqdo-provider-worker
```

`tools/release/package.py` runs the staged `marqdo inspect --environment --json`
and refuses to stage an archive unless `producer.source.sha` and
`worker.source_sha` equal `--source-sha` and the adjacent Bundle reports
`status: verified` with the archived `tree_digest`.
`tools/release/smoke.py` re-runs the same check from the extracted archive, so
a release asset cannot claim a source commit it was not built from. The report
is specified by [`../spec/environment.md`](../spec/environment.md); it never
prints credentials, Analysis content or absolute host paths.

## 6. Tagging and publication (owner approval required)

Only after all gates above are green on the frozen SHA:

```bash
git fetch origin --tags
test "$(git rev-parse HEAD)" = "$(git rev-parse origin/master)"
git tag -a "v${version}" -m "Marqdo CLI v${version}" "$sha"
git push origin "v${version}"
```

Before publication, use the existing Bundle producer and the exact Woodpecker
pipeline number to create the ecosystem release index. Build and cold-test the
archive with the `--bundle-pin` and Bundle directory below, as in sections 3–4.
The receipt is the root producer's build summary and stays with the release
evidence.

```bash
python3 tools/ci/fetch_ecosystem_bundle.py --out target/ecosystem-stdlib \
  --receipt target/ecosystem-stdlib.receipt.json
# Run the existing package and smoke commands with that Bundle.
archive="dist/marqdo-${version}-x86_64-unknown-linux-gnu.tar.gz"
python3 tools/release/release_index.py --archive "$archive" \
  --bundle-receipt target/ecosystem-stdlib.receipt.json \
  --pipeline "$pipeline_number" > dist/release-evidence.json.tmp
mv dist/release-evidence.json.tmp dist/release-evidence.json
```

Create a Gitea draft for the tag with `prerelease: true` and attach the tarball,
its `.sha256`, and `release-evidence.json`. The notes must state:

* prerelease status, support lifetime and the Linux x86_64 platform scope;
* the breaking RFC-LANG-0002 language change and no legacy path;
* the strict policy (same-SHA evidence, or `strict: unsupported` fail-closed);
* the G4 result and its comparison, including any approved shared-node exception;
* independently versioned protocols and stdlib/package versions;
* the checksum-integrity-not-signature caveat and the known-limitations file;
* the exact source SHA and links to the evidence manifest.

Download the draft's assets from Gitea and verify their sizes and digests against
the index. Compare the downloaded index to the local copy and verify the remote
tag points at the tested SHA. Publish the complete draft, then confirm the
public tag and asset set again. Resume an interrupted draft only for the same
tag, commit and matching assets. For an already published release, verify the
existing bytes and send any outstanding notification. Report a mismatch to the
release owner and stop. A failed notification is retried independently through
the root reconcile workflow, with its cron as the recovery path.

Evidence files and the final STATUS update
may land in a **post-release docs commit** that references the tagged SHA, so
that the evidence never has to claim a SHA it cannot contain. Do not force-push,
do not tag a red commit, and do not upload macOS/Windows binaries unless those
platform lanes actually passed.

## 7. Rollback

- Missing or mismatched gate discovered after tagging: record the withdrawal
  in an issue, retain the published tag and assets for traceability, and ship
  a corrected prerelease with a new tag (for example `3.0.0-beta.2`).
- Platform regression: remove that platform from `COMPATIBILITY.md`, the
  release notes and the archive, then fix and re-run the gate.
- Security regression: set strict back to fail-closed/unsupported, publish a
  security note, and do not claim isolation until fresh same-SHA evidence
  exists.
- Performance regression: keep the previous fixed-node baseline, record the
  new WARN/FAIL truthfully, and do not substitute another machine.

## 8. Extension-ecosystem gate (additional, never a substitute)

The external conformance gate is mandatory for every tag. It proves that an
unchanged CLI binary accepts independent `.mq.md` packages, plugins, foreign
kernels, resource providers and CLI tools, and that the negative paths
(unauthorized, wrong digest, wrong target, wrong schema, tampered artifact)
fail closed. Generate the manifest with
`tools/ci/verify_extension_contracts.py`; its `tested_sha` must equal the
tagged commit and its CLI binary hash must be the shipped binary. See
`evidence/extension/README.md`.

## 9. Stable releases

The beta exceptions in §1 (platform scope, G4 WARN, strict-unsupported policy)
do **not** apply to `3.0.0` or LTS. A stable release requires every committed
feature on the supported platforms to have same-SHA security, compatibility and
performance evidence, a public change/migration policy, and a real user-feedback
cycle. Until then the product stays a prerelease.
