//! Reads the connections back from the BUILT genome, through the public getters of
//! `GenomeStorage`, so that the dump and the digest show what the new core would wire and not the
//! migrator's own notes: a mix-up while calling the builder would show here.

use crate::constants::Fiq;
use crate::error::MigrateError;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapperEnum;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticQuantEnum;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use feagi_genome::data::genomes::storage::GenomeStorageLite;
use std::collections::BTreeMap;

/// One mapping entry of the built genome
pub struct BuiltConnection<'a> {
    /// The new id of the source area
    pub source: String,
    /// The new id of the destination area
    pub destination: String,
    /// The connectivity rule id the entry points at
    pub rule: String,
    /// The absolute value of the multiplier
    pub strength: f32,
    pub inhibitory: bool,
    pub delay: SynapticDelay,
    pub mapper: &'a ConnectivityRuleMapperEnum<Fiq>,
}

/// Every mapping entry of the genome, by the text of its entry id. Fails on one whose synapses learn, as
/// the migrator doesn't make those yet
pub fn built_connections(genome: &GenomeStorageLite<Fiq>) -> Result<BTreeMap<String, BuiltConnection<'_>>, MigrateError> {
    let mut found = BTreeMap::new();
    for (identifier, container) in genome.get_mappings_voxel_to_voxel() {
        for (entry_id, entry) in container.get_mappings() {
            let generator = match entry.synapse_model_parameters() {
                SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator)) => generator,
                SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(_)) => {
                    return Err(MigrateError::PlasticConnection {
                        source_area: identifier.source,
                        destination_area: identifier.destination,
                        entry: *entry_id,
                    })
                }
            };
            let multiplier: f32 = generator.axon_bundle_properties().multiplier.dewrap();
            found.insert(
                entry_id.to_string(),
                BuiltConnection {
                    source: identifier.source.to_string(),
                    destination: identifier.destination.to_string(),
                    rule: entry.connectivity_rule_id().to_string(),
                    strength: multiplier.abs(),
                    inhibitory: multiplier < 0.0,
                    delay: entry.delay(),
                    mapper: generator.connectivity_rule(),
                },
            );
        }
    }
    Ok(found)
}
