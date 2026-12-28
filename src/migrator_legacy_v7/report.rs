//! What the step did: what converted, what was skipped and why, what changed. All collections are
//! ordered, so the same input always gives the same bytes.

use crate::migrator_legacy_v7::core_rules::CoreRulesReport;
use crate::migrator_legacy_v7::skip_reason::SkipReason;
use serde::Serialize;
use std::collections::BTreeMap;

/// What the chain of the old crate did before this step
#[derive(Debug, Clone, Serialize)]
pub struct ChainSummary {
    pub from_version: u32,
    pub to_version: u32,
    pub migrators_applied: Vec<String>,
    pub normalizers_applied: Vec<String>,
    pub advisory_warnings: Vec<String>,
    /// What the old validator found wrong in the genome. The step goes on regardless
    pub blocking_errors: Vec<String>,
}

/// Counts of what the genome held and what converted
#[derive(Debug, Clone, Default, Serialize)]
pub struct Counts {
    pub areas_total: u32,
    pub areas_converted: u32,
    pub connections_total: u32,
    pub connections_converted: u32,
    pub regions_total: u32,
    pub regions_converted: u32,
    pub rules_made: u32,
    /// Connected neuron pairs of all converted connections
    pub pairs_total: u64,
    /// Converted connections that were plastic and are built at their starting strength
    pub plastic_connections: u32,
    /// Learned mappings built, from learned connections (`associative_memory`). Apart from the plastic and the fixed ones
    pub learned_mappings: u32,
    /// Memory areas converted
    pub memory_areas: u32,
    /// Memory inputs built, with the twins the file named and the twins the converter made
    pub memory_inputs: u32,
    pub twins_in_file: u32,
    pub twins_made: u32,
    pub modulators_total: u32,
    pub modulators_converted: u32,
}

/// One modulator
#[derive(Debug, Clone, Serialize)]
pub struct ModulatorEntry {
    pub name: String,
    pub kind: Option<String>,
    pub converted: bool,
    pub skip_reason: Option<SkipReason>,
    pub new_id: Option<String>,
    /// The old id of the area it watches
    pub driver: Option<String>,
    /// It made the area for itself
    pub is_own_driver: bool,
    pub duration_bursts: Option<u16>,
    pub pause_bursts: Option<u16>,
    /// How many areas and connections of the new genome list it
    pub users: u32,
    pub notes: Vec<String>,
}

/// One classifier of the old genome. None converts yet
#[derive(Debug, Clone, Serialize)]
pub struct ClassifierEntry {
    pub old_id: String,
    pub name: Option<String>,
    pub skip_reason: SkipReason,
}

/// One cortical area
#[derive(Debug, Clone, Serialize)]
pub struct AreaEntry {
    pub old_id: String,
    pub name: String,
    pub kind: String,
    pub converted: bool,
    pub skip_reason: Option<SkipReason>,
    pub new_id: Option<String>,
    pub notes: Vec<String>,
}

/// One connection of an area to another
#[derive(Debug, Clone, Serialize)]
pub struct ConnectionEntry {
    pub source: String,
    pub destination: String,
    pub position: u32,
    pub morphology_id: Option<String>,
    pub converted: bool,
    pub skip_reason: Option<SkipReason>,
    pub rule: Option<String>,
    pub entry_id: Option<String>,
    pub pairs: Option<u64>,
    pub notes: Vec<String>,
}

/// One region of the old genome
#[derive(Debug, Clone, Serialize)]
pub struct RegionEntry {
    pub old_id: String,
    pub name: String,
    pub new_id: String,
    pub role: String,
    pub notes: Vec<String>,
}

/// A port entry of the old genome that the new one does not have
#[derive(Debug, Clone, Serialize)]
pub struct DroppedPort {
    /// The old id of the region
    pub region: String,
    /// The key the entry was in
    pub list: String,
    /// The old id of the area
    pub area: String,
    pub reason: String,
}

/// One rule made in the new genome
#[derive(Debug, Clone, Serialize)]
pub struct RuleEntry {
    pub name: String,
    pub id: String,
    pub form: String,
    pub from_morphology: String,
    pub notes: Vec<String>,
}

/// A key of the old file that is not carried, and why
#[derive(Debug, Clone, Serialize)]
pub struct IgnoredKey {
    pub scope: String,
    pub key: String,
    pub count: u64,
    pub reason: String,
}

/// A key of the old file that is neither read nor known. Target: none
#[derive(Debug, Clone, Serialize)]
pub struct UnaccountedKey {
    pub scope: String,
    pub key: String,
    pub count: u64,
}

/// Every old id and its new one
#[derive(Debug, Clone, Default, Serialize)]
pub struct IdList {
    pub areas: BTreeMap<String, String>,
    pub regions: BTreeMap<String, String>,
    /// By name
    pub modulators: BTreeMap<String, String>,
}

/// The whole report
#[non_exhaustive]
#[derive(Debug, Clone, Serialize)]
pub struct MigrationReport {
    pub schema_in: u32,
    pub schema_out: u32,
    pub genome_title: String,
    pub genome_id: String,
    pub chain: ChainSummary,
    pub counts: Counts,
    pub areas: Vec<AreaEntry>,
    pub connections: Vec<ConnectionEntry>,
    pub modulators: Vec<ModulatorEntry>,
    pub classifiers: Vec<ClassifierEntry>,
    pub regions: Vec<RegionEntry>,
    pub dropped_ports: Vec<DroppedPort>,
    pub rules: Vec<RuleEntry>,
    /// The old core's replacement of its core rule definitions, and what it changed for this genome
    pub core_rules: CoreRulesReport,
    /// How many parts each skip reason holds
    pub skipped_by_reason: BTreeMap<SkipReason, u64>,
    pub ignored_keys: Vec<IgnoredKey>,
    pub unaccounted_keys: Vec<UnaccountedKey>,
    /// Facts about the conversion as a whole
    pub notes: Vec<String>,
    pub ids: IdList,
    /// SHA-256 of ids, settings and connected pairs of the whole result
    pub digest: String,
}

impl MigrationReport {
    /// The report as pretty JSON
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }
}
