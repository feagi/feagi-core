//! The list of genome changes as programs of the old interface read it, and a change as they send it to be repeated

use feagi_genome::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierBase64};
use feagi_genome::basis::cortical_area::processing::memory::CSTProcessingMemory;
use feagi_genome::basis::cortical_area::CorticalSubType;
use feagi_genome::genome_worker::genome_server::change_log::{
    AreaWithIncoming, ChangeOrigin, ChangeSnapshot, CreatedAreaParams, GenomeChange, GenomeChangeID, GenomeChangeOperation as Operation,
};
use feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::CorticalAreaInfo;
use feagi_genome::genome_worker::genome_server::requests::categories::genome::{
    CreateChangesApplyFeagiRequestMessage, ReadChangesFeagiRequestMessageResponse,
};
use feagi_genome::genome_worker::genome_server::requests::categories::prelude::{
    MappingRule, ModulatorInfo, MorphologyDefinition, RegionMembersEntry,
};
use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
    operation: Written<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    before: Option<Snapshot<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    after: Option<Snapshot<'a>>,
    #[serde(skip_serializing_if = "core::ops::Not::not")]
    snapshot_omitted: bool,
}

/// A change as written. The old interface also said of which type each new area is
#[derive(Serialize)]
#[serde(untagged)]
enum Written<'a> {
    CreatedAreas { kind: &'static str, params: Vec<CreatedArea<'a>> },
    Other(&'a Operation),
}

#[derive(Serialize)]
struct CreatedArea<'a> {
    #[serde(flatten)]
    params: &'a CreatedAreaParams,
    area_type: &'static str,
}

fn written(operation: &Operation) -> Written<'_> {
    match operation {
        Operation::CreateCorticalAreas { params } => Written::CreatedAreas {
            kind: "create_cortical_areas",
            params: params.iter().map(|params| CreatedArea { params, area_type: area_type(&params.cortical_id) }).collect(),
        },
        other => Written::Other(other),
    }
}

/// The old word for the type of an area that a request can make
fn area_type(id: &CorticalIdentifierBase64) -> &'static str {
    match CorticalIdentifier::from(*id) {
        CorticalIdentifier::Sensor(_) => "IPU",
        CorticalIdentifier::Motor(_) => "OPU",
        id if CSTProcessingMemory::owns_cortical_identifier(&id) => "Memory",
        _ => "Custom",
    }
}

/// The old interface wrote what was there without saying of what kind
#[derive(Serialize)]
#[serde(untagged)]
enum Snapshot<'a> {
    Timestep(f64),
    Rules(&'a [MappingRule]),
    AreaWithIncoming(&'a AreaWithIncoming),
    Area(&'a CorticalAreaInfo),
    Region(&'a RegionMembersEntry),
    Morphology(&'a MorphologyDefinition),
    Modulator(&'a ModulatorInfo),
    Areas(&'a BTreeMap<String, CorticalAreaInfo>),
}

/// One thing a change touched. For a rename, `id` is the old name and `related_id` the new one
#[derive(Serialize)]
struct Target<'a> {
    kind: &'static str,
    id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    related_id: Option<&'a str>,
}

fn one<'a>(kind: &'static str, id: &'a str) -> Target<'a> {
    Target { kind, id, related_id: None }
}

fn two<'a>(kind: &'static str, id: &'a str, related_id: &'a str) -> Target<'a> {
    Target {
        kind,
        id,
        related_id: Some(related_id),
    }
}

fn area(id: &CorticalIdentifierBase64) -> Target<'_> {
    one("cortical_area", id.as_str())
}

fn region(id: &str) -> Target<'_> {
    one("brain_region", id)
}

fn targets(operation: &Operation) -> Vec<Target<'_>> {
    match operation {
        Operation::CreateCorticalAreas { params } => params.iter().map(|params| area(&params.cortical_id)).collect(),
        Operation::UpdateCorticalArea { cortical_id, .. } | Operation::DeleteCorticalArea { cortical_id } => vec![area(cortical_id)],
        Operation::MoveIoGroups { moves } => moves.iter().map(|moved| area(&moved.cortical_id)).collect(),
        Operation::CreateBrainRegion { params } => vec![region(&params.region_id)],
        Operation::UpdateBrainRegion { region_id, .. }
        | Operation::DeleteBrainRegion { region_id }
        | Operation::DeleteBrainRegionRaiseMembers { region_id } => {
            vec![region(region_id)]
        }
        Operation::ChangeRegionMembership { areas, regions, to_region } => areas
            .iter()
            .map(area)
            .chain(regions.iter().map(|id| region(id)))
            .chain([region(to_region)])
            .collect(),
        Operation::UpdateCorticalMapping {
            src_area_id, dst_area_id, ..
        } => vec![two("cortical_mapping", src_area_id.as_str(), dst_area_id.as_str())],
        Operation::CreateMorphology { morphology_id, .. }
        | Operation::UpdateMorphology { morphology_id, .. }
        | Operation::DeleteMorphology { morphology_id } => vec![one("morphology", morphology_id)],
        Operation::RenameMorphology { old_id, new_id } => vec![two("morphology", old_id, new_id)],
        Operation::CreateModulator {
            modulator_id,
            driver_cortical_id,
            ..
        } => vec![one("modulator", modulator_id), area(driver_cortical_id)],
        Operation::UpdateModulator { modulator_id, .. } | Operation::DeleteModulator { modulator_id, .. } => vec![one("modulator", modulator_id)],
        Operation::RenameModulator { old_id, new_id } => vec![two("modulator", old_id, new_id)],
        Operation::SetSimulationTimestep { .. } => vec![one("genome", "simulation_timestep")],
    }
}

fn snapshot(snapshot: &ChangeSnapshot) -> Snapshot<'_> {
    match snapshot {
        ChangeSnapshot::Timestep(seconds) => Snapshot::Timestep(*seconds),
        ChangeSnapshot::Rules(rules) => Snapshot::Rules(rules),
        ChangeSnapshot::AreaWithIncoming(area) => Snapshot::AreaWithIncoming(area),
        ChangeSnapshot::Area(area) => Snapshot::Area(area),
        ChangeSnapshot::Region(region) => Snapshot::Region(region),
        ChangeSnapshot::Morphology(definition) => Snapshot::Morphology(definition),
        ChangeSnapshot::Modulator(modulator) => Snapshot::Modulator(modulator),
        ChangeSnapshot::Areas(areas) => Snapshot::Areas(areas),
    }
}

fn milliseconds(time: SystemTime) -> u128 {
    time.duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis())
}

fn change(entry: &GenomeChange) -> Change<'_> {
    let (origin, made) = match entry.origin {
        ChangeOrigin::Local => ("local", entry.time),
        ChangeOrigin::Replayed { made } => ("replayed", made),
    };
    Change {
        sequence: entry.sequence,
        change_id: entry.change_id.to_string(),
        group_id: entry.group_id.to_string(),
        timestamp_ms: milliseconds(made),
        recorded_at_ms: milliseconds(entry.time),
        origin,
        source: "request",
        replayable: true,
        targets: targets(&entry.operation),
        operation: written(&entry.operation),
        before: entry.before.as_ref().map(snapshot),
        after: entry.after.as_ref().map(snapshot),
        snapshot_omitted: entry.snapshot_omitted,
    }
}

/// An entry of the list, sent back to be repeated. Its other fields, and who made it, are not read
#[derive(Deserialize)]
pub(super) struct SentChange {
    change_id: String,
    group_id: String,
    timestamp_ms: u64,
    operation: Operation,
    after: Option<SentAfter>,
}

/// Only the settings of made areas are read back
#[derive(Deserialize)]
#[serde(untagged)]
#[allow(clippy::large_enum_variant)]
enum SentAfter {
    Area(CorticalAreaInfo),
    Areas(BTreeMap<String, CorticalAreaInfo>),
    Other(IgnoredAny),
}

pub(super) fn sent(change: SentChange) -> Option<CreateChangesApplyFeagiRequestMessage> {
    let after = match change.after {
        Some(SentAfter::Area(area)) => Some(ChangeSnapshot::Area(area)),
        Some(SentAfter::Areas(areas)) => Some(ChangeSnapshot::Areas(areas)),
        Some(SentAfter::Other(_)) | None => None,
    };
    Some(CreateChangesApplyFeagiRequestMessage::new(
        GenomeChangeID::try_from_uuid_str(&change.change_id).ok()?,
        GenomeChangeID::try_from_uuid_str(&change.group_id).ok()?,
        UNIX_EPOCH.checked_add(Duration::from_millis(change.timestamp_ms))?,
        change.operation,
        after,
    ))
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
