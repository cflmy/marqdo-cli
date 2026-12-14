//! Diagnostic rendering and JSON envelopes.

use serde_json::{json, Value as Json};

use crate::loader::FileDiagnostic;

/// Severity name.
fn severity_name(diagnostic: &marqdo_value::Diagnostic) -> &'static str {
    match diagnostic.severity {
        marqdo_value::Severity::Error => "error",
        marqdo_value::Severity::Warning => "warning",
        marqdo_value::Severity::Info => "info",
    }
}

/// Text budget for guidance in one rendered diagnostic (issue #160 §5.4).
pub const MAX_GUIDANCE_TEXT_BYTES: usize = 2 * 1024;

/// Render the structured guidance of one diagnostic as the shortest useful
/// text projection. The same facts already exist as machine data; this never
/// invents a repair and truncates with an explicit marker.
pub fn push_guidance(diagnostic: &marqdo_value::Diagnostic, out: &mut String) {
    let Some(guidance) = diagnostic.guidance() else {
        return;
    };
    let mut rendered = String::new();
    if let Some(reason) = &guidance.reason {
        rendered.push_str(&format!("  reason: {reason}\n"));
    }
    if let Some(expected) = &guidance.expected {
        rendered.push_str(&format!("  expected: {}\n", compact_json(expected)));
    }
    if let Some(actual) = &guidance.actual {
        rendered.push_str(&format!("  actual: {}\n", compact_json(actual)));
    }
    for suggestion in guidance.suggestions.iter().take(3) {
        rendered.push_str(&format!("  next: {}\n", suggestion.message()));
        if let Some(argv) = suggestion.argv() {
            rendered.push_str(&format!("  command: {}\n", shell_words(argv)));
        }
        for candidate in suggestion.candidates().iter().take(5) {
            let signature = candidate
                .signature
                .as_deref()
                .map(|signature| format!(" ({signature})"))
                .unwrap_or_default();
            rendered.push_str(&format!("  candidate: {}{signature}\n", candidate.id));
        }
    }
    if guidance.retry != marqdo_value::RetrySafety::Unknown {
        rendered.push_str(&format!("  retry: {}\n", guidance.retry.as_str()));
    }
    for reference in guidance.references.iter().take(2) {
        rendered.push_str(&format!(
            "  help: {} ({})\n",
            reference.target, reference.title
        ));
    }
    if rendered.len() > MAX_GUIDANCE_TEXT_BYTES {
        let mut boundary = MAX_GUIDANCE_TEXT_BYTES;
        while !rendered.is_char_boundary(boundary) {
            boundary -= 1;
        }
        rendered.truncate(boundary);
        rendered
            .push_str("  note: guidance truncated; use the machine output for the full facts\n");
    }
    out.push_str(&rendered);
}

fn compact_json(value: &serde_json::Value) -> String {
    let mut text = serde_json::to_string(value).unwrap_or_else(|_| "<unencodable>".to_string());
    if text.len() > 240 {
        let mut boundary = 240;
        while boundary > 0 && !text.is_char_boundary(boundary) {
            boundary -= 1;
        }
        text.truncate(boundary);
        text.push_str("...");
    }
    text
}

/// POSIX-style readable command line for a process-argument array. It is a
/// display projection only: guidance argv is not a shell program.
fn shell_words(argv: &[String]) -> String {
    argv.iter()
        .map(|argument| {
            if argument.is_empty()
                || !argument
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || "-_./:=@+".contains(ch))
            {
                format!("'{}'", argument.replace('\'', "'\\''"))
            } else {
                argument.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Render one diagnostic that has no file location yet (for example a CLI
/// usage failure before a project is opened).
pub fn render_standalone(diagnostic: &marqdo_value::Diagnostic) -> String {
    let mut out = format!(
        "{}[{}]: {}\n",
        severity_name(diagnostic),
        diagnostic.code,
        diagnostic.message
    );
    for related in &diagnostic.related {
        out.push_str(&format!("  note: {}\n", related.message));
    }
    for hint in &diagnostic.hints {
        out.push_str(&format!("  hint: {hint}\n"));
    }
    push_guidance(diagnostic, &mut out);
    out
}

/// Render diagnostics as human readable text (stderr).
pub fn render_text(diagnostics: &[FileDiagnostic]) -> String {
    let mut out = String::new();
    for item in diagnostics {
        let diagnostic = &item.diagnostic;
        let location = match item.line_col() {
            Some((line, column)) => format!("{}:{line}:{column}", item.path.display()),
            None => item.path.display().to_string(),
        };
        out.push_str(&format!(
            "{}[{}]: {}: {}\n",
            severity_name(diagnostic),
            diagnostic.code,
            location,
            diagnostic.message
        ));
        if let Some(line_text) = item.line_text() {
            let index = marqdo_span::LineIndex::new(&item.source);
            if let Some(span) = diagnostic.span {
                let position = index.line_col(span.start);
                let caret_offset = position.column.saturating_sub(1);
                out.push_str(&format!("  {}\n", line_text.trim_end()));
                out.push_str(&format!(
                    "  {}^\n",
                    " ".repeat(caret_offset.min(line_text.len()))
                ));
            }
        }
        for related in &diagnostic.related {
            let mut message = related.message.clone();
            if let Some(span) = related.span {
                let index = marqdo_span::LineIndex::new(&item.source);
                let position = index.line_col(span.start);
                message = format!("{}:{}: {}", position.line, position.column, message);
            }
            out.push_str(&format!("  note: {message}\n"));
        }
        for hint in &diagnostic.hints {
            out.push_str(&format!("  hint: {hint}\n"));
        }
        push_guidance(diagnostic, &mut out);
    }
    out
}

/// Serialize one diagnostic with file/line/column metadata.
pub fn diagnostic_json(item: &FileDiagnostic) -> Json {
    let diagnostic = &item.diagnostic;
    let (line, column) = item
        .line_col()
        .map(|(line, column)| (Json::from(line), Json::from(column)))
        .unwrap_or((Json::Null, Json::Null));
    let mut value = json!({
        "file": item.path.display().to_string(),
        "module": item.module_id.to_string(),
        "line": line,
        "column": column,
        "severity": severity_name(diagnostic),
        "code": diagnostic.code,
        "message": diagnostic.message,
        "hints": diagnostic.hints,
    });
    if !diagnostic.related.is_empty() {
        let index = marqdo_span::LineIndex::new(&item.source);
        value["related"] = Json::Array(
            diagnostic
                .related
                .iter()
                .map(|note| {
                    let position = note.span.map(|span| index.line_col(span.start));
                    json!({
                        "message": note.message,
                        "span": note.span.map(|span| json!({"start": span.start, "end": span.end})),
                        "line": position.map(|position| position.line),
                        "column": position.map(|position| position.column),
                    })
                })
                .collect(),
        );
    }
    if !diagnostic.extensions.is_empty() {
        value["extensions"] = serde_json::to_value(&diagnostic.extensions).unwrap_or_default();
    }
    value
}

/// Serialize diagnostics.
pub fn diagnostics_json(diagnostics: &[FileDiagnostic]) -> Json {
    Json::Array(diagnostics.iter().map(diagnostic_json).collect())
}

/// Print a JSON value to stdout.
pub fn print_json(value: &Json) {
    println!(
        "{}",
        serde_json::to_string_pretty(value).unwrap_or_default()
    );
}

/// Count errors.
pub fn error_count(diagnostics: &[FileDiagnostic]) -> usize {
    diagnostics
        .iter()
        .filter(|item| item.diagnostic.is_error())
        .count()
}

#[cfg(test)]
mod tests {
    #[test]
    fn compact_json_truncates_on_a_utf8_boundary() {
        let long = serde_json::json!({"причина": "ошибка".repeat(80)});
        let compact = super::compact_json(&long);
        assert!(compact.ends_with("..."));
        assert!(compact.len() <= 243, "{}", compact.len());
        assert!(std::str::from_utf8(compact.as_bytes()).is_ok());
    }
}
