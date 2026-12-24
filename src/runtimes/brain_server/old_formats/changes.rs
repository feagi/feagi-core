//! The list of genome changes as programs of the old interface read it

use feagi_genome::genome_worker::genome_server::change_log::{ChangeSnapshot, GenomeChange, GenomeChangeOperation};
use feagi_genome::genome_worker::genome_server::requests::categories::genome::ReadChangesFeagiRequestMessageResponse;
use feagi_genome::genome_worker::genome_server::requests::categories::prelude::MorphologyDefinition;
use serde::Serialize;
use std::time::UNIX_EPOCH;

#[derive(Serialize)]
struct Page<'a> {
    changes: Vec<Change<'a>>,
    latest_sequence: u32,
    oldest_available_sequence: Option<u32>,
    gap: bool,
    has_more: bool,
}

#[derive(Serialize)]
struct Change<'a> {
    sequence: u32,
    change_id: String,
    group_id: String,
    timestamp_ms: u128,
    recorded_at_ms: u128,
    origin: &'static str,
    source: &'static str,
    replayable: bool,
    targets: Vec<Target<'a>>,
    operation: &'a GenomeChangeOperation,
    #[serde(skip_serializing_if = "Option::is_none")]
    before: Option<Snapshot<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    after: Option<Snapshot<'a>>,
    #[serde(skip_serializing_if = "core::ops::Not::not")]
    snapshot_omitted: bool,
}

/// The old interface wrote what was there without saying of what kind
#[derive(Serialize)]
#[serde(untagged)]
enum Snapshot<'a> {
    Morphology(&'a MorphologyDefinition),
}

/// One thing a change touched. For a rename, `id` is the old name and `related_id` the new one
#[derive(Serialize)]
struct Target<'a> {
    kind: &'static str,
    id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    related_id: Option<&'a str>,
}

fn targets(operation: &GenomeChangeOperation) -> Vec<Target<'_>> {
    use GenomeChangeOperation::*;
    let morphology = |id, related_id| vec![Target { kind: "morphology", id, related_id }];
    match operation {
        CreateMorphology { morphology_id, .. } | UpdateMorphology { morphology_id, .. } | DeleteMorphology { morphology_id } => {
            morphology(morphology_id, None)
        }
        RenameMorphology { old_id, new_id } => morphology(old_id, Some(new_id.as_str())),
    }
}

fn snapshot(snapshot: &ChangeSnapshot) -> Snapshot<'_> {
    match snapshot {
        ChangeSnapshot::Morphology(definition) => Snapshot::Morphology(definition),
    }
}

fn change(entry: &GenomeChange) -> Change<'_> {
    let change_id = entry.change_id.to_string();
    let time_ms = entry.time.duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis());
    Change {
        sequence: entry.sequence,
        group_id: change_id.clone(),
        change_id,
        timestamp_ms: time_ms,
        recorded_at_ms: time_ms,
        origin: "local",
        source: "request",
        replayable: true,
        targets: targets(&entry.operation),
        operation: &entry.operation,
        before: entry.before.as_ref().map(snapshot),
        after: entry.after.as_ref().map(snapshot),
        snapshot_omitted: entry.snapshot_omitted,
    }
}

pub(super) fn page(reply: &ReadChangesFeagiRequestMessageResponse) -> Option<String> {
    serde_json::to_string(&Page {
        changes: reply.changes.iter().map(change).collect(),
        latest_sequence: reply.latest_sequence.unwrap_or(0),
        oldest_available_sequence: reply.oldest_available_sequence,
        gap: reply.gap,
        has_more: reply.has_more,
    })
    .ok()
}
