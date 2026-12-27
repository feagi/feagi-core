//! The record of genome changes: every successful edit, oldest dropped first

use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::{CorticalAreaInfo, GroupMove, OwnCorticalAreaChanges};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::region::RegionType;
use crate::feagi_genome::genome_worker::genome_server::requests::pattern_text::PatternTexts;
use crate::basis::feagi_error;
use crate::basis::feagi_id::feagi_id;
use crate::basis::observability::component;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::time::SystemTime;

/// Most entries held
pub const MAX_ENTRIES: u32 = 10_000;
/// Most bytes all entries take together, each counted as the length of its JSON
pub const MAX_BYTES: u32 = 4 * 1024 * 1024;
/// A larger entry is kept without its `before` and `after`
pub const MAX_ENTRY_BYTES: u32 = 1024 * 1024;

feagi_id! {
    /// The ID of one recorded change
    pub GenomeChangeID: 16,
    uuid = v7,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region_id: Option<String>,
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
// The kinds are held inline, so every entry takes the size of the largest one, whatever its kind
#[allow(clippy::large_enum_variant)]
pub enum GenomeChangeOperation {
    CreateCorticalAreas {
        params: Vec<CreatedAreaParams>,
    },
    /// Only what was asked for is written. A repeat with keys that are not known is refused
    UpdateCorticalArea {
        cortical_id: CorticalIdentifierBase64,
        changes: OwnCorticalAreaChanges,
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
}

/// An area with the mappings that went into it, by the ID of their source, so that a delete can be undone
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AreaWithIncoming {
    pub area: CorticalAreaInfo,
    pub incoming_mappings: BTreeMap<String, Vec<MappingRule>>,
}

/// What was changed, as reading it gives it
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "of", content = "value", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub enum ChangeSnapshot {
    Timestep(f64),
    Rules(Vec<MappingRule>),
    AreaWithIncoming(AreaWithIncoming),
    Area(CorticalAreaInfo),
    Region(RegionMembersEntry),
    Morphology(MorphologyDefinition),
    Modulator(ModulatorInfo),
    Areas(BTreeMap<String, CorticalAreaInfo>),
}

/// Where a change was made
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeOrigin {
    Local,
    /// Made on another brain and repeated here
    Replayed {
        /// When it was made there
        made: SystemTime,
    },
}

/// One recorded change
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GenomeChange {
    /// Counted from 1
    pub sequence: u32,
    pub change_id: GenomeChangeID,
    /// Shared by the changes of one request
    pub group_id: GenomeChangeID,
    /// When it was recorded here
    pub time: SystemTime,
    pub origin: ChangeOrigin,
    pub operation: GenomeChangeOperation,
    pub before: Option<ChangeSnapshot>,
    pub after: Option<ChangeSnapshot>,
    /// The entry was too large to keep `before` and `after`
    pub snapshot_omitted: bool,
}

/// The entries after a cursor
pub(in crate::feagi_genome) struct ChangesSince {
    pub changes: Vec<GenomeChange>,
    /// `None` if no change was recorded
    pub latest_sequence: Option<u32>,
    pub oldest_available_sequence: Option<u32>,
    /// Entries after the cursor were dropped, or the cursor is not of this history
    pub gap: bool,
    pub has_more: bool,
}

struct StoredChange {
    change: GenomeChange,
    bytes: u32,
}

/// Counts what is written to it
struct Length(usize);

impl std::io::Write for Length {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 = self.0.saturating_add(bytes.len());
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The length of the entry as JSON, which stands for what it takes to hold and to send it
fn length(change: &GenomeChange) -> serde_json::Result<u32> {
    let mut length = Length(0);
    serde_json::to_writer(&mut length, change)?;
    Ok(u32::try_from(length.0).unwrap_or(u32::MAX))
}

/// Held by the genome manager
#[derive(Default)]
pub(in crate::feagi_genome) struct ChangeLog {
    entries: VecDeque<StoredChange>,
    bytes: u32,
    latest_sequence: Option<u32>,
}

impl ChangeLog {
    /// Drops the entries, as their brain is gone. One number is left out, so that every reader sees a gap
    pub fn forget(&mut self) {
        self.entries.clear();
        self.bytes = 0;
        self.latest_sequence = Some(self.next_sequence());
    }

    /// The number the next change gets. The first is 1
    fn next_sequence(&self) -> u32 {
        self.latest_sequence.map_or(1, |latest| latest.saturating_add(1))
    }

    /// Whether a change of this ID is held
    pub fn contains(&self, change_id: GenomeChangeID) -> bool {
        self.entries.iter().any(|stored| stored.change.change_id == change_id)
    }

    /// The number of the newest change, `None` if no change was recorded
    pub fn latest(&self) -> Option<u32> {
        self.latest_sequence
    }

    /// Marks what was recorded after `latest` as the repeat of a change made on another brain, and gives the number of the
    /// entry that now has its ID. A change made only in part has its entries under new IDs, so it isn't taken as held
    pub fn mark_replayed(&mut self, latest: Option<u32>, change_id: GenomeChangeID, group_id: GenomeChangeID, made: SystemTime, whole: bool) -> Option<u32> {
        let mut first = None;
        for stored in self.entries.iter_mut().filter(|stored| Some(stored.change.sequence) > latest) {
            let change = &mut stored.change;
            if whole && first.is_none() {
                change.change_id = change_id;
                first = Some(change.sequence);
            }
            change.group_id = group_id;
            change.origin = ChangeOrigin::Replayed { made };
        }
        first
    }

    /// Records an edit that was made
    pub fn record(&mut self, operation: GenomeChangeOperation, before: Option<ChangeSnapshot>, after: Option<ChangeSnapshot>) {
        self.record_in(None, operation, before, after);
    }

    /// An ID for the changes of one request
    pub fn new_group() -> GenomeChangeID {
        GenomeChangeID::new_now()
    }

    /// Records one of the edits of a request that makes several
    pub fn record_in(
        &mut self,
        group: Option<GenomeChangeID>,
        operation: GenomeChangeOperation,
        before: Option<ChangeSnapshot>,
        after: Option<ChangeSnapshot>,
    ) {
        // The number is used up even if the entry can't be kept, so a reader sees a change is missing
        let sequence = self.next_sequence();
        self.latest_sequence = Some(sequence);
        let change_id = GenomeChangeID::new_now();
        let mut change = GenomeChange {
            sequence,
            change_id,
            group_id: group.unwrap_or(change_id),
            time: SystemTime::now(),
            origin: ChangeOrigin::Local,
            operation,
            before,
            after,
            snapshot_omitted: false,
        };
        let mut bytes = length(&change);
        if bytes.as_ref().is_ok_and(|&bytes| bytes > MAX_ENTRY_BYTES) {
            change.before = None;
            change.after = None;
            change.snapshot_omitted = true;
            bytes = length(&change);
        }
        match bytes {
            Ok(bytes) => {
                self.bytes = self.bytes.saturating_add(bytes);
                self.entries.push_back(StoredChange { change, bytes });
            }
            Err(error) => feagi_error!(component::GENOME, "A genome change could not be recorded. {error}"),
        }
        while self.entries.len() > MAX_ENTRIES as usize || self.bytes > MAX_BYTES {
            let Some(oldest) = self.entries.pop_front() else { break };
            self.bytes -= oldest.bytes;
        }
    }

    /// At most `limit` entries after `since`, oldest first
    pub fn since(&self, since: u32, limit: u32) -> ChangesSince {
        let oldest_available_sequence = self.entries.front().map(|stored| stored.change.sequence);
        let first_held = oldest_available_sequence.unwrap_or(self.next_sequence());
        let mut rest = self
            .entries
            .iter()
            .map(|stored| &stored.change)
            .skip_while(|change| change.sequence <= since);
        let changes = rest.by_ref().take(limit as usize).cloned().collect();
        ChangesSince {
            changes,
            latest_sequence: self.latest_sequence,
            oldest_available_sequence,
            // A cursor ahead of the newest number is from before a restart
            gap: since.saturating_add(1) < first_held || since > 0 && Some(since) > self.latest_sequence,
            has_more: rest.next().is_some(),
        }
    }
}

//region Tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::MorphologyDefinitionParameters;

    fn deleted() -> GenomeChangeOperation {
        GenomeChangeOperation::DeleteMorphology {
            morphology_id: "v".to_string(),
        }
    }

    fn vectors(count: usize) -> RecordedRule {
        RecordedRule::Vectors(vec![[1, 1, 1]; count])
    }

    #[test]
    fn the_limits_drop_the_oldest_and_say_so() {
        let mut log = ChangeLog::default();
        assert!(!log.since(0, 1).gap);
        for _ in 0..20_000 {
            log.record(deleted(), None, None);
        }
        assert!(log.entries.len() <= MAX_ENTRIES as usize && log.bytes <= MAX_BYTES);
        assert_eq!(log.bytes, log.entries.iter().map(|stored| stored.bytes).sum::<u32>());
        let all = log.since(0, MAX_ENTRIES);
        assert!(all.gap && !all.has_more);
        assert_eq!(all.latest_sequence, Some(20_000));
        let oldest = all.oldest_available_sequence.unwrap();
        assert!(!log.since(oldest - 1, 1).gap && log.since(oldest - 2, 1).gap);
        let page = log.since(19_997, 2);
        assert_eq!(page.changes.iter().map(|change| change.sequence).collect::<Vec<_>>(), [19_998, 19_999]);
        assert!(page.has_more);
        assert!(!log.since(20_000, 1).gap && log.since(20_001, 1).gap);
    }

    #[test]
    fn a_large_entry_loses_its_snapshots_and_never_its_operation() {
        let mut log = ChangeLog::default();
        let definition = ChangeSnapshot::Morphology(MorphologyDefinition {
            name: "v".to_string(),
            morphology_type: "vectors".to_string(),
            class: "custom".to_string(),
            parameters: MorphologyDefinitionParameters::Vectors(vec![[1, 1, 1]; 200_000]),
            source: "genome".to_string(),
        });
        log.record(deleted(), None, Some(definition));
        let change = &log.since(0, 1).changes[0];
        assert!(change.snapshot_omitted && change.after.is_none());

        // About 1.6 MB each as an operation, which is held whole: two fit, a third pushes out the first
        for _ in 0..3 {
            let operation = GenomeChangeOperation::CreateMorphology {
                morphology_id: "v".to_string(),
                morphology: vectors(200_000),
            };
            log.record(operation, None, None);
        }
        let held: Vec<u32> = log.since(0, MAX_ENTRIES).changes.iter().map(|change| change.sequence).collect();
        assert_eq!(held, [3, 4]);
        assert!(log.bytes <= MAX_BYTES && log.since(0, 1).gap);
    }

    #[test]
    fn a_change_made_in_part_is_not_taken_as_held() {
        let mut log = ChangeLog::default();
        log.record(deleted(), None, None);
        let (change_id, group_id) = (GenomeChangeID::new_now(), GenomeChangeID::new_now());
        let latest = log.latest();
        log.record(deleted(), None, None);
        assert_eq!(log.mark_replayed(latest, change_id, group_id, SystemTime::UNIX_EPOCH, false), None);
        assert!(!log.contains(change_id));
        let changes = log.since(0, MAX_ENTRIES).changes;
        assert_eq!(changes[0].origin, ChangeOrigin::Local);
        assert_eq!(
            changes[1].origin,
            ChangeOrigin::Replayed {
                made: SystemTime::UNIX_EPOCH
            }
        );
        assert_eq!(changes[1].group_id, group_id);
    }

    #[test]
    fn forgetting_is_a_gap_for_every_older_cursor() {
        let mut log = ChangeLog::default();
        log.forget();
        assert!(log.since(0, 1).gap);
        log.record(deleted(), None, None);
        let cursor = log.since(0, 1).latest_sequence.expect("a change was recorded");
        log.forget();
        let page = log.since(cursor, MAX_ENTRIES);
        assert!(page.gap && page.changes.is_empty());
        assert!(!log.since(page.latest_sequence.expect("a change was recorded"), 1).gap);
    }
}

//endregion
