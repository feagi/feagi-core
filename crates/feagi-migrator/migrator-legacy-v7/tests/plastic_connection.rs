//! Reading back a genome with a connection the migrator can't make yet must name it, and not leave it out
#![cfg(feature = "legacy-genomes")]

use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::DimensionalCorticalAreaDimensions;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticQuantEnum;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use feagi_genome::basis::cortical_area::foundation::power::CSTFoundationPower;
use feagi_genome::basis::cortical_area::CorticalSubType;
use feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::ConnectivityRuleIdentifier;
use feagi_genome::data::containers::GenomeObjectMetadata;
use feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};
use migrator_legacy_v7::built::built_connections;
use migrator_legacy_v7::constants::Fiq;
use migrator_legacy_v7::error::MigrateError;

#[test]
fn a_connection_whose_synapses_learn_is_an_error_that_names_it() {
    let metadata = |name: &str| GenomeObjectMetadata::new(name.to_string(), String::new());
    let mut builder =
        GenomeBuilder::<Fiq>::init_void(metadata("Learning"), TargetFrequency::new_from_frequency(30.0).unwrap(), BrainRegionIDBuilder::default());
    let root = *builder.get_root_region_id();
    let power = CSTFoundationPower::new_default_spawning_request_for::<Fiq, NMExclusivePowerQuantFloat32>(());
    let power = builder.add_cortical_area_with_spawning_request(metadata("Power"), Default::default(), root, power).unwrap();
    assert!(built_connections(&builder.export_as_storage_genome_lite()).is_ok_and(|built| built.is_empty()));

    let layout = || {
        NeuronLayoutVoxel::<Fiq>::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([
            1, 1, 1, 1,
        ]))
    };
    let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout(), layout(), ()).unwrap().into_enum();
    let learning = SMV2VPlasticFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper).into_storage_or_generator_enum();
    let mut builder =
        GenomeBuilder::<Fiq>::init_void(metadata("Learning"), TargetFrequency::new_from_frequency(30.0).unwrap(), BrainRegionIDBuilder::default());
    let root = *builder.get_root_region_id();
    let spawn = CSTFoundationPower::new_default_spawning_request_for::<Fiq, NMExclusivePowerQuantFloat32>(());
    assert_eq!(builder.add_cortical_area_with_spawning_request(metadata("Power"), Default::default(), root, spawn).unwrap(), power);
    let entry_id = builder
        .add_cortical_mapping_entry_voxel_to_voxel(power, power, ConnectivityRuleIdentifier::AllToAll, SMV2VPlasticQuantEnum::Float32(learning).into(), None, SynapticDelay::SHORTEST)
        .unwrap();

    let error = built_connections(&builder.export_as_storage_genome_lite()).err().expect("the connection was left out");
    assert!(matches!(&error, MigrateError::PlasticConnection { entry, .. } if *entry == entry_id), "{error}");
    let message = error.to_string();
    assert!(message.contains(&entry_id.to_string()) && message.contains(&power.to_string()), "{message}");
}
