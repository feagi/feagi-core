//! Explicit configuration for the Hillenbrand vowel adapter.
//!
//! Speaker groups, the vowel subset, the held-out fraction of each chosen group, and the
//! split ids are all supplied by the caller. Nothing here is inferred from the files.

use serde::{Deserialize, Serialize};

use crate::contracts::{Split, SplitId};

/// Vowel codes in the Hillenbrand filenames (characters 4-5). This is the file format's
/// inventory, not a tunable default: a code outside it cannot be placed.
pub const VOWEL_CODES: [&str; 12] = [
    "ae", "ah", "aw", "eh", "ei", "er", "ih", "iy", "oa", "oo", "uh", "uw",
];

/// Speaker group selected by the caller. Children are the boy and girl talkers together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpeakerGroup {
    /// Folder `men`, filename letter `m`.
    AdultMen,
    /// Folder `women`, filename letter `w`.
    AdultWomen,
    /// Folder `kids`, filename letters `b` and `g`.
    Children,
}

impl SpeakerGroup {
    /// Stable config name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AdultMen => "adult_men",
            Self::AdultWomen => "adult_women",
            Self::Children => "children",
        }
    }
}

/// Held-out fraction for one speaker group. The count is `round(speakers * fraction)`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupHeldOut {
    /// Group this fraction applies to.
    pub group: SpeakerGroup,
    /// Share of that group's speakers assigned entirely to the held-out split, in `[0, 1]`.
    pub held_out_fraction: f64,
}

impl Eq for GroupHeldOut {}

/// Adapter configuration. Every field is required; there is no inferred subset or split.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HillenbrandVowelsConfig {
    /// Logical dataset name used in asset and version ids.
    pub dataset_name: String,
    /// Groups to load. Any non-empty mix of the three groups.
    pub speaker_groups: Vec<SpeakerGroup>,
    /// Vowel codes to keep, in class-id order. Each code must be two lowercase letters and
    /// must appear in the dataset's own `vowdata.dat` header. [`VOWEL_CODES`] is the published
    /// inventory of that header, not a second list the files are checked against.
    pub vowel_codes: Vec<String>,
    /// Seed for the per-group speaker shuffle. The same seed assigns the same speakers.
    pub split_seed: u64,
    /// One held-out fraction for every group in `speaker_groups`.
    pub held_out_by_group: Vec<GroupHeldOut>,
    /// Split role of the speakers who stay in the training arm.
    pub train_split: Split,
    /// Split id of the training arm.
    pub train_split_id: SplitId,
    /// Split role of the held-out speakers.
    pub held_out_split: Split,
    /// Split id of the held-out arm.
    pub held_out_split_id: SplitId,
    /// When false (the default), tokens listed in `misid.dat` are left out.
    #[serde(default)]
    pub include_misidentified: bool,
}

impl Eq for HillenbrandVowelsConfig {}

impl HillenbrandVowelsConfig {
    /// Returns blocking configuration errors. Never repairs values.
    pub fn validate(&self) -> Result<(), String> {
        if self.dataset_name.trim().is_empty() {
            return Err("dataset_name must be non-empty".to_string());
        }
        if self.speaker_groups.is_empty() {
            return Err("speaker_groups must list at least one group".to_string());
        }
        if !unique(&self.speaker_groups) {
            return Err("speaker_groups lists a group more than once".to_string());
        }
        if self.vowel_codes.is_empty() {
            return Err("vowel_codes must list at least one vowel".to_string());
        }
        if !unique(&self.vowel_codes) {
            return Err("vowel_codes lists a vowel more than once".to_string());
        }
        for code in &self.vowel_codes {
            let bytes = code.as_bytes();
            if bytes.len() != 2 || !bytes.iter().all(|byte| byte.is_ascii_lowercase()) {
                return Err(format!("vowel code '{code}' is not two lowercase letters"));
            }
        }
        if self.held_out_by_group.len() != self.speaker_groups.len() {
            return Err(
                "held_out_by_group must list one fraction for each chosen speaker group"
                    .to_string(),
            );
        }
        let mut seen = Vec::new();
        for row in &self.held_out_by_group {
            if !self.speaker_groups.contains(&row.group) {
                return Err(format!(
                    "held_out fraction for {} is not one of the chosen speaker groups",
                    row.group.as_str()
                ));
            }
            if seen.contains(&row.group) {
                return Err(format!(
                    "held_out fraction for {} is listed more than once",
                    row.group.as_str()
                ));
            }
            seen.push(row.group);
            if !row.held_out_fraction.is_finite() || !(0.0..=1.0).contains(&row.held_out_fraction) {
                return Err(format!(
                    "held_out fraction for {} must be finite and in [0, 1], got {}",
                    row.group.as_str(),
                    row.held_out_fraction
                ));
            }
        }
        for group in &self.speaker_groups {
            if !seen.contains(group) {
                return Err(format!(
                    "speaker group {} has no held_out fraction",
                    group.as_str()
                ));
            }
        }
        if self.train_split_id.0.trim().is_empty() || self.held_out_split_id.0.trim().is_empty() {
            return Err("train and held-out split ids must be non-empty".to_string());
        }
        if self.train_split_id.0 == self.held_out_split_id.0 {
            return Err("train and held-out split ids must differ".to_string());
        }
        Ok(())
    }

    /// Fraction configured for `group`.
    pub fn fraction(&self, group: SpeakerGroup) -> Result<f64, String> {
        self.held_out_by_group
            .iter()
            .find(|row| row.group == group)
            .map(|row| row.held_out_fraction)
            .ok_or_else(|| format!("speaker group {} has no held_out fraction", group.as_str()))
    }
}

/// True when every item appears once.
fn unique<T: PartialEq>(items: &[T]) -> bool {
    items
        .iter()
        .enumerate()
        .all(|(index, item)| !items[..index].contains(item))
}
