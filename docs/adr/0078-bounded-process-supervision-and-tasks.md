# ADR-0078 — Bounded process supervision and run-scoped process tasks

Status: Accepted (2026-12-09). Relates to
[ADR-0044](0044-process-resource-operation.md),
[ADR-0062](0062-resource-operation-ownership-and-core-kinds.md),
[ADR-0063](0063-foreign-kernel-transition-fa.md),
[ADR-0066](0066-structured-tasks-v1.md) and
[ADR-0076](0076-actionable-diagnostic-contract.md).
Owner: architecture review. Authority for issue
[marqdo#168](https://github.com/cflmy/marqdo/issues).

## Context

`resource.request("process.run", [program, args])` is the one explicitly
granted OS-process primitive (ADR-0044), and `std:process` is its `.mq.md`
facade. It runs an exact program with a fixed 5 s deadline, a 1 MiB
stdout/stderr cap and a 1 MiB post-collection check. That is not enough for the
documented engineering use cases (Git, Cargo, GitHub CLI, FFmpeg, release
workflows):

* stdout and stderr are collected only after `wait_with_output`; a child that
  fills a pipe before exiting can deadlock;
* the output cap is checked after unbounded collection, so it is not a real
  resource budget;
* the deadline is not configurable, so any task longer than 5 s cannot be run
  from a `.mq.md` document at all;
* a timeout is reported as `process.timeout` without a terminal identity,
  duration, signal or truncation facts;
* there is no way to start a long task, observe it, cancel it and reap its
  process tree.

The Foreign kernel supervisor in `crates/marqdo-foreign` already implements the
required mechanism: concurrent bounded pipe readers, a non-blocking stdin
writer, a monotonic deadline, process-group termination on Unix and
process-group reaping. The CLI must not grow a second supervisor.

At the same time ADR-0066 (interpreter-level structured tasks) is still
**Proposed**. This ADR does not implement interpreter tasks, a general task
scheduler, a second IPC protocol or a second observation protocol. It adds one
OS-process lifecycle primitive with explicit run-scoped handles.

## Decision

### 1. One bounded supervisor

`marqdo-foreign` exposes one public supervisor module used by both foreign
kernels and `process.*`:

```rust
pub struct ProcessSpec {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
    pub env: Vec<(OsString, OsString)>,
    pub stdin: Option<Vec<u8>>,
    pub timeout: Duration,
    pub output_limit: usize,
}
pub enum Termination { Exited(i32), Signaled(i32), TimedOut }
pub struct ProcessOutput {
    pub termination: Termination,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    pub duration: Duration,
}
```

Guarantees:

* the child is started by direct `argv`; there is no shell, no glob and no
  string interpolation;
* stdout/stderr are drained concurrently **from spawn**, never after exit;
* the combined output budget is enforced while reading; overflow truncates the
  affected stream and sets its `*_truncated` flag (foreign kernels keep their
  existing fail-closed `OutputTooLarge` policy through a separate policy flag);
* stdin is written on its own thread and closed at the end, so a child that
  ignores stdin cannot deadlock the host;
* the deadline uses a monotonic clock and kills the child **and its process
  group** on Unix; on Windows the direct child is killed and a best-effort
  `taskkill /T` covers descendants (documented as best effort, not a sandbox);
* the child environment is cleared. Foreign kernels keep exactly `PATH`; process
  tasks keep exactly `PATH` plus explicitly granted names (see §3). On Windows
  `SYSTEMROOT`/`WINDIR` are additionally preserved for process creation;
* the result preserves the real terminal state: exit code, terminating signal,
  timeout, duration and per-stream truncation. A non-zero exit is a completed
  process, not a transport failure.

Foreign kernel `run`/`call` keep their current observable semantics
(`RunStatus`, typed wire, `ForeignError` mapping); only the shared internals
change.

### 2. `process.run` surface

```text
resource.request("process.run", [program, args])
resource.request("process.run", [program, args, options])
```

`program: Text`, `args: List<Text>`, `options: Map` with a closed key set:

| Key | Type | Default | Rule |
|---|---|---|---|
| `timeout_ms` | Int | 5000 | `1..=600000` (10 min host cap) |
| `output_limit` | Int | 1048576 | `1024..=16777216`, combined stdout+stderr |
| `cwd` | Text | project root | project-relative existing directory inside the root |
| `stdin` | Text | closed | UTF-8 bytes, at most 1 MiB |
| `env_names` | List<Text> | `[]` | at most 32 exact names, each requires `--allow-env NAME` |

Unknown keys, wrong types and out-of-range values are recoverable
`process.invalid_option` before any child is started. `cwd` escapes are
`process.invalid_cwd`; an oversized stdin is `process.stdin_too_large`; an
ungranted environment name is fatal `permission.denied` with the existing
`--allow-env` guidance; a granted but absent name is recoverable
`process.env_missing`.

Successful and completed-process results (including non-zero exits and
timeouts):

```text
{ok:true, value:{
  exit_code: Int|None,          // None on signal or timeout
  signal: Int|None,             // Unix signal number, None otherwise
  termination: "exited"|"signaled"|"timed_out",
  timed_out: Bool,
  duration_ms: Int,
  stdout: Text,
  stderr: Text,
  stdout_truncated: Bool,
  stderr_truncated: Bool
}}
```

`stdout`/`stderr` must be valid UTF-8. Binary or non-UTF-8 output is
recoverable `process.output_not_unicode` and no bytes are silently replaced;
the message tells the caller to redirect the tool's own output to a file and
read it as a project file. A non-zero exit and a timeout are **values**, not
`{ok:false}`; callers branch on `termination`/`exit_code`.

Recoverable `{ok:false, code, message}` codes: `process.not_found`,
`process.permission_denied`, `process.spawn_failed`, `process.invalid_option`,
`process.invalid_cwd`, `process.stdin_too_large`, `process.env_missing`,
`process.output_not_unicode`, `process.too_many_tasks`, `process.wait_timeout`.
Codes are stable; messages carry the provable cause and the next real check.

The 5 s default and the grant model are unchanged. The host cap is not a
security boundary: the child still runs with the CLI user's OS privileges and
is not an OS sandbox.

### 3. Run-scoped process tasks

New project-mode operations, all requiring the same exact
`--allow-process PROGRAM` grant for the program:

```text
process.spawn(program, args[, options]) -> {ok:true, value:Resource}
process.status(task)                   -> {ok:true, value:{state, ...}}
process.output(task)                   -> {ok:true, value:{stdout, stderr, eof, ...}}
process.wait(task[, options])          -> terminal result | process.wait_timeout
process.cancel(task)                   -> {ok:true, value:{canceled:Bool}}
process.close(task)                    -> {ok:true, value:None}
```

* A task handle is the existing opaque `Value::Resource`, minted by the host's
  resource table with a run identity and generation. It cannot be built from
  wire data, a document integer or text, and a forged/stale/cross-run handle is
  fatal `runtime.resource`.
* `process.spawn` accepts the same option keys as `process.run`. `process.wait`
  accepts only `timeout_ms` (the wait budget, default 5000, same range); an
  expired wait leaves the task running and returns recoverable
  `process.wait_timeout`.
* `process.status.state` is `running`, `exited`, `signaled`, `timed_out` or
  `canceled`. Terminal status carries the same terminal fields as `process.run`
  plus byte counts.
* `process.output` returns the cumulative bounded snapshot captured so far.
  Because a snapshot may end mid-codepoint it uses lossy UTF-8 and reports
  `stdout_lossy`/`stderr_lossy`; the terminal `process.run`/`process.wait`
  result stays strict. Reading output before the terminal state is the
  observable path; live push streaming remains in the Observation contract and
  is not implemented by this ADR.
* `process.cancel` kills the process group and reaps; it is idempotent and
  returns `canceled:false` when the task was already terminal.
* `process.close` cancels a live task, reaps it and releases the handle. A
  second close is recoverable `resource.closed`.
* Resource stream operations (`resource.read/write`) on a process-task handle
  are `resource.unsupported`; `process.*` on any other handle is fatal
  `runtime.resource`. `process-task` is a host-owned core resource kind and may
  not be declared by a provider.
* At most **8** open process-task handles per run; `process.close` releases a
  slot. Exceeding the limit is recoverable
  `process.too_many_tasks`. The limit and each task's timeout/output budget are
  charged before spawn. Run teardown kills and reaps every live task; a task
  never outlives its run.
* A task does not grant anything to the child. Capability checks happen at
  spawn, exactly once per program, and environment names are checked then too.

### 4. Boundaries explicitly not changed

* No shell language, `shell=true` switch, glob expansion or implicit `PATH`
  lookup by the host.
* No GitHub/FFmpeg/`gh`-specific builtin, no CI service, no package registry.
* No persistent session, no interpreter task, no concurrent batch scheduler and
  no new observation protocol (ADR-0066 remains Proposed).
* Shell providers reuse the existing `--allow-foreign` grant. No per-provider
  or per-language grant is added; `--allow-foreign` stays a broad explicit
  authorization and is not fine-grained isolation.
* No new public protocol identity or version member. `process.*` operations are
  the reviewed core OS operation family; adding them updates the ADR-0062
  ownership record and architecture gate in the same change.
* `std:process` remains a `.mq.md` facade; it gains the option argument and
  reports the new terminal shape. No Rust builtin or `HostOp` is added.

## Consequences

* Documents can run real engineering commands with an explicit time/output
  budget, observe a long task, cancel it and reap its process tree without
  embedding Python glue.
* The fixed 5 s / post-collection behaviour is replaced in place; there is one
  current contract and no legacy result shape. `std:process` and its tests are
  migrated in the same candidate.
* Windows process-tree termination is best effort until a native Job Object
  implementation runs on a Windows lane; this is recorded as UNVERIFIED, not
  claimed as sandboxing.
* Interpreter-level concurrency and live streaming still require the ADR-0066
  design and a separate change; the sequential `.mq.md` batch wrapper remains
  the only batch surface.
