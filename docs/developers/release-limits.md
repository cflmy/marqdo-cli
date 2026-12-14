# Marqdo 3.1.1-beta.4 — known limitations

This file ships in the release archive as `KNOWN_LIMITATIONS.md`. It is part of
the release record: it defines the platform and feature scope for this Beta.
Items marked **unsupported** must fail closed, not be silently emulated.

Status vocabulary: **supported** (native build/smoke and release support scope),
**build-verified** (native build and installed-archive smoke passed, no product
support claim), **experimental** (disposable artifact, no verification claim),
**unsupported** (deliberately not claimed, fail closed), **not-applicable** (no
artifact for that target).

## Platform support

| Platform | Target triple | Scope | Notes |
|---|---|---|---|
| Linux x86_64 (glibc 2.39 baseline) | `x86_64-unknown-linux-gnu` | **supported** | The archived `marqdo` and `marqdo-provider-worker` binaries are built and installed-archive-smoke-tested on a native runner; this is the supported release platform. |
| Windows x86_64 | `x86_64-pc-windows-msvc` | **build-verified** | Published assets require native build and installed-archive smoke on `windows-2022`. No product support claim; the plugin/provider C ABI, provider worker and Windows Worker ABI remain **unsupported** and fail closed. |
| macOS arm64 | `aarch64-apple-darwin` | **build-verified** | Published assets require native build and installed-archive smoke on `macos-15`. The macOS provider worker transport, native plugin ABI and product support are **not claimed**. |
| macOS x86_64 | — | **not-applicable** | Not built; no release artifact. |
| Linux aarch64 | — | **not-applicable** | Not built; source may build. |

The three native archives carry the same public source SHA and per-asset
`.sha256`; the ecosystem release records the same digests. A native
build/smoke PASS is not a full support claim.

`pure` and `project` are **language execution modes**, not OS sandboxes.
`project` may access resources only through explicit grants, but it runs as the
user and is not a security boundary against hostile code.

## `strict` isolation

`strict` is Linux-only and probe-gated. A stable/LTS release requires
same-SHA G3 evidence from a non-root disposable VM. A release candidate may
record `strict: unsupported` when the packaged archive proves that strict mode
fails closed on the distribution test environment and the maintainer approves
the RC exception; it must not claim an isolation PASS. The CLI fails closed
whenever the runtime probe is unavailable.

Even when available:

* strict L1 covers the interpreter, console and read-only bundled stdlib;
* strict L2 (Worker/Foreign/Provider inside strict) is **unsupported** and every
  such flag is refused with exit 2;
* rlimits are used for resource limits, not cgroup-v2 accounting;
* the network is denied with a network namespace, not a seccomp allowlist;
* a PASS is evidence for isolation correctness, never for performance.

## Extensions

* **Callable plugin ABI v1**: native and worker transports exist. Native loads
  into the host process and requires the explicit unsafe
  `--trust-native-plugin`; a C ABI is not a sandbox. Worker is crash isolation
  with handshake/call timeouts, not an OS sandbox. Wasm, hot unload and a full
  worker capability broker are unsupported. Windows C ABI is not claimed.
* **Resource Provider v2**: Linux x86_64 worker transport only. The
  `marqdo-provider-worker` helper must be next to the `marqdo` executable;
  missing/renamed helpers fail closed (`ext.worker_unavailable`) and PATH is
  never consulted. A provider is not a sandbox.
* **Foreign kernels**: any language can be registered with `kernel.json`, but
  the kernel process is a normal child process; it is not sandboxed, and the
  host must refuse unauthorized, digest-mismatched, timed-out or
  wire-incompatible kernels.
* **CLI tools**: a tool is an ordinary user-authorized executable and does
  **not** inherit `pure`/`project`/`strict` guarantees from the documents it
  reads. `MARQDO_BIN` is the only helper the CLI
  injects; version negotiation was removed.
* **Extension selection** (`marqdo.yaml.extensions`, lock v4) is never
  authorization. `--allow-plugin`, `--allow-provider` and `--allow-foreign`
  are still required.

## Compatibility and versioning

* `3.1.1-beta.2` is a public **Beta** (`prerelease`). The changelog lists changes from the previous tag.
* The product version is independent of protocol versions: Analysis,
  Observation, CLI Tool, Plugin ABI v1, Foreign wire v1, Provider manifest v2
  and lock v4 keep their own identifiers.
* The stdlib Bundle is an independent release with its own package version
  (`marqdo-stdlib` `3.1.1-beta.1` for this cycle); it is installed next to the
  CLI or supplied with `MARQDO_STDLIB_DIR`. A plugin `.mq.md` package version
  such as `0.1.0` is also independent.
* `project.marqdo` in `marqdo.yaml` is enforced in this release. SemVer
  prerelease rules apply: `>=3.0.0,<4.0.0` does **not** accept a prerelease core. Packages and Tools can use a prerelease range such as
  `>=3.1.1-beta.2,<4.0.0`.
* Old `cflmy/marqdo` source syntax, package format and plugin ABI v2 are not
  compatible. There is no `--legacy` or downgrade path; migration is a separate
  documented workflow.

## Artifact integrity

Archives are accompanied by SHA256 checksums and `RELEASE_INFO.json`
(`source_sha`, target triple, toolchain, binary hashes). Checksums prove content
integrity only; they are **not** a publisher signature. A digest obtained from
an untrusted Git URL does not make the code trustworthy.

## Observation

* Implemented: live stdout/stderr chunks, lifecycle/terminal events, call
  instance ids, branch/loop/effect events, explicit bounded value observation.
* Not implemented: memory region/budget metadata (OBS-06/P2), raw memory
  content, breakpoints/stepping/time travel, and a bidirectional debug
  protocol. Do not infer a debugger from this protocol.
* `--mode strict` rejects `--output jsonl` and `--observation-file` before
  launch; there is no silent fallback to `project`.
* The live lane is tested on Linux x86_64; macOS/Windows are unverified for
  this option for this candidate.
* In-process native plugins are rejected with an active machine destination
  (`ext.observation_unsupported_native_plugin`) because they share the process
  and can write the protocol fd directly; worker plugins remain usable.
* Observation lowers confidentiality when values are explicitly enabled. Text
  needs a second opt-in; View/agents must not enable these flags by default.

## Deliberately deferred

strict L2, Wasm plugins, macOS/Windows provider worker, automatic uv/npm
environment creation, a distributed package registry, JIT execution, built-in
Knowledge/Proof/View commands, a mature async/concurrency model, and platform
installers. The planned direction is external Tool repositories consuming the
public protocols, not new core commands.

## Beta migration

The former core `math.*` calls fail static validation with `symbol.unknown`.
Use a pure `.mq.md` library or an explicitly selected ABI backend. See
[the math library migration](libraries.md).
Task/Channel and Resource Control are outside this RC's protocol scope.
