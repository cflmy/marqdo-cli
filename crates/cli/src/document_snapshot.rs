//! Build the immutable read-only document snapshot for the runtime.
//!
//! The snapshot contains exactly the modules that `prepare` already loaded for
//! this run/call (the entry plus its explicit import closure). It reuses the
//! frontend unit index that Analysis revision 3 projects, so `document.outline`
//! and `document.read` return the same identities and byte spans as
//! `check --emit` — without reading files again, parsing Markdown or executing
//! anything.

use std::collections::{BTreeMap, BTreeSet};

use marqdo_host_contract::{DocumentModule, DocumentUnit};
use marqdo_span::Span;

use crate::loader::LoadedProject;

/// Maximum number of modules exposed to the runtime in one run.
const MAX_MODULES: usize = 128;
/// Maximum total source bytes exposed to the runtime in one run.
const MAX_TOTAL_BYTES: usize = 16 * 1024 * 1024;

/// Build the snapshot, or an empty catalog when the loaded project exceeds the
/// documented snapshot budget.
///
/// An over-budget project keeps running normally but the document builtins
/// report `document.too_large` instead of silently serving a truncated view.
pub fn catalog(project: &LoadedProject) -> Vec<DocumentModule> {
    if project.files.len() > MAX_MODULES {
        return Vec::new();
    }
    let total: usize = project.files.values().map(|file| file.source.len()).sum();
    if total > MAX_TOTAL_BYTES {
        return Vec::new();
    }
    project
        .files
        .iter()
        .map(|(module_id, file)| {
            let index = &file.analysis.units;
            let mut anchors_by_unit: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
            for (anchor, unit_id) in &index.anchors {
                anchors_by_unit
                    .entry(unit_id.to_string())
                    .or_default()
                    .insert(anchor.clone());
            }
            let units = index
                .units
                .iter()
                .map(|unit| {
                    let id = unit.id.to_string();
                    let (span, heading_span, mode, parent_id, anchors) = if unit.level == 0 {
                        (
                            Span::new(0, file.source.len()),
                            None,
                            "knowledge".to_string(),
                            None,
                            Vec::new(),
                        )
                    } else {
                        let heading = index
                            .headings
                            .iter()
                            .find(|heading| heading.path == unit.id.path);
                        let full_span = heading
                            .map(|heading| heading.full_span)
                            .unwrap_or(unit.span);
                        let mode = match heading.map(|heading| heading.mode) {
                            Some(marqdo_frontend::units::SemanticMode::Exec) => "exec".to_string(),
                            _ => "knowledge".to_string(),
                        };
                        let parent_id = heading.map(|heading| heading.parent_id.to_string());
                        (
                            full_span,
                            Some(unit.span),
                            mode,
                            parent_id,
                            anchors_by_unit
                                .get(&id)
                                .map(|anchors| anchors.iter().cloned().collect())
                                .unwrap_or_default(),
                        )
                    };
                    DocumentUnit {
                        id,
                        path: unit.id.path.clone(),
                        parent_id,
                        level: unit.level,
                        mode,
                        anchors,
                        span,
                        heading_span,
                    }
                })
                .collect();
            DocumentModule {
                id: module_id.canonical(),
                source_digest: source_digest(&file.source),
                source: file.source.clone(),
                units,
            }
        })
        .collect()
}

fn source_digest(source: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(source.as_bytes());
    hex::encode(hasher.finalize())
}
