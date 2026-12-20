//! Memory inputs and replay twins of an old genome: which area feeds which memory area, and which
//! area is the twin of which input. Only reads the old genome. The builder is called in `lib.rs`.
//!
//! The old core's rules for twins are in `connectome_manager.rs` (`collect_memory_twin_rebuild_jobs`, `memory_owns_twin`).

use crate::areas::AreaKind;
use crate::constants::*;
use crate::input::{ConnectionV7, GenomeV7, read_text};
use std::collections::{BTreeMap, BTreeSet};

/// What the plan needs to know of each old area
#[derive(Debug, Clone, Copy)]
pub struct AreaFacts {
    pub kind: AreaKind,
    /// The area is built in the new genome
    pub converted: bool,
    pub is_power: bool,
}

/// The twin an input gets
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlannedTwin {
    None,
    /// An area of the file, by old id
    File(String),
    /// The converter makes one, as the old core does when it loads
    Make,
}

/// Every input and twin of a genome
#[derive(Debug, Default)]
pub struct MemoryPlan {
    /// By old id of the source and of the memory area
    pub inputs: BTreeMap<(String, String), PlannedTwin>,
    /// The twin of an input of the memory area, by old id of the memory area and of the twin: the source
    pub twin_links: BTreeMap<(String, String), String>,
    /// Memory areas that belong to a classifier. The old core makes no twin for these
    pub classifier_memories: BTreeSet<String>,
}

/// Whether the old core reads this connection as one of `rules`
pub fn is_rule_of(connection: &ConnectionV7, rules: &[&str]) -> bool {
    connection.rule_name().is_some_and(|name| rules.contains(&name))
}

/// A class output the classifiers name: (memory area, class input, class output)
fn named_outputs(genome: &GenomeV7) -> Vec<(String, String, String)> {
    let mut named = Vec::new();
    let Some(classifiers) = genome.classifiers.as_ref().and_then(|lenient| lenient.get()) else {
        return named;
    };
    for classifier in classifiers.values() {
        let memories = [read_text(&classifier.sample_memory_id), read_text(&classifier.class_memory_id)];
        let bindings = classifier.class_bindings.as_ref().and_then(|lenient| lenient.get());
        for memory in memories.into_iter().flatten() {
            for binding in bindings.into_iter().flatten() {
                if let (Some(input), Some(output)) = (read_text(&binding.class_area_id), read_text(&binding.class_output_area_id)) {
                    named.push((memory.to_string(), input.to_string(), output.to_string()));
                }
            }
        }
    }
    named
}

/// Reads every memory input and twin of the genome
pub fn plan_memory(genome: &GenomeV7, facts: &BTreeMap<&str, AreaFacts>) -> MemoryPlan {
    let mut plan = MemoryPlan::default();
    let named = named_outputs(genome);
    if let Some(classifiers) = genome.classifiers.as_ref().and_then(|lenient| lenient.get()) {
        for classifier in classifiers.values() {
            for id in [read_text(&classifier.sample_memory_id), read_text(&classifier.class_memory_id)].into_iter().flatten() {
                plan.classifier_memories.insert(id.to_string());
            }
        }
    }

    // The inputs: a feeding rule from a converted area into a converted memory area. The old core
    // asks for an episodic rule to make a twin
    let mut episodic: BTreeSet<(String, String)> = BTreeSet::new();
    for (source, area) in &genome.blueprint {
        let Some(destinations) = &area.cortical_mapping_dst else { continue };
        let Some(from) = facts.get(source.as_str()).filter(|from| from.converted && !from.is_power) else { continue };
        for (destination, connections) in destinations {
            let Some(to) = facts.get(destination.as_str()) else { continue };
            if to.kind != AreaKind::Memory || !to.converted || source == destination {
                continue;
            }
            for connection in connections {
                if is_rule_of(connection, &FEEDING_RULES) {
                    plan.inputs.insert((source.clone(), destination.clone()), PlannedTwin::None);
                    if connection.rule_name() == Some(FEEDING_RULE_WITH_TWIN) && from.kind != AreaKind::Memory {
                        episodic.insert((source.clone(), destination.clone()));
                    }
                }
            }
        }
    }

    // The twins in the file: a replay rule from the memory area to an ordinary area that says it
    // copies the source. For a classifier's memory the classifier must name it too
    let sources_of: BTreeMap<&str, Vec<&str>> = plan.inputs.keys().fold(BTreeMap::new(), |mut by_memory, (source, memory)| {
        by_memory.entry(memory.as_str()).or_default().push(source.as_str());
        by_memory
    });
    let mut found: Vec<((String, String), String)> = Vec::new();
    for (memory, area) in &genome.blueprint {
        let Some(sources) = sources_of.get(memory.as_str()) else { continue };
        let Some(destinations) = &area.cortical_mapping_dst else { continue };
        for (twin, connections) in destinations {
            let ordinary = facts.get(twin.as_str()).is_some_and(|to| to.converted && to.kind == AreaKind::Custom && !to.is_power);
            if !ordinary || !connections.iter().any(|connection| is_rule_of(connection, &REPLAY_RULES)) {
                continue;
            }
            let copies = genome.blueprint.get(twin).and_then(|twin_area| read_text(&twin_area.memory_twin_of));
            for source in sources {
                let says_so = copies == Some(*source);
                let named_by_classifier = named
                    .iter()
                    .any(|(named_memory, input, output)| named_memory == memory && output == twin && (input == source || says_so));
                let allowed = if plan.classifier_memories.contains(memory) { named_by_classifier } else { says_so };
                if allowed {
                    found.push(((source.to_string(), memory.clone()), twin.clone()));
                }
            }
        }
    }
    for (pair, twin) in found {
        if plan.inputs.get(&pair) == Some(&PlannedTwin::None) {
            plan.twin_links.insert((pair.1.clone(), twin.clone()), pair.0.clone());
            plan.inputs.insert(pair, PlannedTwin::File(twin));
        }
    }

    // Without a twin in the file: one is made for an episodic input of an ordinary memory area
    for pair in &episodic {
        if plan.inputs.get(pair) == Some(&PlannedTwin::None)
            && !plan.classifier_memories.contains(&pair.1)
            && facts.get(pair.0.as_str()).is_some_and(|from| from.kind == AreaKind::Custom)
        {
            plan.inputs.insert(pair.clone(), PlannedTwin::Make);
        }
    }
    plan
}
