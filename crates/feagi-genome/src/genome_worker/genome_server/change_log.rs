//! The record of genome changes: every successful edit, held as text, oldest dropped first.
//! Field names and `kind` tags are those of the old core, so its readers keep working.

use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use crate::genome_worker::genome_server::requests::categories::cortical_area::{CorticalAreaChanges, CorticalAreaInfo};
use crate::genome_worker::genome_server::requests::categories::prelude::{
    GroupMove, MappingRule, ModulatorInfo, MorphologyDefinition, PortEncodingEntry, RegionMembersEntry, RegionType,
};
use crate::genome_worker::genome_server::requests::change_author::ChangeAuthorId;
use crate::genome_worker::genome_server::requests::pattern_text::PatternTexts;
use feagi_basis::feagi_error;
use feagi_basis::observability::component;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};

/// Most entries held
pub const MAX_ENTRIES: usize = 10_000;
/// Most bytes of text all entries take together
pub const MAX_BYTES: usize = 4 * 1024 * 1024;
/// A larger entry is kept without its `before` and `after`
pub const MAX_ENTRY_BYTES: usize = 1024 * 1024;

/// Where a change was made
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeOrigin {
    Local,
    /// Made on another brain and replayed here
    Replayed,
}

/// What made a change
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeSource {
    #[default]
    Request,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeTargetKind {
    CorticalArea,
    CorticalMapping,
    BrainRegion,
    Morphology,
    Modulator,
    Genome,
}

/// One thing a change touched. For a rename, `id` is the old name and `related_id` the new one
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChangeTarget {
    pub kind: ChangeTargetKind,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub related_id: Option<String>,
}

/// What a created area was made as, with what replaying needs beside the fields every area has
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "origin", rename_all = "snake_case")]
pub enum AreaOrigin {
    Custom,
    Memory,
    /// Of a sensor or motor unit, with the fields of the call that makes one
    Unit {
        unit_key: String,
        group_id: u16,
        subunit: u8,
        device_count: u32,
        per_device_dimensions: Option<[u32; 3]>,
        data_type_config: u16,
        /// Where the unit was asked to go, not this area
        unit_position: [i32; 3],
        unit_name: Option<String>,
    },
    /// A copy of another area. Its mappings are in entries of their own
    Clone {
        source_id: CorticalIdentifierBase64,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CreatedAreaParams {
    pub cortical_id: CorticalIdentifierBase64,
    pub name: String,
    pub dimensions: [u32; 3],
    pub position: [i32; 3],
    pub position_2d: [i32; 2],
    /// `IPU`, `OPU`, `Custom` or `Memory`
    pub area_type: String,
    pub region_id: String,
    #[serde(flatten)]
    pub made_as: AreaOrigin,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CreatedRegionParams {
    pub region_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_type: Option<RegionType>,
    pub parent_id: Option<String>,
    pub coordinate_2d: [i32; 2],
    pub coordinate_3d: [i32; 3],
    pub areas: Vec<CorticalIdentifierBase64>,
    pub regions: Vec<String>,
    pub designated_inputs: Vec<String>,
    pub designated_outputs: Vec<String>,
    pub port_encoding: BTreeMap<String, PortEncodingEntry>,
}

/// What an edit of a region changes. What isn't given stays
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RegionProperties {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coordinate_2d: Option<[i32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coordinate_3d: Option<[i32; 3]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub designated_inputs: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub designated_outputs: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port_encoding: Option<BTreeMap<String, PortEncodingEntry>>,
}

/// A connectivity rule as it was made, including a seed that was rolled
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", content = "parameters", rename_all = "snake_case")]
pub enum RecordedRule {
    Vectors(Vec<[i32; 3]>),
    Patterns(PatternTexts),
    Randomizer { seed: u64 },
}

/// One edit, tagged by `kind`
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
// Held for one edit, so the size of the largest kind doesn't matter
#[allow(clippy::large_enum_variant)]
pub enum GenomeChangeOperation {
    CreateCorticalAreas {
        params: Vec<CreatedAreaParams>,
    },
    /// Only what was asked for is written
    UpdateCorticalArea {
        cortical_id: CorticalIdentifierBase64,
        changes: CorticalAreaChanges,
    },
    DeleteCorticalArea {
        cortical_id: CorticalIdentifierBase64,
    },
    MoveIoGroups {
        moves: Vec<GroupMove>,
    },
    CreateBrainRegion {
        params: CreatedRegionParams,
    },
    UpdateBrainRegion {
        region_id: String,
        properties: RegionProperties,
    },
    /// With all that is in it
    DeleteBrainRegion {
        region_id: String,
    },
    /// What is in it goes to the region it is in
    DeleteBrainRegionRaiseMembers {
        region_id: String,
    },
    ChangeRegionMembership {
        areas: Vec<CorticalIdentifierBase64>,
        regions: Vec<String>,
        to_region: String,
    },
    /// Empty `mapping_data` deletes the mapping
    UpdateCorticalMapping {
        src_area_id: CorticalIdentifierBase64,
        dst_area_id: CorticalIdentifierBase64,
        mapping_data: Vec<MappingRule>,
        /// The twin a memory input of this mapping plays back into
        #[serde(default, skip_serializing_if = "Option::is_none")]
        twin_cortical_id: Option<CorticalIdentifierBase64>,
    },
    /// The driver is made with the modulator if `made_driver`
    CreateModulator {
        modulator_id: String,
        write: ModulatorInfo,
        driver_cortical_id: CorticalIdentifierBase64,
        made_driver: bool,
    },
    UpdateModulator {
        modulator_id: String,
        write: ModulatorInfo,
    },
    RenameModulator {
        old_id: String,
        new_id: String,
    },
    DeleteModulator {
        modulator_id: String,
        force: bool,
    },
    SetSimulationTimestep {
        timestep_s: f64,
    },
    CreateMorphology {
        morphology_id: String,
        morphology: RecordedRule,
    },
    UpdateMorphology {
        morphology_id: String,
        morphology: RecordedRule,
    },
    DeleteMorphology {
        morphology_id: String,
    },
    RenameMorphology {
        old_id: String,
        new_id: String,
    },
    /// Marker: a genome replaced the brain, so the entries before it are gone. Can't be replayed
    GenomeLoaded {
        genome_id: String,
        genome_title: String,
    },
}

impl GenomeChangeOperation {
    fn targets(&self) -> Vec<ChangeTarget> {
        use ChangeTargetKind as Kind;
        let one = |kind, id: &str| ChangeTarget {
            kind,
            id: id.to_string(),
            related_id: None,
        };
        let two = |kind, id: &str, related: &str| ChangeTarget {
            kind,
            id: id.to_string(),
            related_id: Some(related.to_string()),
        };
        let area = |id: &CorticalIdentifierBase64| one(Kind::CorticalArea, id.as_str());
        let region = |id: &String| one(Kind::BrainRegion, id);
        match self {
            Self::CreateCorticalAreas { params } => params.iter().map(|params| area(&params.cortical_id)).collect(),
            Self::UpdateCorticalArea { cortical_id, .. } | Self::DeleteCorticalArea { cortical_id } => vec![area(cortical_id)],
            Self::MoveIoGroups { moves } => moves.iter().map(|moved| area(&moved.cortical_id)).collect(),
            Self::CreateBrainRegion { params } => vec![region(&params.region_id)],
            Self::UpdateBrainRegion { region_id, .. } | Self::DeleteBrainRegion { region_id } | Self::DeleteBrainRegionRaiseMembers { region_id } => {
                vec![region(region_id)]
            }
            Self::ChangeRegionMembership { areas, regions, to_region } => areas
                .iter()
                .map(area)
                .chain(regions.iter().map(region))
                .chain([region(to_region)])
                .collect(),
            Self::UpdateCorticalMapping {
                src_area_id, dst_area_id, ..
            } => vec![two(Kind::CorticalMapping, src_area_id.as_str(), dst_area_id.as_str())],
            Self::CreateMorphology { morphology_id, .. }
            | Self::UpdateMorphology { morphology_id, .. }
            | Self::DeleteMorphology { morphology_id } => vec![one(Kind::Morphology, morphology_id)],
            Self::RenameMorphology { old_id, new_id } => vec![two(Kind::Morphology, old_id, new_id)],
            Self::CreateModulator {
                modulator_id,
                driver_cortical_id,
                ..
            } => vec![one(Kind::Modulator, modulator_id), area(driver_cortical_id)],
            Self::UpdateModulator { modulator_id, .. } | Self::DeleteModulator { modulator_id, .. } => vec![one(Kind::Modulator, modulator_id)],
            Self::RenameModulator { old_id, new_id } => vec![two(Kind::Modulator, old_id, new_id)],
            Self::SetSimulationTimestep { .. } => vec![one(Kind::Genome, "simulation_timestep")],
            Self::GenomeLoaded { genome_id, .. } => vec![one(Kind::Genome, genome_id)],
        }
    }
}

/// An area with the mappings that went into it, by the ID of their source, so that a delete can be undone
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AreaWithIncoming {
    pub area: CorticalAreaInfo,
    pub incoming_mappings: BTreeMap<String, Vec<MappingRule>>,
}

/// What was changed, as reading it gives it
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
// Held for one edit, so the size of the largest kind doesn't matter
#[allow(clippy::large_enum_variant)]
pub enum ChangeSnapshot {
    // Read back in this order, so a kind that another one would also accept goes after it
    Timestep(f64),
    Rules(Vec<MappingRule>),
    AreaWithIncoming(AreaWithIncoming),
    Area(CorticalAreaInfo),
    Region(RegionMembersEntry),
    Morphology(MorphologyDefinition),
    Modulator(ModulatorInfo),
    Areas(BTreeMap<String, CorticalAreaInfo>),
}

/// One recorded change
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GenomeChange {
    /// Counted from 1. A load that failed, or an entry that could not be written, leaves a number out
    pub sequence: u64,
    pub change_id: String,
    /// Shared by the changes of one request
    pub group_id: String,
    pub timestamp_ms: i64,
    pub recorded_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    pub origin: ChangeOrigin,
    pub source: ChangeSource,
    pub replayable: bool,
    pub targets: Vec<ChangeTarget>,
    pub operation: GenomeChangeOperation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<ChangeSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<ChangeSnapshot>,
    /// The entry was too large to keep `before` and `after`
    #[serde(default, skip_serializing_if = "core::ops::Not::not")]
    pub snapshot_omitted: bool,
}

/// The entries after a cursor
pub(crate) struct ChangesSince {
    pub changes: Vec<GenomeChange>,
    /// 0 if nothing was recorded
    pub latest_sequence: u64,
    pub oldest_available_sequence: Option<u64>,
    /// Entries after the cursor were dropped
    pub gap: bool,
    pub has_more: bool,
}

struct StoredChange {
    sequence: u64,
    change_id: String,
    /// A [`GenomeChange`] as JSON, so the limit on bytes is exact
    text: String,
}

/// What an entry is stamped with beside what it says
struct Stamp {
    change_id: String,
    group_id: String,
    timestamp_ms: i64,
    agent_id: Option<String>,
    origin: ChangeOrigin,
    source: ChangeSource,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(i64::MAX))
}

/// Held by the genome manager
#[derive(Default)]
pub(crate) struct ChangeLog {
    entries: VecDeque<StoredChange>,
    bytes: usize,
    latest_sequence: u64,
    replaying: Option<Replaying>,
}

/// The change of another brain that is being replayed
pub(crate) struct ReplayedChange {
    pub change_id: String,
    pub group_id: String,
    pub timestamp_ms: i64,
    pub agent_id: Option<String>,
    pub source: ChangeSource,
}

struct Replaying {
    change: ReplayedChange,
    made: Vec<(GenomeChangeOperation, Option<ChangeSnapshot>, Option<ChangeSnapshot>)>,
}

impl ChangeLog {
    /// Whether a change of this ID is held
    pub fn contains(&self, change_id: &str) -> bool {
        self.entries.iter().any(|change| change.change_id == change_id)
    }

    /// What is recorded from now until [`Self::finish_replay`] is what replaying `change` did
    pub fn begin_replay(&mut self, change: ReplayedChange) {
        self.replaying = Some(Replaying { change, made: Vec::new() });
    }

    /// Records what replaying did, and gives the sequence of the change. A change made only in part gets new IDs, so it isn't known
    pub fn finish_replay(&mut self, completed: bool) -> Option<u64> {
        let Replaying { change, made } = self.replaying.take()?;
        let mut sequence = None;
        for (number, (operation, before, after)) in made.into_iter().enumerate() {
            let is_the_change = completed && number == 0;
            let change_id = if is_the_change {
                change.change_id.clone()
            } else {
                uuid::Uuid::now_v7().to_string()
            };
            let group_id = change.group_id.clone();
            let stamp = Stamp {
                change_id,
                group_id,
                timestamp_ms: change.timestamp_ms,
                agent_id: change.agent_id.clone(),
                origin: ChangeOrigin::Replayed,
                source: change.source,
            };
            let added = self.add(stamp, operation, before, after);
            sequence = sequence.or(is_the_change.then_some(added));
        }
        sequence
    }

    /// What the changes of one request share
    pub fn new_group() -> String {
        uuid::Uuid::now_v7().to_string()
    }

    /// Of the newest change, 0 if there is none
    pub fn latest_sequence(&self) -> u64 {
        self.latest_sequence
    }

    /// Drops the entries, as their brain is gone, and records that. The sequence goes on counting.
    /// A genome file of this core holds no ID
    pub fn genome_loaded(&mut self, genome_title: &str) {
        self.entries.clear();
        self.bytes = 0;
        self.record(
            None,
            None,
            GenomeChangeOperation::GenomeLoaded {
                genome_id: String::new(),
                genome_title: genome_title.to_string(),
            },
            None,
            None,
        );
    }

    /// Records an edit that was made. `group_id` is shared by the changes of one request, none for a request with one change
    pub fn record(
        &mut self,
        agent_id: Option<&ChangeAuthorId>,
        group_id: Option<&str>,
        operation: GenomeChangeOperation,
        before: Option<ChangeSnapshot>,
        after: Option<ChangeSnapshot>,
    ) {
        if let Some(replaying) = &mut self.replaying {
            replaying.made.push((operation, before, after));
            return;
        }
        let change_id = uuid::Uuid::now_v7().to_string();
        let group_id = group_id.map_or_else(|| change_id.clone(), str::to_string);
        let agent_id = agent_id.map(|id| id.as_str().to_string());
        let stamp = Stamp {
            change_id,
            group_id,
            timestamp_ms: now_ms(),
            agent_id,
            origin: ChangeOrigin::Local,
            source: ChangeSource::Request,
        };
        self.add(stamp, operation, before, after);
    }

    fn add(&mut self, stamp: Stamp, operation: GenomeChangeOperation, before: Option<ChangeSnapshot>, after: Option<ChangeSnapshot>) -> u64 {
        let sequence = self.latest_sequence + 1;
        let change_id = stamp.change_id.clone();
        let mut change = GenomeChange {
            sequence,
            change_id: stamp.change_id,
            group_id: stamp.group_id,
            timestamp_ms: stamp.timestamp_ms,
            recorded_at_ms: now_ms(),
            agent_id: stamp.agent_id,
            origin: stamp.origin,
            source: stamp.source,
            replayable: !matches!(operation, GenomeChangeOperation::GenomeLoaded { .. }),
            targets: operation.targets(),
            operation,
            before,
            after,
            snapshot_omitted: false,
        };
        let mut text = serde_json::to_string(&change);
        if text.as_ref().is_ok_and(|text| text.len() > MAX_ENTRY_BYTES) {
            change.before = None;
            change.after = None;
            change.snapshot_omitted = true;
            text = serde_json::to_string(&change);
        }
        // The sequence is used up even if the entry can't be written, so a reader sees a change is missing
        self.latest_sequence = sequence;
        match text {
            Ok(text) => {
                self.bytes += text.len();
                self.entries.push_back(StoredChange { sequence, change_id, text });
            }
            Err(error) => feagi_error!(component::GENOME, "A genome change could not be recorded. {error}"),
        }
        while self.entries.len() > MAX_ENTRIES || self.bytes > MAX_BYTES {
            let Some(oldest) = self.entries.pop_front() else { break };
            self.bytes -= oldest.text.len();
        }
        sequence
    }

    /// At most `limit` entries after `since`, oldest first
    pub fn since(&self, since: u64, limit: usize) -> ChangesSince {
        let oldest_available_sequence = self.entries.front().map(|change| change.sequence);
        let first_held = oldest_available_sequence.unwrap_or(self.latest_sequence + 1);
        let mut rest = self.entries.iter().skip_while(|change| change.sequence <= since);
        let changes = rest
            .by_ref()
            .take(limit)
            .filter_map(|change| {
                serde_json::from_str(&change.text)
                    .map_err(|error| feagi_error!(component::GENOME, "Genome change {} could not be read. {error}", change.sequence))
                    .ok()
            })
            .collect();
        ChangesSince {
            changes,
            latest_sequence: self.latest_sequence,
            oldest_available_sequence,
            gap: since.saturating_add(1) < first_held,
            has_more: rest.next().is_some(),
        }
    }
}

//region Tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::genome_worker::genome_server::requests::categories::prelude::MorphologyDefinitionParameters;

    fn definition(parameters: MorphologyDefinitionParameters) -> ChangeSnapshot {
        ChangeSnapshot::Morphology(MorphologyDefinition {
            name: "v".to_string(),
            morphology_type: "vectors".to_string(),
            class: "custom".to_string(),
            parameters,
            source: "genome".to_string(),
        })
    }

    fn deleted(name: String) -> GenomeChangeOperation {
        GenomeChangeOperation::DeleteMorphology { morphology_id: name }
    }

    #[test]
    fn the_limits_drop_the_oldest_and_say_so() {
        let mut log = ChangeLog::default();
        assert!(!log.since(0, 1).gap);
        for _ in 0..20_000 {
            log.record(None, None, deleted("v".to_string()), None, None);
        }
        assert!(log.entries.len() <= MAX_ENTRIES && log.bytes <= MAX_BYTES);
        assert_eq!(log.bytes, log.entries.iter().map(|change| change.text.len()).sum::<usize>());
        let all = log.since(0, MAX_ENTRIES);
        assert!(all.gap && !all.has_more);
        assert_eq!(all.latest_sequence, 20_000);
        let oldest = all.oldest_available_sequence.unwrap();
        assert!(!log.since(oldest - 1, 1).gap && log.since(oldest - 2, 1).gap);
        let page = log.since(19_997, 2);
        assert_eq!(page.changes.iter().map(|change| change.sequence).collect::<Vec<_>>(), [19_998, 19_999]);
        assert!(page.has_more);
        assert!(!log.since(20_000, 1).gap);

        // Too large for one entry, so it is kept without its snapshots
        log.record(
            None,
            None,
            deleted("v".to_string()),
            None,
            Some(definition(MorphologyDefinitionParameters::Vectors(vec![[1, 1, 1]; 200_000]))),
        );
        let change = &log.since(20_000, 1).changes[0];
        assert!(change.snapshot_omitted && change.after.is_none());
    }

    #[test]
    fn every_kind_reads_back_as_it_was_written() {
        let patterns: PatternTexts = serde_json::from_str(r#"[[[0, "*", "?+1"], ["?", "1..4", "!"]]]"#).unwrap();
        let cases = [
            (
                GenomeChangeOperation::CreateMorphology {
                    morphology_id: "v".to_string(),
                    morphology: RecordedRule::Vectors(vec![[0, -1, 2]]),
                },
                definition(MorphologyDefinitionParameters::Vectors(vec![[0, -1, 2]])),
            ),
            (
                GenomeChangeOperation::UpdateMorphology {
                    morphology_id: "v".to_string(),
                    morphology: RecordedRule::Patterns(patterns.clone()),
                },
                definition(MorphologyDefinitionParameters::Patterns(patterns)),
            ),
            (deleted("v".to_string()), definition(MorphologyDefinitionParameters::Functions())),
            (
                GenomeChangeOperation::RenameMorphology {
                    old_id: "v".to_string(),
                    new_id: "w".to_string(),
                },
                definition(MorphologyDefinitionParameters::Functions()),
            ),
            (
                GenomeChangeOperation::CreateMorphology {
                    morphology_id: "r".to_string(),
                    morphology: RecordedRule::Randomizer { seed: 7 },
                },
                definition(MorphologyDefinitionParameters::Functions()),
            ),
        ];
        let mut log = ChangeLog::default();
        for (operation, snapshot) in cases {
            log.record(None, None, operation, Some(snapshot.clone()), Some(snapshot));
        }
        let page = log.since(0, MAX_ENTRIES);
        assert_eq!(page.changes.len(), log.entries.len());
        for (change, held) in page.changes.iter().zip(&log.entries) {
            assert_eq!(serde_json::to_string(change).unwrap(), held.text);
        }
    }

    #[test]
    fn a_held_entry_is_a_number_and_two_texts() {
        assert_eq!(size_of::<StoredChange>(), size_of::<u64>() + 2 * size_of::<String>());
    }
}

//endregion
