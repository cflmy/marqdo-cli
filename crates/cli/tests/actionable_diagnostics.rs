//! Real-binary actionable diagnostics (marqdo#160, ADR-0076).
//!
//! These drive the public CLI and assert the contract rather than message
//! wording: stable codes and exit codes, real usage, real candidates/signature
//! facts, a suggested argv that actually parses, legal `#` file names that are
//! not split, ambiguity that is not auto-resolved, no faked run stream on a
//! usage failure, and one text/machine instance.

#[path = "support/stdlib.rs"]
pub mod stdlib_support;

use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::Value;

static COUNTER: AtomicU32 = AtomicU32::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "marqdo-actionable-diagnostics-{}-{id}-{tag}",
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

fn cli(args: &[&str], dir: &Path) -> Output {
    stdlib_support::cli_command()
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

fn text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn stdout_json(output: &Output) -> Value {
    serde_json::from_str(&stdout(output))
        .unwrap_or_else(|error| panic!("stdout is not JSON ({error}): {}", stdout(output)))
}

const PROGRAM: &str =
    "# 演示\n\n## @exec 求和\n\n`params(加数: Int, 被加数: Int)`\n\n`return 被加数 + 加数`\n";

const SYNTAX_ERROR: &str =
    "# 演示\n\n## @exec 求和\n\n`params(加数: Int)`\n\n`return 加数 + 加书`\n";

#[test]
fn call_file_hash_gives_a_real_split_suggestion_and_no_run_stream() {
    let dir = TempDir::new("joined");
    dir.write("sum.mq.md", PROGRAM);
    let observation = dir.path().join("should-not-exist.json");
    let output = cli(
        &[
            "call",
            "sum.mq.md#求和",
            "--output",
            "json",
            "--observation-file",
            observation.to_str().unwrap(),
        ],
        dir.path(),
    );
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(
        !observation.exists(),
        "a usage failure must not publish an observation snapshot"
    );
    let stderr = text(&output);
    assert!(stderr.contains("cli.call.invalid_target"), "{stderr}");
    assert!(stderr.contains("reason:"), "{stderr}");
    assert!(stderr.contains("retry: conditional"), "{stderr}");
    assert!(
        stderr.contains("marqdo inspect sum.mq.md --signature"),
        "{stderr}"
    );
    // The suggested argv must actually parse and run.
    let inspect = cli(&["inspect", "sum.mq.md", "--signature"], dir.path());
    assert!(
        inspect.status.success(),
        "suggested inspect failed: {}",
        text(&inspect)
    );
    assert!(stdout(&inspect).contains("求和"), "{}", stdout(&inspect));
}

#[test]
fn a_legal_hash_file_name_is_never_split() {
    let dir = TempDir::new("legal-hash");
    dir.write(
        "weird#name.mq.md",
        "# 演示\n\n## @exec 求和\n\n`params(a: Int, b: Int)`\n\n`return a + b`\n\n## @exec main\n\n`return 求和(a=1, b=2)`\n",
    );
    // Two real positional arguments, including a file whose name contains `#`.
    let output = cli(&["call", "weird#name.mq.md", "main"], dir.path());
    assert_eq!(
        output.status.code(),
        Some(0),
        "legal `#` file name was treated as a joined target: {}",
        text(&output)
    );
}

#[test]
fn ambiguous_join_lists_both_real_candidates_without_choosing() {
    let dir = TempDir::new("ambiguous");
    dir.write("amb.mq.md", "# 演示\n\n## @exec main\n\n`return 1`\n");
    // A legal file whose literal name contains `#`.
    dir.write("amb.mq.md#fun", "# 演示\n\n## @exec main\n\n`return 1`\n");
    let output = cli(&["call", "amb.mq.md#fun"], dir.path());
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let stderr = text(&output);
    assert!(stderr.contains("cli.call.invalid_target"), "{stderr}");
    assert!(stderr.contains("amb.mq.md#fun"), "{stderr}");
    assert!(stderr.contains("amb.mq.md"), "{stderr}");
    assert!(
        stderr.contains("choose") || stderr.contains("candidate"),
        "{stderr}"
    );
}

#[test]
fn missing_unknown_and_invalid_invocations_name_the_real_usage() {
    let dir = TempDir::new("usage");
    dir.write("sum.mq.md", PROGRAM);
    let missing = cli(&["call"], dir.path());
    assert_eq!(missing.status.code(), Some(2));
    let stderr = text(&missing);
    assert!(stderr.contains("cli.missing_argument"), "{stderr}");
    assert!(stderr.contains("Usage: marqdo call"), "{stderr}");
    assert!(stderr.contains("retry: conditional"), "{stderr}");

    let unknown = cli(&["call", "sum.mq.md", "求和", "--bogus"], dir.path());
    assert_eq!(unknown.status.code(), Some(2));
    let stderr = text(&unknown);
    assert!(stderr.contains("cli.unknown_option"), "{stderr}");
    assert!(stderr.contains("Usage: marqdo call"), "{stderr}");
    assert!(stderr.contains("marqdo call --help"), "{stderr}");

    let command = cli(&["frobnicate"], dir.path());
    assert_eq!(command.status.code(), Some(2));
    let stderr = text(&command);
    assert!(stderr.contains("cli.unknown_command"), "{stderr}");
    assert!(stderr.contains("marqdo --help"), "{stderr}");
    assert!(stderr.contains("marqdo tool install"), "{stderr}");

    // Help/version are not failures and keep zero exit.
    let help = cli(&["call", "--help"], dir.path());
    assert_eq!(help.status.code(), Some(0));
    assert!(stdout(&help).contains("Usage: marqdo call"));
}

#[test]
fn symbol_typo_lists_real_visible_candidates_in_text_and_machine_output() {
    let dir = TempDir::new("symbol");
    dir.write("typo.mq.md", SYNTAX_ERROR);
    let text_output = cli(&["check", "typo.mq.md"], dir.path());
    assert_eq!(text_output.status.code(), Some(1));
    let stderr = text(&text_output);
    assert!(stderr.contains("symbol.unknown"), "{stderr}");
    assert!(stderr.contains("reason:"), "{stderr}");
    assert!(stderr.contains("candidate: 加数"), "{stderr}");
    assert!(stderr.contains("retry: conditional"), "{stderr}");

    let json_output = cli(&["check", "typo.mq.md", "--json"], dir.path());
    assert_eq!(json_output.status.code(), Some(1));
    let payload = stdout_json(&json_output);
    let diagnostic = payload["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|diagnostic| diagnostic["code"] == "symbol.unknown")
        .expect("symbol.unknown diagnostic");
    let entry = &diagnostic["extensions"]["marqdo.diagnostic.guidance"];
    assert_eq!(entry["critical"], false);
    assert_eq!(entry["data"]["retry"], "conditional");
    let candidates = entry["data"]["suggestions"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|suggestion| suggestion["candidates"].as_array())
        .expect("candidate suggestion");
    assert!(candidates.iter().any(|candidate| candidate["id"] == "加数"));
    // Text and machine output project the same instance: the candidate shown
    // in text is the candidate present in the extension data.
    assert!(text(&text_output).contains(candidates[0]["id"].as_str().unwrap()));
}

#[test]
fn compile_arity_reports_the_real_signature_and_exit_code() {
    let dir = TempDir::new("arity");
    dir.write(
        "arity.mq.md",
        "# 演示\n\n## @exec 求和\n\n`params(a: Int, b: Int)`\n\n`return a + b`\n\n## @exec main\n\n`return 求和(1)`\n",
    );
    let output = cli(&["check", "arity.mq.md"], dir.path());
    assert_eq!(output.status.code(), Some(1));
    let stderr = text(&output);
    assert!(stderr.contains("call.arity"), "{stderr}");
    assert!(stderr.contains("a: Int, b: Int"), "{stderr}");
    assert!(stderr.contains("expected:"), "{stderr}");
    assert!(stderr.contains("actual:"), "{stderr}");
}

#[test]
fn runtime_failure_carries_guidance_in_the_observation_error() {
    let dir = TempDir::new("runtime");
    dir.write("div.mq.md", "# 演示\n\n## @exec main\n\n`return 1 / 0`\n");
    let output = cli(
        &["call", "div.mq.md", "main", "--output", "json"],
        dir.path(),
    );
    assert_eq!(output.status.code(), Some(1));
    let snapshot = stdout_json(&output);
    assert_eq!(snapshot["run"]["status"], "error");
    let terminal = snapshot["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|event| event["kind"] == "run.failed")
        .expect("run.failed");
    let error = &terminal["payload"]["error"];
    assert_eq!(error["code"], "runtime.division_by_zero");
    let entry = &error["extensions"]["marqdo.diagnostic.guidance"];
    assert_eq!(entry["critical"], false);
    assert_eq!(entry["data"]["retry"], "conditional");
    // The text projection shows the same fact and never claims success.
    let stderr = text(&output);
    assert!(stderr.contains("runtime.division_by_zero"), "{stderr}");
    assert!(stderr.contains("reason: division by zero"), "{stderr}");
    assert!(!stderr.contains("run.completed"), "{stderr}");
}

#[test]
fn usage_failure_is_never_machine_success_or_a_fake_observation() {
    let dir = TempDir::new("no-fake");
    dir.write("sum.mq.md", PROGRAM);
    // A usage failure requested machine output; the contract keeps it a usage
    // failure with no protocol stream.
    let output = cli(&["call", "sum.mq.md#求和", "--output", "json"], dir.path());
    assert_eq!(output.status.code(), Some(2));
    assert!(stdout(&output).is_empty(), "{}", stdout(&output));
    assert!(text(&output).contains("cli.call.invalid_target"));
}

#[test]
fn prepare_failures_offer_guidance_without_leaking_host_paths() {
    let dir = TempDir::new("prepare");
    let output = cli(&["check", "missing.mq.md"], dir.path());
    assert_eq!(output.status.code(), Some(2));
    let stderr = text(&output);
    assert!(stderr.contains("project.load"), "{stderr}");
    assert!(stderr.contains("reason:"), "{stderr}");
    assert!(stderr.contains("no program was executed"), "{stderr}");
    // The message names the caller-relative path, never a host absolute path.
    assert!(!stderr.contains("$HOME/marqdo"), "{stderr}");
}
