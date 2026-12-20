//! The inputs of a neuron are added up before the charge it kept: `V + (a + b)`, as the previous engine does it.
//! In `f32`, `(V + 1) + 1` loses both ones when `V` is 2^24, but `V + 2` does not

use burst_basis::burst_engine::BurstEngine;
use burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepResultantEnum, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use burst_basis::multi_engine::BurstEngineIndex;
use burst_basis::visualization::{AllocVisualizationReceiver, AllocVisualizationTransmitter, BurstEngineVisualizationFull};
use burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::neuron_models::model_basis::NeuronModel;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use connectome_basis::neuron_models::neuron_models::exclusive_power::{
    NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance, NMExclusivePowerDataNeuronInternal,
};
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use connectome_basis::neuron_models::neuron_models::NMEnum;
use connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

type Fiq = FeagiIndexQuantizationStandard;
type Visualization = BurstEngineVisualizationFull<Fiq, AllocVisualizationTransmitter<Fiq>>;
type Engine = CPURayonBurstEngine<Fiq, Visualization>;

/// 2^24, above which `f32` can't tell a number from the next one
const KEPT: f32 = 16_777_216.0;
/// Longer than the test runs, so that a neuron fires only once
const RESTS_FOR: f32 = 100.0;

fn universal_properties<NM: NeuronModel<MembranePotentialQuant = f32>>(psp: f32) -> NeuronModelUniversalCorticalProperties<NM> {
    NeuronModelUniversalCorticalProperties {
        cortical_level_psp: CorticalAreaNeuronPotential::new(psp),
        is_psp_uniform: true,
        is_psp_using_neuron_potential: false,
    }
}

fn layout(x: usize) -> NeuronLayoutVoxel<Fiq> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([x, 1, 1, 1]))
}

fn add_area(engine: &mut Engine, neurogenesis: NMEnum<NMNeurogenesisStorageOrGeneratorTag<Fiq>>) -> (EngineCorticalIndex<u16>, usize) {
    let add = ConnectomeReshapeStepCorticalAreaAdd { cortical_area_neurogenesis: neurogenesis };
    match block_on_thread(engine.run_connectome_edit(add.into())).unwrap() {
        ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaAdd(added)) => {
            (added.new_cortical_index, added.visualization_start_index.quant_to_usize())
        }
        _ => panic!("wrong resultant"),
    }
}

/// An area of legacy neurons that fire at `threshold`, keep their charge, send `psp`, and rest for good after one fire
fn add_legacy_area(engine: &mut Engine, neurons: usize, threshold: f32, psp: f32, rests_for: f32) -> (EngineCorticalIndex<u16>, usize) {
    let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
    let generator = NeurogenesisGeneratorUniformDefault {
        universal_properties: universal_properties(psp),
        neuron_layout: layout(neurons),
        cortical_properties: NMFeagiLegacyDataCorticalProperties {
            refractory_period: Period::new(rests_for),
            firing_threshold: CorticalAreaNeuronPotential::new(threshold),
            leak_coefficient: zero,
            leak_variability: zero,
            postsynaptic_current: zero,
            postsynaptic_current_max: zero,
            degeneration: zero,
            firing_threshold_limit: zero,
            excitability: CorticalAreaNeuronPotential::QUANT_ONE,
            consecutive_fire_count_max: 0,
            snooze_period: Period::QUANT_ZERO,
            is_accumulating_charge: true,
        },
        cortical_internal: Default::default(),
        cortical_variance: NMFeagiLegacyDataCorticalVariance {
            firing_threshold_increment_x: zero,
            firing_threshold_increment_y: zero,
            firing_threshold_increment_z: zero,
        },
        neuron_internal: NMFeagiLegacyDataNeuronInternal { refractory_countdown: Period::QUANT_ZERO },
    };
    add_area(engine, NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(generator))))
}

/// Every neuron of `source` sends to every neuron of `destination`
fn connect(engine: &mut Engine, source: (EngineCorticalIndex<u16>, usize), destination: (EngineCorticalIndex<u16>, usize), source_neurons: usize, destination_neurons: usize) {
    let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout(source_neurons), layout(destination_neurons), ()).unwrap().into_enum();
    let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper).into_storage_or_generator_enum();
    let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
        source_index: source.0,
        destination_index: destination.0,
        synaptogenesis: SMV2VMultiplierQuantEnum::Float32(synaptogenesis).into(),
        delay: SynapticDelay::SHORTEST,
    };
    assert!(block_on_thread(engine.run_connectome_edit(add.into())).is_ok());
}

/// A neuron that keeps 2^24 gets two inputs of 1 in one burst. Gives if it fired afterwards, which it does only with a
/// threshold of 2^24 + 2 if the inputs were added up first
///
/// ```text
/// power -> gate_a (1 neuron, sends 2^24) ------------> keeper (fires from 2^24 + 2)
///   |
///   +----> gate_b (1 neuron, sends 1) -> gate_c (2 neurons, send 1 each) -> keeper
/// ```
///
/// Burst 0 the power neuron fires, burst 1 the gates a and b, so the keeper has 2^24 after it. Burst 2 the two neurons
/// of gate c, so the keeper gets its two ones at the end of it
fn keeper_fires_with_two_inputs() -> bool {
    let (transmitter, receiver): (_, AllocVisualizationReceiver<Fiq>) = FeagiChannelAllocBuilder::create_channels(2);
    let parameters = CPURayonBurstEngineInitParameters { run_seed: 1, ..Default::default() };
    let mut engine = block_on_thread(<Engine as BurstEngine<Fiq, Visualization>>::init_burst_engine(parameters, BurstEngineIndex(0), transmitter)).unwrap();

    let power_generator = NeurogenesisGeneratorUniformDefault {
        universal_properties: universal_properties(1.0),
        neuron_layout: layout(1),
        cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
        cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
        cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
        neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
    };
    let power = add_area(&mut engine, NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(NeurogenesisStorageOrGenerator::Generator(power_generator))));
    let gate_a = add_legacy_area(&mut engine, 1, 1.0, KEPT, RESTS_FOR);
    let gate_b = add_legacy_area(&mut engine, 1, 1.0, 1.0, RESTS_FOR);
    let gate_c = add_legacy_area(&mut engine, 2, 1.0, 1.0, RESTS_FOR);
    let keeper = add_legacy_area(&mut engine, 1, KEPT + 2.0, 1.0, 0.0);
    connect(&mut engine, power, gate_a, 1, 1);
    connect(&mut engine, power, gate_b, 1, 1);
    connect(&mut engine, gate_b, gate_c, 1, 2);
    connect(&mut engine, gate_a, keeper, 1, 1);
    connect(&mut engine, gate_c, keeper, 2, 1);

    let mut fired = false;
    for _ in 0..6 {
        block_on_thread(engine.run_burst(true));
        let data = receiver.try_recv().unwrap();
        fired |= data.bit_data.store()[keeper.1] & 1 == 1;
    }
    fired
}

#[test]
fn the_inputs_are_added_up_before_the_charge_that_was_kept() {
    assert!(keeper_fires_with_two_inputs(), "(V + 1) + 1 was 2^24 again, so the inputs were not added up first");
}
