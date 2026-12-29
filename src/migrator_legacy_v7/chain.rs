//! Brings an old genome to schema 7 with `feagi-evolutionary` and reads it typed, never as `RuntimeGenome`, which adds random ids and seeds.

use crate::migrator_legacy_v7::constants::SCHEMA_VERSION_IN;
use crate::migrator_legacy_v7::error::MigrateError;
use crate::migrator_legacy_v7::input::{ConnectionV7, GenomeV7, OriginalHeader};
use crate::migrator_legacy_v7::report::ChainSummary;
use feagi_evolutionary::genome::migrate_genome_value_to_current;
use serde_json::{Value, json};

/// Stands in for the name of a connection rule that has none. The chain refuses a whole genome for one of those
const NO_RULE_NAME: &str = "(no rule name)";

/// A genome at schema 7
pub struct Upgraded {
    pub genome: GenomeV7,
    /// What the chain drops from flat files, read from the original document
    pub header: OriginalHeader,
    pub chain: ChainSummary,
}

/// Runs the chain on the bytes of a genome file of any schema from 2 to 7
pub fn upgrade_to_v7(bytes: &[u8]) -> Result<Upgraded, MigrateError> {
    let mut original: Value = serde_json::from_slice(bytes).map_err(MigrateError::NotJson)?;
    let header: OriginalHeader = serde_json::from_slice(bytes).map_err(MigrateError::NotJson)?;
    if header.version.is_none() && header.genome_schema_version.is_none() && header.blueprint.is_none() {
        return Err(MigrateError::NotAGenome);
    }
    name_unnamed_rules(&mut original);
    let (upgraded, result) = migrate_genome_value_to_current(original).map_err(|error| MigrateError::Chain(error.to_string()))?;
    if result.to_version.0 != SCHEMA_VERSION_IN {
        return Err(MigrateError::WrongSchema {
            found: result.to_version.0,
            expected: SCHEMA_VERSION_IN,
        });
    }
    let mut genome: GenomeV7 = serde_json::from_value(upgraded).map_err(MigrateError::NotVersion7)?;
    take_stand_in_names_back(&mut genome);
    let names = |list: &[&'static str]| list.iter().map(|name| (*name).to_string()).collect::<Vec<String>>();
    Ok(Upgraded {
        genome,
        header,
        chain: ChainSummary {
            from_version: result.from_version.0,
            to_version: result.to_version.0,
            migrators_applied: names(&result.migrators_applied),
            normalizers_applied: names(&result.normalizers_applied),
            advisory_warnings: result.advisory_warnings,
            blocking_errors: result.blocking_errors,
        },
    })
}

/// The connections of flat files are under keys that end like this
const FLAT_CONNECTIONS_KEY_END: &str = "-dstmap-d";

/// Gives connections without a rule name one for as long as the chain runs, so that the step after it leaves out only them, and says so
fn name_unnamed_rules(original: &mut Value) {
    let Some(blueprint) = original.get_mut("blueprint").and_then(Value::as_object_mut) else { return };
    for (key, value) in blueprint {
        let destinations = if key.ends_with(FLAT_CONNECTIONS_KEY_END) { Some(value) } else { value.get_mut("cortical_mapping_dst") };
        let Some(destinations) = destinations.and_then(Value::as_object_mut) else { continue };
        for rule in destinations.values_mut().filter_map(Value::as_array_mut).flatten() {
            let name = match &*rule {
                Value::Object(fields) => fields.get("morphology_id"),
                Value::Array(entries) => entries.first(),
                _ => continue,
            };
            if name.and_then(Value::as_str).is_none_or(str::is_empty) {
                // Nothing else of it is read
                *rule = json!({"morphology_id": NO_RULE_NAME});
            }
        }
    }
}

fn take_stand_in_names_back(genome: &mut GenomeV7) {
    let areas = genome.blueprint.values_mut();
    for connection in areas.filter_map(|area| area.cortical_mapping_dst.as_mut()).flat_map(|destinations| destinations.values_mut()).flatten() {
        if let ConnectionV7::Rule(rule) = connection {
            rule.morphology_id.take_if(|name| name == NO_RULE_NAME);
        }
    }
}
