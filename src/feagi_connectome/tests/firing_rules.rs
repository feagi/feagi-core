#![cfg(all(feature = "burst-cpu", feature = "allow-reshape-edits"))]
//! The firing rules of the legacy model on the real engine: a fire limit, negative input, and firing only with input.
//! The one-burst overrides are checked on a single neuron, as the engine has no way to set them yet

use crate::connectome_basis::modulation::ModulatorListIndex;
use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantKind;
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
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal, NMFeagiLegacyDataNeuronScratch,
};
use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
use crate::connectome_basis::spike_train::SpikeTrain;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use crate::connectome_burst::burst_basis::burst_engine::BurstEngine;
use crate::connectome_burst::burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use crate::connectome_burst::burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepResultantEnum, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use crate::connectome_burst::burst_basis::multi_engine::BurstEngineIndex;
use crate::connectome_burst::burst_basis::visualization::{AllocVisualizationReceiver, AllocVisualizationTransmitter, BurstEngineVisualizationFull};
use crate::connectome_burst::burst_cpu::modulator_dynamics::ModulationLevels;
use crate::connectome_burst::burst_cpu::neuron_model_dynamics::{CPUParallelNeuronDynamics, NeuronCPUParallelDynamics};
use crate::connectome_burst::burst_cpu::shared_structs::{NeuronRandom, SeededRandom, CorticalAreaUbiquitousFlags, InverseOutgoingConnectionCount, PerNeuronUbiquitousFlags};
use crate::connectome_burst::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::BurstIndex;

#[allow(clippy::upper_case_acronyms)]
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

/// A power area of one neuron, which fires every burst and sends `psp`
fn add_power(engine: &mut Engine, psp: f32) -> (EngineCorticalIndex<u16>, usize) {
    let generator = NeurogenesisGeneratorUniformDefault {
        universal_properties: NeuronModelUniversalCorticalProperties {
            cortical_level_psp: CorticalAreaNeuronPotential::new(psp),
            is_psp_uniform: true,
            is_psp_using_neuron_potential: false,
        },
        neuron_layout: layout(1),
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

type Properties = NMFeagiLegacyDataCorticalProperties<NMFeagiLegacyQuantStandard32Bit>;

fn potential(value: f32) -> CorticalAreaNeuronPotential<f32> {
    CorticalAreaNeuronPotential::new(value)
}

/// Fires at 1, keeps its charge without leaking, has no refractory period, and accumulates
fn properties() -> Properties {
    let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
    NMFeagiLegacyDataCorticalProperties {
        refractory_period: Period::QUANT_ZERO,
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
        is_accumulating_charge: true,
        constant_leak: CorticalAreaNeuronPotential::QUANT_ZERO,
        homeostat: None,
    }
}

/// A legacy area of one neuron with the given settings, which sends `psp` when it fires
fn add_legacy(engine: &mut Engine, psp: f32, properties: Properties) -> (EngineCorticalIndex<u16>, usize) {
    let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
    let generator = NeurogenesisGeneratorUniformDefault {
        universal_properties: NeuronModelUniversalCorticalProperties {
            cortical_level_psp: potential(psp),
            is_psp_uniform: true,
            is_psp_using_neuron_potential: false,
        },
        neuron_layout: layout(1),
        cortical_properties: properties,
        cortical_internal: Default::default(),
        cortical_variance: NMFeagiLegacyDataCorticalVariance { firing_threshold_increment_x: zero, firing_threshold_increment_y: zero, firing_threshold_increment_z: zero },
        neuron_internal: NMFeagiLegacyDataNeuronInternal::new(Period::QUANT_ZERO),
    };
    add_area(
        engine,
        NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(generator))),
    )
}

fn map_all_to_all(engine: &mut Engine, source: EngineCorticalIndex<u16>, destination: EngineCorticalIndex<u16>) {
    let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout(1), layout(1), ()).unwrap().into_enum();
    let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper).into_storage_or_generator_enum();
    let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
        source_index: source,
        destination_index: destination,
        synaptogenesis: SMV2VMultiplierQuantEnum::Float32(synaptogenesis).into(),
        delay: SynapticDelay::SHORTEST,
    };
    assert!(block_on_thread(engine.run_connectome_edit(add.into())).is_ok());
}

/// Runs `bursts` bursts, and gives for each area ('1' per burst it fired in, '_' if not) the pattern of its only neuron.
/// The areas are given as the byte they start at
fn patterns(engine: &mut Engine, receiver: &AllocVisualizationReceiver<FIQ>, bursts: usize, areas: &[usize]) -> Vec<String> {
    let mut patterns = vec![String::new(); areas.len()];
    for _ in 0..bursts {
        block_on_thread(engine.run_burst(true));
        let data = receiver.try_recv().unwrap();
        for (pattern, byte) in patterns.iter_mut().zip(areas) {
            pattern.push(if data.bit_data.store()[*byte] & 1 == 1 { '1' } else { '_' });
        }
    }
    patterns
}

/// A limit of 3 and nothing to rest with, driven every burst: 3 fires, then the one burst of the pause, in which the
/// charge is kept, so the burst after it fires again
#[test]
fn a_fire_limit_pauses_a_neuron_on_the_engine() {
    let (mut engine, receiver) = engine();
    let (power, _) = add_power(&mut engine, 1.0);
    let (limited, limited_byte) = add_legacy(&mut engine, 1.0, Properties { consecutive_fire_count_max: 3, ..properties() });
    map_all_to_all(&mut engine, power, limited);
    // The input of a burst is there in the next one
    assert_eq!(patterns(&mut engine, &receiver, 9, &[limited_byte]), ["_111_111_"]);
}

/// A neuron that is driven by +1 every burst, and by -5 every other burst. At a threshold of -2 an accumulating
/// neuron that ignores the sum of -4 fires from the charge of 0, and one that doesn't can't reach it
#[test]
fn an_accumulating_neuron_ignores_a_negative_sum_and_another_does_not() {
    let (mut engine, receiver) = engine();
    let (power, _) = add_power(&mut engine, 1.0);
    // Fires in every other burst (the 1st, 3rd and so on), and its input arrives in the burst after
    let (pulse, _) = add_legacy(&mut engine, -5.0, Properties { refractory_period: Period::QUANT_ONE, is_accumulating_charge: false, ..properties() });
    let low = |is_accumulating_charge| Properties { firing_threshold: potential(-2.0), is_accumulating_charge, ..properties() };
    let (accumulating, accumulating_byte) = add_legacy(&mut engine, 1.0, low(true));
    let (not_accumulating, not_accumulating_byte) = add_legacy(&mut engine, 1.0, low(false));
    map_all_to_all(&mut engine, power, pulse);
    for area in [accumulating, not_accumulating] {
        map_all_to_all(&mut engine, power, area);
        map_all_to_all(&mut engine, pulse, area);
    }
    // Sums of +1, -4, +1, -4 and so on from the 2nd burst. None in the 1st, where nothing fires
    assert_eq!(patterns(&mut engine, &receiver, 6, &[accumulating_byte, not_accumulating_byte]), ["_11111", "_1_1_1"]);
}

/// Strong input (3) that goes over the upper limit of 2 every 5th burst, and weak input (0.25) every other burst.
/// The charge left of the strong input leaks to 0.8125 in the window, where it only fires once the weak input arrives
#[test]
fn a_neuron_above_its_upper_limit_that_leaks_into_the_window_fires_only_with_input() {
    let (mut engine, receiver) = engine();
    let (power, _) = add_power(&mut engine, 1.0);
    let (strong, _) = add_legacy(&mut engine, 3.0, Properties { refractory_period: Period::new(4.0), ..properties() });
    let (weak, _) = add_legacy(&mut engine, 0.25, Properties { refractory_period: Period::QUANT_ONE, ..properties() });
    let (held_back, held_back_byte) = add_legacy(
        &mut engine,
        1.0,
        Properties { leak_coefficient: potential(0.5), firing_threshold_limit: potential(2.0), ..properties() },
    );
    for area in [strong, weak] {
        map_all_to_all(&mut engine, power, area);
        map_all_to_all(&mut engine, area, held_back);
    }
    // 3.25 then 1.625 without input (no fire), then 1.0625 (fire); later 3.125, 1.5625, then 1.8125 (fire)
    assert_eq!(patterns(&mut engine, &receiver, 10, &[held_back_byte]), ["____1___1_"]);
}

/// Inputs of +1 and -1 add up to nothing, and still count as input. A neuron without any is not in this
#[test]
fn inputs_that_cancel_out_count_as_input() {
    let (mut engine, receiver) = engine();
    let (up, _) = add_power(&mut engine, 1.0);
    let (down, _) = add_power(&mut engine, -1.0);
    let at_zero = Properties { firing_threshold: potential(0.0), ..properties() };
    let (driven, driven_byte) = add_legacy(&mut engine, 1.0, at_zero.clone());
    let (_alone, alone_byte) = add_legacy(&mut engine, 1.0, at_zero);
    map_all_to_all(&mut engine, up, driven);
    map_all_to_all(&mut engine, down, driven);
    assert_eq!(patterns(&mut engine, &receiver, 5, &[driven_byte, alone_byte]), ["_1111", "_____"]);
}

//region The overrides, on a single neuron

type Dynamics = CPUParallelNeuronDynamics<FIQ, NMFeagiLegacyQuantKind>;
type Nm = NMFeagiLegacyQuantStandard32Bit;

/// One neuron, run through `process_neuron_dynamics_for_psp` a burst at a time with its scratch kept
struct Neuron {
    layout: NeuronLayoutVoxel<FIQ>,
    index: CorticalAreaNeuronLocalIndex<u32>,
    properties: Properties,
    internal: NMFeagiLegacyDataNeuronInternal<Nm>,
    scratch: NMFeagiLegacyDataNeuronScratch<Nm>,
    /// As the firing phase keeps it, long enough for these tests
    train: [u32; 1],
    flags: PerNeuronUbiquitousFlags,
    cortical_flags: CorticalAreaUbiquitousFlags,
    burst: u32,
}

impl Neuron {
    fn new(properties: Properties) -> Self {
        Self {
            layout: layout(1),
            index: CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(0),
            properties,
            internal: NMFeagiLegacyDataNeuronInternal::new(Period::QUANT_ZERO),
            scratch: Default::default(),
            train: [0],
            flags: PerNeuronUbiquitousFlags::default(),
            cortical_flags: CorticalAreaUbiquitousFlags::default(),
            burst: 0,
        }
    }

    /// Runs a burst with `input` added up already, as phase 6 leaves it. Gives if the neuron fired
    fn burst(&mut self, input: f32) -> bool {
        let mut buffer = potential(input);
        self.flags.set_scratch_is_getting_incoming_fire(input != 0.0);
        let cortical_variance = NMFeagiLegacyDataCorticalVariance::<Nm> {
            firing_threshold_increment_x: potential(0.0),
            firing_threshold_increment_y: potential(0.0),
            firing_threshold_increment_z: potential(0.0),
        };
        let mut neuron_variance = Nm::generate_neuron_variance::<FIQ>(&self.index, &self.layout, &cortical_variance);
        let mut cortical_scratch = Default::default();
        let no_modulators = ModulationLevels::new(&[], &[0, 0], &[]).list(ModulatorListIndex::NONE);
        let mut area_state = Default::default();
        <Dynamics as NeuronCPUParallelDynamics<FIQ, Nm>>::process_model_cortical_area_dynamics(&self.layout, no_modulators, &self.properties, &mut Default::default(), &mut cortical_scratch, &mut area_state);
        <Dynamics as NeuronCPUParallelDynamics<FIQ, Nm>>::process_neuron_dynamics_for_psp(
            &mut buffer,
            &BurstIndex::default(),
            &mut BurstIndex::default(),
            &self.layout,
            &self.index,
            &self.properties,
            &Default::default(),
            &cortical_scratch,
            &area_state,
            &mut self.internal,
            &mut self.scratch,
            &mut neuron_variance,
            &self.cortical_flags,
            &potential(1.0),
            &InverseOutgoingConnectionCount::new_from_count::<FIQ>(1),
            &mut self.flags,
            || SpikeTrain::new(&self.train),
            NeuronRandom::new(SeededRandom::from_seed(1).with(self.burst), self.index.quant_to_usize()),
        );
        self.burst += 1;
        // What the firing phase records: what the neuron did in the end, overrides and probes included
        self.train[0] = (self.train[0] << 1) | u32::from(self.flags.scratch_is_firing());
        self.flags.scratch_is_firing()
    }
}

/// Fires at 1, rests for 2 bursts after a fire, and after 2 fires in a row for 1 more
fn limited_neuron() -> Neuron {
    Neuron::new(Properties {
        refractory_period: Period::new(2.0),
        snooze_period: Period::new(1.0),
        consecutive_fire_count_max: 2,
        ..properties()
    })
}

/// A forced fire starts no rest, but it is in the spike train, so it counts towards the limit where it is a rest and a burst after
/// another fire. The count kept before left it out
#[test]
fn a_forced_fire_counts_towards_the_limit_and_starts_no_rest() {
    let mut neuron = limited_neuron();
    neuron.flags.set_scratch_is_forced_to_fire(true);
    assert!(neuron.burst(0.0));
    assert!(neuron.internal.refractory_countdown == Period::QUANT_ZERO);
    // Not resting, so the next input makes it fire, 1 burst after the forced fire
    assert!(neuron.burst(1.0));
    assert!(
        neuron.internal.refractory_countdown == Period::new(2.0),
        "with no rest after the forced fire, the two aren't a rest apart"
    );

    // A forced fire a rest and a burst after a fire does make a run of two
    let mut neuron = limited_neuron();
    assert!(neuron.burst(1.0));
    assert!(!neuron.burst(0.0) && !neuron.burst(0.0), "resting");
    neuron.flags.set_scratch_is_forced_to_fire(true);
    assert!(neuron.burst(0.0));
    // The next fire of that run would come after another rest. Before, the bursts without input in between ended the run
    assert!(!neuron.burst(0.0) && !neuron.burst(0.0));
    assert!(
        !neuron.burst(1.0),
        "a third fire 3 bursts after two that are 3 apart, so the limit pauses it"
    );
}

/// A burst held silent leaves the rest as it is, and no fire in the train, so it ends a run: the fire after it is the first
/// of a new one. The count kept before went on over it, and that fire added the snooze
#[test]
fn a_burst_held_silent_leaves_the_rest_and_ends_the_run() {
    let mut neuron = limited_neuron();
    assert!(neuron.burst(1.0));
    assert!(neuron.internal.refractory_countdown == Period::new(2.0));

    neuron.flags.set_scratch_is_held_silent(true);
    assert!(!neuron.burst(1.0));
    assert!(neuron.internal.refractory_countdown == Period::new(2.0));

    // Held without input as well
    neuron.flags.set_scratch_is_held_silent(true);
    assert!(!neuron.burst(0.0));
    assert!(neuron.internal.refractory_countdown == Period::new(2.0));

    // The next bursts are normal ones, which rest, and then it fires as the first of a run
    assert!(!neuron.burst(1.0));
    assert!(neuron.internal.refractory_countdown == Period::new(1.0));
    assert!(!neuron.burst(1.0));
    assert!(neuron.burst(1.0));
    assert!(
        neuron.internal.refractory_countdown == Period::new(2.0),
        "the first of a run, so no snooze"
    );
}

//endregion
