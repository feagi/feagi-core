//! The record of genome changes: every successful edit, held as text, oldest dropped first.
//! Field names and `kind` tags are those of the old core, so its readers keep working.

use crate::genome_worker::genome_server::requests::categories::prelude::MorphologyDefinition;
use crate::genome_worker::genome_server::requests::change_author::ChangeAuthorId;
use crate::genome_worker::genome_server::requests::pattern_text::PatternTexts;
use feagi_basis::feagi_error;
use feagi_basis::observability::component;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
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
}

/// What made a change
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeSource {
    Request,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeTargetKind {
    Morphology,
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
    /// Marker: a genome replaced the brain, so the entries before it are gone. Can't be replayed
    GenomeLoaded {
        genome_id: String,
        genome_title: String,
    },
}

impl GenomeChangeOperation {
    fn targets(&self) -> Vec<ChangeTarget> {
        let (id, related_id) = match self {
            Self::CreateMorphology { morphology_id, .. }
            | Self::UpdateMorphology { morphology_id, .. }
            | Self::DeleteMorphology { morphology_id } => (morphology_id, None),
            Self::RenameMorphology { old_id, new_id } => (old_id, Some(new_id.clone())),
            Self::GenomeLoaded { genome_id, .. } => {
                return vec![ChangeTarget {
                    kind: ChangeTargetKind::Genome,
                    id: genome_id.clone(),
                    related_id: None,
                }];
            }
        };
        vec![ChangeTarget {
            kind: ChangeTargetKind::Morphology,
            id: id.clone(),
            related_id,
        }]
    }
}

/// What was changed, as reading it gives it
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ChangeSnapshot {
    Morphology(MorphologyDefinition),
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
    /// A [`GenomeChange`] as JSON, so the limit on bytes is exact
    text: String,
}

/// Held by the genome manager
#[derive(Default)]
pub(crate) struct ChangeLog {
    entries: VecDeque<StoredChange>,
    bytes: usize,
    latest_sequence: u64,
}

impl ChangeLog {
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
        let sequence = self.latest_sequence + 1;
        let change_id = uuid::Uuid::now_v7().to_string();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(i64::MAX));
        let mut change = GenomeChange {
            sequence,
            group_id: group_id.map_or_else(|| change_id.clone(), str::to_string),
            change_id,
            timestamp_ms: now,
            recorded_at_ms: now,
            agent_id: agent_id.map(|id| id.as_str().to_string()),
            origin: ChangeOrigin::Local,
            source: ChangeSource::Request,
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
                self.entries.push_back(StoredChange { sequence, text });
            }
            Err(error) => feagi_error!(component::GENOME, "A genome change could not be recorded. {error}"),
        }
        while self.entries.len() > MAX_ENTRIES || self.bytes > MAX_BYTES {
            let Some(oldest) = self.entries.pop_front() else { break };
            self.bytes -= oldest.text.len();
        }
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
    fn a_held_entry_is_a_number_and_a_text() {
        assert_eq!(size_of::<StoredChange>(), size_of::<u64>() + size_of::<String>());
    }
}

//endregion
