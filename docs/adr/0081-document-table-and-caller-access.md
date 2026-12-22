# ADR-0081 — Read-only document table projection and caller module identity

Status: **Accepted** (2026-12-22).
Related: [ADR-0074](0074-document-runtime-read.md), [ADR-0064](0064-stable-core-extension-boundary.md), [ADR-0071](0071-engine-host-contract-boundary.md), [ADR-0076](0076-actionable-diagnostic-contract.md), [ADR-0077](0077-versionless-public-protocol.md).

## Context

Marqdo's frozen Markdown profile (`marqdo.md.v1`) already parses GFM tables into canonical `MdKind::Table` / `MdKind::TableRow` / `MdKind::TableCell` AST nodes with UTF-8 source spans and alignments. The runtime already has a first-class `Value::Table` type with read-only primitives (`table.columns`, `table.row`, `table.cell`, `长度`), and the standard library already provides collection operations (`std:collections/table`) and GFM serialization (`std:data/table`).

The missing bridge is read-only runtime access from an already-loaded document's parsed AST to a `Value::Table`. Without it, programs that consume Markdown tables must re-parse raw text returned by `document.read(...)` using fragile string splitting, which diverges from the authoritative GFM parser on tables without outer pipes, cells with spaces, escaped pipes (`\|`), empty cells, and inline formatting.

In addition, library modules such as `std:data/table` need a reliable way to resolve caller-relative anchors (such as `"#采购清单"` or `"warehouse.mq.md#商品清单"`) against the calling user module rather than the library's own module identity.

## Decision

We adopt a three-layer architecture matching Marqdo 3.x:

1. **Markdown AST (`marqdo-markdown` / `marqdo.md.v1`) stays unchanged.**
   GFM tables remain inert document data. No new Markdown syntax is introduced, no variables are declared automatically, no cells are executed, and tables are not required to appear inside `@exec` sections.

2. **Minimal read-only Host & Runtime projection (`marqdo-host-contract`, `marqdo-host`, `marqdo-runtime`, `cli`).**
   - `marqdo-host-contract` adds `DocumentTable` to `DocumentModule` and a default-unavailable `Host::document_table(module, unit, index?, expected_digest?, ctx)` method.
   - The composition root (`crates/cli/src/document_snapshot.rs`) extracts `DocumentTable` entries directly from the already-parsed `MdNode` AST during snapshot construction (zero re-parsing, zero disk I/O), attributing each table to its innermost owning unit by span (matching `marqdo-frontend::resources`).
   - Two pure builtins expose this to programs:
     - `document.table(module, unit, index?, expected_digest?) -> Map`: returns `{ok: true, module, unit, anchors, source_digest, index, table_count, span, alignments, table}` or a structured `document.*` failure map (`document.not_loaded`, `document.unknown_unit`, `document.stale_source`, `document.no_table`, `document.ambiguous_table`, `document.table_out_of_range`, `document.too_large`, `document.invalid_request`). Cells remain `Text` (`plain_text(cell).trim()`). `Value::Table` is materialized on call.
     - `document.caller() -> Map`: returns `{ok: true, current_module, caller_module, entry_module}` using canonical logical module IDs from the interpreter's module call stack (never host paths). `caller_module` is the nearest enclosing frame whose module differs from `current_module` (or `current_module` when called directly in the entry module).

3. **Standard library owns ergonomic access, explicit typing, and serialization.**
   - `std:collections/table` adds record/column/cell access helpers (`记录`, `记录集`, `取列`, `取值`) alongside its existing collection operations.
   - `std:data/table` adds `读取` and `按类型读取` (explicit column type map `"Text"` / `"Int"` / `"Float"` / `"Bool"` with structured `table.type_mismatch` location reporting), delegates `记录`/`记录集`/`取列`/`取值` to `std:collections/table` without duplication, and retains `转GFM`.

## Boundaries & Protocol Evolution Classification

- **Change class**: additive runtime builtins (`document.table`, `document.caller`) and an additive default-unavailable `Host::document_table` method.
- **No wire changes**: `marqdo.analysis`, `marqdo.observation`, `marqdo.cli-tool`, `marqdo.environment`, `marqdo.diagnostic`, and Value Wire are completely unchanged. No protocol version numbers are introduced (ADR-0077).
- **Read-only & bounded**: no files are opened, no dynamic imports occur, no Markdown is re-parsed at runtime, and explicit table budgets (`MAX_TABLE_COLUMNS = 1024`, `MAX_TABLE_ROWS = 100000`, `MAX_TABLE_CELLS = 500000`) fail closed with `document.too_large`.
- **Single-source identity**: `document_snapshot::catalog` derives units, spans, digests, and tables from the exact same load used by `check --emit`.
- **Engine isolation**: `marqdo-runtime` and `marqdo-host-contract` continue to have zero dependency on `marqdo-markdown`, the loader, or host filesystem paths (ADR-0071).

## Rejected Alternatives

- **Re-parsing Markdown tables in stdlib via string splitting**: creates a second Markdown grammar that diverges from comrak on outer-pipe-omitted GFM tables, escaped pipes, whitespace, and inline formatting.
- **Implicit cell type inference**: corrupts string identifiers such as `"001"` into integers (`1`) and creates surprising type instability across document edits. All cells stay `Text` by default; typed conversion is explicit via `std:data/table.按类型读取`.
- **Silently selecting the first table when a unit contains multiple tables**: hides ambiguity. Omitting `index` on a multi-table unit returns `document.ambiguous_table` with `table_count` and guidance to specify `0..table_count-1`.
- **Exposing host filesystem paths**: violates the loaded-snapshot authority model of ADR-0074.
- **Expanding `ref("#anchor")` to tables in this phase**: requires a broader disambiguation design when a single heading owns functions, formulas, code fences, and tables simultaneously. Deferred until the resource-reference model is unified.

## Consequences

- Programs can read native GFM tables directly as structured `Table` values without duplicating Markdown parsing.
- Library functions can resolve caller-relative references safely even across nested internal helper calls inside the same library module.
- Existing `document.outline` and `document.read` behavior and all wire schemas remain backward-compatible.
- Future schema-driven reading (`按模式读取`) and unified `ref()` table support can build directly on `document.table` without changing the Host contract.
