//! The core rules of the old core. When it loads a genome and one of the 30 core morphology names
//! is missing (`ensure_core_components`), it replaces every definition it ships with its own and
//! adds the missing ones. Rules the genome uses then mean what the old core ships, not what the
//! file says. This does the same before anything is translated, and says so in the report.
//!
//! The definitions come from the published crate (`feagi_evolutionary::add_core_morphologies`),
//! not from a copy. Only the 30 names are listed here (`CORE_RULE_NAMES`).

use crate::constants::*;
use crate::error::MigrateError;
use crate::input::{CatchAll, ConnectionV7, GenomeV7, MorphologyParametersV7, MorphologyV7};
use feagi_evolutionary::{Morphology, MorphologyRegistry, MorphologyType, add_core_morphologies};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// What the replacement did, for the report
#[derive(Debug, Clone, Default, Serialize)]
pub struct CoreRulesReport {
    /// If one of the 30 names was missing and the old core's definitions replaced the file's
    pub replaced: bool,
    /// The names of the 30 that the file did not define
    pub missing: Vec<String>,
    /// Core definitions that connections of the genome use, that the file defined differently, and
    /// that now mean what the old core ships
    pub used_and_different: Vec<String>,
    /// Core definitions that connections use and the file did not have at all
    pub used_and_added: Vec<String>,
}

/// The definitions the connections are translated from
pub struct Effective {
    pub morphologies: BTreeMap<String, MorphologyV7>,
    pub report: CoreRulesReport,
}

/// The morphologies of the genome as the old core would use them: the file's own if it has all 30
/// core names, otherwise those with every shipped definition in place of the file's
pub fn effective_morphologies(genome: &GenomeV7) -> Result<Effective, MigrateError> {
    let mut morphologies = genome.neuron_morphologies.clone();
    let missing: Vec<String> = CORE_RULE_NAMES
        .iter()
        .filter(|name| !genome.neuron_morphologies.contains_key(**name))
        .map(|name| (*name).to_string())
        .collect();
    let mut report = CoreRulesReport {
        missing: missing.clone(),
        ..CoreRulesReport::default()
    };
    if missing.is_empty() {
        return Ok(Effective { morphologies, report });
    }
    report.replaced = true;

    let used = used_morphology_names(genome);
    let mut shipped = MorphologyRegistry::new();
    add_core_morphologies(&mut shipped);
    for (name, definition) in shipped.iter() {
        let replacement = from_shipped(definition)?;
        if used.contains(name.as_str()) {
            match genome.neuron_morphologies.get(name) {
                Some(own) if !same_definition(own, &replacement) => report.used_and_different.push(name.clone()),
                Some(_) => {}
                None => report.used_and_added.push(name.clone()),
            }
        }
        morphologies.insert(name.clone(), replacement);
    }
    report.used_and_different.sort();
    report.used_and_added.sort();
    Ok(Effective { morphologies, report })
}

/// The morphology names that any connection of the genome names
fn used_morphology_names(genome: &GenomeV7) -> BTreeSet<&str> {
    let mut used = BTreeSet::new();
    for area in genome.blueprint.values() {
        for connections in area.cortical_mapping_dst.iter().flat_map(|destinations| destinations.values()) {
            for connection in connections {
                if let ConnectionV7::Rule(rule) = connection
                    && let Some(name) = rule.morphology_id.as_deref()
                {
                    used.insert(name);
                }
            }
        }
    }
    used
}

/// A shipped definition in the shape of a file's, through Serde
fn from_shipped(definition: &Morphology) -> Result<MorphologyV7, MigrateError> {
    let kind = match definition.morphology_type {
        MorphologyType::Vectors => OLD_TYPE_VECTORS,
        MorphologyType::Patterns => OLD_TYPE_PATTERNS,
        MorphologyType::Functions => OLD_TYPE_FUNCTIONS,
        MorphologyType::Composite => OLD_TYPE_COMPOSITE,
    };
    let parameters = serde_json::to_value(&definition.parameters).map_err(MigrateError::NotJson)?;
    let parameters: MorphologyParametersV7 = serde_json::from_value(parameters).map_err(MigrateError::NotVersion7)?;
    Ok(MorphologyV7 {
        kind: Some(kind.to_string()),
        parameters: Some(parameters),
        other: CatchAll::new(),
    })
}

/// If two definitions make the same wiring: the same type, vectors and patterns. The stored parts
/// of a composite are not read by the old core
pub fn same_definition(left: &MorphologyV7, right: &MorphologyV7) -> bool {
    let parts = |morphology: &MorphologyV7| {
        morphology
            .parameters
            .as_ref()
            .map(|parameters| (parameters.vectors.clone(), parameters.patterns.clone()))
            .unwrap_or_default()
    };
    left.kind_and_inferred().map(|(kind, _)| kind) == right.kind_and_inferred().map(|(kind, _)| kind) && parts(left) == parts(right)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_30_names_are_all_shipped() {
        let mut shipped = MorphologyRegistry::new();
        add_core_morphologies(&mut shipped);
        for name in CORE_RULE_NAMES {
            assert!(shipped.contains(name), "{name} is not shipped by the published crate");
        }
        assert_eq!(CORE_RULE_NAMES.iter().collect::<BTreeSet<_>>().len(), 30);
    }
}
