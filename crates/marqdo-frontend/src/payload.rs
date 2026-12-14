//! Payload extraction with a payload → file span map.
//!
//! Inside an `@exec` scope, `Strong`, `Emph` and inline `Code` are equivalent
//! one-statement carriers. For `Strong`/`Emph` the payload is the
//! concatenation of their direct `text` and `code` children; a nested carrier
//! is an error. The expression/statement parser sees only the concatenated
//! string, so its spans are payload-relative; this module maps them back to the
//! original file so diagnostics point at real source.

use marqdo_expression::{Arg, AssignTarget, Expr, RecordEntry, Statement, StatementKind};
use marqdo_markdown::{MdKind, MdNode, PayloadError};
use marqdo_span::Span;

/// One contiguous payload segment and where it came from in the file.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Segment {
    payload_start: usize,
    payload_end: usize,
    file: Span,
    byte_exact: bool,
}

/// Map from concatenated payload offsets back to original file spans.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PayloadSegments {
    segments: Vec<Segment>,
    payload_len: usize,
}

impl PayloadSegments {
    /// Build the payload string and its span map for an executable node.
    ///
    /// The strict shape rules are identical to
    /// [`marqdo_markdown::executable_payload`]: only `text` and `code` children
    /// are allowed, everything else is a hard error.
    pub fn of(node: &MdNode) -> Result<(String, PayloadSegments), PayloadError> {
        Self::from_children(&node.children)
    }

    /// Build a payload with offsets into the original Markdown source.
    pub(crate) fn of_in_source(
        node: &MdNode,
        source: &str,
    ) -> Result<(String, PayloadSegments), PayloadError> {
        Self::from_children_with_source(&node.children, Some(source))
    }

    /// Build a payload from an arbitrary child slice (used for call suffixes).
    pub fn from_children(children: &[MdNode]) -> Result<(String, PayloadSegments), PayloadError> {
        Self::from_children_with_source(children, None)
    }

    fn from_children_with_source(
        children: &[MdNode],
        source: Option<&str>,
    ) -> Result<(String, PayloadSegments), PayloadError> {
        let mut payload = String::new();
        let mut result = PayloadSegments::default();
        for child in children {
            let literal = child.literal.as_deref().unwrap_or_default();
            match &child.kind {
                MdKind::Text => {
                    // Escapes and entities can change the AST text. When the
                    // original bytes differ, retain the node's source range.
                    let exact = source.is_none_or(|source| {
                        source.get(child.span.start..child.span.end) == Some(literal)
                    });
                    result.push_segment(literal.len(), child.span, exact);
                }
                MdKind::Code { ticks } => {
                    let mapped = source.map_or_else(
                        || Self::single(literal, code_content(child.span, *ticks)),
                        |source| Self::for_code(literal, child.span, *ticks, source),
                    );
                    for segment in mapped.segments {
                        result.push_segment(
                            segment.payload_end - segment.payload_start,
                            segment.file,
                            segment.byte_exact,
                        );
                    }
                }
                other => {
                    return Err(PayloadError {
                        span: child.span,
                        reason: format!(
                            "`{}` is not a valid payload inside an executable node",
                            other.tag()
                        ),
                    });
                }
            }
            payload.push_str(literal);
        }
        Ok((payload, result))
    }

    /// Build a single-segment payload map for one literal code span.
    pub fn single(literal: &str, file: Span) -> PayloadSegments {
        let mut result = Self::default();
        result.push_segment(literal.len(), file, true);
        result
    }

    pub(crate) fn for_code(literal: &str, carrier: Span, ticks: usize, source: &str) -> Self {
        let file = code_content(carrier, ticks);
        let mut result = Self::default();
        let Some(mut raw) = source.get(file.start..file.end) else {
            result.push_segment(literal.len(), carrier, false);
            return result;
        };
        if raw == literal {
            return Self::single(literal, file);
        }

        // CommonMark replaces line endings with spaces and, when both edges
        // are spaces and the contents are not all spaces, removes one at each
        // edge. Check against the AST literal before assigning byte offsets.
        let normalized = raw.replace("\r\n", " ").replace(['\r', '\n'], " ");
        let mut start = file.start;
        if normalized != literal {
            let unpadded = normalized
                .strip_prefix(' ')
                .and_then(|text| text.strip_suffix(' '))
                .filter(|text| text.bytes().any(|byte| byte != b' '));
            if unpadded != Some(literal) {
                result.push_segment(literal.len(), file, false);
                return result;
            }
            let leading = if raw.starts_with("\r\n") { 2 } else { 1 };
            let trailing = if raw.ends_with("\r\n") { 2 } else { 1 };
            raw = &raw[leading..raw.len() - trailing];
            start += leading;
        }
        for part in raw.split_inclusive("\r\n") {
            if let Some(before) = part.strip_suffix("\r\n") {
                let end = start + before.len();
                result.push_segment(before.len(), Span::new(start, end), true);
                result.push_segment(1, Span::new(end, end + 2), false);
            } else {
                result.push_segment(part.len(), Span::new(start, start + part.len()), true);
            }
            start += part.len();
        }
        result
    }

    fn push_segment(&mut self, len: usize, file: Span, byte_exact: bool) {
        if len > 0 {
            self.segments.push(Segment {
                payload_start: self.payload_len,
                payload_end: self.payload_len + len,
                file,
                byte_exact,
            });
            self.payload_len += len;
        }
    }

    /// Payload length in bytes.
    pub fn len(&self) -> usize {
        self.payload_len
    }

    /// Whether the payload is empty.
    pub fn is_empty(&self) -> bool {
        self.payload_len == 0
    }

    /// Map a payload byte offset to a file byte offset.
    ///
    /// A boundary offset belongs to the *next* segment so that a span starting
    /// exactly at a code-span boundary maps to the first byte inside the code
    /// span, not to its backtick delimiter.
    pub fn map_offset(&self, offset: usize) -> usize {
        let offset = offset.min(self.payload_len);
        for segment in &self.segments {
            if segment.payload_start <= offset && offset < segment.payload_end {
                return if segment.byte_exact {
                    (segment.file.start + offset - segment.payload_start).min(segment.file.end)
                } else {
                    segment.file.start
                };
            }
        }
        self.segments
            .last()
            .map(|segment| segment.file.end)
            .unwrap_or(0)
    }

    /// Map a payload span to a file span.
    pub fn map_span(&self, span: Span) -> Span {
        let start = self.map_offset(span.start);
        let end = span.end.min(self.payload_len);
        if span.start >= end {
            return Span::new(start, start);
        }
        // An exclusive end belongs to the preceding segment. This keeps the
        // closing delimiter of an adjacent inline code node out of the span.
        let end = self
            .segments
            .iter()
            .find(|segment| segment.payload_start < end && end <= segment.payload_end)
            .map_or(start, |segment| {
                if segment.byte_exact {
                    (segment.file.start + end - segment.payload_start).min(segment.file.end)
                } else {
                    segment.file.end
                }
            });
        Span::new(start, end)
    }

    /// Map and rewrite every span in an expression tree.
    pub fn rewrite_expr(&self, expr: &mut Expr) {
        rewrite_expr_spans(expr, self);
    }

    /// Map and rewrite every span in a parsed statement.
    pub fn rewrite_statement(&self, statement: &mut Statement) {
        statement.span = self.map_span(statement.span);
        if let StatementKind::Assign { target, value } = &mut statement.kind {
            match target {
                AssignTarget::Local { name_span, .. } => {
                    *name_span = self.map_span(*name_span);
                }
                AssignTarget::Index { base, index, span } => {
                    *span = self.map_span(*span);
                    self.rewrite_expr(base);
                    self.rewrite_expr(index);
                }
            }
            self.rewrite_expr(value);
        }
        if let StatementKind::Expr(expr) = &mut statement.kind {
            self.rewrite_expr(expr);
        }
    }

    /// Map and rewrite every span in a call argument list.
    pub fn rewrite_args(&self, args: &mut [Arg]) {
        for arg in args {
            arg.span = self.map_span(arg.span);
            self.rewrite_expr(&mut arg.value);
        }
    }
}

fn rewrite_expr_spans(expr: &mut Expr, segments: &PayloadSegments) {
    match expr {
        Expr::Int(_) | Expr::Float(_) | Expr::Text(_) | Expr::Bool(_) | Expr::None => {}
        Expr::Ident(ident) => ident.span = segments.map_span(ident.span),
        Expr::List(items) => {
            for item in items {
                rewrite_expr_spans(item, segments);
            }
        }
        Expr::Record(entries) => {
            for entry in entries {
                entry.key_span = segments.map_span(entry.key_span);
                rewrite_expr_spans(&mut entry.value, segments);
            }
        }
        Expr::Unary { operand, span, .. } => {
            *span = segments.map_span(*span);
            rewrite_expr_spans(operand, segments);
        }
        Expr::Binary {
            left, right, span, ..
        } => {
            *span = segments.map_span(*span);
            rewrite_expr_spans(left, segments);
            rewrite_expr_spans(right, segments);
        }
        Expr::Call { callee, args, span } => {
            *span = segments.map_span(*span);
            rewrite_expr_spans(callee, segments);
            for arg in args {
                arg.span = segments.map_span(arg.span);
                rewrite_expr_spans(&mut arg.value, segments);
            }
        }
        Expr::Member { base, span, .. } => {
            *span = segments.map_span(*span);
            rewrite_expr_spans(base, segments);
        }
        Expr::Index {
            base, index, span, ..
        } => {
            *span = segments.map_span(*span);
            rewrite_expr_spans(base, segments);
            rewrite_expr_spans(index, segments);
        }
    }
}

fn code_content(span: Span, ticks: usize) -> Span {
    Span::new(
        span.start.saturating_add(ticks),
        span.end.saturating_sub(ticks),
    )
}

/// Record entry is re-exported for completeness of the walker contract.
pub type _RecordEntry = RecordEntry;

#[cfg(test)]
mod tests {
    use super::*;
    use marqdo_markdown::parse;

    fn first_strong(source: &str) -> MdNode {
        let doc = parse(source);
        let mut found = None;
        doc.root.walk(&mut |node| {
            if found.is_none() && node.kind == MdKind::Strong {
                found = Some(node.clone());
            }
        });
        found.expect("strong node")
    }

    #[test]
    fn payload_and_spans_are_preserved() {
        let source = "正文 **结果 = 1 + 2** 结尾";
        let node = first_strong(source);
        let (payload, segments) = PayloadSegments::of(&node).unwrap();
        assert_eq!(payload, "结果 = 1 + 2");
        let span = segments.map_span(Span::new(0, 6));
        assert_eq!(&source[span.start..span.end], "结果");
        // "1" starts after "结果 = " (9 bytes).
        let one = segments.map_span(Span::new(9, 10));
        assert_eq!(&source[one.start..one.end], "1");
    }

    #[test]
    fn span_maps_across_text_and_code_segments() {
        let source = "**面积 = `计算(r=1)`**";
        let node = first_strong(source);
        let (payload, segments) = PayloadSegments::of(&node).unwrap();
        assert_eq!(payload, "面积 = 计算(r=1)");
        let start = payload.find("计算").unwrap();
        let call = segments.map_span(Span::new(start, start + "计算".len()));
        assert_eq!(&source[call.start..call.end], "计算");
    }

    #[test]
    fn nested_markup_is_a_hard_error() {
        let node = first_strong("**a *b* c**");
        let error = PayloadSegments::of(&node).unwrap_err();
        assert!(error.reason.contains("emph"));
    }
}

#[cfg(test)]
mod extra_span_tests {
    use super::*;
    use marqdo_markdown::parse;

    fn first_strong(source: &str) -> MdNode {
        let doc = parse(source);
        let mut found = None;
        doc.root.walk(&mut |node| {
            if found.is_none() && node.kind == MdKind::Strong {
                found = Some(node.clone());
            }
        });
        found.expect("strong node")
    }

    #[test]
    fn double_backtick_code_span_maps_inside_both_delimiters() {
        let source = "**``n = 2 ** 3``**";
        let node = first_strong(source);
        let (payload, segments) = PayloadSegments::of(&node).unwrap();
        assert_eq!(payload, "n = 2 ** 3");
        let two = payload.find('2').expect("literal 2");
        let span = segments.map_span(Span::new(two, two + 1));
        assert_eq!(&source[span.start..span.end], "2");
        assert_eq!(&source[2..4], "``");
        assert_eq!(&source[span.start..span.start + 6], "2 ** 3");
    }

    #[test]
    fn utf8_prefix_and_multiline_payload_map_to_original_bytes() {
        let source = "**中文 = `2 ** 3`**";
        let node = first_strong(source);
        let (payload, segments) = PayloadSegments::of(&node).unwrap();
        assert_eq!(payload, "中文 = 2 ** 3");
        let chinese = payload.find("中文").expect("chinese");
        let span = segments.map_span(Span::new(chinese, chinese + "中文".len()));
        assert_eq!(&source[span.start..span.end], "中文");
        let power = payload.find("2 ** 3").expect("power");
        let span = segments.map_span(Span::new(power, power + "2 ** 3".len()));
        assert_eq!(&source[span.start..span.end], "2 ** 3");
    }

    #[test]
    fn condition_literal_span_excludes_backticks_for_one_and_two_ticks() {
        for source in [
            "## @exec f\n\n`if n ** 2 ==`\n",
            "## @exec f\n\n``if n ** 2 ==``\n",
        ] {
            let result = crate::analyze_source("index.mq.md", source);
            let diagnostic = result
                .diagnostics
                .iter()
                .find(|diagnostic| diagnostic.code == marqdo_value::codes::SEM_SYNTAX)
                .unwrap_or_else(|| panic!("no sem.syntax diagnostic for {source:?}"));
            let span = diagnostic
                .span
                .expect("condition parse error has a source span");
            let condition = source.find("n ** 2 ==").expect("condition text");
            let closing = source.rfind('`').expect("closing backtick");
            assert!(
                span.start >= condition && span.end <= closing,
                "span must point inside the carrier payload, before the closing backtick:                  {span:?} in {source:?}"
            );
        }
    }

    #[test]
    fn condition_description_rejects_executable_roles() {
        // RFC-LANG-0002 no longer rejects Strong/Emph next to a code span:
        // every carrier is an independent statement. The preserved intent is
        // that a malformed control sequence after `if` is a hard error; it is
        // repurposed as an unclosed-control negative.
        for tail in ["**print(1)**", "*1*"] {
            let source = format!("## @exec f\n\n`if n > 0` {tail}\n");
            let result = crate::analyze_source("index.mq.md", &source);
            assert!(
                result
                    .diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.code == "sem.unclosed_control"),
                "executable tail `{tail}` was not rejected: {:#?}",
                result.diagnostics
            );
        }
    }

    #[test]
    fn condition_description_allows_inert_inline_content() {
        // Inline code spans are payload carriers in Exec scope, so the old inert
        // `惰性代码` example is now a statement; prose, a link and a carrier-free
        // block quote remain inert and must not be rejected.
        let source = "## @exec f\n\n`n = 1`\n\n1. `n > 0` 普通说明与 [链接](#f)。\n\n   > print(1)\n\n`return n`\n";
        let result = crate::analyze_source("index.mq.md", source);
        assert!(
            !result.has_errors(),
            "inert description was rejected: {:#?}",
            result.diagnostics
        );
    }
}
