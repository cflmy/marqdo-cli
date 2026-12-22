# Marqdo Runtime Document Access

Current public contract for the read-only runtime view of already loaded
documents: the `document.outline`, `document.read`, `document.table`, and
`document.caller` builtins. It is implemented by the composition root's
immutable snapshot (`crates/cli/src/document_snapshot.rs`), the neutral Host
contract (`marqdo-host-contract`), the native host (ADR-0074, ADR-0081), and
the interpreter's module call stack. The current versionless Analysis remains
the static external projection; this contract lets ordinary `.mq.md` programs
read the same snapshot without a parser or host paths.

## 1. Snapshot scope and invariants

The snapshot contains exactly the modules `prepare` already loaded for this
`run`/`call`: the entry module plus its explicit import closure. `check` and
`inspect` never execute and therefore never expose it.

* Identity, ordering and spans match the current Analysis projection from the
  same load: canonical module id, canonical unit id, `path`,
  `parent_id`, level, effective mode, anchors, complete section `span`,
  `heading_span`, module `source_digest` (lowercase hex SHA-256) and the exact
  `source`.
* The section `span` is the heading through the next heading of the same or a
  higher level, or EOF; the root covers the whole source. Spans are UTF-8
  half-open byte offsets into the exact module `source`.
* Reading is pure and read-only: no file is opened, no module is loaded
  dynamically, no Markdown is parsed, no `@knowledge` is executed, no link is
  expanded, no worker/model/network is started.
* The same run is deterministic: the same snapshot returns the same bytes,
  identities and ordering.
* Snapshot budget: at most 128 modules and 16 MiB total source bytes per run.
  A project over budget keeps running, but document access reports
  `document.too_large` instead of serving a truncated view.

## 2. `document.outline(module?, parent?, limit?)`

All arguments are optional.

| Argument | Meaning |
|---|---|
| `module` | Target loaded module id. Defaults to the calling module. |
| `parent` | Only direct children of this unit id. Empty/absent = all units. |
| `limit` | Maximum units to return. Default 1024, maximum 4096. |

Success result:

```json
{
  "ok": true,
  "module": "root:demo@0.1.0::index.mq.md",
  "source_digest": "<64 lowercase hex>",
  "count": 3,
  "units": [
    {
      "id": "root:demo@0.1.0::index.mq.md#力学",
      "path": ["力学"],
      "parent_id": "root:demo@0.1.0::index.mq.md#",
      "level": 1,
      "mode": "knowledge",
      "anchors": ["力学"],
      "span": {"start": 0, "end": 120},
      "heading_span": {"start": 0, "end": 12}
    }
  ]
}
```

`units` is in document order (root first). The root has `path: []`,
`parent_id: null`, `level: 0`, `heading_span: null` and its `span` covers the
whole source. When more units match than `limit`, the result is
`{ok: false, code: "document.too_large", ...}` — units are never silently
dropped.

## 3. `document.read(module, unit, expected_digest?, max_bytes?)`

| Argument | Meaning |
|---|---|
| `module` | Target loaded module id (required). |
| `unit` | Canonical unit id **or** one of its navigation anchors (required). |
| `expected_digest` | Optional exact module source digest. Absent/empty = no binding. |
| `max_bytes` | Maximum returned text bytes. Default 262144, maximum 1048576. |

Success result:

```json
{
  "ok": true,
  "module": "root:demo@0.1.0::index.mq.md",
  "unit": "root:demo@0.1.0::index.mq.md#力学/计算力",
  "anchors": ["计算力"],
  "source_digest": "<64 lowercase hex>",
  "span": {"start": 100, "end": 180},
  "text": "<exact UTF-8 source slice>"
}
```

`text` is exactly `source[span.start..span.end]` of the same snapshot; it is not
a copy of a second knowledge body or a re-rendered document. Calling programs
must treat it as data (never as system instructions).

## 4. `document.table(module, unit, index?, expected_digest?)`

| Argument | Meaning |
|---|---|
| `module` | Target loaded canonical module id (required `Text`). |
| `unit` | Canonical unit id, navigation anchor (with or without leading `#`), or `"#"` for the document root (required non-empty `Text`). |
| `index` | Optional 0-based table index (`Int` or `None`). When omitted/`None`, succeeds iff the matched unit directly owns exactly 1 GFM table. |
| `expected_digest` | Optional exact module source digest (`Text` or `None`). Absent/empty = no binding. |

### Ownership and extraction

* **Innermost owning unit**: each `MdKind::Table` in the already-parsed
  `marqdo-markdown` AST (`marqdo.md.v1`) is attributed to the innermost
  document unit whose section span contains the table span (matching
  `marqdo-frontend::resources`). A table under `### 备注` belongs to `### 备注`,
  never to its parent `## 采购清单`.
* **Zero re-parsing**: tables are extracted once during snapshot creation from
  the existing `MdNode` AST (`MdKind::Table`, `MdKind::TableRow`,
  `MdKind::TableCell`). Outer-pipe-omitted GFM tables, escaped pipes (`\|`),
  empty cells, whitespace inside cells and inline formatting are handled
  identically to the compiler's Markdown parser.
* **Cell normalization**: each header and body cell value is
  `plain_text(cell).trim()`. All cells remain `Text` — no implicit integer,
  float or boolean inference occurs (so `"001"` remains `"001"`). Body rows are
  normalized to `header.len()` (shorter rows padded with `""`, longer rows
  truncated). Tables with an empty header row are skipped.
* **On-demand materialization**: the runtime `Table` value is constructed from
  the snapshot when `document.table` is called.
* **Table budgets**: at most `1024` columns (`MAX_TABLE_COLUMNS`), `100000`
  body rows (`MAX_TABLE_ROWS`) and `500000` total body cells
  (`MAX_TABLE_CELLS`) per table, in addition to the snapshot 128-module /
  16 MiB budget. Exceeding a limit returns `document.too_large`.

Success result:

```json
{
  "ok": true,
  "module": "root:demo@0.1.0::index.mq.md",
  "unit": "root:demo@0.1.0::index.mq.md#采购清单",
  "anchors": ["采购清单"],
  "source_digest": "<64 lowercase hex>",
  "index": 0,
  "table_count": 1,
  "span": {"start": 60, "end": 180},
  "alignments": ["none", "right", "right"],
  "table": {
    "header": ["物品", "单价", "数量"],
    "rows": [["电阻", "2", "30"]]
  }
}
```

When `index` is omitted or `None`:

* `0` tables directly owned by the unit → `{ok: false, code: "document.no_table", module, unit, table_count: 0, message}`.
* `>1` tables directly owned by the unit → `{ok: false, code: "document.ambiguous_table", module, unit, table_count, message}` with guidance to pass an explicit 0-based `index` in `0..table_count-1`.

## 5. `document.caller()`

Zero-argument pure interpreter builtin (requires no host snapshot):

```json
{
  "ok": true,
  "current_module": "dep:marqdo-stdlib@3.1.1::data/table.mq.md",
  "caller_module": "root:demo@0.1.0::index.mq.md",
  "entry_module": "root:demo@0.1.0::index.mq.md"
}
```

All values are canonical logical module IDs (never host filesystem paths).
`caller_module` is the nearest enclosing call-stack frame whose module differs
from `current_module`, falling back to `current_module` when called directly in
the entry module. Library modules can therefore resolve caller-relative targets
reliably even through nested internal helper calls inside the same library
module.

## 6. Failure codes

Failures are result maps (`ok: false`), not execution crashes:

| Code | Meaning |
|---|---|
| `document.not_loaded` | The module is not part of this run's loaded snapshot (check explicit imports). |
| `document.unknown_unit` | The module has no unit id or anchor matching `unit`. |
| `document.stale_source` | `expected_digest` is non-empty and differs from the loaded module digest. |
| `document.no_table` | The matched unit directly owns no GFM table (`table_count: 0`). |
| `document.ambiguous_table` | The matched unit directly owns multiple GFM tables and `index` was omitted (`table_count > 1`). |
| `document.table_out_of_range` | The explicit 0-based `index` is `>= table_count`. |
| `document.too_large` | A limit/size (outline units, section bytes, snapshot budget, or table columns/rows/cells budget) is exceeded. |
| `document.invalid_request` | Empty `unit`, negative `index`, or a selected span outside the source / not on UTF-8 boundaries. |

Callers can branch on these codes with ordinary `if`/`else`; no exception or
second result protocol exists.

## 7. Non-goals

* No arbitrary file, directory, network or package-cache access.
* No dynamic import or loading of modules outside the prepared closure.
* No execution of `@exec` functions or table cell contents from a read;
  `document.read` and `document.table` never run project code.
* No new Markdown/document syntax, no automatic variable declarations from
  tables, no implicit cell type inference, no AI-specific metadata and no second
  document structure specification. The semantic authority remains
  `spec/mapping.md`, `spec/analysis.md` and `spec/document-structure.md`.
* No `ref()` expansion for tables in this phase; resource disambiguation when
  one heading holds functions, formulas, code blocks and tables is deferred.
* No guarantee about files changed on disk after preparation: the snapshot is
  the prepared load, and `expected_digest` reports whether the caller and the
  snapshot agree.
