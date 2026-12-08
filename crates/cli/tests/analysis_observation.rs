//! Public Analysis and Observation black-box contracts (spec/analysis.md,
//! spec/observation.md).
#[path = "support/stdlib.rs"]
pub mod stdlib_support;

#[path = "support/observation.rs"]
pub mod observation;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

static COUNTER: AtomicU32 = AtomicU32::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "marqdo-protocol-test-{}-{id}-{tag}",
            std::process::id()
        ));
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

fn cli(dir: &Path, args: &[&str]) -> Output {
    stdlib_support::cli_command()
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run marqdo")
}

fn write(dir: &Path, name: &str, source: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, source).unwrap();
    path
}

const PROGRAM: &str = r#"# @knowledge 数学

## @exec 加一

`params(n)`

`return n + 1`

## @exec main

`结果 = 加一(41)`

`打印("secret-value")`

`return 结果`
"#;

#[test]
fn analysis_is_deterministic_and_has_stable_semantic_nodes() {
    let dir = TempDir::new("analysis");
    write(dir.path(), "index.mq.md", PROGRAM);
    let first = dir.path().join("first.json");
    let second = dir.path().join("second.json");
    for path in [&first, &second] {
        let output = cli(
            dir.path(),
            &[
                "check",
                "index.mq.md",
                "--refs",
                "--emit",
                path.to_str().unwrap(),
            ],
        );
        assert_eq!(
            output.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let first_bytes = std::fs::read(&first).unwrap();
    let second_bytes = std::fs::read(&second).unwrap();
    assert_eq!(first_bytes, second_bytes, "analysis must be deterministic");

    let analysis: serde_json::Value = serde_json::from_slice(&first_bytes).unwrap();
    assert_eq!(analysis["schema"], "marqdo.analysis");
    assert!(analysis.get("schema_version").is_none());
    let module = &analysis["modules"][0];
    assert_eq!(module["id"], "root:default::index.mq.md");
    assert_eq!(module["package_instance_id"], "root:default");
    assert!(
        analysis["project"]["root_id"]
            .as_str()
            .unwrap_or_default()
            .starts_with("sha256:"),
        "standalone documents use a workspace snapshot identity"
    );
    assert_eq!(analysis["project"]["identity_kind"], "workspace_snapshot");
    assert_eq!(module["functions"].as_array().unwrap().len(), 2);
    let main = module["functions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|function| function["local_name"] == "main")
        .unwrap();
    let body = main["body"].as_array().unwrap();
    assert_eq!(body.last().unwrap()["kind"], "return");
    let calls = module["calls"].as_array().unwrap();
    assert!(calls.iter().any(|call| call["state"] == "function"
        && call["target"] == "root:default::index.mq.md::数学.加一"));

    // Independent Python consumer, if available.
    let consumer = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("tests/consumers/analysis_consumer.py");
    if let Ok(output) = Command::new("python3").arg(&consumer).arg(&first).output() {
        assert_eq!(
            output.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).starts_with("functions="));
    }
}

#[test]
fn analysis_identity_is_location_independent() {
    let first = TempDir::new("analysis-identity-a");
    let second = TempDir::new("analysis-identity-b");
    let source = "## @exec main\n\n`x = 1`\n\n`return x`\n";
    for dir in [&first, &second] {
        write(
            dir.path(),
            "marqdo.yaml",
            "project:\n  name: doc\n  version: 0.1.0\n",
        );
        write(dir.path(), "index.mq.md", source);
    }
    let mut bytes = Vec::new();
    for dir in [&first, &second] {
        let target = dir.path().join("analysis.json");
        let output = cli(
            dir.path(),
            &["check", "index.mq.md", "--emit", target.to_str().unwrap()],
        );
        assert_eq!(
            output.status.code(),
            Some(0),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        bytes.push(std::fs::read(&target).unwrap());
    }
    assert_eq!(
        bytes[0], bytes[1],
        "moving a project must not change Analysis bytes"
    );
    let text = String::from_utf8(bytes[0].clone()).unwrap();
    assert!(
        !text.contains(first.path().to_str().unwrap()),
        "machine path leaked into Analysis"
    );
    let analysis: serde_json::Value = serde_json::from_slice(&bytes[0]).unwrap();
    assert_eq!(analysis["project"]["root_id"], "root:doc@0.1.0");
    assert_eq!(analysis["project"]["identity_kind"], "manifest");
}

#[test]
fn analysis_projects_memory_place_targets_additively() {
    let dir = TempDir::new("analysis-place");
    let source =
        "## @exec main\n\n`内存 = memory.new(1, 2)`\n\n`内存[0] = 7`\n\n`return 内存[0]`\n";
    write(dir.path(), "index.mq.md", source);
    let target = dir.path().join("analysis.json");
    let output = cli(
        dir.path(),
        &["check", "index.mq.md", "--emit", target.to_str().unwrap()],
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let analysis: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&target).unwrap()).unwrap();
    let body = analysis["modules"][0]["functions"][0]["body"]
        .as_array()
        .expect("body is an array");
    assert_eq!(body[0]["target"], "内存");
    assert_eq!(body[1]["target"]["kind"], "index");
    assert_eq!(body[1]["target"]["base"]["kind"], "variable");
    assert_eq!(body[1]["target"]["index"]["kind"], "literal");
    assert_eq!(body[1]["target"]["index"]["type"], "int");
}

#[test]
fn analysis_projects_addressable_formula_and_code_resources() {
    let dir = TempDir::new("analysis-resources");
    let source = r#"## @exec calc

`params(x)`

$$A = x + 1$$

```python
print(1)
```

`return x`
"#;
    write(
        dir.path(),
        "marqdo.yaml",
        "project:\n  name: res\n  version: 0.1.0\n",
    );
    write(dir.path(), "index.mq.md", source);
    let target = dir.path().join("analysis.json");
    let output = cli(
        dir.path(),
        &["check", "index.mq.md", "--emit", target.to_str().unwrap()],
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let analysis: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&target).unwrap()).unwrap();
    let resources = analysis["modules"][0]["resources"].as_array().unwrap();
    assert_eq!(resources.len(), 2, "{resources:?}");
    let formula = resources
        .iter()
        .find(|resource| resource["kind"] == "formula")
        .unwrap();
    let code = resources
        .iter()
        .find(|resource| resource["kind"] == "code")
        .unwrap();
    assert_eq!(
        formula["id"],
        "root:res@0.1.0::index.mq.md#resource:formula-1"
    );
    assert_eq!(code["id"], "root:res@0.1.0::index.mq.md#resource:code-1");
    assert_eq!(formula["module_id"], "root:res@0.1.0::index.mq.md");
    assert_eq!(formula["language"], serde_json::Value::Null);
    assert_eq!(code["language"], "python");
    assert_eq!(formula["content_digest"].as_str().unwrap().len(), 64);
    assert_eq!(code["content_digest"].as_str().unwrap().len(), 64);
    let source = analysis["modules"][0]["source"]
        .as_str()
        .expect("exact source is public");
    assert!(source.contains("A = x + 1"));
    assert_eq!(
        source.len(),
        analysis["modules"][0]["source_digest"]
            .as_str()
            .map(|_| source.len())
            .unwrap_or(0)
    );
}

#[test]
fn snapshot_budget_truncates_long_loops_without_failing_the_run() {
    let dir = TempDir::new("trace-budget");
    write(
        dir.path(),
        "index.mq.md",
        "## @exec main\n\n`i = 0`\n\n`while i < 500`\n\n`i = i + 1`\n\n`end`\n\n`return i`\n",
    );
    let trace_path = dir.path().join("trace.json");
    let output = cli(
        dir.path(),
        &[
            "run",
            "index.mq.md",
            "--observation-file",
            trace_path.to_str().unwrap(),
            "--observe-max-events",
            "20",
        ],
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let trace: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&trace_path).unwrap()).unwrap();
    assert!(trace.get("schema_version").is_none());
    assert_eq!(trace["run"]["status"], "ok");
    assert_eq!(
        trace["events"][0]["payload"]["limits"]["max_observation_events"],
        20
    );
    assert_eq!(trace["capture"]["truncated"]["reason"], "event_budget");
    assert_eq!(trace["capture"]["truncated"]["limit"], 20);
    let events = trace["events"].as_array().unwrap();
    assert_eq!(events.len(), 24);
    assert_eq!(events[22]["kind"], "observation.truncated");
    assert_eq!(events[23]["kind"], "run.completed");
    let mut previous = None;
    for event in events {
        let seq = event["seq"].as_u64().unwrap();
        if let Some(previous) = previous {
            assert!(seq > previous);
        }
        previous = Some(seq);
    }
}

#[test]
fn failed_check_removes_stale_analysis() {
    let dir = TempDir::new("analysis-error");
    write(dir.path(), "bad.mq.md", "## @exec main\n\n`return x +`\n");
    let target = dir.path().join("analysis.json");
    std::fs::write(&target, "stale").unwrap();
    let output = cli(
        dir.path(),
        &["check", "bad.mq.md", "--emit", target.to_str().unwrap()],
    );
    assert_eq!(output.status.code(), Some(1));
    assert!(!target.exists(), "stale success artifact must be removed");
}

#[test]
fn check_that_cannot_load_the_project_removes_stale_analysis() {
    let dir = TempDir::new("analysis-load-error");
    write(dir.path(), "index.mq.md", "## @exec main\n\n`return 1`\n");
    let target = dir.path().join("analysis.json");
    let first = cli(
        dir.path(),
        &["check", "index.mq.md", "--emit", target.to_str().unwrap()],
    );
    assert_eq!(first.status.code(), Some(0), "{first:?}");
    assert!(target.exists());

    // The load failure happens before the compile-error cleanup branch, so the
    // remove must also cover the prepare path.
    let failed = cli(
        dir.path(),
        &["check", "missing.mq.md", "--emit", target.to_str().unwrap()],
    );
    assert_ne!(failed.status.code(), Some(0), "{failed:?}");
    assert!(
        !target.exists(),
        "a load failure must not leave the previous Analysis in place"
    );
}

#[test]
fn snapshot_records_calls_effects_and_status_without_secrets() {
    if stdlib_support::try_bundle_dir().is_none() {
        eprintln!("SKIP: the print effect needs an external stdlib Bundle (combination lane)");
        return;
    }
    let dir = TempDir::new("trace");
    write(dir.path(), "index.mq.md", PROGRAM);
    let trace_path = dir.path().join("trace.json");
    let output = cli(
        dir.path(),
        &[
            "run",
            "index.mq.md",
            "--observation-file",
            trace_path.to_str().unwrap(),
        ],
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = std::fs::read_to_string(&trace_path).unwrap();
    assert!(
        !text.contains("secret-value"),
        "values must not be recorded"
    );
    let trace: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(trace["schema"], "marqdo.observation");
    assert!(trace.get("schema_version").is_none());
    assert_eq!(trace["run"]["status"], "ok");
    assert_eq!(
        trace["events"][1]["payload"]["entry"],
        "root:default::index.mq.md::main"
    );
    let events = trace["events"].as_array().unwrap();
    assert!(events.iter().any(|event| event["kind"] == "call.enter"
        && event["payload"]["module_id"] == "root:default::index.mq.md"));
    assert!(events.iter().any(|event| event["kind"] == "effect"));
    assert!(events.iter().any(|event| event["kind"] == "call.exit"));
    let mut previous = None;
    for event in events {
        let seq = event["seq"].as_u64().unwrap();
        if let Some(previous) = previous {
            assert!(seq > previous);
        }
        previous = Some(seq);
    }

    // Error runs still write a terminal trace.
    write(dir.path(), "bad.mq.md", "## @exec main\n\n`x = 1 // 0`\n");
    let error_trace = dir.path().join("error-trace.json");
    let output = cli(
        dir.path(),
        &[
            "run",
            "bad.mq.md",
            "--observation-file",
            error_trace.to_str().unwrap(),
        ],
    );
    assert_eq!(output.status.code(), Some(1));
    let trace: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&error_trace).unwrap()).unwrap();
    assert_eq!(trace["run"]["status"], "error");
    assert_eq!(
        trace["events"].as_array().unwrap().last().unwrap()["payload"]["error"]["code"],
        "runtime.division_by_zero"
    );
}

#[test]
fn multi_arm_branch_preserves_analysis_and_carrier_positions() {
    let dir = TempDir::new("else-if");
    let source = r#"## @exec 分类

`params(数值: Int)`

1. `if 数值 < 0`

   `return -1`

2. **else if 数值 == 0**

   `return 0`

> *else if 数值 == 1*
>
> `return 1`

`else`

`return 2`

`end`
"#;
    write(dir.path(), "index.mq.md", source);
    let output = cli(
        dir.path(),
        &["check", "index.mq.md", "--emit", "analysis.json"],
    );
    assert!(output.status.success(), "{output:?}");
    let analysis: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("analysis.json")).unwrap()).unwrap();
    assert!(analysis.get("schema_version").is_none());
    assert_eq!(analysis["producer"]["markdown_profile"], "marqdo.md.v1");
    let branch = &analysis["modules"][0]["functions"][0]["body"][0];
    assert_eq!(branch["kind"], "branch");
    let arms = branch["arms"].as_array().unwrap();
    assert_eq!(arms.len(), 4);
    for (arm, carrier) in arms.iter().zip([
        "`if 数值 < 0`",
        "**else if 数值 == 0**",
        "*else if 数值 == 1*",
        "`else`",
    ]) {
        let start = source.find(carrier).unwrap();
        let expected = serde_json::json!({"start": start, "end": start + carrier.len()});
        assert_eq!(arm["span"], expected);
        assert_eq!(arm["condition_span"], expected);
    }
    for (input, expected) in [("-3", "-1"), ("0", "0"), ("1", "1"), ("9", "2")] {
        let output = cli(
            dir.path(),
            &[
                "call",
                "index.mq.md",
                "分类",
                "--arg",
                &format!("数值={input}"),
                "--output",
                "json",
            ],
        );
        assert!(output.status.success(), "{output:?}");
        let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(observation::terminal(&result)["value"]["decimal"], expected);
    }
}

#[test]
fn an_imported_loop_transfer_uses_current_schema_and_keeps_the_else_if_call_edge() {
    let dir = TempDir::new("imported-loop");
    write(
        dir.path(),
        "gate.mq.md",
        "## @exec enabled\n\n`while true`\n\n`break`\n\n`end`\n\n`return true`\n",
    );
    write(
        dir.path(),
        "index.mq.md",
        r#"---
import:
  gate: "./gate.mq.md"
---

## @exec main

`if false`

`return 0`

`else if gate.enabled()`

`return 1`

`end`
"#,
    );
    let result = cli(
        dir.path(),
        &["check", "index.mq.md", "--emit", "analysis.json"],
    );
    assert!(result.status.success(), "{result:?}");
    let analysis: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.path().join("analysis.json")).unwrap()).unwrap();
    assert!(analysis.get("schema_version").is_none());
    let root = analysis["modules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|module| module["relative_path"] == "index.mq.md")
        .unwrap();
    let calls = root["calls"].as_array().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["state"], "function");
    assert!(calls[0]["target"]
        .as_str()
        .unwrap()
        .ends_with("::gate.mq.md::enabled"));
}

#[test]
fn invalid_loop_control_rejects_check_and_does_not_execute_the_function() {
    let dir = TempDir::new("invalid-loop");
    write(
        dir.path(),
        "index.mq.md",
        "## @exec main\n\n`打印(\"unreachable output\")`\n\n`break`\n",
    );
    write(dir.path(), "stale.json", "previous output");
    let checked = cli(
        dir.path(),
        &["check", "index.mq.md", "--emit", "stale.json", "--json"],
    );
    assert_eq!(checked.status.code(), Some(1), "{checked:?}");
    assert!(String::from_utf8_lossy(&checked.stdout).contains("sem.break_outside_loop"));
    assert!(!String::from_utf8_lossy(&checked.stdout).contains("unreachable output"));
    assert!(!dir.path().join("stale.json").exists());

    let run = cli(dir.path(), &["run", "index.mq.md"]);
    assert_eq!(run.status.code(), Some(1), "{run:?}");
    assert!(run.stdout.is_empty());
}

#[test]
fn snapshot_records_core_calls_without_any_stdlib() {
    let dir = TempDir::new("trace-core");
    write(
        dir.path(),
        "index.mq.md",
        r#"## @exec 加一

`params(n)`

`return n + 1`

## @exec main

`结果 = 加一(41)`

`return 结果`
"#,
    );
    let trace_path = dir.path().join("trace.json");
    let output = cli(
        dir.path(),
        &[
            "run",
            "index.mq.md",
            "--observation-file",
            trace_path.to_str().unwrap(),
        ],
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let trace: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&trace_path).unwrap()).unwrap();
    assert_eq!(trace["schema"], "marqdo.observation");
    assert!(trace.get("schema_version").is_none());
    assert_eq!(trace["run"]["status"], "ok");
    let events = trace["events"].as_array().unwrap();
    assert!(events.iter().any(|event| event["kind"] == "call.enter"
        && event["payload"]["module_id"] == "root:default::index.mq.md"));
    assert!(events.iter().any(|event| event["kind"] == "call.exit"));
    let mut previous = None;
    for event in events {
        let seq = event["seq"].as_u64().unwrap();
        if let Some(previous) = previous {
            assert!(seq > previous);
        }
        previous = Some(seq);
    }
}
