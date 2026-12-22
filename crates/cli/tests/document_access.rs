//! Contract tests for the runtime document snapshot (`document.outline` /
//! `document.read`, marqdo-cli#24).
//!
//! The tests drive the real binary and compare every read with the public
//! Analysis revision 3 projection: same module/unit identity, same source
//! digest, same exact UTF-8 byte span. They also cover the structured failure
//! results (not loaded, unknown unit, stale source, too large).

#[path = "support/stdlib.rs"]
pub mod stdlib_support;

use std::path::{Path, PathBuf};
use std::process::Output;

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "marqdo-document-access-{tag}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn write(&self, relative: &str, contents: &str) {
        let path = self.path().join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, contents).unwrap();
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

fn run_program(dir: &Path) -> serde_json::Value {
    let output = cli(&["run", "index.mq.md", "--output", "json"], dir);
    assert!(
        output.status.success(),
        "run failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let terminal = report["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|event| event["kind"] == "run.completed")
        .expect("run.completed event");
    terminal["payload"]["value"].clone()
}

fn fixture() -> TempDir {
    let dir = TempDir::new("fixture");
    dir.write(
        "index.mq.md",
        "---\nimport:\n  other: ./other.mq.md\n---\n\n# @knowledge 主\n\n## 说明\n\n主正文。\n\n## @exec main\n\n\
         **`纲 = document.outline()`**\n\n\
         **`别的纲 = document.outline(\"root:default::other.mq.md\")`**\n\n\
         **`读 = document.read(纲.module, \"root:default::index.mq.md#主/说明\")`**\n\n\
         **`按锚点 = document.read(\"root:default::other.mq.md\", \"远程说明\")`**\n\n\
         **`过期 = document.read(纲.module, \"说明\", \"sha256:0000000000000000000000000000000000000000000000000000000000000000\")`**\n\n\
         **`缺模块 = document.read(\"root:default::missing.mq.md\", \"x\")`**\n\n\
         **`超限 = document.read(纲.module, \"说明\", \"\", 2)`**\n\n\
         **`限纲 = document.outline(纲.module, \"\", 1)`**\n\n\
         `return [纲.ok, 纲.count, 纲.source_digest, 别的纲.ok, 别的纲.count, 读.ok, 读.text, 按锚点.ok, 按锚点.text, 过期.ok, 过期.code, 缺模块.ok, 缺模块.code, 超限.code, 限纲.code]`\n",
    );
    dir.write(
        "other.mq.md",
        "# @knowledge 远程\n\n## 远程说明\n\n远程正文。\n",
    );
    dir
}

#[test]
fn outline_and_read_match_the_public_analysis_projection() {
    let dir = fixture();
    let values = run_program(dir.path());
    let items = values["items"].as_array().unwrap();

    // Analysis is produced by the same candidate and the same load.
    let artifact = dir.path().join("analysis.json");
    let check = cli(
        &["check", "index.mq.md", "--emit", artifact.to_str().unwrap()],
        dir.path(),
    );
    assert!(check.status.success());
    let analysis: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&artifact).unwrap()).unwrap();

    let modules = analysis["modules"].as_array().unwrap();
    let entry = modules
        .iter()
        .find(|module| module["id"] == "root:default::index.mq.md")
        .unwrap();
    let other = modules
        .iter()
        .find(|module| module["id"] == "root:default::other.mq.md")
        .unwrap();

    assert_eq!(items[0]["value"], serde_json::Value::Bool(true));
    assert_eq!(
        items[1]["decimal"]
            .as_str()
            .unwrap()
            .parse::<usize>()
            .unwrap(),
        entry["units"].as_array().unwrap().len()
    );
    let entry_digest = entry["source_digest"].as_str().unwrap();
    assert_eq!(items[2]["value"].as_str().unwrap(), entry_digest);
    assert_eq!(items[3]["value"], serde_json::Value::Bool(true));
    assert_eq!(
        items[4]["decimal"]
            .as_str()
            .unwrap()
            .parse::<usize>()
            .unwrap(),
        other["units"].as_array().unwrap().len()
    );

    // Exact source slice for the unit, byte-for-byte.
    let read = items[6]["value"].as_str().unwrap();
    let section = entry["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|unit| unit["id"] == "root:default::index.mq.md#主/说明")
        .unwrap();
    let start = section["span"]["start"].as_u64().unwrap() as usize;
    let end = section["span"]["end"].as_u64().unwrap() as usize;
    let source = entry["source"].as_str().unwrap();
    assert_eq!(
        read,
        &source[start..end],
        "read must be the exact section slice"
    );
    assert!(read.contains("主正文。"));

    // Anchor read resolves to the same unit and exact text in the imported module.
    let remote = items[8]["value"].as_str().unwrap();
    let remote_section = other["units"]
        .as_array()
        .unwrap()
        .iter()
        .find(|unit| unit["id"] == "root:default::other.mq.md#远程/远程说明")
        .unwrap();
    let remote_start = remote_section["span"]["start"].as_u64().unwrap() as usize;
    let remote_end = remote_section["span"]["end"].as_u64().unwrap() as usize;
    assert_eq!(
        remote,
        &other["source"].as_str().unwrap()[remote_start..remote_end]
    );

    // Structured failures, not execution crashes.
    assert_eq!(items[9]["value"], serde_json::Value::Bool(false));
    assert_eq!(items[10]["value"], "document.stale_source");
    assert_eq!(items[11]["value"], serde_json::Value::Bool(false));
    assert_eq!(items[12]["value"], "document.not_loaded");
    assert_eq!(items[13]["value"], "document.too_large");
    assert_eq!(items[14]["value"], "document.too_large");
}

#[test]
fn document_read_anchors_use_canonical_unit_paths_and_utf8_bytes() {
    let dir = TempDir::new("anchors");
    dir.write(
        "index.mq.md",
        "# @knowledge 甲\n\n## 说明\n\n第一段。\n\n# @knowledge 乙\n\n## 说明\n\n第二段。\n\n## @exec main\n\n\
         **`one = document.read(\"root:default::index.mq.md\", \"说明\")`**\n\n\
         **`two = document.read(\"root:default::index.mq.md\", \"说明-2\")`**\n\n\
         `return [one.ok, two.ok, one.text, two.text]`\n",
    );
    let values = run_program(dir.path());
    let items = values["items"].as_array().unwrap();
    assert_eq!(items[0]["value"], serde_json::Value::Bool(true));
    assert_eq!(items[1]["value"], serde_json::Value::Bool(true));
    assert!(items[2]["value"].as_str().unwrap().contains("第一段。"));
    assert!(items[3]["value"].as_str().unwrap().contains("第二段。"));
    assert_ne!(items[2]["value"], items[3]["value"]);
}

#[test]
fn document_table_extracts_gfm_variants_and_isolates_child_units() {
    let dir = TempDir::new("tables-variants");
    dir.write(
        "index.mq.md",
        "# @knowledge 采购\n\n\
         ## 采购清单\n\n\
         | 供应商 | 商品 | 数量 | 备注 |\n\
         | --- | --- | ---: | --- |\n\
         | 上海 供应商 A | **苹果** | `10` | A\\|B |\n\
         | 杭州 供应商 B | 香蕉 | | |\n\n\
         ### 备注\n\n\
         | 键 | 值 |\n\
         | --- | --- |\n\
         | 子节 | 独立 |\n\n\
         ## 无外框\n\n\
         商品 | 数量\n\
         -----|-----\n\
         橙子 | 15\n\n\
         ## 仅表头\n\n\
         | 列甲 | 列乙 |\n\
         | --- | --- |\n\n\
         ## 多表\n\n\
         | 甲 | 值 |\n\
         | --- | --- |\n\
         | a | 1 |\n\n\
         | 乙 | 值 |\n\
         | --- | --- |\n\
         | b | 2 |\n\n\
         ## 无表\n\n\
         纯文字说明。\n\n\
         ## @exec main\n\n\
         `outline = document.outline()`\n\n\
         `mod_id = outline.module`\n\n\
         `t1 = document.table(mod_id, \"#采购清单\")`\n\n\
         `t_sub = document.table(mod_id, \"备注\")`\n\n\
         `t_nopipe = document.table(mod_id, \"#无外框\")`\n\n\
         `t_empty = document.table(mod_id, \"#仅表头\")`\n\n\
         `t_ambig = document.table(mod_id, \"#多表\")`\n\n\
         `t_m0 = document.table(mod_id, \"#多表\", 0)`\n\n\
         `t_m1 = document.table(mod_id, \"#多表\", 1)`\n\n\
         `t_mnone = document.table(mod_id, \"#采购清单\", None)`\n\n\
         `t_oor = document.table(mod_id, \"#多表\", 2)`\n\n\
         `t_neg = document.table(mod_id, \"#多表\", -1)`\n\n\
         `t_none = document.table(mod_id, \"#无表\")`\n\n\
         `t_unknown = document.table(mod_id, \"#不存在\")`\n\n\
         `t_unloaded = document.table(\"root:default::missing.mq.md\", \"#x\")`\n\n\
         `t_stale = document.table(mod_id, \"#采购清单\", None, \"0000000000000000000000000000000000000000000000000000000000000000\")`\n\n\
         `return {t1: t1, t_sub: t_sub, t_nopipe: t_nopipe, t_empty: t_empty, t_ambig: t_ambig, t_m0: t_m0, t_m1: t_m1, t_mnone: t_mnone, t_oor: t_oor, t_neg: t_neg, t_none: t_none, t_unknown: t_unknown, t_unloaded: t_unloaded, t_stale: t_stale, digest: outline.source_digest}`\n",
    );

    let result = run_program(dir.path());
    let get = |k: &str| -> serde_json::Value { result["entries"][k].clone() };
    let field = |obj: &serde_json::Value, k: &str| -> serde_json::Value {
        assert!(
            obj["entries"].is_object(),
            "expected map object for field `{k}` in {obj}"
        );
        obj["entries"][k].clone()
    };

    // Match Analysis module/unit/digest.
    let artifact = dir.path().join("analysis.json");
    let check = cli(
        &["check", "index.mq.md", "--emit", artifact.to_str().unwrap()],
        dir.path(),
    );
    assert!(check.status.success());
    let analysis: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&artifact).unwrap()).unwrap();
    let entry = &analysis["modules"].as_array().unwrap()[0];
    let entry_digest = entry["source_digest"].as_str().unwrap();

    // Primary table: spaces preserved, inline markup plain_text, escaped pipe, empty cell.
    let t1 = get("t1");
    assert_eq!(field(&t1, "ok")["value"], serde_json::Value::Bool(true));
    assert_eq!(field(&t1, "table_count")["decimal"], "1");
    assert_eq!(field(&t1, "index")["decimal"], "0");
    assert_eq!(field(&t1, "source_digest")["value"], entry_digest);
    assert_eq!(
        field(&t1, "unit")["value"],
        "root:default::index.mq.md#采购/采购清单"
    );
    let table1 = field(&t1, "table");
    let header1: Vec<&str> = table1["header"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(header1, vec!["供应商", "商品", "数量", "备注"]);
    let rows1 = table1["rows"].as_array().unwrap();
    assert_eq!(rows1.len(), 2);
    assert_eq!(rows1[0][0]["value"], "上海 供应商 A");
    assert_eq!(rows1[0][1]["value"], "苹果");
    assert_eq!(rows1[0][2]["value"], "10");
    assert_eq!(rows1[0][3]["value"], "A|B");
    assert_eq!(rows1[1][0]["value"], "杭州 供应商 B");
    assert_eq!(rows1[1][2]["value"], "");
    assert_eq!(rows1[1][3]["value"], "");

    // Verify span matches the table bytes in source.
    let span1 = field(&t1, "span");
    let s1 = field(&span1, "start")["decimal"]
        .as_str()
        .unwrap()
        .parse::<usize>()
        .unwrap();
    let e1 = field(&span1, "end")["decimal"]
        .as_str()
        .unwrap()
        .parse::<usize>()
        .unwrap();
    let src = entry["source"].as_str().unwrap();
    assert!(src[s1..e1].contains("上海 供应商 A"));

    // Child heading table isolated from parent.
    let t_sub = get("t_sub");
    assert_eq!(field(&t_sub, "ok")["value"], serde_json::Value::Bool(true));
    assert_eq!(
        field(&t_sub, "unit")["value"],
        "root:default::index.mq.md#采购/采购清单/备注"
    );

    // Outer-pipe-omitted table.
    let t_nopipe = get("t_nopipe");
    assert_eq!(
        field(&t_nopipe, "ok")["value"],
        serde_json::Value::Bool(true)
    );
    let nopipe_rows = field(&t_nopipe, "table")["rows"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(nopipe_rows[0][0]["value"], "橙子");
    assert_eq!(nopipe_rows[0][1]["value"], "15");

    // Header-only table.
    let t_empty = get("t_empty");
    assert_eq!(
        field(&t_empty, "ok")["value"],
        serde_json::Value::Bool(true)
    );
    assert_eq!(
        field(&t_empty, "table")["rows"].as_array().unwrap().len(),
        0
    );

    // Explicit None index on single table succeeds.
    assert_eq!(
        field(&get("t_mnone"), "ok")["value"],
        serde_json::Value::Bool(true)
    );

    // Multi-table disambiguation & negatives.
    let t_ambig = get("t_ambig");
    assert_eq!(
        field(&t_ambig, "ok")["value"],
        serde_json::Value::Bool(false)
    );
    assert_eq!(field(&t_ambig, "code")["value"], "document.ambiguous_table");
    assert_eq!(field(&t_ambig, "table_count")["decimal"], "2");

    let t_m0 = get("t_m0");
    assert_eq!(field(&t_m0, "ok")["value"], serde_json::Value::Bool(true));
    assert_eq!(field(&t_m0, "table")["header"][0].as_str().unwrap(), "甲");
    let t_m1 = get("t_m1");
    assert_eq!(field(&t_m1, "ok")["value"], serde_json::Value::Bool(true));
    assert_eq!(field(&t_m1, "table")["header"][0].as_str().unwrap(), "乙");

    assert_eq!(
        field(&get("t_oor"), "code")["value"],
        "document.table_out_of_range"
    );
    assert_eq!(
        field(&get("t_neg"), "code")["value"],
        "document.invalid_request"
    );
    assert_eq!(field(&get("t_none"), "code")["value"], "document.no_table");
    assert_eq!(
        field(&get("t_unknown"), "code")["value"],
        "document.unknown_unit"
    );
    assert_eq!(
        field(&get("t_unloaded"), "code")["value"],
        "document.not_loaded"
    );
    assert_eq!(
        field(&get("t_stale"), "code")["value"],
        "document.stale_source"
    );
}

#[test]
fn document_caller_reports_direct_and_cross_module_callers() {
    let dir = TempDir::new("caller");
    dir.write(
        "index.mq.md",
        "---\nimport:\n  lib: ./lib.mq.md\n---\n\n# @exec app\n\n## main\n\n\
         `direct = document.caller()`\n\n\
         `via_lib = lib.outer()`\n\n\
         `return {direct: direct, via_lib: via_lib}`\n",
    );
    dir.write(
        "lib.mq.md",
        "# @exec lib\n\n## inner\n\n`params()`\n\n`return document.caller()`\n\n\
         ## outer\n\n`params()`\n\n`return inner()`\n",
    );
    let result = run_program(dir.path());
    let get = |k: &str| -> serde_json::Value { result["entries"][k].clone() };
    let field = |obj: &serde_json::Value, k: &str| -> serde_json::Value {
        assert!(
            obj["entries"].is_object(),
            "expected map object for field `{k}` in {obj}"
        );
        obj["entries"][k].clone()
    };

    let direct = get("direct");
    assert_eq!(field(&direct, "ok")["value"], serde_json::Value::Bool(true));
    assert_eq!(
        field(&direct, "current_module")["value"],
        "root:default::index.mq.md"
    );
    assert_eq!(
        field(&direct, "caller_module")["value"],
        "root:default::index.mq.md"
    );
    assert_eq!(
        field(&direct, "entry_module")["value"],
        "root:default::index.mq.md"
    );

    // index -> lib.outer -> lib.inner: caller_module must skip lib.outer and return index!
    let via_lib = get("via_lib");
    assert_eq!(
        field(&via_lib, "ok")["value"],
        serde_json::Value::Bool(true)
    );
    assert_eq!(
        field(&via_lib, "current_module")["value"],
        "root:default::lib.mq.md"
    );
    assert_eq!(
        field(&via_lib, "caller_module")["value"],
        "root:default::index.mq.md"
    );
    assert_eq!(
        field(&via_lib, "entry_module")["value"],
        "root:default::index.mq.md"
    );
}
