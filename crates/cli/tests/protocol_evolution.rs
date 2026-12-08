//! Baseline compatibility matrix for ADR-0077 / marqdo#161.
//!
//! These tests drive the real CLI binary and the independent Python consumers
//! checked into `tests/consumers`. They prove the parts of the issue's §10
//! matrix that the current integration can execute locally:
//!
//! * the versionless current contracts (stable identity plus named
//!   capabilities) and the real offline capability report;
//! * a baseline same-contract consumer keeps working when an unknown
//!   non-critical extension appears, and rejects an unknown critical one;
//! * extension wrapper/budget/lifecycle rules fail closed;
//! * a new non-critical Observation extension event keeps the sequence and
//!   terminal valid for an unchanged baseline consumer;
//! * duplicate JSON members and the retired versioned shape are rejected
//!   explicitly, with no probe or legacy decode;
//! * the Analysis digest binding still covers the exact emitted bytes.
//!
//! Cases that need a component outside this repository (View/MQDH release
//! combinations) are recorded as UNVERIFIED in the issue evidence, never faked
//! here.

#[path = "support/stdlib.rs"]
pub mod stdlib_support;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{json, Value};

static COUNTER: AtomicU32 = AtomicU32::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "marqdo-protocol-evolution-{}-{id}-{tag}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn write(&self, name: &str, source: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, source).unwrap();
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/cli has a parent")
        .parent()
        .expect("crates has a parent")
        .to_path_buf()
}

fn cli(args: &[&str], dir: &Path) -> Output {
    stdlib_support::cli_command()
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

const PROGRAM: &str = "# 演示\n\n## @exec 求和\n\n`params(加数: Int, 被加数: Int)`\n\n`return 被加数 + 加数`\n\n## @exec main\n\n`return 求和(加数=1, 被加数=2)`\n";

fn emit_analysis(dir: &Path) -> PathBuf {
    dir.join("analysis.json")
}

fn emit(dir: &Path) -> Value {
    let path = emit_analysis(dir);
    let output = cli(
        &["check", "index.mq.md", "--emit", path.to_str().unwrap()],
        dir,
    );
    assert!(output.status.success(), "{output:?}");
    serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap()
}

fn run_observation(dir: &Path) -> PathBuf {
    let path = dir.join("observation.json");
    let output = cli(
        &[
            "run",
            "index.mq.md",
            "--output",
            "json",
            "--observation-file",
            path.to_str().unwrap(),
        ],
        dir,
    );
    assert!(output.status.success(), "{output:?}");
    path
}

fn python_available() -> bool {
    Command::new("python3")
        .args(["-c", "import jsonschema"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn analysis_consumer(path: &Path) -> Output {
    Command::new("python3")
        .arg(repo_root().join("tests/consumers/analysis_consumer.py"))
        .arg(path)
        .output()
        .expect("run analysis consumer")
}

fn observation_consumer(snapshot: &Path, schema: bool) -> Output {
    let mut command = Command::new("python3");
    command
        .arg(repo_root().join("tests/consumers/observation_consumer.py"))
        .arg("--snapshot")
        .arg(snapshot);
    if schema {
        command.arg("--validate-schema");
    }
    command.output().expect("run observation consumer")
}

fn protocol_validator(analysis: &Path, observation: &Path) -> Output {
    Command::new("python3")
        .arg(repo_root().join("tests/consumers/validate_protocols.py"))
        .arg(analysis)
        .arg(observation)
        .arg(repo_root().join("examples/tool-unknown-name/tool.json"))
        .output()
        .expect("run protocol validator")
}

fn write_json(path: &Path, value: &Value) {
    std::fs::write(path, serde_json::to_vec_pretty(value).unwrap()).unwrap();
}

fn assert_consumer_accepts(analysis: &Path, label: &str) {
    let output = analysis_consumer(analysis);
    assert!(
        output.status.success(),
        "{label}: baseline consumer rejected the artifact: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn assert_consumer_rejects(analysis: &Path, label: &str) {
    let output = analysis_consumer(analysis);
    assert!(
        !output.status.success(),
        "{label}: baseline consumer accepted a violating artifact"
    );
}

#[test]
fn capability_report_is_versionless_and_identical_across_runs() {
    let dir = TempDir::new("report");
    dir.write("index.mq.md", PROGRAM);
    let analysis = emit(dir.path());
    assert_eq!(analysis["schema"], "marqdo.analysis");
    assert!(
        analysis.get("schema_version").is_none(),
        "the current Analysis contract has no version member"
    );
    // Absent and empty extensions are equivalent for the producer.
    assert!(
        analysis.get("extensions").is_none(),
        "an Analysis with no capability must omit `extensions`"
    );

    let first = cli(&["inspect", "--environment", "--json"], dir.path());
    let second = cli(&["inspect", "--environment", "--json"], dir.path());
    assert_eq!(first.status.code(), Some(0));
    assert_eq!(
        first.stdout, second.stdout,
        "capability report is not deterministic"
    );
    let report: Value = serde_json::from_slice(&first.stdout).unwrap();
    assert!(
        report.get("schema_version").is_none(),
        "the current environment report has no version member"
    );
    let protocols = &report["protocols"];
    for protocol in [
        "marqdo.analysis",
        "marqdo.observation",
        "marqdo.cli-tool",
        "marqdo.diagnostic",
    ] {
        let entry = protocols[protocol].as_object().unwrap();
        assert_eq!(
            entry.keys().map(String::as_str).collect::<Vec<_>>(),
            vec!["features"],
            "{protocol} must carry only capabilities"
        );
    }
    let features = protocols["marqdo.analysis"]["features"]
        .as_array()
        .unwrap()
        .iter()
        .map(|feature| feature.as_str().unwrap().to_string())
        .collect::<Vec<_>>();
    assert!(features.contains(&"marqdo.analysis.extensions".to_string()));
    assert!(features.contains(&"marqdo.diagnostic.guidance".to_string()));
    if python_available() {
        let report_path = dir.path().join("environment.json");
        std::fs::write(&report_path, &first.stdout).unwrap();
        let consumer = Command::new("python3")
            .arg(repo_root().join("tests/consumers/environment_consumer.py"))
            .arg(&report_path)
            .output()
            .expect("run environment consumer");
        assert!(
            consumer.status.success(),
            "environment consumer rejected the report: {}",
            String::from_utf8_lossy(&consumer.stderr)
        );
    }

    // The report is an offline installation fact: no absolute path, secret or
    // project content leaks in.
    let text = String::from_utf8_lossy(&first.stdout).to_lowercase();
    assert!(!text.contains("/root/"), "{text}");
    assert!(!text.contains("secret"), "{text}");
    assert!(!text.contains("api_key"), "{text}");
}

#[test]
fn baseline_consumer_accepts_unknown_non_critical_and_rejects_unknown_critical() {
    if !python_available() {
        eprintln!("python3 + jsonschema unavailable; consumer matrix skipped");
        return;
    }
    let dir = TempDir::new("extensions");
    dir.write("index.mq.md", PROGRAM);
    let analysis = emit(dir.path());
    assert_consumer_accepts(&emit_analysis(dir.path()), "current contract");

    // A same-contract producer adds one optional capability the baseline
    // consumer has never seen. The original task is still correct.
    let mut with_extension = analysis.clone();
    with_extension["extensions"] = json!({
        "com.example.metrics": {"critical": false, "data": {"sample": [1, 2]}}
    });
    let path = dir.path().join("analysis-noncritical.json");
    write_json(&path, &with_extension);
    assert_consumer_accepts(&path, "unknown non-critical extension");

    // An empty map has exactly the same meaning as an absent one.
    let mut empty = analysis.clone();
    empty["extensions"] = json!({});
    let path = dir.path().join("analysis-empty.json");
    write_json(&path, &empty);
    assert_consumer_accepts(&path, "empty extensions");

    // The same unknown capability marked critical must be rejected: a consumer
    // may not report success for semantics it does not understand.
    let mut critical = with_extension.clone();
    critical["extensions"]["com.example.metrics"]["critical"] = json!(true);
    let path = dir.path().join("analysis-critical.json");
    write_json(&path, &critical);
    assert_consumer_rejects(&path, "unknown critical extension");

    // Known capability with a critical flag that contradicts its contract.
    critical["extensions"] = json!({
        "marqdo.diagnostic.guidance": {"critical": true, "data": {"reason": "x"}}
    });
    let path = dir.path().join("analysis-guidance-critical.json");
    write_json(&path, &critical);
    assert_consumer_rejects(&path, "critical diagnostic guidance");

    // Known non-critical capability with a valid payload is accepted.
    let mut guidance = analysis.clone();
    guidance["extensions"] = json!({
        "marqdo.diagnostic.guidance": {
            "critical": false,
            "data": {
                "reason": "the entry function is inferred",
                "suggestions": [{
                    "kind": "inspect",
                    "applicability": "exact",
                    "message": "inspect the real signature",
                    "argv": ["marqdo", "inspect", "index.mq.md", "--signature"]
                }],
                "retry": "conditional"
            }
        }
    });
    let path = dir.path().join("analysis-guidance.json");
    write_json(&path, &guidance);
    assert_consumer_accepts(&path, "valid diagnostic guidance");

    // Wrapper, identity and budget violations fail closed.
    for (label, extensions) in [
        (
            "invalid capability identity",
            json!({"Not A Capability": {"critical": false, "data": null}}),
        ),
        (
            "wrapper extra member",
            json!({"com.example.one": {"critical": false, "data": null, "extra": 1}}),
        ),
    ] {
        let mut bad = analysis.clone();
        bad["extensions"] = extensions;
        let path = dir.path().join("analysis-bad-wrapper.json");
        write_json(&path, &bad);
        assert_consumer_rejects(&path, label);
    }

    let mut too_many = analysis.clone();
    too_many["extensions"] = json!((0..65)
        .map(|index| (
            format!("com.example.cap-{index}"),
            json!({"critical": false, "data": index}),
        ))
        .collect::<serde_json::Map<String, Value>>());
    let path = dir.path().join("analysis-too-many.json");
    write_json(&path, &too_many);
    assert_consumer_rejects(&path, "too many extensions");

    let mut oversized = analysis.clone();
    oversized["extensions"] = json!({
        "com.example.big": {"critical": false, "data": "x".repeat(256 * 1024 + 1)}
    });
    let path = dir.path().join("analysis-oversized.json");
    write_json(&path, &oversized);
    assert_consumer_rejects(&path, "oversized extension data");

    let mut deep = analysis.clone();
    let mut nested = json!(null);
    for _ in 0..40 {
        nested = json!([nested]);
    }
    deep["extensions"] = json!({
        "com.example.deep": {"critical": false, "data": nested}
    });
    let path = dir.path().join("analysis-deep.json");
    write_json(&path, &deep);
    assert_consumer_rejects(&path, "over-deep extension data");

    // The retired versioned shape is an explicit mismatch, not a probe target.
    // Both the beta.1 shape (version 4) and older shapes carry a member the
    // current contract does not define.
    for version in [4, 3] {
        let mut retired = analysis.clone();
        retired["schema_version"] = json!(version);
        let path = dir.path().join(format!("analysis-retired-{version}.json"));
        write_json(&path, &retired);
        assert_consumer_rejects(&path, "retired versioned Analysis");
    }
}

#[test]
fn duplicate_json_members_are_rejected_before_last_value_wins() {
    if !python_available() {
        eprintln!("python3 + jsonschema unavailable; duplicate-key matrix skipped");
        return;
    }
    let dir = TempDir::new("duplicate");
    dir.write("index.mq.md", PROGRAM);
    let analysis = emit(dir.path());
    run_observation(dir.path());

    let mut text = serde_json::to_string(&analysis).unwrap();
    text.pop(); // trailing `}`
    text.push_str(
        ",\"extensions\":{\"com.example.one\":{\"critical\":false,\"data\":1},\
         \"com.example.one\":{\"critical\":false,\"data\":2}}",
    );
    text.push('}');
    let analysis_path = dir.path().join("analysis-duplicate.json");
    std::fs::write(&analysis_path, text).unwrap();
    let output = protocol_validator(&analysis_path, &dir.path().join("observation.json"));
    assert!(
        !output.status.success(),
        "duplicate extension identity was accepted"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("duplicate"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn observation_extension_events_keep_sequence_and_terminal_for_baseline_consumer() {
    if !python_available() {
        eprintln!("python3 + jsonschema unavailable; observation matrix skipped");
        return;
    }
    let dir = TempDir::new("observation-extension");
    dir.write("index.mq.md", PROGRAM);
    let snapshot_path = run_observation(dir.path());
    let baseline = observation_consumer(&snapshot_path, true);
    assert!(baseline.status.success(), "{baseline:?}");

    let snapshot: Value = serde_json::from_slice(&std::fs::read(&snapshot_path).unwrap()).unwrap();
    let events = snapshot["events"].as_array().unwrap().clone();
    let last = events.len() - 1;
    assert_eq!(events[last]["kind"], "run.completed");
    assert!(snapshot.get("schema_version").is_none());

    // A retired version member on the snapshot or on an event is rejected; it
    // is not a probe target and there is no legacy reader.
    for (label, retired) in [
        ("snapshot", {
            let mut value = snapshot.clone();
            value["schema_version"] = json!(2);
            value
        }),
        ("event", {
            let mut value = snapshot.clone();
            value["events"][0]["schema_version"] = json!(2);
            value
        }),
    ] {
        let path = dir.path().join(format!("observation-retired-{label}.json"));
        write_json(&path, &retired);
        assert!(
            !observation_consumer(&path, true).status.success(),
            "a retired {label} version member was accepted"
        );
    }

    let extension_event = json!({
        "schema": "marqdo.observation",
        "run_id": snapshot["run"]["id"],
        "seq": last,
        "kind": "extension",
        "payload": {},
        "extensions": {
            "com.example.metrics": {"critical": false, "data": {"elapsed_ns": 10}}
        }
    });

    let mut extended_events = events.clone();
    extended_events.insert(last, extension_event.clone());
    for (index, event) in extended_events.iter_mut().enumerate() {
        event["seq"] = json!(index as u64);
    }
    let mut extended = snapshot.clone();
    extended["events"] = Value::Array(extended_events);
    let path = dir.path().join("observation-extended.json");
    write_json(&path, &extended);
    let accepted = observation_consumer(&path, true);
    assert!(
        accepted.status.success(),
        "baseline Observation consumer rejected a valid extension event: {}",
        String::from_utf8_lossy(&accepted.stderr)
    );

    // Extension before `run.started` is a lifecycle violation even though the
    // wrapper is well formed.
    let mut early = snapshot.clone();
    let mut early_events = events.clone();
    let mut event = extension_event.clone();
    event["seq"] = json!(1);
    early_events.insert(1, event);
    for (index, event) in early_events.iter_mut().enumerate() {
        event["seq"] = json!(index as u64);
    }
    early["events"] = Value::Array(early_events);
    let path = dir.path().join("observation-early.json");
    write_json(&path, &early);
    assert!(!observation_consumer(&path, true).status.success());

    // No event may follow the single terminal.
    let mut late = snapshot.clone();
    let mut late_events = events.clone();
    let mut event = extension_event.clone();
    event["seq"] = json!(late_events.len());
    late_events.push(event);
    late["events"] = Value::Array(late_events);
    let path = dir.path().join("observation-late.json");
    write_json(&path, &late);
    assert!(!observation_consumer(&path, true).status.success());

    // The extension event has an empty payload and exactly one entry.
    let mut bad_payload = extended.clone();
    bad_payload["events"][last]["payload"] = json!({"not": "empty"});
    let path = dir.path().join("observation-bad-payload.json");
    write_json(&path, &bad_payload);
    assert!(!observation_consumer(&path, true).status.success());

    let mut two_entries = extended;
    two_entries["events"][last]["extensions"]["com.example.other"] =
        json!({"critical": false, "data": null});
    let path = dir.path().join("observation-two-entries.json");
    write_json(&path, &two_entries);
    assert!(!observation_consumer(&path, true).status.success());
}

#[test]
fn analysis_digest_binds_the_exact_emitted_bytes_and_location_is_deterministic() {
    if !python_available() {
        eprintln!("python3 + jsonschema unavailable; digest matrix skipped");
        return;
    }
    let first = TempDir::new("determinism-a");
    let second = TempDir::new("determinism-b");
    first.write("index.mq.md", PROGRAM);
    second.write("index.mq.md", PROGRAM);
    let analysis_a = emit(first.path());
    let analysis_b = emit(second.path());
    assert_eq!(
        analysis_a, analysis_b,
        "Analysis must not depend on the checkout directory"
    );

    let snapshot_path = run_observation(first.path());
    let consumer = Command::new("python3")
        .arg(repo_root().join("tests/consumers/observation_consumer.py"))
        .arg("--snapshot")
        .arg(&snapshot_path)
        .arg("--analysis")
        .arg(emit_analysis(first.path()))
        .output()
        .unwrap();
    assert!(consumer.status.success(), "{consumer:?}");

    // Changing the artifact after the run invalidates the binding: a projection
    // with added bytes (even a capability) is not the original digest.
    let mut bytes = std::fs::read(emit_analysis(first.path())).unwrap();
    bytes.extend_from_slice(b"\n");
    std::fs::write(emit_analysis(first.path()), bytes).unwrap();
    let consumer = Command::new("python3")
        .arg(repo_root().join("tests/consumers/observation_consumer.py"))
        .arg("--snapshot")
        .arg(&snapshot_path)
        .arg("--analysis")
        .arg(emit_analysis(first.path()))
        .output()
        .unwrap();
    assert!(
        !consumer.status.success(),
        "a changed Analysis artifact was still accepted as the run binding"
    );
}
