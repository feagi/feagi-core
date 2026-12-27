#![cfg(all(feature = "burst-cpu", feature = "allow-reshape-edits"))]

use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::{
    NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance, NMExclusivePowerDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use crate::connectome_basis::visualization::{BurstVisualizationData, VISUALIZATION_PACKET_HEADER_LEN, VISUALIZATION_VERSION};
use crate::connectome_burst::burst_basis::burst_engine::BurstEngine;
use crate::connectome_burst::burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use crate::connectome_burst::burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepResultantEnum, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use crate::connectome_burst::burst_basis::multi_engine::BurstEngineIndex;
use crate::connectome_burst::burst_basis::visualization::{AllocVisualizationReceiver, AllocVisualizationTransmitter, BurstEngineVisualizationFull};
use crate::connectome_burst::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelReceiver;
use crate::basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

type FIQ = FeagiIndexQuantizationStandard;
type Visualization = BurstEngineVisualizationFull<FIQ, AllocVisualizationTransmitter<FIQ>>;
type Engine = CPURayonBurstEngine<FIQ, Visualization>;

const CHANNEL_SLOTS: usize = 2;

fn engine() -> (Engine, AllocVisualizationReceiver<FIQ>) {
    let (transmitter, receiver) = FeagiChannelAllocBuilder::create_channels(CHANNEL_SLOTS);
    let engine = block_on_thread(<Engine as BurstEngine<FIQ, Visualization>>::init_burst_engine(
        CPURayonBurstEngineInitParameters::default(),
        BurstEngineIndex(0),
        transmitter,
    ))
    .unwrap();
    (engine, receiver)
}

fn layout(x: usize) -> NeuronLayoutVoxel<FIQ> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([x, 1, 1, 1]))
}

/// Adds an area, giving its index and the byte its visualization starts at. Checks that the change counter
/// it gives goes up with every area, where areas have indexes in order
fn add_area(engine: &mut Engine, neurogenesis: NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>) -> (EngineCorticalIndex<u16>, usize) {
    let add = ConnectomeReshapeStepCorticalAreaAdd { cortical_area_neurogenesis: neurogenesis };
    match block_on_thread(engine.run_connectome_edit(add.into())).unwrap() {
        ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaAdd(added)) => {
            assert_eq!(added.visualization_change_counter.0 as usize, added.new_cortical_index.quant_to_usize() + 1);
            (added.new_cortical_index, added.visualization_start_index.quant_to_usize())
        }
        _ => panic!("wrong resultant"),
    }
}

/// An area of `neurons` in a row, which all fire every burst
fn add_power(engine: &mut Engine, neurons: usize) -> (EngineCorticalIndex<u16>, usize) {
    let generator = NeurogenesisGeneratorUniformDefault {
        universal_properties: NeuronModelUniversalCorticalProperties {
            cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
            is_psp_uniform: true,
            is_psp_using_neuron_potential: false,
        },
        neuron_layout: layout(neurons),
        cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
        cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
        cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
        neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
    };
    add_area(
        engine,
        NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(NeurogenesisStorageOrGenerator::Generator(generator))),
    )
}

/// An area of `neurons` in a row, which fire with any input of at least 1, then rest for a burst. The
/// threshold goes up by `threshold_increment_x` per neuron
fn add_legacy(engine: &mut Engine, neurons: usize, threshold_increment_x: f32) -> (EngineCorticalIndex<u16>, usize) {
    let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
    let generator = NeurogenesisGeneratorUniformDefault {
        universal_properties: NeuronModelUniversalCorticalProperties {
            cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
            is_psp_uniform: true,
            is_psp_using_neuron_potential: false,
        },
        neuron_layout: layout(neurons),
        cortical_properties: NMFeagiLegacyDataCorticalProperties {
            refractory_period: Period::QUANT_ONE,
            firing_threshold: CorticalAreaNeuronPotential::QUANT_ONE,
            leak_coefficient: zero,
            leak_variability: zero,
            postsynaptic_current: zero,
            postsynaptic_current_max: zero,
            degeneration: zero,
            firing_threshold_limit: zero,
            excitability: CorticalAreaNeuronPotential::QUANT_ONE,
            consecutive_fire_count_max: 0,
            snooze_period: Period::QUANT_ZERO,
            is_accumulating_charge: false,
            constant_leak: CorticalAreaNeuronPotential::QUANT_ZERO,
            homeostat: None,
        },
        cortical_internal: Default::default(),
        cortical_variance: NMFeagiLegacyDataCorticalVariance {
            firing_threshold_increment_x: CorticalAreaNeuronPotential::new(threshold_increment_x),
            firing_threshold_increment_y: zero,
            firing_threshold_increment_z: zero,
        },
        neuron_internal: NMFeagiLegacyDataNeuronInternal::new(Period::QUANT_ZERO),
    };
    add_area(
        engine,
        NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(generator))),
    )
}

fn map_all_to_all(engine: &mut Engine, source: (EngineCorticalIndex<u16>, usize), destination: (EngineCorticalIndex<u16>, usize)) {
    let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout(source.1), layout(destination.1), ()).unwrap().into_enum();
    let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper).into_storage_or_generator_enum();
    let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
        source_index: source.0,
        destination_index: destination.0,
        synaptogenesis: SMV2VMultiplierQuantEnum::Float32(synaptogenesis).into(),
        delay: SynapticDelay::SHORTEST,
    };
    assert!(block_on_thread(engine.run_connectome_edit(add.into())).is_ok());
}

fn burst(engine: &mut Engine, receiver: &AllocVisualizationReceiver<FIQ>) -> BurstVisualizationData<FIQ> {
    block_on_thread(engine.run_burst(true));
    receiver.try_recv().unwrap()
}

#[test]
fn firing_neurons_are_visualized() {
    let (mut engine, receiver) = engine();
    let empty = burst(&mut engine, &receiver);
    assert_eq!((empty.version, empty.change_counter.0, empty.bit_data.store().len()), (VISUALIZATION_VERSION, 0, 0));

    // None of these fill their bytes, and engine neurons have no such gaps. Never firing, the second
    // would show if bits ended up in the wrong area
    let (_, a) = add_power(&mut engine, 3);
    let (_, b) = add_legacy(&mut engine, 33, 0.0);
    let (_, c) = add_power(&mut engine, 11);
    assert_eq!([a, b, c], [0, 4, 12]);

    let data = burst(&mut engine, &receiver);
    assert_eq!(data.change_counter.0, 3);
    let mut expected = [0u8; 16];
    expected[a] = 0b111;
    expected[c..c + 2].copy_from_slice(&[0xFF, 0b111]);
    assert_eq!(data.bit_data.store().as_slice(), expected);

    let packet = data.to_packet();
    assert_eq!(packet[..usize::from(VISUALIZATION_PACKET_HEADER_LEN)], [VISUALIZATION_VERSION, 3, 0]);
    assert_eq!(packet[usize::from(VISUALIZATION_PACKET_HEADER_LEN)..], expected);
}

#[test]
fn activity_travels_through_mappings() {
    let (mut engine, receiver) = engine();
    let (last, last_byte) = add_legacy(&mut engine, 1, 0.0);
    // Thresholds of 1, 1.5, 2 and so on, so an input of 3 only fires the first 5
    let (middle, middle_byte) = add_legacy(&mut engine, 10, 0.5);
    let (power, power_byte) = add_power(&mut engine, 3);
    map_all_to_all(&mut engine, (power, 3), (middle, 10));
    map_all_to_all(&mut engine, (middle, 10), (last, 1));

    let bursts: Vec<[u8; 3]> = (0..5)
        .map(|_| {
            let data = burst(&mut engine, &receiver);
            let bytes = data.bit_data.store();
            [bytes[power_byte], bytes[middle_byte], bytes[last_byte]]
        })
        .collect();
    assert_eq!(bursts, [[0b111, 0, 0], [0b111, 0b11111, 0], [0b111, 0, 1], [0b111, 0b11111, 0], [0b111, 0, 1]]);
}

/// Enough neurons for threads to split them up
#[test]
fn large_areas_are_visualized_in_full() {
    let (mut engine, receiver) = engine();
    add_power(&mut engine, 100_003);
    let data = burst(&mut engine, &receiver);
    let bytes = data.bit_data.store();
    assert_eq!(bytes.len(), 12_504);
    assert!(bytes[..12_500].iter().all(|byte| *byte == 0xFF));
    assert_eq!(bytes[12_500..], [0b111, 0, 0, 0]);
}

#[test]
fn bursts_never_wait_on_visualization() {
    let (mut engine, receiver) = engine();
    add_power(&mut engine, 1);

    block_on_thread(engine.run_burst(false));
    assert!(receiver.try_recv().is_err());

    // More than there are slots
    for _ in 0..CHANNEL_SLOTS + 2 {
        block_on_thread(engine.run_burst(true));
    }
    for _ in 0..CHANNEL_SLOTS {
        assert!(receiver.try_recv().is_ok());
    }
    assert!(receiver.try_recv().is_err());

    // Areas added since the slots were last used
    add_power(&mut engine, 1);
    assert_eq!(burst(&mut engine, &receiver).bit_data.store().as_slice(), [1, 0, 0, 0, 1, 0, 0, 0]);

    drop(receiver);
    block_on_thread(engine.run_burst(true));
}
