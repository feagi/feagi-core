//! What the example prints with `--dump`: the settings of each converted area, and for each
//! converted connection every connected pair, under the old area ids. The pairs, the strength and
//! the sign are read back from the built genome (`built.rs`), so they are what the new core would
//! wire. Only the old ids and the position come from the migrator's own records.

use crate::areas::AreaSettings;
use crate::built::built_connections;
use crate::constants::Fiq;
use crate::error::MigrateError;
use crate::rules::{neuron_place, visit_pairs};
use crate::{ConvertedArea, ConvertedMemoryInput, Migrated};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapperEnum;
use feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use serde::Serialize;
use serde::ser::{SerializeSeq, Serializer};
use std::collections::{BTreeMap, HashMap};

/// The dump of a migration
#[derive(Serialize)]
pub struct MigrationDump<'a> {
    pub areas: BTreeMap<&'a str, AreaDump<'a>>,
    pub connections: Vec<ConnectionDump<'a>>,
    /// Every memory input with its twin, by old id
    pub memory_inputs: &'a [ConvertedMemoryInput],
}

/// One converted area
#[derive(Serialize)]
pub struct AreaDump<'a> {
    pub name: &'a str,
    pub kind: &'static str,
    pub new_id: &'a str,
    pub dimensions: [u32; 3],
    pub neurons_per_voxel: u32,
    pub neuron_count: u64,
    pub settings: &'a AreaSettings,
}

/// One converted connection
#[derive(Serialize)]
pub struct ConnectionDump<'a> {
    /// The old id, found from the new id the built mapping names
    pub source: String,
    pub destination: String,
    pub position: u32,
    pub morphology_id: &'a str,
    /// The connectivity rule id of the built entry
    pub rule: String,
    /// The absolute value of the multiplier
    pub strength: f32,
    pub inhibitory: bool,
    /// Bursts until the output of a synapse arrives
    pub delay: u8,
    pub pair_count: u64,
    /// Each pair as source x, y, z and rank, then destination x, y, z and rank
    pub pairs: PairsDump<'a>,
}

/// The pairs of a mapper, written one by one
pub struct PairsDump<'a>(&'a ConnectivityRuleMapperEnum<Fiq>);

impl Serialize for PairsDump<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mapper = self.0;
        let mut sequence = serializer.serialize_seq(usize::try_from(connection_pairs(mapper)).ok())?;
        let (source, destination) = (mapper.source_layout(), mapper.destination_layout());
        let mut failure = None;
        visit_pairs(mapper, |from, to| {
            if failure.is_some() {
                return;
            }
            let [sx, sy, sz, sr] = neuron_place(source, from);
            let [dx, dy, dz, dr] = neuron_place(destination, to);
            if let Err(error) = sequence.serialize_element(&[sx, sy, sz, sr, dx, dy, dz, dr]) {
                failure = Some(error);
            }
        });
        match failure {
            Some(error) => Err(error),
            None => sequence.end(),
        }
    }
}

impl Migrated {
    /// The settings and the connected pairs of everything converted. The connections are read from
    /// the built genome; a genome that holds full storage has none read (the step builds the lite form)
    pub fn dump(&self) -> Result<MigrationDump<'_>, MigrateError> {
        let mut connections = Vec::new();
        if let GenomeStorageLiteOrFull::Lite(genome) = &self.genome {
            let built = built_connections(genome)?;
            let old_of: HashMap<&str, &str> = self.areas.iter().map(|area| (area.new_id.as_str(), area.old_id.as_str())).collect();
            let old_id = |new_id: &str| old_of.get(new_id).map_or_else(|| new_id.to_string(), |old| (*old).to_string());
            for record in &self.connections {
                let Some(entry) = built.get(&record.entry_id) else {
                    continue;
                };
                connections.push(ConnectionDump {
                    source: old_id(&entry.source),
                    destination: old_id(&entry.destination),
                    position: record.position,
                    morphology_id: &record.morphology_id,
                    rule: entry.rule.clone(),
                    strength: entry.strength,
                    inhibitory: entry.inhibitory,
                    delay: entry.delay.bursts(),
                    pair_count: connection_pairs(entry.mapper),
                    pairs: PairsDump(entry.mapper),
                });
            }
        }
        Ok(MigrationDump {
            areas: self.areas.iter().map(|area| (area.old_id.as_str(), area_dump(area))).collect(),
            connections,
            memory_inputs: &self.memory_inputs,
        })
    }
}

fn area_dump(area: &ConvertedArea) -> AreaDump<'_> {
    let [x, y, z] = area.dimensions;
    AreaDump {
        name: &area.name,
        kind: area.kind,
        new_id: &area.new_id,
        dimensions: area.dimensions,
        neurons_per_voxel: area.neurons_per_voxel,
        neuron_count: u64::from(x) * u64::from(y) * u64::from(z) * u64::from(area.neurons_per_voxel),
        settings: &area.settings,
    }
}

/// How many pairs the mapper holds
fn connection_pairs(mapper: &ConnectivityRuleMapperEnum<Fiq>) -> u64 {
    use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
    mapper.number_of_neuron_pairs().quant_to_u64_unchecked()
}
