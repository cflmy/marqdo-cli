//! Read-only document snapshot exposed to the language runtime.
//!
//! The engine must not read project files, parse Markdown or depend on the
//! loader. The composition root builds one immutable snapshot of the modules
//! that were already statically loaded (`check`/`run`/`call` share the same
//! `prepare` step) and hands it to the host. The host exposes two read-only
//! operations over that snapshot; nothing here can execute code, load a module,
//! start a worker or access the network.
//!
//! Identity and spans follow the public Analysis revision 3 projection:
//! canonical module/unit ids, UTF-8 half-open byte spans, exact source text and
//! the module `source_digest`. Reading a section never re-parses the document.

use marqdo_span::Span;

/// One unit of a loaded document snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentUnit {
    /// Canonical unit identity (same rendering as Analysis `units[].id`).
    pub id: String,
    /// Canonical heading path (empty for the document root).
    pub path: Vec<String>,
    /// Parent unit id (`None` for the root).
    pub parent_id: Option<String>,
    /// Heading level (0 for the root).
    pub level: u8,
    /// Effective mode: `exec` or `knowledge`.
    pub mode: String,
    /// GitHub-style navigation anchors naming this unit (sorted, unique).
    pub anchors: Vec<String>,
    /// Complete section span: heading through the next same-or-higher heading
    /// or EOF. The root covers the whole source.
    pub span: Span,
    /// Heading span (`None` for the root).
    pub heading_span: Option<Span>,
}

/// One GFM table extracted from the already-parsed Markdown AST of a loaded
/// document snapshot. Cells remain raw `Text` (`plain_text(cell).trim()`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentTable {
    /// Canonical id of the innermost unit owning this table.
    pub unit_id: String,
    /// 0-based order of this table within `unit_id`.
    pub index_in_unit: usize,
    /// UTF-8 half-open byte span of the table node in `source`.
    pub span: Span,
    /// Column alignments (`none` / `left` / `center` / `right`).
    pub alignments: Vec<String>,
    /// Header cell texts in column order.
    pub header: Vec<String>,
    /// Body rows; each row has exactly `header.len()` cell texts.
    pub rows: Vec<Vec<String>>,
}

/// One statically loaded module in the snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentModule {
    /// Canonical module identity (same rendering as Analysis `modules[].id`).
    pub id: String,
    /// SHA-256 of the exact source bytes, lowercase hex (no prefix).
    pub source_digest: String,
    /// Exact UTF-8 source text.
    pub source: String,
    /// Units in document order, root first.
    pub units: Vec<DocumentUnit>,
    /// GFM tables in document order, each attributed to its innermost unit.
    pub tables: Vec<DocumentTable>,
}
