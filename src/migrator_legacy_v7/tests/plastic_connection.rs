//! Reading back a genome with a mapping that learns reports it as a connection with its start weight, and marks it
#![cfg(feature = "legacy-genomes")]

use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::DimensionalCorticalAreaDimensions;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use feagi_connectome::connectome_basis::synapse_models::plasticity::{OneSidedFiring, PlasticityRuleSettings, PlasticityWindow};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    PlasticityMode, SMV2VPlasticDataAxonBundleProperties, SMV2VPlasticQuantEnum, plastic_generator_parameters,
};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::VoxelToVoxelSynaptogenesisGenerator;
use feagi_genome::basis::cortical_area::foundation::power::CSTFoundationPower;
use feagi_genome::basis::cortical_area::CorticalSubType;
use feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::ConnectivityRuleIdentifier;
use feagi_genome::data::containers::GenomeObjectMetadata;
use feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};
use migrator_legacy_v7::built::built_connections;
use migrator_legacy_v7::constants::Fiq;

#[test]
fn a_mapping_that_learns_is_read_back_with_its_start_weight_and_settings() {
    let metadata = |name: &str| GenomeObjectMetadata::new(name.to_string(), String::new());
    let mut builder =
        GenomeBuilder::<Fiq>::init_void(metadata("Learning"), TargetFrequency::new_from_frequency(30.0).unwrap(), BrainRegionIDBuilder::default());
    let root = *builder.get_root_region_id();
    let power = CSTFoundationPower::new_default_spawning_request_for::<Fiq, NMExclusivePowerQuantFloat32>(());
    let power = builder.add_cortical_area_with_spawning_request(metadata("Power"), Default::default(), root, power).unwrap();

    let layout = || {
        NeuronLayoutVoxel::<Fiq>::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([
            1, 1, 1, 1,
        ]))
    };
    let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout(), layout(), ()).unwrap().into_enum();
    let properties = SMV2VPlasticDataAxonBundleProperties {
        start_weight: 2.5,
        is_inhibitory: true,
        mode: PlasticityMode::RewardGated,
        rule: PlasticityRuleSettings {
            window: PlasticityWindow::new(9).unwrap(),
            constant: 3,
            ltp_multiplier: 2,
            ltd_multiplier: 1,
            learning_rate: 0.5,
            trace_decay_bursts: 7,
            max_weight: Some(6.0),
            one_sided_firing: OneSidedFiring::IsIgnored,
            is_associative: false,
        },
    };
    let parameters = plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(properties.clone()).unwrap();
    let learning = VoxelToVoxelSynaptogenesisGenerator::<Fiq, SMV2VPlasticFloat32Definition>::new(mapper, parameters).into_storage_or_generator_enum();
    let entry_id = builder
        .add_cortical_mapping_entry_voxel_to_voxel(power, power, ConnectivityRuleIdentifier::AllToAll, SMV2VPlasticQuantEnum::Float32(learning).into(), None, SynapticDelay::SHORTEST)
        .unwrap();

    let genome = builder.export_as_storage_genome_lite();
    let built = built_connections(&genome).expect("a mapping that learns reads back");
    let entry = &built[&entry_id.to_string()];
    assert_eq!((entry.strength, entry.inhibitory), (2.5, true));
    assert_eq!(entry.learning, Some(&properties));
    assert_eq!((entry.source.as_str(), entry.destination.as_str()), (power.to_string().as_str(), power.to_string().as_str()));
}
