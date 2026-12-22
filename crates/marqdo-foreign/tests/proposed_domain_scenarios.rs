//! Proposed domain scenarios for ADR-0080, not evidence of adoption.
//!
//! No active component outside `extensions/foreign` was found calling Foreign
//! kernels in these domains. These tests use the real `marqdo-foreign` library,
//! a real Python kernel and self-contained fixtures to verify concrete inputs,
//! typed outputs, ordering and per-item failures that a future concurrent task
//! surface must support. They intentionally use test-only Rust threads, not a
//! production interface, and must remain buildable in a standalone CLI clone.

use std::sync::Barrier;
use std::time::Duration;

use marqdo_foreign::{
    call_with_registry, ForeignError, KernelRegistry, RunRequest, RunResult, RunStatus,
};
use marqdo_value::Value;
use serde_json::{json, Value as Json};

fn request(source: &str, input: Json) -> RunRequest {
    RunRequest {
        language: "python".to_string(),
        source: source.to_string(),
        input: Some(input),
        timeout: Duration::from_secs(5),
        max_output_bytes: 1024 * 1024,
    }
}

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

fn typed_list(items: Vec<Json>) -> Json {
    json!({"type": "list", "items": items})
}

fn typed_order(quantity: &str, unit_cents: &str, discount_bps: &str) -> Json {
    typed_map(vec![
        ("quantity", typed_int(quantity)),
        ("unit_cents", typed_int(unit_cents)),
        ("discount_bps", typed_int(discount_bps)),
    ])
}

fn run_batch(specs: Vec<(&str, RunRequest)>) -> Vec<(&str, Result<RunResult, ForeignError>)> {
    let registry = KernelRegistry::builtin();
    let barrier = Barrier::new(specs.len());
    std::thread::scope(|scope| {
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
            .map(|handle| handle.join().expect("batch worker"))
            .collect()
    })
}

fn map_field<'a>(value: &'a Value, key: &str) -> &'a Value {
    match value {
        Value::Map(map) => map
            .get(key)
            .unwrap_or_else(|| panic!("missing map field `{key}` in {value:?}")),
        other => panic!("expected map, got {other:?}"),
    }
}

#[test]
fn data_partition_summary_proposed_scenario() {
    let kernel = r#"
import json, sys

request = json.load(sys.stdin)
value = request["input"]
if value["type"] != "list":
    sys.stderr.buffer.write(b"expected an order list\n")
    sys.exit(3)
count = 0
net_total = 0
for item in value["items"]:
    if item["type"] != "map":
        sys.stderr.buffer.write(b"invalid order\n")
        sys.exit(3)
    entries = item["entries"]
    quantity = int(entries["quantity"]["decimal"])
    unit_cents = int(entries["unit_cents"]["decimal"])
    discount_bps = int(entries["discount_bps"]["decimal"])
    if quantity <= 0 or discount_bps < 0 or discount_bps > 10000:
        sys.stderr.buffer.write(b"invalid order\n")
        sys.exit(3)
    gross = quantity * unit_cents
    net_total += gross - (gross * discount_bps // 10000)
    count += 1
print(json.dumps({
    "type": "map",
    "entries": {
        "count": {"type": "int", "decimal": str(count)},
        "net_total_cents": {"type": "int", "decimal": str(net_total)},
    },
}))
"#;
    let clean_orders = typed_list(vec![
        typed_order("2", "1000", "0"),
        typed_order("1", "500", "1000"),
    ]);
    let invalid_orders = typed_list(vec![typed_order("1", "1000", "12000")]);
    let other_orders = typed_list(vec![typed_order("3", "250", "2000")]);
    let results = run_batch(vec![
        ("partition-0", request(kernel, clean_orders)),
        ("partition-1", request(kernel, invalid_orders)),
        ("partition-2", request(kernel, other_orders)),
    ]);

    let first = results[0].1.as_ref().expect("first partition");
    assert_eq!(first.status, RunStatus::Success);
    let first_value = first.value.as_ref().expect("typed map");
    assert_eq!(map_field(first_value, "count"), &Value::int(2));
    assert_eq!(map_field(first_value, "net_total_cents"), &Value::int(2450));

    let second = results[1].1.as_ref().expect("call failure is a RunResult");
    assert_eq!(second.status, RunStatus::Failed);
    assert_eq!(second.exit_code, Some(3));
    assert_eq!(second.stderr, "invalid order\n");

    let third = results[2].1.as_ref().expect("third partition");
    assert_eq!(third.status, RunStatus::Success);
    let third_value = third.value.as_ref().expect("typed map");
    assert_eq!(map_field(third_value, "count"), &Value::int(1));
    assert_eq!(map_field(third_value, "net_total_cents"), &Value::int(600));
}

const DOC_SPEC: &str = "# Spec\n\nIntro [reference](https://example.invalid/spec).\n\n```md\n# fenced heading\n[fenced link](https://example.invalid/x)\n```\n\n## Rules\n\nUse the [contract](https://example.invalid/c).\n";
const DOC_NOTES: &str = "# Notes\n\nNo fence here. See [one](https://example.invalid/one) and [two](https://example.invalid/two).\n\n### Deep\n";
const DOC_PLAIN: &str = "No heading, no links.\nSecond line.\n";

#[test]
fn document_metrics_proposed_scenario() {
    let kernel = r##"
import json, re, sys

request = json.load(sys.stdin)
value = request["input"]
if value["type"] != "text":
    sys.stderr.buffer.write(b"expected document text\n")
    sys.exit(4)
lines = value["value"].splitlines()
in_fence = False
headings = 0
links = 0
for line in lines:
    stripped = line.lstrip()
    if stripped.startswith("```") or stripped.startswith("~~~"):
        in_fence = not in_fence
        continue
    if in_fence:
        continue
    if re.match(r"^#{1,6}\s", line):
        headings += 1
    links += len(re.findall(r"\[[^\]]+\]\([^)]+\)", line))
print(json.dumps({
    "type": "map",
    "entries": {
        "lines": {"type": "int", "decimal": str(len(lines))},
        "headings": {"type": "int", "decimal": str(headings)},
        "links": {"type": "int", "decimal": str(links)},
    },
}))
"##;
    let results = run_batch(vec![
        ("spec", request(kernel, typed_text(DOC_SPEC))),
        ("invalid-document", request(kernel, typed_int("0"))),
        ("notes", request(kernel, typed_text(DOC_NOTES))),
        ("plain", request(kernel, typed_text(DOC_PLAIN))),
    ]);

    for (result_index, name, expected_lines, expected_headings, expected_links) in [
        (0usize, "spec", 12i64, 2i64, 2i64),
        (2usize, "notes", 5, 2, 2),
        (3usize, "plain", 2, 0, 0),
    ] {
        let result = results[result_index].1.as_ref().expect("document result");
        assert_eq!(result.status, RunStatus::Success, "{name}");
        let value = result.value.as_ref().expect("typed map");
        assert_eq!(
            map_field(value, "lines"),
            &Value::int(expected_lines),
            "{name}"
        );
        assert_eq!(
            map_field(value, "headings"),
            &Value::int(expected_headings),
            "{name}"
        );
        assert_eq!(
            map_field(value, "links"),
            &Value::int(expected_links),
            "{name}"
        );
    }
    let invalid = results[1].1.as_ref().expect("invalid document failure");
    assert_eq!(invalid.status, RunStatus::Failed);
    assert_eq!(invalid.exit_code, Some(4));
    assert_eq!(invalid.stderr, "expected document text\n");
}

#[test]
fn parameter_sweep_proposed_scenario() {
    let kernel = r#"
import json, sys

request = json.load(sys.stdin)
value = request["input"]
if value["type"] != "map":
    sys.stderr.buffer.write(b"expected scenario map\n")
    sys.exit(5)
entries = value["entries"]
principal = int(entries["principal_cents"]["decimal"])
rate = int(entries["rate_bps"]["decimal"])
years = int(entries["years"]["decimal"])
if principal < 0 or rate < 0 or years < 0:
    sys.stderr.buffer.write(b"invalid scenario\n")
    sys.exit(5)
final = principal * (10000 + rate) ** years // (10000 ** years)
print(json.dumps({
    "type": "map",
    "entries": {
        "final_cents": {"type": "int", "decimal": str(final)},
        "interest_cents": {"type": "int", "decimal": str(final - principal)},
    },
}))
"#;
    let scenario = |principal: &str, rate: &str, years: &str| {
        typed_map(vec![
            ("principal_cents", typed_int(principal)),
            ("rate_bps", typed_int(rate)),
            ("years", typed_int(years)),
        ])
    };
    let results = run_batch(vec![
        (
            "scenario-0",
            request(kernel, scenario("100000", "500", "3")),
        ),
        (
            "scenario-1",
            request(kernel, scenario("250000", "-100", "2")),
        ),
        ("scenario-2", request(kernel, scenario("50000", "800", "2"))),
    ]);

    let first = results[0].1.as_ref().expect("first scenario");
    assert_eq!(first.status, RunStatus::Success);
    let value = first.value.as_ref().expect("typed map");
    assert_eq!(map_field(value, "final_cents"), &Value::int(115762));
    assert_eq!(map_field(value, "interest_cents"), &Value::int(15762));

    let invalid = results[1].1.as_ref().expect("invalid scenario failure");
    assert_eq!(invalid.status, RunStatus::Failed);
    assert_eq!(invalid.exit_code, Some(5));
    assert_eq!(invalid.stderr, "invalid scenario\n");

    let last = results[2].1.as_ref().expect("last scenario");
    assert_eq!(last.status, RunStatus::Success);
    let value = last.value.as_ref().expect("typed map");
    assert_eq!(map_field(value, "final_cents"), &Value::int(58320));
    assert_eq!(map_field(value, "interest_cents"), &Value::int(8320));
}
