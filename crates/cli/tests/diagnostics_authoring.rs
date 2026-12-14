//! Black-box authoring diagnostics for the CLI product (marqdo-cli#34).
//!
//! These tests drive the real binary through the public CLI. They pin the
//! contract that an author-facing diagnostic explains what the executable
//! payload actually is, which canonical callable a bad call resolved to, what
//! its real parameter list is and where that signature came from. The
//! machine-readable output must carry the same facts as the text output, and
//! warning-only checking must stay a success exit.
//!
//! Native Windows/PowerShell argument delivery is a separate platform lane; on
//! Unix the argument round-trip is exercised with Unicode, spaces, quotes and a
//! backslash. Foreign/process verification is not part of this file.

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
        // A Chinese path with spaces: argv and diagnostic rendering must not
        // depend on an ASCII, space-free working directory.
        let path = std::env::temp_dir().join(format!(
            "marqdo-诊断 测试-{}-{id}-{tag}",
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

fn cli(args: &[&str], dir: &Path) -> Output {
    stdlib_support::cli_command()
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap()
}

fn write(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn stdout_json(output: &Output) -> serde_json::Value {
    serde_json::from_str(&stdout(output))
        .unwrap_or_else(|error| panic!("stdout is not JSON ({error}): {}", stdout(output)))
}

fn diagnostics(json: &serde_json::Value) -> &[serde_json::Value] {
    json["diagnostics"]
        .as_array()
        .unwrap_or_else(|| panic!("no diagnostics array: {json}"))
}

fn find_diagnostic<'a>(json: &'a serde_json::Value, code: &str) -> &'a serde_json::Value {
    diagnostics(json)
        .iter()
        .find(|diagnostic| diagnostic["code"] == code)
        .unwrap_or_else(|| panic!("no `{code}` diagnostic: {json}"))
}

const INLINE_FORMULA: &str =
    "# 演示\n\n## @exec 圆面积\n\n`params(r: Float)`\n\n`面积 = pi * r * r`\n\n`return 面积`\n";

const MATH_FORMULA: &str = "# 演示\n\n## @exec 圆面积\n\n`params(r: Float)`\n\n面积公式：\n\n$$面积 = pi * r * r$$\n\n`return r`\n";

const INFERRED_FUNCTION: &str = "# 演示\n\n## @exec 求和\n\n`return 被加数 + 加数`\n\n## @exec main\n\n`return 求和(被加数=1, 加数=2)`\n";

const INFERRED_BAD_CALL: &str = "# 演示\n\n## @exec 求和\n\n`return 被加数 + 加数`\n\n## @exec main\n\n`return 求和(x=1, y=2)`\n";

#[test]
fn late_signature_reports_the_blocking_payload_across_heading_segments() {
    let dir = TempDir::new("signature-position");
    let path = dir.path().join("late.mq.md");
    let before = "# @exec 演示\n\n## 求和\n\n例如，在这里写 `0`。\n\n### @knowledge 说明\n\n`42`\n\n### @exec 计算\n\n`params(数)`\n\n`return 数`\n";
    write(&path, before);

    let output = cli(&["check", "late.mq.md"], dir.path());
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(stderr(&output).contains("the first executable payload of this Exec H2 is `0`"));

    let output = cli(&["check", "late.mq.md", "--json"], dir.path());
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    let value = stdout_json(&output);
    let diagnostic = find_diagnostic(&value, "sem.signature_position");
    assert_eq!(diagnostic["line"], 13);
    assert_eq!(diagnostic["related"][0]["line"], 5);
    let start = diagnostic["related"][0]["span"]["start"].as_u64().unwrap() as usize;
    let end = diagnostic["related"][0]["span"]["end"].as_u64().unwrap() as usize;
    assert_eq!(&before[start..end], "`0`");
    assert_eq!(
        diagnostic["extensions"]["marqdo.diagnostic.guidance"]["data"]["retry"],
        "conditional"
    );

    let after = before
        .replace("## 求和\n\n", "## 求和\n\n`params(数)`\n\n")
        .replace("### @exec 计算\n\n`params(数)`\n\n", "### @exec 计算\n\n");
    write(&path, &after);
    let output = cli(&["check", "late.mq.md", "--json"], dir.path());
    assert_eq!(output.status.code(), Some(0), "{}", stdout(&output));

    write(
        &path,
        &after.replace("`return 数`", "`params(数)`\n\n`return 数`"),
    );
    let output = cli(&["check", "late.mq.md", "--json"], dir.path());
    assert_eq!(output.status.code(), Some(1), "{}", stdout(&output));
    let value = stdout_json(&output);
    let diagnostic = find_diagnostic(&value, "sem.signature_position");
    assert_eq!(diagnostic["related"][0]["line"], 5);
    assert!(diagnostic["related"][0]["message"]
        .as_str()
        .unwrap()
        .contains("declaration already accepted"));
}

#[test]
fn analysis_signature_spans_follow_original_utf8_bytes() {
    let dir = TempDir::new("signature-spans");
    let source = dir.path().join("signature.mq.md");
    for carrier in [
        "` params(读数, p = -1) `",
        "`` params(读数,\r\np = -1) ``",
        "**params(`读数`, p = -1)**",
    ] {
        write(
            &source,
            &format!("# @exec 测试\n\n## 查\n\n{carrier}\n\n`return 读数 + p`\n"),
        );
        let output = cli(
            &["check", "signature.mq.md", "--emit", "signature.json"],
            dir.path(),
        );
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let bytes = std::fs::read(dir.path().join("signature.json")).unwrap();
        let analysis: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let module = &analysis["modules"][0];
        let source = module["source"].as_str().unwrap();
        let params = &module["functions"][0]["signature"]["params"];
        let slice = |span: &serde_json::Value| {
            let start = span["start"].as_u64().unwrap() as usize;
            let end = span["end"].as_u64().unwrap() as usize;
            source.get(start..end).unwrap()
        };
        assert_eq!(slice(&params[0]["span"]), "读数", "{carrier:?}");
        assert_eq!(slice(&params[1]["span"]), "p = -1", "{carrier:?}");
        assert_eq!(slice(&params[1]["default"]["span"]), "-1", "{carrier:?}");
    }
}

// Authoring journey: a display formula typed as inline `Code` inside an
// `@exec` heading is executable payload, not a comment. The error must name the
// owning function and the inert structures, so the fix is obvious without
// guessing from the presence of non-ASCII characters.
#[test]
fn inline_exec_payload_formula_reports_exec_context_and_inert_math() {
    let dir = TempDir::new("inline");
    write(&dir.path().join("inline.mq.md"), INLINE_FORMULA);

    let check = cli(&["check", "inline.mq.md"], dir.path());
    assert_eq!(check.status.code(), Some(1), "{}", stderr(&check));
    let text = stderr(&check);
    assert!(text.contains("symbol.unknown"), "{text}");
    assert!(text.contains("in @exec function `演示.圆面积`"), "{text}");
    assert!(text.contains("`$$...$$` math blocks are inert"), "{text}");
    assert!(text.contains("`@knowledge` section"), "{text}");

    let json = cli(&["check", "inline.mq.md", "--json"], dir.path());
    assert_eq!(json.status.code(), Some(1), "{}", stderr(&json));
    let payload = stdout_json(&json);
    let diagnostic = find_diagnostic(&payload, "symbol.unknown");
    assert!(
        diagnostic["message"]
            .as_str()
            .unwrap()
            .contains("in @exec function `演示.圆面积`"),
        "{payload}"
    );
    let hints = diagnostic["hints"].as_array().expect("hints");
    assert!(
        hints.iter().any(|hint| hint
            .as_str()
            .unwrap()
            .contains("`$$...$$` math blocks are inert")),
        "{payload}"
    );
    assert_eq!(payload["errors"], 1);
    assert_eq!(payload["success"], false);
}

// The same formula as a `$$` display block is inert: the document checks.
#[test]
fn math_block_display_formula_is_inert() {
    let dir = TempDir::new("math");
    write(&dir.path().join("math.mq.md"), MATH_FORMULA);
    let check = cli(&["check", "math.mq.md"], dir.path());
    assert_eq!(check.status.code(), Some(0), "{}", stderr(&check));
}

// An inferred signature keeps working for valid named arguments, while a wrong
// name explains the canonical identity, the real parameters and how to declare
// them. `check` and `run` must report the identical structured error.
#[test]
fn inferred_signature_arity_names_identity_parameters_and_params_suggestion() {
    let dir = TempDir::new("inferred");
    write(&dir.path().join("sum.mq.md"), INFERRED_FUNCTION);
    let valid = cli(&["check", "sum.mq.md"], dir.path());
    assert_eq!(valid.status.code(), Some(0), "{}", stderr(&valid));

    write(&dir.path().join("bad.mq.md"), INFERRED_BAD_CALL);
    let check = cli(&["check", "bad.mq.md"], dir.path());
    assert_eq!(check.status.code(), Some(1), "{}", stderr(&check));
    let check_text = stderr(&check);
    assert!(check_text.contains("call.arity"), "{check_text}");
    assert!(check_text.contains("canonical function:"), "{check_text}");
    assert!(check_text.contains("::演示.求和"), "{check_text}");
    assert!(
        check_text.contains("parameters inferred from the body:"),
        "{check_text}"
    );
    assert!(
        check_text.contains("declare `params(加数, 被加数)`"),
        "{check_text}"
    );

    let run = cli(&["run", "bad.mq.md"], dir.path());
    assert_eq!(run.status.code(), Some(1), "{}", stderr(&run));
    assert!(stdout(&run).is_empty(), "run must refuse before any output");
    let arity_lines = |text: &str| {
        text.lines()
            .filter(|line| line.contains("call.arity"))
            .map(ToString::to_string)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        arity_lines(&check_text),
        arity_lines(&stderr(&run)),
        "check and run must report the same arity diagnostic"
    );

    let json = cli(&["check", "bad.mq.md", "--json"], dir.path());
    let payload = stdout_json(&json);
    let diagnostic = find_diagnostic(&payload, "call.arity");
    let hints = diagnostic["hints"].as_array().expect("hints");
    let hints = hints
        .iter()
        .filter_map(|hint| hint.as_str())
        .collect::<Vec<_>>();
    assert!(
        hints.contains(&"canonical function: root:default::bad.mq.md::演示.求和"),
        "{hints:?}"
    );
    assert!(
        hints
            .iter()
            .any(|hint| hint.contains("declare `params(加数, 被加数)`")),
        "{hints:?}"
    );
}

// A warning-only check is a success in both output modes; the exit status and
// the machine-readable counts agree.
#[test]
fn warning_only_check_exits_zero_in_text_and_json() {
    let dir = TempDir::new("warning");
    write(&dir.path().join("sum.mq.md"), INFERRED_FUNCTION);
    let text = cli(&["check", "sum.mq.md"], dir.path());
    assert_eq!(text.status.code(), Some(0), "{}", stderr(&text));
    assert!(
        stderr(&text).contains("sem.inferred_signature"),
        "{}",
        stderr(&text)
    );

    let json = cli(&["check", "sum.mq.md", "--json"], dir.path());
    assert_eq!(json.status.code(), Some(0), "{}", stderr(&json));
    let payload = stdout_json(&json);
    assert_eq!(payload["success"], true);
    assert_eq!(payload["errors"], 0);
    let warning = find_diagnostic(&payload, "sem.inferred_signature");
    assert_eq!(warning["severity"], "warning");
}

// The documented invocation is two positional arguments. `FILE#FUNCTION` is a
// consumer-side adapter spelling, not a CLI argument, and must fail as usage.
#[test]
fn call_requires_two_positional_arguments_and_records_run_completed() {
    let dir = TempDir::new("call");
    write(
        &dir.path().join("sum.mq.md"),
        "# 演示\n\n## @exec 求和\n\n`params(加数: Int, 被加数: Int)`\n\n`return 被加数 + 加数`\n",
    );

    let joined = cli(&["call", "sum.mq.md#求和", "--output", "json"], dir.path());
    assert_eq!(joined.status.code(), Some(2), "{}", stderr(&joined));
    assert!(
        stderr(&joined).contains("cli.call.invalid_target"),
        "{}",
        stderr(&joined)
    );
    assert!(
        stderr(&joined).contains("FILE and FUNCTION separately"),
        "{}",
        stderr(&joined)
    );

    let separate = cli(
        &[
            "call",
            "sum.mq.md",
            "求和",
            "--arg",
            "加数=1",
            "--arg",
            "被加数=2",
            "--output",
            "json",
        ],
        dir.path(),
    );
    assert_eq!(separate.status.code(), Some(0), "{}", stderr(&separate));
    let payload = stdout_json(&separate);
    let terminal = payload["events"]
        .as_array()
        .expect("events")
        .iter()
        .find(|event| event["kind"] == "run.completed")
        .expect("run.completed event");
    assert_eq!(terminal["payload"]["status"], "ok");
    assert_eq!(terminal["payload"]["value"]["decimal"], "3");
    assert_eq!(payload["run"]["status"], "ok");
}

// Environment inspection is independent of a project entry document and is
// scriptable: it reports identity facts without requiring a `FILE`.
#[test]
fn inspect_environment_without_entry_document_is_machine_readable() {
    let dir = TempDir::new("environment");
    let output = cli(&["inspect", "--environment", "--json"], dir.path());
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let payload = stdout_json(&output);
    assert!(payload.get("schema_version").is_none());
    assert!(payload["schema"].as_str().unwrap().contains("environment"));
    assert_eq!(payload["platform"]["os"], std::env::consts::OS);
    assert!(payload["protocols"]["marqdo.analysis"]["features"].is_array());
    assert!(payload["producer"]["version"]
        .as_str()
        .unwrap()
        .contains("3.1.1"));
}

// Argument delivery through the OS must preserve a Unicode path, quoted text,
// spaces, a backslash and a numeric value over a non-ASCII working directory.
#[test]
fn unicode_space_path_and_quoted_arguments_reach_the_function() {
    let dir = TempDir::new("argv");
    write(
        &dir.path().join("args.mq.md"),
        "# 演示\n\n## @exec 检查\n\n`params(文本: Text, 数字: Int)`\n\n`return 文本 == \"路径 空格/中文 \\\\ 引号'\\\" 制表\\t\" and 数字 == 7`\n",
    );
    let output = cli(
        &[
            "call",
            "args.mq.md",
            "检查",
            "--arg",
            "文本=\"路径 空格/中文 \\\\ 引号'\\\" 制表\t\"",
            "--arg",
            "数字=7",
            "--output",
            "json",
        ],
        dir.path(),
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let payload = stdout_json(&output);
    let terminal = payload["events"]
        .as_array()
        .expect("events")
        .iter()
        .find(|event| event["kind"] == "run.completed")
        .expect("run.completed event");
    assert_eq!(
        terminal["payload"]["value"],
        serde_json::json!({"type": "bool", "value": true})
    );
}
