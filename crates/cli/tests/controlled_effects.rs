//! Controlled external-execution paths through the real CLI (marqdo-cli#34).
//!
//! The point is to pin the *existing* contract, not to widen it: foreign
//! kernels stay behind `--allow-foreign`, `process.run` keeps an exact program
//! grant and structured argv (no shell string), missing kernels/programs and
//! non-zero exits stay explicit, and nothing here may fall back to an
//! unrestricted process. The long-running timeout case is covered by the
//! recorded evidence rather than a 5-10 s unit test.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::atomic::{AtomicU32, Ordering};

#[path = "support/stdlib.rs"]
pub mod stdlib_support;

static COUNTER: AtomicU32 = AtomicU32::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("marqdo-effects-{}-{id}-{tag}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn cli(args: &[&str], dir: &Path) -> Output {
    stdlib_support::cli_command()
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

fn cli_with_path(args: &[&str], dir: &Path, path: &str) -> Output {
    stdlib_support::cli_command()
        .args(args)
        .current_dir(dir)
        .env("PATH", path)
        .output()
        .unwrap()
}

fn write(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

fn stdout_json(output: &Output) -> serde_json::Value {
    serde_json::from_str(&String::from_utf8_lossy(&output.stdout))
        .unwrap_or_else(|error| panic!("stdout is not JSON ({error})"))
}

fn terminal<'a>(payload: &'a serde_json::Value, kind: &str) -> &'a serde_json::Value {
    payload["events"]
        .as_array()
        .expect("events array")
        .iter()
        .find(|event| event["kind"] == kind)
        .unwrap_or_else(|| panic!("no `{kind}` event: {payload}"))
}

fn python_available() -> bool {
    std::process::Command::new("python3")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

const FOREIGN_CALL: &str = "## @knowledge Python 翻倍\n\n```python\nimport json, sys\nenvelope = json.load(sys.stdin)\nn = int(envelope[\"input\"][\"decimal\"])\nprint(json.dumps({\"type\": \"int\", \"decimal\": str(n * 2)}))\n```\n\n## @exec main\n\n`return foreign.call(ref(\"#python-翻倍\"), 21)`\n";

const FOREIGN_FAIL: &str = "## @knowledge Python 失败\n\n```python\nimport sys\nsys.stderr.write(\"kernel failed on purpose\\n\")\nsys.exit(4)\n```\n\n## @exec main\n\n`return foreign.call(ref(\"#python-失败\"), 1)`\n";

#[test]
fn foreign_call_runs_a_python_kernel_with_typed_result() {
    if !python_available() {
        eprintln!("SKIP: python3 is unavailable");
        return;
    }
    let dir = TempDir::new("foreign-ok");
    write(&dir.path().join("foreign.mq.md"), FOREIGN_CALL);
    let output = cli(
        &[
            "run",
            "foreign.mq.md",
            "--allow-foreign",
            "--output",
            "json",
        ],
        dir.path(),
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let payload = stdout_json(&output);
    assert_eq!(payload["run"]["status"], "ok");
    assert_eq!(
        terminal(&payload, "run.completed")["payload"]["value"],
        serde_json::json!({"type": "int", "decimal": "42"})
    );
    // The controlled effect is visible as an Observation effect event.
    assert!(payload["events"]
        .as_array()
        .unwrap()
        .iter()
        .any(|event| event["kind"] == "effect"));
}

#[test]
fn foreign_call_requires_the_allow_foreign_grant() {
    let dir = TempDir::new("foreign-denied");
    write(&dir.path().join("foreign.mq.md"), FOREIGN_CALL);
    let output = cli(&["run", "foreign.mq.md"], dir.path());
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("permission.denied"),
        "{}",
        stderr(&output)
    );
    assert!(
        stderr(&output).contains("foreign kernel execution was not granted"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn foreign_kernel_unavailable_is_explicit() {
    let dir = TempDir::new("foreign-missing");
    write(&dir.path().join("foreign.mq.md"), FOREIGN_CALL);
    // Hide the interpreter from PATH: the host may not silently fall back to
    // an unrestricted or different process.
    let output = cli_with_path(
        &["run", "foreign.mq.md", "--allow-foreign"],
        dir.path(),
        "/nonexistent",
    );
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("kernel.unavailable"),
        "{}",
        stderr(&output)
    );
    assert!(stderr(&output).contains("python"), "{}", stderr(&output));
}

#[test]
fn foreign_nonzero_exit_preserves_status_code_and_stderr() {
    if !python_available() {
        eprintln!("SKIP: python3 is unavailable");
        return;
    }
    let dir = TempDir::new("foreign-fail");
    write(&dir.path().join("foreign.mq.md"), FOREIGN_FAIL);
    let output = cli(&["run", "foreign.mq.md", "--allow-foreign"], dir.path());
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    let text = stderr(&output);
    assert!(text.contains("foreign.failure"), "{text}");
    assert!(text.contains("exit_code 4"), "{text}");
    assert!(text.contains("kernel failed on purpose"), "{text}");
}

const PROCESS_RUN: &str = "## @exec main\n\n`return resource.request(\"process.run\", [\"{program}\", [\"--version\"]])`\n";

#[test]
fn process_run_uses_exact_argv_and_reports_success() {
    let dir = TempDir::new("process-ok");
    let program = env!("CARGO_BIN_EXE_marqdo");
    write(
        &dir.path().join("process.mq.md"),
        &PROCESS_RUN.replace("{program}", program),
    );
    let output = cli(
        &[
            "run",
            "process.mq.md",
            "--allow-process",
            program,
            "--output",
            "json",
        ],
        dir.path(),
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let payload = stdout_json(&output);
    let value = &terminal(&payload, "run.completed")["payload"]["value"];
    assert_eq!(value["entries"]["ok"]["value"], true, "{value}");
    let result = &value["entries"]["value"]["entries"];
    assert_eq!(result["exit_code"]["decimal"], "0", "{value}");
    assert_eq!(result["termination"]["value"], "exited", "{value}");
    assert_eq!(
        result["stderr"]["value"], "",
        "the child must not inherit a broken stderr stream: {value}"
    );
    assert!(
        result["stdout"]["value"]
            .as_str()
            .unwrap()
            .starts_with("marqdo "),
        "{value}"
    );
}

#[test]
fn process_run_requires_an_exact_program_grant_and_rejects_shell_strings() {
    let dir = TempDir::new("process-denied");
    let program = "/nonexistent/marqdo-issue-34-program";
    write(
        &dir.path().join("process.mq.md"),
        &PROCESS_RUN.replace("{program}", program),
    );

    let denied = cli(&["run", "process.mq.md"], dir.path());
    assert_eq!(denied.status.code(), Some(1), "{}", stderr(&denied));
    assert!(
        stderr(&denied).contains("permission.denied"),
        "{}",
        stderr(&denied)
    );

    // A granted but missing program is a recoverable `process.not_found`
    // result, not a spawn of some shell string.
    let missing = cli(
        &[
            "run",
            "process.mq.md",
            "--allow-process",
            program,
            "--output",
            "json",
        ],
        dir.path(),
    );
    assert_eq!(missing.status.code(), Some(0), "{}", stderr(&missing));
    let payload = stdout_json(&missing);
    let value = &terminal(&payload, "run.completed")["payload"]["value"];
    assert_eq!(value["entries"]["ok"]["value"], false, "{value}");
    assert_eq!(
        value["entries"]["code"]["value"], "process.not_found",
        "{value}"
    );

    // The program string that contains a space plus shell syntax is still one
    // exact path: it is not re-split and no shell interprets `;`.
    let shell_string = format!("{program} --version");
    write(
        &dir.path().join("process.mq.md"),
        &PROCESS_RUN.replace("{program}", &shell_string),
    );
    let shell = cli(
        &[
            "run",
            "process.mq.md",
            "--allow-process",
            &shell_string,
            "--output",
            "json",
        ],
        dir.path(),
    );
    assert_eq!(shell.status.code(), Some(0), "{}", stderr(&shell));
    let payload = stdout_json(&shell);
    let value = &terminal(&payload, "run.completed")["payload"]["value"];
    assert_eq!(value["entries"]["ok"]["value"], false, "{value}");
    assert_eq!(
        value["entries"]["code"]["value"], "process.not_found",
        "a shell string must never be interpreted: {value}"
    );
}

// --- Run-scoped process tasks through a real document (ADR-0078) -----------

const PROCESS_TASK: &str = r#"## @exec main

`params()`

启动一个受精确授权的子进程，等待其真实终态并关闭任务句柄。

**启动 = resource.request("process.spawn", ["/bin/sh", ["-c", "printf out; printf err >&2; exit 5"]])**

**等待 = resource.request("process.wait", [启动.value])**

**关闭 = resource.request("process.close", [启动.value])**

`return {started: 启动.ok, waited: 等待.ok, exit_code: 等待.value.exit_code, stdout: 等待.value.stdout, stderr: 等待.value.stderr, closed: 关闭.ok}`
"#;

#[test]
fn process_task_handle_round_trips_through_a_document() {
    let dir = TempDir::new("process-task");
    write(&dir.path().join("task.mq.md"), PROCESS_TASK);
    let output = cli(
        &[
            "call",
            "task.mq.md",
            "main",
            "--allow-process",
            "/bin/sh",
            "--output",
            "json",
        ],
        dir.path(),
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let payload = stdout_json(&output);
    let value = &terminal(&payload, "run.completed")["payload"]["value"]["entries"];
    assert_eq!(value["started"]["value"], true, "{value}");
    assert_eq!(value["waited"]["value"], true, "{value}");
    assert_eq!(value["exit_code"]["decimal"], "5", "{value}");
    assert_eq!(value["stdout"]["value"], "out", "{value}");
    assert_eq!(value["stderr"]["value"], "err", "{value}");
    assert_eq!(value["closed"]["value"], true, "{value}");
}

#[test]
fn process_task_requires_the_exact_program_grant() {
    let dir = TempDir::new("process-task-denied");
    write(&dir.path().join("task.mq.md"), PROCESS_TASK);
    let denied = cli(&["call", "task.mq.md", "main"], dir.path());
    assert_eq!(denied.status.code(), Some(1), "{}", stderr(&denied));
    assert!(
        stderr(&denied).contains("permission.denied"),
        "{}",
        stderr(&denied)
    );
}

#[test]
fn static_check_never_starts_a_process_task() {
    let dir = TempDir::new("process-task-check");
    let marker = dir.path().join("marker");
    let doc = PROCESS_TASK.replace(
        "printf out; printf err >&2; exit 5",
        "printf out; printf err >&2; : > marker; exit 5",
    );
    write(&dir.path().join("task.mq.md"), &doc);
    let checked = cli(&["check", "task.mq.md"], dir.path());
    assert_eq!(checked.status.code(), Some(0), "{}", stderr(&checked));
    assert!(!marker.exists(), "check must not create a child process");
}
