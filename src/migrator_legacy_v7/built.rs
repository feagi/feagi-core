//! Reads connections back from the built genome, so dump and digest show what the new core would wire.

use crate::migrator_legacy_v7::constants::Fiq;
use crate::migrator_legacy_v7::error::MigrateError;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapperEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{SMV2VPlasticDataAxonBundleProperties, SMV2VPlasticQuantEnum};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::feagi_genome::data::genomes::storage::GenomeStorageLite;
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
    /// What the synapses learn by, for an entry that learns. Its start weight is `strength`
    pub learning: Option<&'a SMV2VPlasticDataAxonBundleProperties>,
}

/// Every mapping entry of the genome, by the text of its entry id. An entry that learns reports its start weight as the
/// strength
pub fn built_connections(genome: &GenomeStorageLite<Fiq>) -> Result<BTreeMap<String, BuiltConnection<'_>>, MigrateError> {
    let mut found = BTreeMap::new();
    for (identifier, container) in genome.get_mappings_voxel_to_voxel() {
        for (entry_id, entry) in container.get_mappings() {
            let (strength, inhibitory, mapper, learning) = match entry.synapse_model_parameters() {
                SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator)) => {
                    let multiplier: f32 = generator.axon_bundle_properties().multiplier.dewrap();
                    (multiplier.abs(), multiplier < 0.0, generator.connectivity_rule(), None)
                }
                SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)) => {
                    let properties = generator.axon_bundle_properties();
                    (properties.start_weight, properties.is_inhibitory, generator.connectivity_rule(), Some(properties))
                }
            };
            found.insert(
                entry_id.to_string(),
                BuiltConnection {
                    source: identifier.source.to_string(),
                    destination: identifier.destination.to_string(),
                    rule: entry.connectivity_rule_id().to_string(),
                    strength,
                    inhibitory,
                    delay: entry.delay(),
                    mapper,
                    learning,
                },
            );
        }
    }
    Ok(found)
}
