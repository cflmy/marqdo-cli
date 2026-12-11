//! Bounded `process.*` supervision and budget behaviour (ADR-0078).
//!
//! Unix-only where the fixture programs (`/bin/sh`, `/bin/cat`, `/bin/pwd`) are
//! assumed; the Windows lane keeps its own coverage and is recorded separately.

#![cfg(unix)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use marqdo_host::{Capabilities, StdHost};
use marqdo_host_contract::{ExecutionContext, Host};
use marqdo_sandbox::SandboxMode;
use marqdo_value::Value;

fn context() -> ExecutionContext {
    ExecutionContext::new("index.mq.md".to_string(), None)
}

fn field<'a>(value: &'a Value, name: &str) -> &'a Value {
    match value {
        Value::Map(map) => map.get(name).unwrap_or_else(|| panic!("missing `{name}`")),
        other => panic!("expected a Map, got {other:?}"),
    }
}

fn options(entries: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    Value::Map(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_string(), value))
            .collect::<BTreeMap<_, _>>(),
    )
}

fn run(host: &mut StdHost, program: &str, args: &[&str], extra: Option<Value>) -> Value {
    let mut values = vec![
        Value::text(program),
        Value::List(args.iter().map(|arg| Value::text(*arg)).collect()),
    ];
    if let Some(extra) = extra {
        values.push(extra);
    }
    host.resource_request("process.run", values, &context())
        .unwrap()
}

fn project(root: &PathBuf, capabilities: Capabilities) -> StdHost {
    StdHost::new(SandboxMode::Project, capabilities, root)
}

#[test]
fn non_zero_exit_is_a_terminal_value_not_a_failure() {
    let dir = tempfile::tempdir().unwrap();
    let mut host = project(
        &dir.path().to_path_buf(),
        Capabilities::project().allow_process("/bin/sh"),
    );
    let result = run(
        &mut host,
        "/bin/sh",
        &["-c", "printf err >&2; exit 7"],
        None,
    );
    assert_eq!(field(&result, "ok"), &Value::Bool(true));
    let value = field(&result, "value");
    assert_eq!(field(value, "exit_code"), &Value::int(7));
    assert_eq!(field(value, "termination"), &Value::text("exited"));
    assert_eq!(field(value, "timed_out"), &Value::Bool(false));
    assert_eq!(field(value, "stdout"), &Value::text(""));
    assert_eq!(field(value, "stderr"), &Value::text("err"));
}

#[test]
fn configurable_timeout_returns_a_real_timed_out_state() {
    let dir = tempfile::tempdir().unwrap();
    let mut host = project(
        &dir.path().to_path_buf(),
        Capabilities::project().allow_process("/bin/sh"),
    );
    let started = std::time::Instant::now();
    let result = run(
        &mut host,
        "/bin/sh",
        &["-c", "sleep 5"],
        Some(options([("timeout_ms", Value::int(250))])),
    );
    assert_eq!(field(&result, "ok"), &Value::Bool(true));
    let value = field(&result, "value");
    assert_eq!(field(value, "termination"), &Value::text("timed_out"));
    assert_eq!(field(value, "timed_out"), &Value::Bool(true));
    assert_eq!(field(value, "exit_code"), &Value::None);
    assert!(started.elapsed() < std::time::Duration::from_secs(4));
}

#[test]
fn stdin_is_explicit_and_bounded() {
    let dir = tempfile::tempdir().unwrap();
    let mut host = project(
        &dir.path().to_path_buf(),
        Capabilities::project().allow_process("/bin/cat"),
    );
    let result = run(
        &mut host,
        "/bin/cat",
        &[],
        Some(options([("stdin", Value::text("hello stdin"))])),
    );
    let value = field(&result, "value");
    assert_eq!(field(value, "stdout"), &Value::text("hello stdin"));

    // No stdin option means a closed stdin, so `cat` sees EOF immediately.
    let closed = run(&mut host, "/bin/cat", &[], None);
    assert_eq!(field(&closed, "ok"), &Value::Bool(true));
}

#[test]
fn cwd_must_stay_inside_the_project_root() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    let mut host = project(
        &dir.path().to_path_buf(),
        Capabilities::project().allow_process("/bin/pwd"),
    );
    let result = run(
        &mut host,
        "/bin/pwd",
        &[],
        Some(options([("cwd", Value::text("sub"))])),
    );
    let value = field(&result, "value");
    let stdout = match field(value, "stdout") {
        Value::Text(text) => text.trim_end().to_string(),
        other => panic!("expected Text, got {other:?}"),
    };
    assert!(
        stdout.ends_with("/sub"),
        "child cwd must be the requested project subdirectory, got `{stdout}`"
    );

    let escape = run(
        &mut host,
        "/bin/pwd",
        &[],
        Some(options([("cwd", Value::text("../"))])),
    );
    assert_eq!(field(&escape, "ok"), &Value::Bool(false));
    assert_eq!(field(&escape, "code"), &Value::text("process.invalid_cwd"));
}

#[test]
fn environment_names_need_the_exact_env_grant() {
    let dir = tempfile::tempdir().unwrap();
    let mut denied = project(
        &dir.path().to_path_buf(),
        Capabilities::project().allow_process("/bin/sh"),
    );
    let error = denied
        .resource_request(
            "process.run",
            vec![
                Value::text("/bin/sh"),
                Value::List(vec![
                    Value::text("-c"),
                    Value::text("printf %s \"$MQRDO_TEST\""),
                ]),
                options([("env_names", Value::List(vec![Value::text("MQRDO_TEST")]))]),
            ],
            &context(),
        )
        .unwrap_err();
    assert_eq!(
        error.category,
        marqdo_value::ErrorCategory::PermissionDenied
    );

    // SAFETY: test-only process environment mutation, restored by the caller.
    std::env::set_var("MQRDO_TEST", "granted-value");
    let mut granted = project(
        &dir.path().to_path_buf(),
        Capabilities::project()
            .allow_process("/bin/sh")
            .allow_env("MQRDO_TEST"),
    );
    let result = run(
        &mut granted,
        "/bin/sh",
        &["-c", "printf %s \"$MQRDO_TEST\""],
        Some(options([(
            "env_names",
            Value::List(vec![Value::text("MQRDO_TEST")]),
        )])),
    );
    let value = field(&result, "value");
    assert_eq!(field(value, "stdout"), &Value::text("granted-value"));

    std::env::set_var("MQRDO_UNSET", "");
    std::env::remove_var("MQRDO_UNSET");
    let mut missing = project(
        &dir.path().to_path_buf(),
        Capabilities::project()
            .allow_process("/bin/sh")
            .allow_env("MQRDO_UNSET"),
    );
    let missing_result = run(
        &mut missing,
        "/bin/sh",
        &["-c", "true"],
        Some(options([(
            "env_names",
            Value::List(vec![Value::text("MQRDO_UNSET")]),
        )])),
    );
    assert_eq!(field(&missing_result, "ok"), &Value::Bool(false));
    assert_eq!(
        field(&missing_result, "code"),
        &Value::text("process.env_missing")
    );
}

#[test]
fn output_flood_is_bounded_without_deadlock() {
    let dir = tempfile::tempdir().unwrap();
    let mut host = project(
        &dir.path().to_path_buf(),
        Capabilities::project().allow_process("/bin/sh"),
    );
    let result = run(
        &mut host,
        "/bin/sh",
        &[
            "-c",
            "i=0; while [ $i -lt 20000 ]; do printf 'out %s\\n' \"$i\"; printf 'err %s\\n' \"$i\" >&2; i=$((i+1)); done",
        ],
        Some(options([("output_limit", Value::int(8192))])),
    );
    let value = field(&result, "value");
    let stdout_len = match field(value, "stdout") {
        Value::Text(text) => text.len(),
        other => panic!("expected Text, got {other:?}"),
    };
    let stderr_len = match field(value, "stderr") {
        Value::Text(text) => text.len(),
        other => panic!("expected Text, got {other:?}"),
    };
    assert!(
        stdout_len + stderr_len <= 8192,
        "combined output must stay bounded: {stdout_len} + {stderr_len}"
    );
    assert!(
        field(value, "stdout_truncated") == &Value::Bool(true)
            || field(value, "stderr_truncated") == &Value::Bool(true)
    );
}

#[test]
fn signal_and_non_utf8_are_distinguishable() {
    let dir = tempfile::tempdir().unwrap();
    let mut host = project(
        &dir.path().to_path_buf(),
        Capabilities::project().allow_process("/bin/sh"),
    );
    let signaled = run(&mut host, "/bin/sh", &["-c", "kill -TERM $$"], None);
    let value = field(&signaled, "value");
    assert_eq!(field(value, "termination"), &Value::text("signaled"));
    assert_eq!(field(value, "exit_code"), &Value::None);

    let binary = run(&mut host, "/bin/sh", &["-c", "printf '\\377'"], None);
    assert_eq!(field(&binary, "ok"), &Value::Bool(false));
    assert_eq!(
        field(&binary, "code"),
        &Value::text("process.output_not_unicode")
    );
}

#[test]
fn argv_with_spaces_unicode_and_shell_metacharacters_is_exact() {
    let dir = tempfile::tempdir().unwrap();
    let mut host = project(
        &dir.path().to_path_buf(),
        Capabilities::project().allow_process("/bin/echo"),
    );
    let result = run(
        &mut host,
        "/bin/echo",
        &["two words", "中 文", "a;b", "$(x)", "*", "'quoted'"],
        None,
    );
    let value = field(&result, "value");
    let stdout = match field(value, "stdout") {
        Value::Text(text) => text.clone(),
        other => panic!("expected Text, got {other:?}"),
    };
    assert_eq!(
        stdout.trim_end(),
        "two words 中 文 a;b $(x) * 'quoted'",
        "argv must be passed verbatim without shell interpretation"
    );
}

#[test]
fn invalid_options_are_recoverable_before_spawn() {
    let dir = tempfile::tempdir().unwrap();
    let mut host = project(
        &dir.path().to_path_buf(),
        Capabilities::project().allow_process("/bin/echo"),
    );
    for extra in [
        options([("timeout_ms", Value::int(0))]),
        options([("output_limit", Value::int(1))]),
        options([("stdin", Value::int(3))]),
        options([("unknown", Value::int(1))]),
    ] {
        let result = run(&mut host, "/bin/echo", &["x"], Some(extra));
        assert_eq!(field(&result, "ok"), &Value::Bool(false));
        assert_eq!(
            field(&result, "code"),
            &Value::text("process.invalid_option")
        );
    }
}

// --- Run-scoped process tasks (ADR-0078) ------------------------------------

fn task_handle(value: Value) -> marqdo_value::ResourceHandle {
    match value {
        Value::Resource(handle) => handle,
        other => panic!("expected a process task handle, got {other:?}"),
    }
}

#[test]
fn spawn_status_output_wait_and_close_share_one_lifecycle() {
    let dir = tempfile::tempdir().unwrap();
    let mut host = project(
        &dir.path().to_path_buf(),
        Capabilities::project().allow_process("/bin/sh"),
    );
    let spawned = host
        .resource_request(
            "process.spawn",
            vec![
                Value::text("/bin/sh"),
                Value::List(vec![
                    Value::text("-c"),
                    Value::text("printf ready; sleep 5"),
                ]),
            ],
            &context(),
        )
        .unwrap();
    let task = task_handle(field(&spawned, "value").clone());

    std::thread::sleep(std::time::Duration::from_millis(150));
    let status = host
        .resource_request("process.status", vec![Value::Resource(task)], &context())
        .unwrap();
    let status_value = field(&status, "value");
    assert_eq!(field(status_value, "state"), &Value::text("running"));
    assert_eq!(field(status_value, "eof"), &Value::Bool(false));

    let output = host
        .resource_request("process.output", vec![Value::Resource(task)], &context())
        .unwrap();
    let output_value = field(&output, "value");
    let text = match field(output_value, "stdout") {
        Value::Text(text) => text.clone(),
        other => panic!("expected Text, got {other:?}"),
    };
    assert!(text.contains("ready"), "cumulative snapshot: {text}");

    let waited = host
        .resource_request(
            "process.wait",
            vec![
                Value::Resource(task),
                options([("timeout_ms", Value::int(100))]),
            ],
            &context(),
        )
        .unwrap();
    assert_eq!(field(&waited, "ok"), &Value::Bool(false));
    assert_eq!(field(&waited, "code"), &Value::text("process.wait_timeout"));

    let canceled = host
        .resource_request("process.cancel", vec![Value::Resource(task)], &context())
        .unwrap();
    assert_eq!(
        field(field(&canceled, "value"), "canceled"),
        &Value::Bool(true)
    );
    let terminal = host
        .resource_request("process.status", vec![Value::Resource(task)], &context())
        .unwrap();
    assert_eq!(
        field(field(&terminal, "value"), "state"),
        &Value::text("canceled")
    );

    host.resource_request("process.close", vec![Value::Resource(task)], &context())
        .unwrap();
    let closed = host
        .resource_request("process.close", vec![Value::Resource(task)], &context())
        .unwrap_err();
    assert_eq!(closed.code(), "resource.closed");
}

#[test]
fn a_finished_task_waits_to_a_terminal_value_and_reports_its_real_status() {
    let dir = tempfile::tempdir().unwrap();
    let mut host = project(
        &dir.path().to_path_buf(),
        Capabilities::project().allow_process("/bin/sh"),
    );
    let spawned = host
        .resource_request(
            "process.spawn",
            vec![
                Value::text("/bin/sh"),
                Value::List(vec![
                    Value::text("-c"),
                    Value::text("printf out; printf err >&2; exit 4"),
                ]),
            ],
            &context(),
        )
        .unwrap();
    let task = task_handle(field(&spawned, "value").clone());
    let waited = host
        .resource_request("process.wait", vec![Value::Resource(task)], &context())
        .unwrap();
    assert_eq!(field(&waited, "ok"), &Value::Bool(true));
    let value = field(&waited, "value");
    assert_eq!(field(value, "exit_code"), &Value::int(4));
    assert_eq!(field(value, "termination"), &Value::text("exited"));
    assert_eq!(field(value, "stdout"), &Value::text("out"));
    assert_eq!(field(value, "stderr"), &Value::text("err"));
    host.resource_request("process.close", vec![Value::Resource(task)], &context())
        .unwrap();
}

#[test]
fn task_handles_cannot_be_forged_or_used_as_streams() {
    let dir = tempfile::tempdir().unwrap();
    let mut host = project(
        &dir.path().to_path_buf(),
        Capabilities::project().allow_process("/bin/echo"),
    );
    let forged = host
        .resource_request("process.status", vec![Value::text("1")], &context())
        .unwrap_err();
    assert_eq!(forged.category, marqdo_value::ErrorCategory::Type);

    let stdout = host
        .resource_open("stdio", "stdout", &["write".to_string()], &context())
        .unwrap();
    let not_a_task = host
        .resource_request("process.status", vec![stdout], &context())
        .unwrap_err();
    assert_eq!(
        not_a_task.category,
        marqdo_value::ErrorCategory::ResourceUnsupported
    );

    let mut other = project(
        &dir.path().to_path_buf(),
        Capabilities::project().allow_process("/bin/echo"),
    );
    let foreign_handle = other
        .resource_open("stdio", "stdout", &["write".to_string()], &context())
        .unwrap();
    let cross_run = host
        .resource_request("process.status", vec![foreign_handle], &context())
        .unwrap_err();
    assert_eq!(
        cross_run.category,
        marqdo_value::ErrorCategory::ResourceFault
    );
}

#[test]
fn task_count_is_bounded_and_close_releases_the_slot() {
    let dir = tempfile::tempdir().unwrap();
    let mut host = project(
        &dir.path().to_path_buf(),
        Capabilities::project().allow_process("/bin/sleep"),
    );
    let mut tasks = Vec::new();
    for _ in 0..8 {
        let spawned = host
            .resource_request(
                "process.spawn",
                vec![
                    Value::text("/bin/sleep"),
                    Value::List(vec![Value::text("30")]),
                ],
                &context(),
            )
            .unwrap();
        tasks.push(task_handle(field(&spawned, "value").clone()));
    }
    let overflow = host
        .resource_request(
            "process.spawn",
            vec![
                Value::text("/bin/sleep"),
                Value::List(vec![Value::text("30")]),
            ],
            &context(),
        )
        .unwrap();
    assert_eq!(field(&overflow, "ok"), &Value::Bool(false));
    assert_eq!(
        field(&overflow, "code"),
        &Value::text("process.too_many_tasks")
    );

    for task in tasks {
        host.resource_request("process.close", vec![Value::Resource(task)], &context())
            .unwrap();
    }
    // The budget is released by close.
    let spawned = host
        .resource_request(
            "process.spawn",
            vec![
                Value::text("/bin/sleep"),
                Value::List(vec![Value::text("0")]),
            ],
            &context(),
        )
        .unwrap();
    assert_eq!(field(&spawned, "ok"), &Value::Bool(true));
}

#[test]
fn dropping_the_host_reaps_live_tasks_before_they_can_act() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("marker");
    {
        let mut host = project(
            &dir.path().to_path_buf(),
            Capabilities::project().allow_process("/bin/sh"),
        );
        host.resource_request(
            "process.spawn",
            vec![
                Value::text("/bin/sh"),
                Value::List(vec![Value::text("-c"), Value::text("sleep 1; : > marker")]),
            ],
            &context(),
        )
        .unwrap();
    }
    std::thread::sleep(std::time::Duration::from_millis(1600));
    assert!(
        !marker.exists(),
        "run teardown must kill and reap a live process task"
    );
}
