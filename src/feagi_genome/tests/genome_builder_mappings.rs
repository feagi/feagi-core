#![cfg(feature = "std")]

use super::common;

use common::{builder_with_stored_mapping, MULTIPLIER};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::{SMV2VMultiplierQuantEnum, V2VMultiplier};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::{
    VoxelToVoxelSynaptogenesis, VoxelToVoxelSynaptogenesisStorageOrGenerator,
};
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::ConnectivityRuleIdentifier;

#[test]
fn lite_export_turns_stored_synapses_into_a_generator() {
    let (builder, mapping_id, entry_id) = builder_with_stored_mapping();
    let genome = builder.export_as_storage_genome_lite();

    let entry = &genome.get_mappings_voxel_to_voxel()[&mapping_id].get_mappings()[&entry_id];
    assert_eq!(entry.connectivity_rule_id(), ConnectivityRuleIdentifier::AllToAll);
    // The type only allows a generator, so just check the axon bundle data was kept
    let SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator)) = entry.synapse_model_parameters() else {
        panic!("not a multiplier mapping");
    };
    assert_eq!(generator.axon_bundle_properties().multiplier, V2VMultiplier::new(MULTIPLIER));
}

#[test]
fn full_export_keeps_stored_synapses() {
    let (builder, mapping_id, entry_id) = builder_with_stored_mapping();
    let genome = builder.export_as_storage_genome_full();

    let entry = &genome.get_mappings_voxel_to_voxel()[&mapping_id].get_mappings()[&entry_id];
    let SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(synaptogenesis)) = entry.synapse_model_parameters() else {
        panic!("not a multiplier mapping");
    };
    assert!(matches!(synaptogenesis, VoxelToVoxelSynaptogenesisStorageOrGenerator::Storage(_)));
}
