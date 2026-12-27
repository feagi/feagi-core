#![cfg(all(feature = "burst-cpu", feature = "allow-reshape-edits"))]

use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::{
    NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance, NMExclusivePowerDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::{
    SMV2VMultiplierDataAxonBundleProperties, SMV2VMultiplierQuantEnum, V2VMultiplier,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::storage::{
    VoxelToVoxelSynapseInternalStorage, VoxelToVoxelSynaptogenesisStorage, VoxelToVoxelSynaptogenesisStorageParameters,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::{VoxelToVoxelSynaptogenesis, VoxelToVoxelSynaptogenesisStorageOrGenerator};
use crate::connectome_basis::synapse_models::voxel_to_voxel::{EngineAxonBundleIndex, SynapseV2VModelDefinition};
use crate::connectome_burst::burst_basis::burst_engine::BurstEngine;
use crate::connectome_burst::burst_basis::connectome_editing::{ConnectomeEditError, ConnectomeEditResultantEnum};
use crate::connectome_burst::burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepResultantEnum, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use crate::connectome_burst::burst_basis::multi_engine::BurstEngineIndex;
use crate::connectome_burst::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use crate::basis::parallelism::block_on_thread;

type FIQ = FeagiIndexQuantizationStandard;
type Engine = CPURayonBurstEngine<FIQ, ()>;
type Synaptogenesis = VoxelToVoxelSynaptogenesisStorageOrGenerator<FIQ, SMV2VMultiplierFloat32Definition>;

fn layout() -> NeuronLayoutVoxel<FIQ> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([2, 2, 1, 1]))
}

/// An engine with 2 power areas of 4 neurons each
fn engine_with_areas() -> Engine {
    let mut engine: Engine = block_on_thread(<Engine as BurstEngine<FIQ, ()>>::init_burst_engine(CPURayonBurstEngineInitParameters::default(), BurstEngineIndex(0), ())).unwrap();
    for _ in 0..2 {
        let generator = NeurogenesisGeneratorUniformDefault::<FIQ, NMExclusivePowerQuantFloat32> {
            universal_properties: NeuronModelUniversalCorticalProperties {
                cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                is_psp_uniform: false,
                is_psp_using_neuron_potential: false,
            },
            neuron_layout: layout(),
            cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
            cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
            cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
            neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
        };
        let add = ConnectomeReshapeStepCorticalAreaAdd {
            cortical_area_neurogenesis: NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(NeurogenesisStorageOrGenerator::Generator(generator))),
        };
        assert!(block_on_thread(engine.run_connectome_edit(add.into())).is_ok());
    }
    engine
}

fn all_to_all() -> Synaptogenesis {
    let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout(), layout(), ()).unwrap().into_enum();
    SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper).into_storage_or_generator_enum()
}

fn add_mapping(engine: &mut Engine, source: u16, destination: u16, synaptogenesis: Synaptogenesis) -> Result<EngineAxonBundleIndex<u16>, ConnectomeEditError<FIQ>> {
    let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
        source_index: EngineCorticalIndex::new(source),
        destination_index: EngineCorticalIndex::new(destination),
        synaptogenesis: SMV2VMultiplierQuantEnum::Float32(synaptogenesis).into(),
        delay: SynapticDelay::SHORTEST,
    };
    match block_on_thread(engine.run_connectome_edit(add.into()))? {
        ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::VoxelToVoxelMappingEntryAdd(added)) => Ok(added.mapping_axon_index),
        _ => panic!("wrong resultant"),
    }
}

#[test]
fn mappings_are_added_between_bursts() {
    let mut engine = engine_with_areas();
    // Twice between the same areas, the other way, and an area to itself
    for (bundle, (source, destination)) in [(0, 1), (0, 1), (1, 0), (1, 1)].into_iter().enumerate() {
        let added = add_mapping(&mut engine, source, destination, all_to_all()).unwrap();
        assert_eq!(added, EngineAxonBundleIndex::new(bundle as u16));
        block_on_thread(engine.run_burst(false));
    }
}

#[test]
fn invalid_mappings_are_refused_without_corruption() {
    let mut engine = engine_with_areas();

    for (source, destination) in [(7, 0), (0, 7)] {
        let error = add_mapping(&mut engine, source, destination, all_to_all()).unwrap_err();
        assert!(matches!(error, ConnectomeEditError::ConnectomeReshapingError(ConnectomeReshapeError::InvalidCorticalAreaIndex(_))));
        assert!(!error.is_connectome_corrupted());
    }

    // Data of a single synapse, while the rule has 16
    let storage = VoxelToVoxelSynaptogenesisStorage::new(
        ConnectivityRuleMapperAllToAll::init_generator(layout(), layout(), ()).unwrap().into_enum(),
        VoxelToVoxelSynaptogenesisStorageParameters {
            synapse_internal_data: VoxelToVoxelSynapseInternalStorage(vec![()]),
            axon_bundle_properties: SMV2VMultiplierDataAxonBundleProperties { multiplier: V2VMultiplier::QUANT_ONE },
            axon_bundle_internal: (),
            axon_bundle_scratch: (),
            axon_bundle_variance: (),
        },
    );
    let error = add_mapping(&mut engine, 0, 1, Synaptogenesis::Storage(storage)).unwrap_err();
    assert!(matches!(error, ConnectomeEditError::ConnectomeReshapingError(ConnectomeReshapeError::InvalidSynaptogenesis)));
    assert!(!error.is_connectome_corrupted());

    // Still the first one
    assert_eq!(add_mapping(&mut engine, 0, 1, all_to_all()).unwrap(), EngineAxonBundleIndex::new(0));
}
