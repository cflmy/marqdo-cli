# ADR-0080 — Run-scoped Foreign kernel tasks for concurrent migration batches

Status: **Proposed** (2026-12-15, revised 2026-12-15). Not accepted. This
proposal does not change `spec/foreign.md`, the builtin list, the Host operation
list, the capability report or any installed candidate until architecture
review accepts it.

Relates to [ADR-0044](0044-process-resource-operation.md),
[ADR-0063](0063-foreign-kernel-transition-fa.md),
[ADR-0066](0066-structured-tasks-v1.md),
[ADR-0077](0077-versionless-public-protocol.md) and
[ADR-0078](0078-bounded-process-supervision-and-tasks.md).

## Context

### Old behavior and current blocking surfaces

Marqdo 2.9 `run_many` and `call_many` ran multiple Foreign invocations with a
bounded worker count: default 4, `0` meant `min(items, 8)`, positive values
were capped at 32. `run_many` returned every item in input order, including
process failures and error records. `call_many` waited for all workers and then
reported every failed input index. The old implementation is
`v2.9.1:src/host/foreign.rs::run_prepared`, `run_many` and `call_many`; the
observable cases are in `v2.9.1:tests/gold.rs` and
`v2.9.1:tests/lib/foreign-{call,invoke,json,env-timeout}.mq.md`.

The current 3.x error behavior is narrower than “a process failure aborts the
caller”:

| Surface | non-zero process exit | kernel timeout | protocol/output failure | infrastructure |
|---|---|---|---|---|
| `foreign.run` document builtin | returned as a result map (`status:"failed"`, real `exit_code`, `stderr`) | returned as a result map (`status:"timed_out"`, `exit_code:None`) | output-limit is `resource.exhausted`; no typed protocol check | `kernel.unavailable`, `host.error`, integrity and spawn failures are fatal |
| `foreign.call` library | `Ok(RunResult)` with `status:Failed`, real `exit_code` and `stderr`; no value | `Err(ForeignError::Timeout { seconds })` | `Err(Protocol { message })` or `Err(OutputTooLarge { limit })` | `Err(KernelUnavailable/Spawn/Io/Integrity/EnvironmentIntegrity)` |
| `foreign.call` document builtin | fatal `foreign.failure` with real status/exit/stderr in the message | fatal `resource.exhausted` | protocol → fatal `foreign.failure`; output limit → fatal `resource.exhausted` | fatal `kernel.unavailable`/`host.error`/integrity diagnostics |

Thus raw failed and timed-out processes are observable values, while the typed
document path cannot continue after a failed item. `.mq.md` has no exception
catching, so a sequential package loop cannot collect later typed values or all
failing indices. It also has no primitive to overlap two one-shot kernels.
`extensions/foreign` already exposes `批量运行` (serial raw run, all process
statuses collected) and `逐项调用` (serial typed calls, first failure stops).
`tests/workloads/typed-batch-failure.mq.md` proves later items do not run;
`tests/workloads/many-limitation.mq.md` uses two marker-synchronized kernels to
prove serial execution. Neither is a concurrency or all-items-settled
equivalent.

The existing `foreign.call` library error variants also hide useful facts:
`Timeout` carries only seconds, `Protocol` only a message, `OutputTooLarge` only
a limit, and `KernelUnavailable` only language/hint. The host has already
captured raw stdout/stderr/status, but the library error type does not expose
it. A future task result must retain those available fields rather than forcing
a second execution or a second decoder. `concurrent_batch_feasibility.rs`
verifies the available values and these gaps.

### Existing mechanisms reviewed

* `process.spawn` and its handles (ADR-0078) are the right mechanism for
  independent programs, including engineering-tool batches. They do not select
  a Code resource, consult `KernelRegistry`, apply provider integrity/environment
  checks or decode typed Foreign values. Using them for a Foreign kernel would
  duplicate the Wire envelope, registry, supervised program-file lifecycle and
  typed decoder in the extension or a user script, which is forbidden.
* `.mq.md` functions cannot run concurrently or catch fatal host errors. The
  package can serialize calls and collect raw failed/timeout maps, but cannot
  produce concurrent typed results or all typed failure indices.
* ADR-0066 is the general interpreter-task proposal, but remains Proposed and
  much broader. It could later become the preferred vehicle; it does not yet
  provide the Foreign outcome fields required here.
* Adding a host `foreign.batch` convenience operation was considered and
  deferred: it would move ordering/failure aggregation policy into the host and
  duplicate the task-handle model already accepted for processes.

## Domain use-case evidence

Root `docs/ARCHITECTURE.md` lines 154 and 167, and
[ADR-0064](0064-stable-core-extension-boundary.md), require a new
builtin/HostOp ADR to show why existing mechanisms are insufficient, a minimal
reproduction, three unrelated domain use cases that need the same primitive,
replacement and positive/negative evidence, and either a working composition
example or an explanation why existing interfaces cannot express one. The
"至少三个领域真实复用" requirement in `ARCHITECTURE.md` lines 152 and 166 is the
separate **Stdlib** admission rule; this ADR does not turn it into a new
"three adopting or committed domains" gate for a core builtin. Adoption facts
are still recorded honestly and are not fabricated.

Repository search found **one actual consumer** and three **proposed** domain
use cases. No active component outside `extensions/foreign` currently calls
Foreign kernels or has committed to these scenarios.

| Use case | Status | Input / output and positive/negative evidence |
|---|---|---|
| `extensions/foreign` migration package | Actual consumer | Old `run_many`/`call_many` callers need bounded concurrency, input order, all-items settled and failure indices. `tests/workloads/typed-batch-failure.mq.md` proves the current first-failure stop; `many-limitation.mq.md` proves serial execution. Positive/negative old behavior is frozen in `v2.9.1:tests/lib/foreign-{call,json,invoke}.mq.md`. |
| Data/ETL order partitions | Proposed; no active adopter | `proposed_domain_scenarios.rs::data_partition_summary_proposed_scenario` feeds typed order partitions, computes validated count and net total per partition, and makes one invalid order a per-item failure while other partitions succeed. |
| Document analysis | Proposed; no active adopter | `proposed_domain_scenarios.rs::document_metrics_proposed_scenario` runs over fixed embedded Markdown fixtures, ignores fenced code when counting headings and links, returns typed `{lines, headings, links}`, and has one wrong-type document failure. |
| Numeric parameter sweep | Proposed; no active adopter | `proposed_domain_scenarios.rs::parameter_sweep_proposed_scenario` evaluates several fixed principal/rate/year scenarios with integer compound-interest arithmetic, returns typed final/interest totals, and has one invalid scenario failure. |

Why the same restricted primitive is needed: every row needs a Code resource
resolved through the explicit KernelRegistry, the existing Foreign Wire codec,
provider integrity/environment checks and a typed per-item outcome. The
extension package can orchestrate only if the host exposes a bounded,
run-scoped task outcome; it cannot catch a fatal builtin error or overlap two
blocking calls.

For each proposed row, single-call execution cannot process the other items
after a fatal typed failure; a sequential loop can return order and raw
process statuses but cannot overlap work or continue after a fatal typed item;
`process.*` would require re-creating the Foreign Wire envelope, provider
resolution, integrity checks and typed decoding in a generated script or the
package (forbidden duplication and a weaker authorization boundary). No
existing `resource.request` operation accepts a Code resource or exposes
Foreign kernel results. ADR-0066's general interpreter tasks are not
implemented and do not by themselves provide the Foreign-specific typed
outcome. These are the reasons existing interfaces cannot express the
composition; there is no working public composition until an accepted ADR and
implementation exist.

The three proposed tests use the real `marqdo-foreign` library, real Python
kernels and test-only Rust threads. They verify concrete inputs, typed outputs,
ordering and per-item failures, but are **not adoption evidence** and do not by
themselves prove end-to-end performance value. Whether these three unrelated
use cases are sufficient evidence is an architecture-review judgment; if review
finds the scenarios too small or too close to concurrency demonstrations, it
should require stronger adopter or measured workload evidence instead of
accepting them automatically. A simple sum or square alone was treated as
insufficient and replaced by the richer fixtures above. The fixtures are
embedded in the test file; the crate's tests pass in a standalone CLI clone
with no parent or sibling checkouts.

An engineering CLI batch (Cargo, linters, `gh`, FFmpeg) is deliberately not
listed as a reason: `process.*` already serves it under ADR-0078, so it does not
justify a Foreign-specific builtin.

## Test-level feasibility and existing-contract fix

`cli/crates/marqdo-foreign/tests/concurrent_batch_feasibility.rs` is a test-only
probe, not a production interface. Using ordinary Rust threads and the existing
one-shot API plus `KernelRegistry`, it verifies:

* two bidirectional-marker Python kernels really overlap; the fast kernel
  deliberately completes first while results are joined in input order;
* per-item success, process failure, protocol failure, timeout, output limit
  and missing-kernel outcomes retain the available fields and expose the
  current error-variant gaps listed above;
* raw `run` keeps failed and timed-out processes as values.

The same probe found existing-contract defects. `SpawnedProcess` enforced its
wall-clock deadline and `Fail` overflow only when a caller polled it; a task not
polled, or polled only after another task's long wait, could outlive its budget.
A bounded background watchdog now enforces deadline and fail-closed overflow
independently of polling. Further deterministic tests exposed that
`is_running()` stayed true after a Fail-overflow wait returned
`OutputTooLarge`, and that overflow discovered while the readers were being
joined during collection could be cached as a normal terminal. `poll()` now
gives Fail-overflow precedence, rechecks overflow after collection, never
caches that terminal, and `is_running()` treats a failed-overflow task as
stopped after reaping; repeated waits still return `OutputTooLarge`. Coverage
includes unpolled deadline/overflow, waiting for another task first, overflow
during collection, repeated wait, cancel-vs-natural-exit, natural terminal
preservation and watchdog stop on drop; Truncate behavior remains covered by
the existing supervisor tests. Existing foreign, process-task and CLI
controlled-effect suites pass. These are internal fixes of the current
contract, not part of the proposed public task API.

## Proposal

Add a minimal run-scoped task surface for existing Foreign kernels, reusing the
one bounded `marqdo_foreign` supervisor, the existing KernelRegistry, the opaque
run-scoped Resource handle table and the existing Wire codec. No Foreign
execution engine, scheduler thread pool, wire version or batch policy is added.

### 1. Proposed builtins

Names and exact result envelopes remain review points. If accepted they become
additive builtins and corresponding Host operations; existing `foreign.run` and
`foreign.call` are unchanged.

```text
foreign.spawn(ref, input, {mode: "run"|"call"})
    -> {ok:true, value:Resource}
     | {ok:false, code, message [, details]}

foreign.wait(task)
    -> mode-specific outcome (below)

foreign.cancel(task)
    -> {ok:true, value:{canceled:Bool}}

foreign.close(task)
    -> {ok:true, value:None}
```

`foreign.spawn` validates the Code resource, mode, input and provider before
starting a child. Wrong argument types/shapes are pre-execution diagnostics.
The extension's task-list validation remains `foreign.invalid_task` with an
index and must run before any spawn. A missing provider, provider/environment
integrity failure, spawn failure, I/O failure, or task-capacity failure returns
a recoverable `{ok:false, code, message, details}` at the item's position and
mints no handle/child. Other items may still proceed. A runtime permission
denial is different: it is a fatal `permission.denied` for the run, aborts
further spawns, and run teardown cancels/reaps every already-started task. It is
not available to the extension as a per-item success/failure value.

The `mode` is fixed for the task lifetime:

* `run` mode captures raw stdout/stderr as `foreign.run` does. `wait` returns
  `{ok:true, value:{status, stdout, stderr, exit_code, duration_ms, value:None}}`
  for success, non-zero exit, signal and timeout. Output-limit exhaustion is
  not a terminal process/failure value: it is recoverable
  `{ok:false, code:"resource.exhausted", details:{kind:"output_limit", limit}}`,
  with partial output discarded as today. Cancellation is `status:"canceled"`
  with `exit_code:None`.
* `call` mode decodes exactly one typed value. `wait` returns
  `{ok:true, value:<typed Value>}` on success, or a recoverable
  `{ok:false, code, message, details}` with the already-captured facts where
  available:
  * process failure → `code:"foreign.failure"`, `details.kind:"process"`,
    with status, real exit code, stderr and duration;
  * timeout → `code:"resource.exhausted"`, `details.kind:"timeout"`, with
    timeout/captured stderr/duration where available;
  * output-limit → `code:"resource.exhausted"`, `details.kind:"output_limit"`,
    with limit and captured stderr where available;
  * protocol failure → `code:"foreign.failure"`, `details.kind:"protocol"`,
    with parser cause, status/exit/stderr/duration where available;
  * cancellation → `code:"foreign.canceled"`, `details.kind:"canceled"`.
  Protocol validation uses the existing codec and HostHandle rejection; no
  second decoder is added.

`foreign.wait` blocks until the task reaches a terminal state, bounded by the
existing per-kernel timeout (10 seconds by default). It returns in the order the
caller waits, never reorders handles. Repeated `wait` on a terminal, unclosed
handle returns the same cached outcome without re-execution. After `close`, the
handle is closed and wait/cancel/close use the existing closed-handle diagnostic.
No batch ordering or concurrency policy is added to the host; the `.mq.md`
package owns spawning up to its chosen bound and mapping handles back to input
indices.

`foreign.cancel` is idempotent. If the child already exited before the cancel,
it returns `{canceled:false}` and preserves the real terminal result; if cancel
wins it kills/reaps and subsequent wait reports the canceled outcome. There is
no fabricated exit code. `foreign.close` cancels a live task, reaps it and
releases the handle. A second close is not idempotent success; it reports the
existing `resource.closed` handle error. If a later spawn fails after earlier
tasks started, those earlier tasks remain live handles that must be waited or
closed; returning from the function or ending the run tears down and reaps all
live tasks. No failed spawn leaks a handle.

### 2. Authorization, handles and budgets

* Project mode only, with the existing `--allow-foreign` grant checked once at
  spawn for each task. `pure` and `strict` reject it before execution. No
  per-language or per-provider grant is added, and a manifest or project
  declaration still grants nothing.
* Handles are the existing opaque run-scoped `Resource` type, minted only by
  the host and not constructible from integers, text, wire data or snapshots.
  The handle table diagnoses non-handles, wrong-kind handles, stale/cross-run
  handles and closed handles with its existing categories (`runtime.type`,
  `runtime.resource`, `resource.unsupported`, `resource.closed`); they are not
  recoverable per-item results.
* The run-wide task budget stays **8** live handles, counted across process
  tasks and Foreign tasks so the two families cannot multiply the bound.
  Waiting for a terminal state does not release the slot; only close does.
  Spawn beyond the bound returns recoverable `foreign.too_many_tasks` for
  Foreign or `process.too_many_tasks` for process before the child starts.
  Existing process-only runs keep their current 8-handle limit. This shared
  accounting is a deliberate new rule for runs mixing both families.
* Each task keeps the existing Foreign host budgets: default 10 second
  wall-clock timeout and 1 MiB combined captured output. No per-task budget
  override is proposed in this minimal slice. Concurrency above 8, including the
  old cap of 32, is not restored without separate review.
* Deadline and fail-closed output enforcement must not depend on the caller
  polling that task. The shared supervisor watchdog must enforce them even when
  another task is being waited or the document exits early. Run teardown cancels,
  kills and reaps every live Foreign task using the same supervisor and
  process-group rules as ADR-0078.
* No new observation protocol or event kind is introduced. Existing diagnostic
  and effect-observation mechanisms remain authoritative. If implementation
  needs a machine-readable availability declaration, it must follow ADR-0077:
  no protocol version, no `schema_version`/`api_revision`/`generation`, and no
  runtime version probing. The proposed named feature under the existing
  analysis protocol is `marqdo.analysis.foreign_task_builtins`; a consumer
  requiring it rejects before execution when absent. The static analyzer also
  rejects the unknown builtin names on older CLIs (`symbol.unknown`) before any
  child starts. The extension package must declare its product dependency and
  must not silently fall back to a serial approximation.

### 3. Diagnostics and missing-capability behavior

* Structural task-list errors stay in the extension (`foreign.invalid_task`,
  with `index`). Host argument/type errors remain ordinary pre-execution
  diagnostics.
* Per-item process, protocol, timeout/output and infrastructure failures remain
  distinguishable through the fields above. A failed item never becomes
  `value:None` or success. Later items are not suppressed by a per-item failure.
* The capability is additive. It adds no protocol version, no `schema_version`
  and no second parser. On a CLI that does not provide these builtins, analysis
  fails before any child starts (`symbol.unknown`); the extension must not
  silently fall back to a serial approximation or probe a version. A package
  using the new entry points must publish separately against a compatible
  product dependency.
* No API is added to `resource.request`; Foreign remains a Code-bearing builtin
  boundary. If review prefers the general ADR-0066 task model, this proposal can
  be withdrawn in favor of its acceptance and implementation, but the
  all-items-settled behavior still needs an explicit acceptance case.

## Acceptance before implementation

1. Reproduce the old `run_many`/`call_many` behavior from the frozen 2.9.1
   fixtures and compare with the current `typed-batch-failure.mq.md`,
   `many-limitation.mq.md` and the test-only feasibility probes:
   `cargo test --locked -p marqdo-foreign --lib --test
   concurrent_batch_feasibility --test proposed_domain_scenarios`.
2. Confirm the ADR-0064 / ARCHITECTURE evidence: three unrelated use cases that
   need the same primitive, minimal reproduction, explanation of why existing
   interfaces cannot express it, and positive/negative evidence. Record actual
   versus proposed status and do not invent an adoption threshold. If review
   judges the proposed scenarios insufficient, require stronger adopter or
   measured-workload evidence rather than accepting a concurrency demo alone.
3. With the current 3.1.1 baseline consumers unchanged, add CLI tests for:
   concurrent marker-synchronized kernels proving real overlap; input-order
   waits after deliberately reversed completion; bounded 8 handles shared across
   process and Foreign tasks; all later items completing after an early failure;
   failing-index and exit/stderr/duration reporting; process/protocol/timeout/
   output/infrastructure distinctions; fatal permission denial and cleanup;
   reject forged/cross-run/closed handles; duplicate wait and close rules;
   cancel-vs-natural-exit race; `is_running` and repeated wait after
   Fail-overflow; overflow discovered during reader collection; no handle leak
   after partial spawn failure; background deadline/overflow enforcement;
   watchdog stop on drop; Truncate non-regression; cancellation/reap and
   run-teardown cleanup.
4. Verify the extension package can implement both raw collect-all and typed
   collect-all on the new handles without copying Wire, a registry, a scheduler
   or a decoder, and add the real consumer tests separately.
5. Verify the missing-capability behavior on `3.1.1-beta.3` and
   `3.1.1-beta.4`: the proposed builtin fixture
   `extensions/foreign/tests/blocked/proposed-foreign-spawn.mq.md` must fail
   statically with `symbol.unknown` and leave no execution marker; existing
   serial package behavior must remain unchanged.
6. Record the release boundary: the old beta.3/beta.4 binaries reject the new
   builtins statically; unrelated components need no change, and no existing
   successful 3.x consumer changes behavior.

## Alternatives considered

* **Serial extension loop.** Rejected: it cannot overlap work, cannot continue
  after a fatal typed failure and cannot report all failure indices.
* **Host `foreign.batch` convenience operation.** Deferred: it would move batch
  ordering and failure aggregation policy into the host and duplicate the
  task-handle pattern already accepted for processes.
* **Nested CLI invocation or extension-side wire decoding.** Rejected: it
  bypasses authorization, duplicates the Wire/registry/supervisor and would
  make a new execution surface.
* **General interpreter tasks only (ADR-0066).** Not sufficient yet: ADR-0066
  is broad and unimplemented. It may become the preferred vehicle, but the
  Foreign consumer's acceptance cases above are still required.
* **Process tasks for Foreign kernels.** Rejected: independent-program tasks
  do not carry Code, registry, integrity or typed Wire semantics; using them
  would duplicate the Foreign boundary.
