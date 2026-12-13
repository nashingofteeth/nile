//! Read-only workspace status for the clip expert.
//!
//! `status` summarizes intents, deliverables, reports, corrections and cases
//! without writing project state. Opening the expert context may create its
//! standard workspace directories. Batch assembly is a driver loop: each
//! intent applies against its own base revision, so a delivery makes the
//! remaining approved intents stale; the CAS conflict names the intent to
//! re-propose and re-approve.

use std::collections::BTreeMap;

use nle_expert_kit::ExpertContext;
use serde::Serialize;
use serde_json::{Value, json};

use crate::error::Error;

fn state_name(state: nle_core::IntentState) -> String {
    serde_json::to_value(state)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_else(|| format!("{state:?}").to_ascii_lowercase())
}

fn count_states<T: Serialize>(
    items: &[T],
    state: impl Fn(&T) -> String,
) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for item in items {
        *counts.entry(state(item)).or_insert(0) += 1;
    }
    counts
}

fn files_in(dir: &std::path::Path) -> Vec<Value> {
    // Never follow a symlinked directory or file out of the workspace.
    if !std::fs::symlink_metadata(dir)
        .is_ok_and(|metadata| metadata.is_dir() && !metadata.file_type().is_symlink())
    {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() || file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if metadata.is_file() {
            out.push(json!({
                "file": path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
                "bytes": metadata.len(),
                "modified_ms": metadata.modified().ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|elapsed| elapsed.as_millis() as u64),
            }));
        }
    }
    out.sort_by(|left, right| {
        left["file"]
            .as_str()
            .unwrap_or("")
            .cmp(right["file"].as_str().unwrap_or(""))
    });
    out
}

/// Read-only workspace summary.
pub fn status(context: &mut ExpertContext) -> Result<Value, Error> {
    let project = context.show()?;
    let list = context.intents(None)?;
    let cases = context.cases().list()?;
    let workspace = context.workspace().to_path_buf();
    let intents: Vec<Value> = list
        .intents
        .iter()
        .map(|intent| {
            json!({
                "id": intent.id,
                "title": intent.title,
                "state": state_name(intent.state),
                "sequence": intent.sequence,
                "actions": intent.actions,
                "updated_ms": intent.updated,
            })
        })
        .collect();
    Ok(json!({
        "workspace": workspace,
        "active_sequence": (!project.sequences.is_empty()).then(|| project.active_id()),
        "intents": intents,
        "intent_states": count_states(&list.intents, |intent| state_name(intent.state)),
        "deliverables": files_in(&workspace.join("deliverables")),
        "reports": files_in(&workspace.join("reports")),
        "cases": count_states(&cases, |case| format!("{:?}", case.state).to_ascii_lowercase()),
        "directives": workspace.join("directives.json").is_file(),
        "corrections": workspace.join("corrections.json").is_file(),
        "selections": files_in(&workspace.join("selections")),
    }))
}
