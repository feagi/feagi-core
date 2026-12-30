//! Brings an old genome to schema 7 with `feagi-evolutionary` and reads it typed, never as `RuntimeGenome`, which adds random ids and seeds.

use crate::migrator_legacy_v7::constants::SCHEMA_VERSION_IN;
use crate::migrator_legacy_v7::error::MigrateError;
use crate::migrator_legacy_v7::input::{ConnectionV7, GenomeV7, Lenient, ListEntryV7, OriginalHeader, read_text};
use crate::migrator_legacy_v7::report::ChainSummary;
use feagi_evolutionary::genome::migrate_genome_value_to_current;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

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
    let original: Value = serde_json::from_slice(bytes).map_err(MigrateError::NotJson)?;
    let header: OriginalHeader = serde_json::from_slice(bytes).map_err(MigrateError::NotJson)?;
    if header.version.is_none() && header.genome_schema_version.is_none() && header.blueprint.is_none() {
        return Err(MigrateError::NotAGenome);
    }
    let original = name_unnamed_rules(original)?;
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

/// A genome file of any schema, as far as its connections
#[derive(Deserialize, Serialize)]
struct Document {
    blueprint: BTreeMap<String, BlueprintEntry>,
    #[serde(flatten)]
    other: BTreeMap<String, Value>,
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum BlueprintEntry {
    Area(AreaConnections),
    /// Any other object. It holds connections only in a flat file, under their key
    Flat(Destinations),
    Other(Value),
}

#[derive(Deserialize, Serialize)]
struct AreaConnections {
    cortical_mapping_dst: Destinations,
    #[serde(flatten)]
    other: BTreeMap<String, Value>,
}

/// Destination id to the connections to it
type Destinations = BTreeMap<String, Connections>;

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Connections {
    List(Vec<Connection>),
    Other(Value),
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Connection {
    /// Nothing else of the connection is read
    #[serde(skip_deserializing)]
    StandIn {
        // Skipped too, or the derive borrows it from the input
        #[serde(skip_deserializing)]
        morphology_id: &'static str,
    },
    AsRead(Value),
}

/// Only to read the rule name of a connection, in its list or dictionary form
#[derive(Deserialize)]
#[serde(untagged)]
enum RuleName {
    List(Vec<ListEntryV7>),
    Rule { morphology_id: Option<Lenient<String>> },
}

/// Neither form means that it isn't a connection, and it is left alone
fn is_unnamed(connection: &Value) -> bool {
    match RuleName::deserialize(connection) {
        Ok(RuleName::List(entries)) => !matches!(entries.first(), Some(ListEntryV7::Text(name)) if !name.is_empty()),
        Ok(RuleName::Rule { morphology_id }) => read_text(&morphology_id).is_none_or(str::is_empty),
        Err(_) => false,
    }
}

/// Gives connections without a rule name one for as long as the chain runs, so that the step after it leaves out only them, and says so
fn name_unnamed_rules(original: Value) -> Result<Value, MigrateError> {
    // The chain gives its own error for a document without a blueprint
    let Ok(mut document) = Document::deserialize(&original) else {
        return Ok(original);
    };
    // A whole genome is held once less
    drop(original);
    for (key, entry) in &mut document.blueprint {
        let destinations = match entry {
            BlueprintEntry::Area(area) => &mut area.cortical_mapping_dst,
            BlueprintEntry::Flat(destinations) if key.ends_with(FLAT_CONNECTIONS_KEY_END) => destinations,
            _ => continue,
        };
        for connections in destinations.values_mut() {
            let Connections::List(connections) = connections else { continue };
            for connection in connections {
                if matches!(connection, Connection::AsRead(read) if is_unnamed(read)) {
                    *connection = Connection::StandIn { morphology_id: NO_RULE_NAME };
                }
            }
        }
    }
    serde_json::to_value(document).map_err(MigrateError::NotJson)
}

fn take_stand_in_names_back(genome: &mut GenomeV7) {
    let areas = genome.blueprint.values_mut();
    for connection in areas.filter_map(|area| area.cortical_mapping_dst.as_mut()).flat_map(|destinations| destinations.values_mut()).flatten() {
        if let ConnectionV7::Rule(rule) = connection {
            rule.morphology_id.take_if(|name| name == NO_RULE_NAME);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{NO_RULE_NAME, name_unnamed_rules};
    use serde_json::{Value, json};

    fn unchanged(document: Value) {
        assert_eq!(name_unnamed_rules(document.clone()).expect("the step gives JSON back"), document);
    }

    #[test]
    fn the_naming_step_changes_nothing_else() {
        let named = json!({"morphology_id": "projector", "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": false});
        unchanged(json!({
            "unknown": {"large": u64::MAX, "negative": -7, "decimal": 0.25, "whole": 3.0, "nothing": null, "nested": [{"a": []}]},
            "blueprint": {
                "area": {
                    "cortical_name": "A",
                    "large": u64::MAX,
                    "cortical_mapping_dst": {"B": [named, ["projector", -1, 0.5, false], 7, "text", null], "C": {"not": ["a list"]}, "D": null}
                },
                "area without connections": {"cortical_name": "B", "cortical_mapping_dst": null},
                "_____10c-x-cx-_other-d": {"not a connection": [{}, []]},
                "_____10c-x-cx-dstmap-d": {"B": [named], "C": 5},
                "number": -2.5,
                "list": [{}]
            }
        }));
    }

    #[test]
    fn a_rule_connection_without_a_text_name_gets_the_stand_in() {
        let named = json!({"morphology_id": "projector"});
        for unnamed in [json!({"morphology_id": 5}), json!([]), json!(["", 1, 1.0, false])] {
            let document = json!({"blueprint": {"area": {"cortical_mapping_dst": {"B": [unnamed, named]}}}});
            let renamed = name_unnamed_rules(document).expect("the step gives JSON back");
            let expected = json!([{"morphology_id": NO_RULE_NAME}, named]);
            assert_eq!(renamed["blueprint"]["area"]["cortical_mapping_dst"]["B"], expected, "{unnamed}");
        }
    }

    #[test]
    fn a_document_without_a_blueprint_object_is_passed_on() {
        unchanged(json!({"genome_id": "test genome"}));
        unchanged(json!({"blueprint": [{}]}));
    }
}
