//! Test-only feasibility probes for a future concurrent Foreign batch surface.
//!
//! These tests use the existing one-shot `marqdo-foreign` API, `KernelRegistry`
//! and supervisor from ordinary Rust threads. They do not define, emulate or
//! expose a production task/batch interface. The goal is to verify what the
//! current library can actually do concurrently and which per-item fields are
//! observable (or missing) before a CLI ADR is accepted.

use std::process::Command;
use std::sync::{Barrier, Mutex};
use std::time::Duration;

use marqdo_foreign::supervisor::{
    OverflowPolicy, ProcessError, SpawnedProcess, Termination, WaitOutcome,
};
use marqdo_foreign::{
    call_with_registry, detect, run_with_registry, ForeignError, KernelRegistry, RunRequest,
    RunStatus,
};
use marqdo_value::Value;
use serde_json::{json, Value as Json};

fn typed_text(text: &str) -> Json {
    json!({"type": "text", "value": text})
}

fn typed_int(decimal: &str) -> Json {
    json!({"type": "int", "decimal": decimal})
}

fn typed_map(entries: Vec<(&str, Json)>) -> Json {
    let mut map = serde_json::Map::new();
    for (key, value) in entries {
        map.insert(key.to_string(), value);
    }
    json!({"type": "map", "entries": map})
}

fn request(language: &str, source: &str) -> RunRequest {
    RunRequest {
        language: language.to_string(),
        source: source.to_string(),
        input: None,
        timeout: Duration::from_secs(5),
        max_output_bytes: 1024 * 1024,
    }
}

fn python(source: &str) -> RunRequest {
    request("python", source)
}

fn python_program() -> std::path::PathBuf {
    detect("python")
        .unwrap_or_else(|| panic!("`python` kernel must be installed for tests"))
        .program
}

#[test]
fn concurrent_calls_overlap_and_join_in_input_order() {
    let dir = tempfile::tempdir().expect("tempdir");
    let slow = dir.path().join("slow.marker");
    let fast = dir.path().join("fast.marker");
    let script = r#"
import json, pathlib, sys, time

request = json.load(sys.stdin)
items = request["input"]["entries"]
mine = pathlib.Path(items["mine"]["value"])
other = pathlib.Path(items["other"]["value"])
mine.write_text("ready", encoding="utf-8")
deadline = time.monotonic() + 5
while not other.exists():
    if time.monotonic() > deadline:
        sys.stderr.write("marker timeout\n")
        sys.exit(9)
    time.sleep(0.01)
time.sleep(int(items["delay_ms"]["decimal"]) / 1000)
value = items["value"]["decimal"]
print(json.dumps({"type": "int", "decimal": value}))
"#;

    let slow_input = typed_map(vec![
        ("mine", typed_text(slow.to_str().unwrap())),
        ("other", typed_text(fast.to_str().unwrap())),
        ("delay_ms", typed_int("200")),
        ("value", typed_int("0")),
    ]);
    let fast_input = typed_map(vec![
        ("mine", typed_text(fast.to_str().unwrap())),
        ("other", typed_text(slow.to_str().unwrap())),
        ("delay_ms", typed_int("0")),
        ("value", typed_int("1")),
    ]);
    let mut request_zero = python(script);
    request_zero.input = Some(slow_input);
    let mut request_one = python(script);
    request_one.input = Some(fast_input);

    let registry = KernelRegistry::builtin();
    let barrier = Barrier::new(2);
    let completion = Mutex::new(Vec::<usize>::new());
    let results: Vec<(usize, Result<_, ForeignError>)> = std::thread::scope(|scope| {
        let zero = scope.spawn(|| {
            barrier.wait();
            let result = call_with_registry(&request_zero, &registry);
            completion.lock().expect("completion lock").push(0);
            (0, result)
        });
        let one = scope.spawn(|| {
            barrier.wait();
            let result = call_with_registry(&request_one, &registry);
            completion.lock().expect("completion lock").push(1);
            (1, result)
        });
        vec![
            zero.join().expect("thread zero"),
            one.join().expect("thread one"),
        ]
    });

    assert_eq!(
        *completion.lock().expect("completion lock"),
        vec![1, 0],
        "the fast marker-synchronized kernel must finish first"
    );
    assert_eq!(results[0].0, 0);
    assert_eq!(results[1].0, 1);
    let first = results[0].1.as_ref().expect("first result");
    let second = results[1].1.as_ref().expect("second result");
    assert_eq!(first.status, RunStatus::Success);
    assert_eq!(second.status, RunStatus::Success);
    assert_eq!(first.value, Some(Value::int(0)));
    assert_eq!(second.value, Some(Value::int(1)));
}

#[test]
fn failure_outcomes_keep_available_fields_and_missing_fields() {
    let mut success = python(r#"print('{"type":"int","decimal":"10"}')"#);
    success.input = None;
    let mut failure = python("import sys\nsys.stderr.write('boom')\nsys.exit(3)\n");
    failure.timeout = Duration::from_secs(5);
    let protocol = python("print('not a wire value')\n");
    let mut timeout = python("import time\ntime.sleep(5)\n");
    timeout.timeout = Duration::from_millis(150);
    let mut overflow = python("import sys\nsys.stdout.write('x' * 2048)\nsys.stdout.flush()\n");
    overflow.max_output_bytes = 1024;
    let mut missing = python("print('never')\n");
    missing.language = "cobol".to_string();
    let success_after = python(r#"print('{"type":"int","decimal":"42"}')"#);

    let registry = KernelRegistry::builtin();
    let specs: Vec<(&str, RunRequest)> = vec![
        ("success", success),
        ("process-failure", failure),
        ("protocol", protocol),
        ("timeout", timeout),
        ("output-limit", overflow),
        ("missing-kernel", missing),
        ("success-after", success_after),
    ];
    let barrier = Barrier::new(specs.len());
    let results: Vec<(&str, Result<_, ForeignError>)> = std::thread::scope(|scope| {
        let registry = &registry;
        let barrier = &barrier;
        let handles: Vec<_> = specs
            .into_iter()
            .map(|(name, request)| {
                scope.spawn(move || {
                    barrier.wait();
                    (name, call_with_registry(&request, registry))
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("worker"))
            .collect()
    });

    let success = results[0].1.as_ref().expect("success");
    assert_eq!(success.status, RunStatus::Success);
    assert_eq!(success.value, Some(Value::int(10)));

    let failed = results[1].1.as_ref().expect("call failed is a RunResult");
    assert_eq!(failed.status, RunStatus::Failed);
    assert_eq!(failed.exit_code, Some(3));
    assert_eq!(failed.stderr, "boom");
    assert!(failed.value.is_none());

    assert!(matches!(results[2].1, Err(ForeignError::Protocol { .. })));
    assert!(matches!(results[3].1, Err(ForeignError::Timeout { .. })));
    assert!(matches!(
        results[4].1,
        Err(ForeignError::OutputTooLarge { limit: 1024 })
    ));
    assert!(matches!(
        results[5].1,
        Err(ForeignError::KernelUnavailable { .. })
    ));
    let after = results[6].1.as_ref().expect("success after failures");
    assert_eq!(after.value, Some(Value::int(42)));
}

#[test]
fn raw_run_keeps_failed_and_timed_out_as_values() {
    let registry = KernelRegistry::builtin();
    let mut failed = python("import sys\nsys.stderr.write('raw boom')\nsys.exit(4)\n");
    failed.input = None;
    let result = run_with_registry(&failed, &registry).expect("run failure is a value");
    assert_eq!(result.status, RunStatus::Failed);
    assert_eq!(result.exit_code, Some(4));
    assert_eq!(result.stderr, "raw boom");
    assert!(result.value.is_none());

    let mut timeout = python("import time\ntime.sleep(5)\n");
    timeout.input = None;
    timeout.timeout = Duration::from_millis(150);
    let result = run_with_registry(&timeout, &registry).expect("run timeout is a value");
    assert_eq!(result.status, RunStatus::TimedOut);
    assert_eq!(result.exit_code, None);
}

#[test]
fn waiting_for_another_task_does_not_postpone_deadline() {
    let dir = tempfile::tempdir().expect("tempdir");
    let marker = dir.path().join("late.marker");
    let program = python_program();
    let mut first = Command::new(&program);
    first
        .arg("-c")
        .arg("import pathlib, sys, time\nmine = pathlib.Path(sys.argv[1])\ntime.sleep(0.4)\nmine.write_text('late', encoding='utf-8')\n")
        .arg(&marker);
    let mut first = SpawnedProcess::spawn(
        first,
        None,
        Some(Duration::from_millis(150)),
        64 * 1024,
        OverflowPolicy::Truncate,
    )
    .expect("spawn first");

    let mut second = Command::new(&program);
    second.arg("-c").arg("import time\ntime.sleep(0.6)\n");
    let mut second = SpawnedProcess::spawn(
        second,
        None,
        Some(Duration::from_secs(5)),
        64 * 1024,
        OverflowPolicy::Truncate,
    )
    .expect("spawn second");

    let _ = second.wait(None).expect("wait second");
    let marker_exists = marker.exists();
    let outcome = first.wait(None).expect("wait first");
    assert!(
        !marker_exists,
        "waiting for another task postponed the first task's deadline"
    );
    match outcome {
        WaitOutcome::Terminal(output) => {
            assert_eq!(output.termination, Termination::TimedOut);
        }
        WaitOutcome::WaitTimeout => panic!("wait without a budget must not time out"),
    }
}

#[test]
fn deadline_is_enforced_while_task_is_not_polled() {
    let dir = tempfile::tempdir().expect("tempdir");
    let marker = dir.path().join("late.marker");
    let mut command = Command::new(python_program());
    command
        .arg("-c")
        .arg("import pathlib, sys, time\nmine = pathlib.Path(sys.argv[1])\ntime.sleep(0.8)\nmine.write_text('late', encoding='utf-8')\n")
        .arg(&marker);
    let mut task = SpawnedProcess::spawn(
        command,
        None,
        Some(Duration::from_millis(150)),
        64 * 1024,
        OverflowPolicy::Truncate,
    )
    .expect("spawn");

    std::thread::sleep(Duration::from_millis(1200));
    let marker_exists = marker.exists();
    let outcome = task.wait(None).expect("wait");
    assert!(
        !marker_exists,
        "the deadline was not enforced without polling"
    );
    match outcome {
        WaitOutcome::Terminal(output) => {
            assert_eq!(output.termination, Termination::TimedOut);
        }
        WaitOutcome::WaitTimeout => panic!("wait without a budget must not time out"),
    }
}

#[test]
fn output_overflow_is_enforced_while_task_is_not_polled() {
    let dir = tempfile::tempdir().expect("tempdir");
    let marker = dir.path().join("late.marker");
    let mut command = Command::new(python_program());
    command
        .arg("-c")
        .arg("import pathlib, sys, time\nmine = pathlib.Path(sys.argv[1])\nsys.stdout.write('x' * 2048)\nsys.stdout.flush()\ntime.sleep(0.8)\nmine.write_text('late', encoding='utf-8')\n")
        .arg(&marker);
    let mut task = SpawnedProcess::spawn(
        command,
        None,
        Some(Duration::from_secs(5)),
        1024,
        OverflowPolicy::Fail,
    )
    .expect("spawn");

    std::thread::sleep(Duration::from_millis(1200));
    let marker_exists = marker.exists();
    let error = task.wait(None).expect_err("overflow must be an error");
    assert!(
        !marker_exists,
        "the output overflow was not enforced without polling"
    );
    assert!(matches!(
        error,
        ProcessError::OutputTooLarge { limit: 1024 }
    ));
}

#[test]
fn fail_overflow_is_not_running_and_repeat_wait_stays_error() {
    let mut command = Command::new(python_program());
    command
        .arg("-c")
        .arg("import sys\nsys.stdout.write('x' * 2048)\nsys.stdout.flush()\n");
    let mut task = SpawnedProcess::spawn(
        command,
        None,
        Some(Duration::from_secs(5)),
        1024,
        OverflowPolicy::Fail,
    )
    .expect("spawn");
    let first = task.wait(None).expect_err("overflow must be an error");
    assert!(matches!(
        first,
        ProcessError::OutputTooLarge { limit: 1024 }
    ));
    assert!(
        !task.is_running(),
        "a Fail-overflow task must not keep reporting running"
    );
    let second = task
        .wait(None)
        .expect_err("repeat wait must stay an overflow error");
    assert!(matches!(
        second,
        ProcessError::OutputTooLarge { limit: 1024 }
    ));
}

#[test]
fn quick_exit_combined_output_limit_is_an_error() {
    let mut command = Command::new(python_program());
    command.arg("-c").arg(
        "import sys\nsys.stdout.write('a' * 600)\nsys.stderr.write('b' * 600)\nsys.stdout.flush()\nsys.stderr.flush()\n",
    );
    let mut task = SpawnedProcess::spawn(
        command,
        None,
        Some(Duration::from_secs(5)),
        1024,
        OverflowPolicy::Fail,
    )
    .expect("spawn");
    let error = task
        .wait(None)
        .expect_err("combined overflow must be an error");
    assert!(matches!(
        error,
        ProcessError::OutputTooLarge { limit: 1024 }
    ));
    assert!(!task.is_running());
}
