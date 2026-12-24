//! The record of genome changes: every successful edit, oldest dropped first

use crate::genome_worker::genome_server::requests::categories::prelude::MorphologyDefinition;
use crate::genome_worker::genome_server::requests::pattern_text::PatternTexts;
use feagi_basis::feagi_error;
use feagi_basis::feagi_id::feagi_id;
use feagi_basis::observability::component;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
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
pub enum GenomeChangeOperation {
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

/// What was changed, as reading it gives it
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "of", content = "value", rename_all = "snake_case")]
pub enum ChangeSnapshot {
    Morphology(MorphologyDefinition),
}

/// One recorded change
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GenomeChange {
    /// Counted from 1
    pub sequence: u32,
    pub change_id: GenomeChangeID,
    pub time: SystemTime,
    pub operation: GenomeChangeOperation,
    pub before: Option<ChangeSnapshot>,
    pub after: Option<ChangeSnapshot>,
    /// The entry was too large to keep `before` and `after`
    pub snapshot_omitted: bool,
}

/// The entries after a cursor
pub(crate) struct ChangesSince {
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
pub(crate) struct ChangeLog {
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

    /// Records an edit that was made
    pub fn record(&mut self, operation: GenomeChangeOperation, before: Option<ChangeSnapshot>, after: Option<ChangeSnapshot>) {
        // The number is used up even if the entry can't be kept, so a reader sees a change is missing
        let sequence = self.next_sequence();
        self.latest_sequence = Some(sequence);
        let mut change = GenomeChange {
            sequence,
            change_id: GenomeChangeID::new_now(),
            time: SystemTime::now(),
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
        let mut rest = self.entries.iter().map(|stored| &stored.change).skip_while(|change| change.sequence <= since);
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
    use crate::genome_worker::genome_server::requests::categories::prelude::MorphologyDefinitionParameters;

    fn deleted() -> GenomeChangeOperation {
        GenomeChangeOperation::DeleteMorphology { morphology_id: "v".to_string() }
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
            let operation = GenomeChangeOperation::CreateMorphology { morphology_id: "v".to_string(), morphology: vectors(200_000) };
            log.record(operation, None, None);
        }
        let held: Vec<u32> = log.since(0, MAX_ENTRIES).changes.iter().map(|change| change.sequence).collect();
        assert_eq!(held, [3, 4]);
        assert!(log.bytes <= MAX_BYTES && log.since(0, 1).gap);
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
