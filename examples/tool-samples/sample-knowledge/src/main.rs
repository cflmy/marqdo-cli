//! Independent Tool Protocol v1 consumer: reads a small part of Analysis.

use std::fs;

fn string_field<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\"");
    let start = json.find(&needle)? + needle.len();
    let colon = json[start..].find(':')? + start;
    let quote = json[colon..].find('"')? + colon;
    let rest = &json[quote + 1..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}


fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args
        .iter()
        .position(|arg| arg == "--analysis")
        .and_then(|index| args.get(index + 1))
        .or_else(|| args.first())
        .unwrap_or_else(|| {
            eprintln!("usage: sample-knowledge --analysis <analysis.json>");
            std::process::exit(2);
        });
    let json = fs::read_to_string(path).unwrap_or_else(|error| {
        eprintln!("sample-knowledge: cannot read {path}: {error}");
        std::process::exit(1);
    });
    let schema = string_field(&json, "schema").unwrap_or_default();
    if schema != "marqdo.analysis" {
        eprintln!("sample-knowledge: expected marqdo.analysis, got {schema:?}");
        std::process::exit(1);
    }
    if json.contains("\"schema_version\"") {
        eprintln!("sample-knowledge: retired versioned Analysis; regenerate it with the current CLI");
        std::process::exit(1);
    }
    let references = json.matches("\"references\"").count();
    println!("sample-knowledge schema={schema} reference_sets={references}");
}
