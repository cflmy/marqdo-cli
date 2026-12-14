# Releasing Marqdo CLI (`3.1.1-beta.3` and later)

This document is the release procedure for the current prerelease line. It does
**not** grant permission to tag or publish: a tag requires the gates below to
be green on the exact candidate and an explicit maintainer sign-off recorded in
the release notes. Where this document and an accepted ADR disagree, the ADR and
the current spec win; where this document and a release record disagree, the
GitHub Actions run/job and the published bytes are the evidence and the
disagreement must be recorded, not smoothed over.

The last published release is `3.1.1-beta.3` (tag `v3.1.1-beta.3`, public source
commit `92d7829e23001acdae9e6896f95cdc9101db55f5`, 2026-12-11). The previous
published release was `3.1.1-beta.2` (tag `v3.1.1-beta.2`, public source
`97fc603da8cb0fa4bd62a161ba7e869331c89102`, 2026-12-09). The current
development tree is post-release `master`; it is not that release commit. The
next release from a later tree must be **`3.1.1-beta.4`** (or a later version)
with a version bump, a new tag/source SHA, fresh gates, new assets and a new root
aggregation. Never re-tag or republish `3.1.1-beta.3`.

The historical `3.0.0-beta.1`/`3.0.0-rc.*` procedure is preserved in the tagged
release notes and evidence. It must not be used to justify a current release:
since the ecosystem Beta (`marqdo#119`/`marqdo#120`, `marqdo#126`) the CLI is a
standalone release unit built and published through the root-governed GitHub
Actions workflows.

## 1. Current release contract (ecosystem Beta and later)

- **CI authority is GitHub Actions only.** The reusable governed contract lives
  in the public root repository `cflmy/marqdo`; the CLI repository carries thin
  `ci`/`release` entries that call it at an exact public root commit.
  Woodpecker and the internal Gitea CI are retired for this line.
- **Standalone component release (`marqdo#126`).** The CLI builds, tests,
  packages and publishes its own platform archives and SHA-256 files. Its
  release gates are CLI-local: the governed component CI, the native
  platform build + installed-archive smoke, artifact identity/checksums and the
  documentation facts. It **does not depend on any external content**: no stdlib
  Bundle, no other component or root approval, no external conformance fixture
  repository, and no prior consumer acceptance. External conformance, ecosystem
  consumers and root aggregation are acceptance facts of *their* owners; making
  them CLI release prerequisites would create a circular dependency (the
  consumers/fixtures consume the very CLI candidate they would have to accept
  first).
- **Platform builds run on native runners.** The governed `platform-build`
  matrix currently builds `ubuntu-24.04` (`x86_64-unknown-linux-gnu`),
  `windows-2022` (`x86_64-pc-windows-msvc`) and `macos-15`
  (`aarch64-apple-darwin`). A cross-compile is an extra compile gate, never a
  substitute for the native build and installed-archive smoke.
- **The root owns publication.** The governed `release` workflow creates the
  component GitHub Release, verifies frozen assets and performs an anonymous
  read-back. The root ecosystem `project-release` then aggregates the accepted
  component releases into one machine-readable `release-manifest.json` with
  `COMPONENT-SHA256SUMS`, `SHA256SUMS`, `SOURCE_MAP.json` and
  `current.json`. Gitee mirrors the same bytes; a mirror never builds or
  overwrites the original.
- **Platform status is declared, not inferred.** `COMPATIBILITY.md` uses the
  `supported` / `build-verified` / `experimental` / `unsupported` /
  `not-applicable` vocabulary. A native build + installed-archive smoke PASS is
  `build-verified`, not full support. The supported release platform for this
  line is Linux x86_64 (glibc 2.39 baseline).

### 1.1 Gate mapping by profile

`tools/ci/release_evidence.py` implements the profile rules; the table records
how platform status maps to each profile.

| Gate | Beta | RC | Stable / LTS |
|---|---|---|---|
| `linux` | PASS | PASS | PASS |
| `windows` | PASS or UNSUPPORTED | UNSUPPORTED (Linux-scope RC) | PASS |
| `macos` | PASS or UNSUPPORTED | UNSUPPORTED (Linux-scope RC) | PASS |
| `strict_vm` | PASS or UNSUPPORTED (declared fail-closed) | PASS, or UNSUPPORTED with maintainer approval and same-SHA fail-closed smoke | PASS (disposable VM, non-root user) |
| `extension` | PASS | PASS | PASS |
| `clean_install` | PASS | PASS | PASS |
| `version_compat` | PASS | PASS | PASS |
| `performance` | PASS or WARN | PASS, or WARN with maintainer approval on a shared fixed node | PASS on a dedicated fixed node |

A missing, skipped, failed or SHA-mismatched gate is `DO_NOT_RELEASE`; never
hand-edit a manifest to PASS. A Beta may scope to Linux and mark
Windows/macOS `UNSUPPORTED`; if a Windows/macOS archive is published, it is
built and smoke-tested natively and declared `build-verified`, never
`supported`. A stable/LTS release requires every gate PASS, including all
declared platforms and the disposable-VM strict PASS. Beta exceptions never
carry over to stable/LTS.

## 2. Candidate gate (same SHA)

Freeze one release candidate SHA first; any later source change creates a new
SHA and requires re-running every gate. On that SHA:

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --release --locked -p marqdo-cli -p marqdo-provider-worker
```

Record `rustc -vV`, `cargo --version`, the candidate SHA and both binary
SHA-256 values. `tools/release/package.py` writes them into `RELEASE_INFO.json`.

Additional same-SHA gates (all CLI-local):

1. **Governed CI**: the root-governed plan PASS for the component, including the
   dependency-direction, engine-boundary and plugin-SDK gates; the public
   projection identity (`SOURCE_MAP.json`) must match the candidate.
2. **Strict policy (profile-scoped)**: either same-SHA `strict-evidence.json`
   from the disposable VM (outcome PASS, non-root uid), or an explicitly tested
   **fail-closed `strict: unsupported`** policy in the release notes. A local
   root/container run is never promoted to a remote claim. Missing VM evidence
   does not block an independent prerelease; it limits the claim to
   `strict: unsupported` and must be declared.
3. **Performance (profile-scoped)**: a correctness-verified `MEASURED` report on
   the fixed node (see `performance.md`) when the profile requires it. A
   shared-node WARN needs explicit maintainer approval plus the
   environment/limits in the release notes; TCG/QEMU and development-container
   timings are `SMOKE`, never release evidence. A Beta may omit the fixed-node
   PASS if it records `UNVERIFIED` and does not claim a performance result.
4. **Documentation facts**: `README`, `CHANGELOG`, `COMPATIBILITY`,
   `docs/STATUS`, this file and the developer guides describe the same product
   version and platform status; `docs_consistency` enforces the snapshot
   version and rejects stale support claims.

**Not CLI release gates** (recorded separately, owned by the consumer/ecosystem
side): external conformance against another repository, View/Knowledge/Prove/
Lint acceptance, root ecosystem aggregation, and any requirement for a prior
approval from a downstream component. They must not be added back as component
release prerequisites.

## 3. Release archive

The archive is standalone and built deterministically from a clean tree at
`SOURCE_SHA`:

```bash
version="$(cargo metadata --no-deps --format-version 1 --offline \
  | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="marqdo-cli"))')"
sha="$(git rev-parse HEAD)"
export MARQDO_BUILD_SOURCE_SHA="$sha"
cargo build --release --locked -p marqdo-cli -p marqdo-provider-worker
python3 tools/release/package.py --version "$version" --source-sha "$sha" \
  --target x86_64-unknown-linux-gnu --standalone
# dist/marqdo-<version>-x86_64-unknown-linux-gnu.tar.gz(+.sha256)
```

`--standalone` is the normal release profile: no stdlib source tree is staged and
`RELEASE_INFO.json.stdlib` is `null`. If a maintainer explicitly wants a bundled
archive, `--stdlib-dir <verified-bundle> --bundle-pin tools/stdlib/bundle-pin.json`
is available, but it is not a release requirement.

Contents: `marqdo` **and** the same-target `marqdo-provider-worker` in the same
directory, `LICENSE-APACHE`, `README.md`, `CHANGELOG.md`, `COMPATIBILITY.md`,
`KNOWN_LIMITATIONS.md` (generated from `docs/developers/release-limits.md`),
`RELEASE_INFO.json`, `SOURCE_SHA`, `spec/`, `docs/developers/`, `examples/`
(with host-built plugin/provider/math-backend artifacts) and `tests/consumers/`.

`RELEASE_INFO.json` records product, product version, `source_sha`, target
triple, toolchain, protocol revisions, binary hashes and `supported_platforms`.
The same-target worker must stay next to the CLI: the provider transport resolves
only that sibling, never `PATH`.

Do not publish an archive with only the CLI, with a mismatched worker target, or
with a checksum that does not match the bytes. The archive must carry the
current `COMPATIBILITY.md`/`KNOWN_LIMITATIONS.md`; a released archive whose
shipped docs name a different product version is a release-record defect.

## 4. Native installed-archive smoke (from the archive only)

Run outside the source tree. The governed plan extracts the archive into a fresh
directory and exercises only the shipped binaries:

```bash
python3 tools/release/smoke.py --archive dist/marqdo-*.tar.gz
```

It verifies the `.sha256`, `RELEASE_INFO.json`/`SOURCE_SHA`, the pinned source
SHA embedded in both binaries, offline `--version`/`--help`, `check`/`run`/`call`,
lock/sync, Analysis and Observation consumers, Tool install/dispatch, plugin
transports, a foreign kernel, Resource Provider v2 through the shipped worker
(positive, unauthorized and missing-helper fail-closed) and strict mode when the
host actually supports it. The bundled stdlib cases run only with an explicitly
supplied, verified Bundle; the standalone profile must fail closed without one
and never fall back to a build-machine source path.

Run this smoke on each native target that is published. The 3.1.0-beta.1
release ran it on `ubuntu-24.04`, `windows-2022` and `macos-15`; the Linux
archive additionally passed an independent cold install on a Linux x86_64 host.
A separate local exercise extracted the rc.7 and beta.1 archives side by side and
ran the same program with each binary (the earlier archive with its bundled
stdlib, the beta.1 archive with the independently released Bundle next to it);
this is an archive-level compatibility check, not an in-place system upgrade.

## 5. Release evidence

Two layers exist and must not be conflated:

1. **Per-archive identity** — `RELEASE_INFO.json`, `SOURCE_SHA`, the per-asset
   `.sha256` and the binary hashes. These bind the bytes to a build and are the
   primary evidence of an independent CLI component release.
2. **Owner/ecosystem acceptance record** — `tools/ci/release_evidence.py`
   produces a SHA-bound manifest for profiles that intentionally include
   environment and external-consumer gates. It is an acceptance record of the
   owner that chooses those gates, **not** a prerequisite of the independent CLI
   component release. Its `extension` gate refers to an external conformance
   fixture and must not be used to make CLI delivery depend on another
   repository.

For a CLI component release, record the CLI-local gates (governed CI, native
build/install smoke, archive identity, docs facts) and the declared platform/
strict/performance statuses. The example below records an **ecosystem/owner
acceptance** run; use it only when that owner's policy requires the extra gates:

```bash
sha="$(git rev-parse HEAD)"
python3 tools/ci/release_evidence.py --profile beta --target-sha "$sha" \
  --gate linux=PASS:$sha:<github-actions-run-url> \
  --gate strict_vm=UNSUPPORTED:$sha:<fail-closed-smoke-log> \
  --gate extension=PASS:$sha:docs/evidence/extension/$sha/manifest.json \
  --gate clean_install=PASS:$sha:<smoke-job-url> \
  --gate version_compat=PASS:$sha:<version-test-log-or-run> \
  --gate windows=UNSUPPORTED:$sha:<linux-scope-beta-support-matrix> \
  --gate macos=UNSUPPORTED:$sha:<linux-scope-beta-support-matrix> \
  --out "docs/evidence/ci/$sha/manifest.json"

# Optional for Beta: add `--gate performance=WARN:$sha:<approved-shared-node-evidence>`
# only with the maintainer approval recorded in the release notes.
# A platform published as `build-verified` cites its native build + smoke jobs
# in the release notes; it is not turned into a `windows=PASS` / `macos=PASS`
# full-gate claim by that publication.
```

`BETA_RELEASE_CANDIDATE` / `RC_RELEASE_CANDIDATE` / `RELEASE_CANDIDATE` is the
recorded decision of that owner; `DO_NOT_RELEASE` only blocks that owner's
publication, not the independent CLI component release. For the ecosystem Beta
release path, the root-governed release run and the aggregated
`release-manifest.json` are the publication facts; both record tag, source SHA,
asset name, size and SHA-256, and the root manifest is accompanied by
`COMPONENT-SHA256SUMS` and `SHA256SUMS`.

If the fixture repository's reference projects declare a `project.marqdo` range
that does not accept the tested prerelease core, that is a consumer-side fixture
update; it must not be turned into a CLI release blocker.

### 5.1 Environment identity binding

Release builds must embed the release commit in both binaries:

```bash
export MARQDO_BUILD_SOURCE_SHA="$(git rev-parse HEAD)"
cargo build --release --locked -p marqdo-cli -p marqdo-provider-worker
```

`tools/release/package.py` runs the staged `marqdo inspect --environment --json`
and refuses to stage an archive unless `producer.source.sha` and
`worker.source_sha` equal `--source-sha` (and, when a Bundle is staged, that the
adjacent Bundle reports `status: verified` with the archived `tree_digest`).
`tools/release/smoke.py` re-runs the same check from the extracted archive, so a
release asset cannot claim a source commit it was not built from. The report is
specified by [`../spec/environment.md`](../spec/environment.md); it never prints
credentials, Analysis content or absolute host paths.

## 6. Publication (owner approval required)

Only after all gates above are green on the frozen SHA and the maintainer has
signed off:

1. Dispatch the governed component `release` workflow at the exact public
   candidate commit with the version and, if applicable, the approved Bundle
   URL/SHA-256. The workflow refuses to move an existing tag, freezes assets,
   publishes the GitHub prerelease and performs an anonymous read-back.
2. Run/verify the root `project-release` aggregation. The root release records
   the same asset names, sizes and SHA-256 for every component; a mismatch stops
   the release.
3. Verify the Gitee mirror serves the same bytes for each component asset; a
   mirror failure is availability, not a change of the accepted identity.
4. Publish the release notes stating: prerelease status, tag/source SHA,
   platform scope and status, the language/contract changes with migration
   guidance, the strict policy, the performance result and any approved
   exception, independently versioned protocols and Bundle version, the
   checksum-integrity-not-signature caveat, and the known-limitations file.
5. After publication, verify the public tag, the asset set and the root
   `current.json`/`release-manifest.json` again. A post-release docs commit may
   update `docs/STATUS.md` and evidence with the tagged SHA; the published
   assets stay immutable.

Do not force-push, do not tag a red candidate, and do not upload a platform
archive unless that platform's native build and smoke actually passed.

## 7. Rollback

- Missing or mismatched gate discovered after tagging: record the withdrawal in
  an issue, retain the published tag/assets for traceability, and ship a
  corrected prerelease with a new tag.
- Platform regression: change that platform's status in `COMPATIBILITY.md`,
  `release-limits.md` and the release notes, stop publishing its archive, fix
  and re-run the native gate.
- Security regression: set strict back to fail-closed/unsupported, publish a
  security note, and do not claim isolation until fresh same-SHA evidence
  exists.
- Performance regression: keep the previous fixed-node baseline, record the new
  WARN/FAIL truthfully, and do not substitute another machine.
- Installation rollback: reinstall the previous published archive and verify
  `--version`, `check`/`run`/`call` and the Bundle digest. The 3.1.0-beta.1
  cycle extracted the rc.7 and beta.1 archives side by side on Linux and ran the
  same program with each; that is an archive-level compatibility check, not an
  in-place system upgrade.

## 8. Extension-ecosystem acceptance (consumer/ecosystem side, not a CLI release gate)

External conformance proves that an unchanged CLI binary accepts independent
`.mq.md` packages, plugins, foreign kernels, resource providers and CLI tools,
and that the negative paths fail closed. It is valuable evidence, but it lives
on the **consumer/ecosystem side**: it consumes a published or frozen CLI
candidate, the fixture repository and the consumers are separately owned, and
the fixture projects may legitimately declare their own `project.marqdo`
ranges. It therefore **must not** be a prerequisite for the CLI component
release — that would make the CLI wait for the entities that wait for the CLI.

For an ecosystem acceptance run, use `tools/ci/verify_extension_contracts.py`
with an explicit source checkout of the tested component SHA, the published or
frozen CLI binary and a pinned fixture SHA; record the result in the consumer's
evidence. A fixture/project range mismatch (for example a pinned fixture that
still declares `>=3.0.0-beta.1,<4.0.0` while testing `3.1.0-beta.1`) is a
consumer-side fixture update, not a CLI release blocker. See
`evidence/extension/README.md`.

## 9. Stable / LTS releases

The Beta exceptions in §1.1 do **not** apply to a stable or LTS release. A
stable/LTS release requires every committed feature on every declared platform
to have same-SHA security, compatibility and performance evidence, a
disposable-VM strict PASS, a dedicated fixed-node performance PASS, a public
change/migration policy and a real user-feedback cycle. Until then the product
stays a prerelease; do not describe a Beta as stable.
