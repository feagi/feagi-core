//! Input from outside reaches neurons like input through synapses, and the firing of watched areas comes back

use crate::burst_basis::burst_engine::BurstEngine;
use crate::burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use crate::burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepCorticalAreaRemove, ConnectomeReshapeStepCorticalAreaResize, ConnectomeReshapeStepResultantEnum, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd
};
use crate::burst_basis::multi_engine::BurstEngineIndex;
use crate::burst_basis::neuron_io::{BurstEngineNeuronIo, NeuronIoError, NeuronSignal};
use crate::burst_basis::visualization::{AllocVisualizationTransmitter, BurstEngineVisualizationFull};
use crate::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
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
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

type Fiq = FeagiIndexQuantizationStandard;
type Visualization = BurstEngineVisualizationFull<Fiq, AllocVisualizationTransmitter<Fiq>>;
type Engine = CPURayonBurstEngine<Fiq, Visualization>;

const NEURONS: usize = 4;

fn universal_properties<NM: NeuronModel<MembranePotentialQuant = f32>>(psp: f32) -> NeuronModelUniversalCorticalProperties<NM> {
    NeuronModelUniversalCorticalProperties {
        cortical_level_psp: CorticalAreaNeuronPotential::new(psp),
        is_psp_uniform: true,
        is_psp_using_neuron_potential: true,
    }
}

fn layout(x: usize) -> NeuronLayoutVoxel<Fiq> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([x, 1, 1, 1]))
}

fn add_area(engine: &mut Engine, neurogenesis: NMEnum<NMNeurogenesisStorageOrGeneratorTag<Fiq>>) -> (EngineCorticalIndex<u16>, usize) {
    let add = ConnectomeReshapeStepCorticalAreaAdd {
        cortical_area_neurogenesis: neurogenesis,
    };
    match block_on_thread(engine.run_connectome_edit(add.into())).unwrap() {
        ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaAdd(added)) => {
            (added.new_cortical_index, added.visualization_start_index.quant_to_usize())
        }
        _ => panic!("wrong resultant"),
    }
}

/// An area of 4 legacy neurons that send the potential they fire with
fn add_legacy_area(engine: &mut Engine, threshold: f32, rests_for: f32, keeps_charge: bool) -> EngineCorticalIndex<u16> {
    add_area(engine, legacy_neurogenesis(NEURONS, threshold, rests_for, keeps_charge)).0
}

fn legacy_neurogenesis(neurons: usize, threshold: f32, rests_for: f32, keeps_charge: bool) -> NMEnum<NMNeurogenesisStorageOrGeneratorTag<Fiq>> {
    let area = LegacyArea {
        neurons,
        threshold,
        rests_for,
        keeps_charge,
        ..PLAIN
    };
    area.neurogenesis()
}

#[derive(Clone, Copy)]
struct LegacyArea {
    neurons: usize,
    threshold: f32,
    rests_for: f32,
    keeps_charge: bool,
    excitability: f32,
    /// In a row. 0 for no limit
    most_fires: u32,
    /// What its neurons send, instead of the potential they fire with
    own_charge: Option<f32>,
}

/// Fires with a charge of 1, and sends it
const PLAIN: LegacyArea = LegacyArea {
    neurons: NEURONS,
    threshold: 1.0,
    rests_for: 0.0,
    keeps_charge: false,
    excitability: 1.0,
    most_fires: 0,
    own_charge: None,
};

impl LegacyArea {
    fn neurogenesis(self) -> NMEnum<NMNeurogenesisStorageOrGeneratorTag<Fiq>> {
        let Self {
            neurons,
            threshold,
            rests_for,
            keeps_charge,
            excitability,
            most_fires,
            own_charge,
        } = self;
        let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
        let generator = NeurogenesisGeneratorUniformDefault {
            universal_properties: NeuronModelUniversalCorticalProperties {
                is_psp_using_neuron_potential: own_charge.is_none(),
                ..universal_properties(own_charge.unwrap_or(1.0))
            },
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
                excitability: CorticalAreaNeuronPotential::new(excitability),
                consecutive_fire_count_max: most_fires,
                // After the last fire in a row
                snooze_period: Period::new(if most_fires > 0 { 3.0 } else { 0.0 }),
                is_accumulating_charge: keeps_charge,
                constant_leak: CorticalAreaNeuronPotential::QUANT_ZERO,
                homeostat: None,
            },
            cortical_internal: Default::default(),
            cortical_variance: NMFeagiLegacyDataCorticalVariance {
                firing_threshold_increment_x: zero,
                firing_threshold_increment_y: zero,
                firing_threshold_increment_z: zero,
            },
            neuron_internal: NMFeagiLegacyDataNeuronInternal::new(Period::QUANT_ZERO),
        };
        NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(
            generator,
        )))
    }
}

/// Every neuron of `source` sends to every neuron of `destination`
fn connect(engine: &mut Engine, source: EngineCorticalIndex<u16>, destination: EngineCorticalIndex<u16>) {
    let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout(NEURONS), layout(NEURONS), ())
        .unwrap()
        .into_enum();
    let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper).into_storage_or_generator_enum();
    let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
        source_index: source,
        destination_index: destination,
        synaptogenesis: SMV2VMultiplierQuantEnum::Float32(synaptogenesis).into(),
        delay: SynapticDelay::SHORTEST,
    };
    assert!(block_on_thread(engine.run_connectome_edit(add.into())).is_ok());
}

fn engine() -> Engine {
    let (transmitter, _) = FeagiChannelAllocBuilder::create_channels(2);
    block_on_thread(<Engine as BurstEngine<Fiq, Visualization>>::init_burst_engine(
        CPURayonBurstEngineInitParameters {
            run_seed: 1,
            ..Default::default()
        },
        BurstEngineIndex(0),
        transmitter,
    ))
    .unwrap()
}

fn signals(list: &[(usize, f32)]) -> Vec<NeuronSignal<Fiq>> {
    list.iter()
        .map(|(neuron, potential)| NeuronSignal {
            neuron: CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(*neuron),
            potential: *potential,
        })
        .collect()
}

/// Runs a burst, and gives which neurons of an area fired in each of them
fn burst<const N: usize>(engine: &mut Engine, areas: [EngineCorticalIndex<u16>; N]) -> [Vec<usize>; N] {
    block_on_thread(engine.run_burst(false));
    areas.map(|area| {
        let mut fired = Vec::new();
        engine.for_each_fired_neuron(area, |neuron| fired.push(neuron.quant_to_usize())).unwrap();
        fired
    })
}

const NOTHING: &[usize] = &[];

#[test]
fn input_fires_its_neuron_in_the_next_burst_and_the_one_behind_it_a_burst_later() {
    let mut engine = engine();
    let first = add_legacy_area(&mut engine, 1.0, 0.0, false);
    let second = add_legacy_area(&mut engine, 1.0, 0.0, false);
    connect(&mut engine, first, second);

    assert_eq!(burst(&mut engine, [first, second]), [NOTHING, NOTHING]);
    engine.add_neuron_input(first, &signals(&[(2, 1.5)])).unwrap();
    assert_eq!(burst(&mut engine, [first, second]), [&[2], NOTHING]);
    assert_eq!(
        burst(&mut engine, [first, second]),
        [NOTHING, &[0, 1, 2, 3]],
        "every neuron of the second area is behind it"
    );
    assert_eq!(burst(&mut engine, [first, second]), [NOTHING, NOTHING], "input counts for one burst");
}

/// So input is not a forced fire, and it is added once
#[test]
fn the_threshold_decides() {
    let mut engine = engine();
    let area = add_legacy_area(&mut engine, 1.0, 0.0, false);
    engine.add_neuron_input(area, &signals(&[(0, 0.75), (1, 1.0)])).unwrap();
    assert_eq!(burst(&mut engine, [area]), [&[1]]);
    engine.add_neuron_input(area, &signals(&[(0, 0.75)])).unwrap();
    assert_eq!(burst(&mut engine, [area]), [NOTHING], "nothing was kept of the first one");

    // Both before the same burst, once in two calls and once in one
    engine.add_neuron_input(area, &signals(&[(0, 0.75), (3, 0.5), (3, 0.5)])).unwrap();
    engine.add_neuron_input(area, &signals(&[(0, 0.5)])).unwrap();
    assert_eq!(burst(&mut engine, [area]), [&[0, 3]]);
}

/// As in the previous engine, which added all input of a neuron before it looked at whether the sum was below zero
#[test]
fn the_signals_of_a_neuron_add_up_before_a_neuron_that_keeps_its_charge_ignores_a_sum_below_zero() {
    let mut engine = engine();
    let area = add_legacy_area(&mut engine, 1.0, 0.0, true);
    engine.add_neuron_input(area, &signals(&[(0, 0.5), (1, 0.5), (2, 0.5)])).unwrap();
    assert_eq!(burst(&mut engine, [area]), [NOTHING]);
    // Neuron 0 gets 0.25 in all, not 0.75. Neuron 1 gets less than nothing in all, which is ignored. Neuron 2 gets 0.5
    engine
        .add_neuron_input(area, &signals(&[(0, 0.75), (1, 0.25), (2, 0.5), (0, -0.5), (1, -0.75)]))
        .unwrap();
    assert_eq!(burst(&mut engine, [area]), [&[2]]);
    engine.add_neuron_input(area, &signals(&[(0, 0.25), (1, 0.5)])).unwrap();
    assert_eq!(burst(&mut engine, [area]), [&[0, 1]], "neuron 0 was at 0.75, neuron 1 still at 0.5");
}

#[test]
fn each_call_adds_up_its_own_signals() {
    let mut engine = engine();
    let area = add_legacy_area(&mut engine, 1.0, 0.0, true);
    // Neuron 0 gets 0.5 in all, neuron 1 less than nothing, neuron 2 gets 0.5
    engine
        .add_neuron_input(area, &signals(&[(0, 0.75), (1, 0.25), (2, 1.0), (0, -0.25), (1, -0.75), (2, -0.5)]))
        .unwrap();
    // Neuron 0 gets 0.5 more, neuron 1 gets 1.0, neuron 2 nothing in all. Anything left of the first call would change that
    engine
        .add_neuron_input(area, &signals(&[(0, 0.75), (1, 1.25), (2, 0.25), (0, -0.25), (1, -0.25), (2, -0.25)]))
        .unwrap();
    assert_eq!(burst(&mut engine, [area]), [&[0, 1]]);
    engine.add_neuron_input(area, &signals(&[(2, 0.5)])).unwrap();
    assert_eq!(burst(&mut engine, [area]), [&[2]], "neuron 2 was still at 0.5");
}

/// Where the sums run out of digits or range, only adding in the order of the signals gives these results
#[test]
fn very_large_signals_add_up_in_their_order() {
    let mut engine = engine();
    let area = add_legacy_area(&mut engine, 1.0, 0.0, true);
    const MOST: f32 = f32::MAX;
    // Neuron 0 ends at infinity. Neuron 1 ends at 1.0, as the two large signals go first. Neuron 2 ends at nothing, as 1.0 is lost in one
    let input = [
        (0, MOST),
        (1, -MOST),
        (2, MOST),
        (0, MOST),
        (1, MOST),
        (2, 1.0),
        (0, -MOST),
        (1, 1.0),
        (2, -MOST),
    ];
    engine.add_neuron_input(area, &signals(&input)).unwrap();
    assert_eq!(burst(&mut engine, [area]), [&[0, 1]]);
    // No sum is left over, and neuron 2 is still at nothing
    engine
        .add_neuron_input(area, &signals(&[(1, 0.5), (1, -0.25), (2, 1.25), (2, -0.25)]))
        .unwrap();
    assert_eq!(burst(&mut engine, [area]), [&[2]]);
}

#[test]
fn input_adds_to_what_comes_through_synapses() {
    let mut engine = engine();
    let first = add_legacy_area(&mut engine, 1.0, 0.0, false);
    let second = add_legacy_area(&mut engine, 1.5, 0.0, false);
    connect(&mut engine, first, second);
    for (outside, expected) in [(0.25, NOTHING), (0.5, &[1])] {
        engine.add_neuron_input(first, &signals(&[(0, 1.0)])).unwrap();
        burst(&mut engine, [first]);
        engine.add_neuron_input(second, &signals(&[(1, outside)])).unwrap();
        assert_eq!(burst(&mut engine, [second]), [expected]);
    }
}

#[test]
fn a_neuron_that_keeps_its_charge_adds_up_over_bursts() {
    let mut engine = engine();
    let area = add_legacy_area(&mut engine, 1.0, 0.0, true);
    for expected in [NOTHING, &[3]] {
        engine.add_neuron_input(area, &signals(&[(3, 0.5)])).unwrap();
        assert_eq!(burst(&mut engine, [area]), [expected]);
    }
    // As with input through synapses, less than nothing doesn't lower the charge of such a neuron
    for (potential, expected) in [(0.5, NOTHING), (-5.0, NOTHING), (0.5, &[3])] {
        engine.add_neuron_input(area, &signals(&[(3, potential)])).unwrap();
        assert_eq!(burst(&mut engine, [area]), [expected]);
    }
}

#[test]
fn input_is_lost_while_a_neuron_rests() {
    let mut engine = engine();
    let area = add_legacy_area(&mut engine, 1.0, 2.0, false);
    let fired: Vec<usize> = (0..7)
        .map(|_| {
            engine.add_neuron_input(area, &signals(&[(0, 1.0)])).unwrap();
            burst(&mut engine, [area])[0].len()
        })
        .collect();
    assert_eq!(fired, [1, 0, 0, 1, 0, 0, 1]);
}

/// A neuron with a threshold of 0 fires in a burst it gets input in, and in no other
#[test]
fn input_counts_as_input() {
    let mut engine = engine();
    let area = add_legacy_area(&mut engine, 0.0, 0.0, false);
    assert_eq!(burst(&mut engine, [area]), [NOTHING]);
    engine.add_neuron_input(area, &signals(&[(0, 0.5), (1, 0.0)])).unwrap();
    assert_eq!(burst(&mut engine, [area]), [&[0]], "a potential of 0 is no input");
    assert_eq!(burst(&mut engine, [area]), [NOTHING]);
}

#[test]
fn wrong_input_changes_nothing() {
    let mut engine = engine();
    let area = add_legacy_area(&mut engine, 1.0, 0.0, false);
    let unknown = EngineCorticalIndex::quant_from_usize_unchecked(7);
    assert_eq!(engine.add_neuron_input(unknown, &signals(&[(0, 1.0)])), Err(NeuronIoError::UnknownArea));
    assert_eq!(
        engine.add_neuron_input(area, &signals(&[(0, 1.0), (NEURONS, 1.0)])),
        Err(NeuronIoError::UnknownNeuron)
    );
    assert_eq!(engine.for_each_fired_neuron(unknown, |_| {}), Err(NeuronIoError::UnknownArea));
    assert_eq!(burst(&mut engine, [area]), [NOTHING], "the good neuron got nothing either");
}

/// The neurons of the area behind it move into its place
#[test]
fn a_removed_area_takes_no_input_and_gives_no_fires() {
    let mut engine = engine();
    let removed = add_legacy_area(&mut engine, 1.0, 0.0, false);
    let behind = add_legacy_area(&mut engine, 1.0, 0.0, false);
    assert!(block_on_thread(engine.run_connectome_edit(ConnectomeReshapeStepCorticalAreaRemove { area: removed }.into())).is_ok());
    assert_eq!(engine.add_neuron_input(removed, &signals(&[(0, 5.0)])), Err(NeuronIoError::UnknownArea));
    assert_eq!(burst(&mut engine, [behind]), [Vec::<usize>::new()], "the input went to the area behind");

    assert_eq!(engine.add_neuron_input(behind, &signals(&[(0, 5.0)])), Ok(()));
    assert_eq!(burst(&mut engine, [behind]), [vec![0]]);
    let mut seen = 0;
    assert_eq!(engine.for_each_fired_neuron(removed, |_| seen += 1), Err(NeuronIoError::UnknownArea));
    assert_eq!(seen, 0);
}

/// After a resize, input for the area goes to its new neurons: where it starts and how many it has, not what they were. The area behind it
/// moved when the resized area got its neurons at the end
#[test]
fn a_resized_area_takes_input_for_its_new_neurons() {
    let mut engine = engine();
    let resized = add_legacy_area(&mut engine, 1.0, 0.0, false);
    let behind = add_legacy_area(&mut engine, 1.0, 0.0, false);
    assert_eq!(engine.add_neuron_input(resized, &signals(&[(5, 5.0)])), Err(NeuronIoError::UnknownNeuron));

    for neurons in [6, 2] {
        let step = ConnectomeReshapeStepCorticalAreaResize {
            area: resized,
            cortical_area_neurogenesis: legacy_neurogenesis(neurons, 1.0, 0.0, false),
        };
        assert!(block_on_thread(engine.run_connectome_edit(step.into())).is_ok());
        // Neurons of the new size take input, and the next one does not
        assert_eq!(
            engine.add_neuron_input(resized, &signals(&[(neurons, 5.0)])),
            Err(NeuronIoError::UnknownNeuron)
        );
        engine.add_neuron_input(resized, &signals(&[(neurons - 1, 5.0)])).unwrap();
        engine.add_neuron_input(behind, &signals(&[(0, 5.0)])).unwrap();
        let [fired_resized, fired_behind] = burst(&mut engine, [resized, behind]);
        assert_eq!(fired_resized, vec![neurons - 1], "the last neuron of the area as it is now");
        assert_eq!(fired_behind, vec![0], "the area behind kept its own neurons");
        assert_eq!(burst(&mut engine, [resized, behind]), [NOTHING, NOTHING], "nothing else was set off");
    }
}

//region Forced neurons

/// The potential a forced neuron gets in these tests. Far from any threshold here
const FORCED: f32 = 100.0;

/// An area, and one behind it that fires if a neuron of the first sends at least `sent_at_least`
fn area_and_receiver(engine: &mut Engine, area: LegacyArea, sent_at_least: f32) -> [EngineCorticalIndex<u16>; 2] {
    let area = add_area(engine, area.neurogenesis()).0;
    let receiver = add_legacy_area(engine, sent_at_least, 0.0, false);
    connect(engine, area, receiver);
    [area, receiver]
}

#[test]
fn a_forced_neuron_fires_once_and_sends_its_potential() {
    for (sent_at_least, received) in [(FORCED, [0, 1, 2, 3].as_slice()), (FORCED + 0.5, NOTHING)] {
        let mut engine = engine();
        // Its own threshold is higher than the potential
        let areas = area_and_receiver(&mut engine, LegacyArea { threshold: 1000.0, ..PLAIN }, sent_at_least);
        engine.force_neurons_to_fire(areas[0], &signals(&[(2, FORCED)])).unwrap();
        assert_eq!(burst(&mut engine, areas), [&[2], NOTHING]);
        assert_eq!(burst(&mut engine, areas), [NOTHING, received]);
        assert_eq!(burst(&mut engine, areas), [NOTHING, NOTHING]);
    }
}

/// As for any other fire of such an area
#[test]
fn a_forced_neuron_sends_the_charge_of_its_area_if_that_has_one() {
    for (sent_at_least, received) in [(7.0, [0, 1, 2, 3].as_slice()), (7.5, NOTHING)] {
        let mut engine = engine();
        let area = LegacyArea {
            own_charge: Some(7.0),
            ..PLAIN
        };
        let areas = area_and_receiver(&mut engine, area, sent_at_least);
        engine.force_neurons_to_fire(areas[0], &signals(&[(0, FORCED)])).unwrap();
        burst(&mut engine, areas);
        assert_eq!(burst(&mut engine, areas), [NOTHING, received]);
    }
}

#[test]
fn a_resting_neuron_fires_when_forced_and_rests_no_longer_for_it() {
    let mut engine = engine();
    let area = add_legacy_area(&mut engine, 1.0, 3.0, false);
    engine.add_neuron_input(area, &signals(&[(0, 1.0)])).unwrap();
    assert_eq!(burst(&mut engine, [area]), [&[0]]);
    // The first of three bursts it rests for
    engine.force_neurons_to_fire(area, &signals(&[(0, FORCED)])).unwrap();
    assert_eq!(burst(&mut engine, [area]), [&[0]]);
    for expected in [NOTHING, NOTHING, &[0]] {
        engine.add_neuron_input(area, &signals(&[(0, 1.0)])).unwrap();
        assert_eq!(burst(&mut engine, [area]), [expected]);
    }
}

/// Also if something fired into the neuron in the burst before, which would let its model run
#[test]
fn a_forced_fire_does_not_start_a_rest() {
    for gets_fired_into in [false, true] {
        let mut engine = engine();
        let source = add_legacy_area(&mut engine, 1.0, 0.0, false);
        let area = add_legacy_area(&mut engine, 1.0, 5.0, false);
        connect(&mut engine, source, area);
        if gets_fired_into {
            // Too little for the neurons behind it to fire
            engine.force_neurons_to_fire(source, &signals(&[(0, 0.25)])).unwrap();
        }
        burst(&mut engine, [source]);
        engine.force_neurons_to_fire(area, &signals(&[(1, FORCED)])).unwrap();
        assert_eq!(burst(&mut engine, [area]), [&[1]], "fired into: {gets_fired_into}");
        engine.add_neuron_input(area, &signals(&[(1, 1.0)])).unwrap();
        assert_eq!(burst(&mut engine, [area]), [&[1]], "fired into: {gets_fired_into}");
    }
}

#[test]
fn neither_excitability_nor_a_fire_limit_holds_a_forced_neuron_back() {
    let mut engine = engine();
    let never = add_area(&mut engine, LegacyArea { excitability: 0.0, ..PLAIN }.neurogenesis()).0;
    let limited = add_area(&mut engine, LegacyArea { most_fires: 2, ..PLAIN }.neurogenesis()).0;
    let input = signals(&[(3, 5.0)]);
    for expected in [[NOTHING, &[3]], [NOTHING, &[3]], [NOTHING, NOTHING]] {
        engine.add_neuron_input(never, &input).unwrap();
        engine.add_neuron_input(limited, &input).unwrap();
        assert_eq!(burst(&mut engine, [never, limited]), expected);
    }
    for _ in 0..4 {
        engine.force_neurons_to_fire(never, &signals(&[(3, FORCED)])).unwrap();
        engine.force_neurons_to_fire(limited, &signals(&[(3, FORCED)])).unwrap();
        assert_eq!(burst(&mut engine, [never, limited]), [&[3], &[3]]);
    }
}

/// Forced twice, a neuron sends the first potential. The charge it had is not added either
#[test]
fn a_neuron_forced_twice_before_a_burst_fires_once() {
    for (sent_at_least, received) in [(2.0, [0, 1, 2, 3].as_slice()), (2.5, NOTHING)] {
        let mut engine = engine();
        let area = LegacyArea {
            threshold: 10.0,
            keeps_charge: true,
            ..PLAIN
        };
        let areas = area_and_receiver(&mut engine, area, sent_at_least);
        engine.add_neuron_input(areas[0], &signals(&[(1, 5.0)])).unwrap();
        assert_eq!(burst(&mut engine, areas), [NOTHING, NOTHING], "it keeps this charge");
        engine.force_neurons_to_fire(areas[0], &signals(&[(1, 2.0), (1, 50.0)])).unwrap();
        engine.force_neurons_to_fire(areas[0], &signals(&[(1, 50.0)])).unwrap();
        assert_eq!(burst(&mut engine, areas), [&[1], NOTHING]);
        assert_eq!(burst(&mut engine, areas), [NOTHING, received]);
    }
}

#[test]
fn forcing_wrong_neurons_changes_nothing() {
    let mut engine = engine();
    let area = add_legacy_area(&mut engine, 1.0, 0.0, false);
    let unknown = EngineCorticalIndex::quant_from_usize_unchecked(7);
    assert_eq!(
        engine.force_neurons_to_fire(unknown, &signals(&[(0, FORCED)])),
        Err(NeuronIoError::UnknownArea)
    );
    assert_eq!(
        engine.force_neurons_to_fire(area, &signals(&[(0, FORCED), (NEURONS, FORCED)])),
        Err(NeuronIoError::UnknownNeuron)
    );
    assert_eq!(burst(&mut engine, [area]), [NOTHING]);
}

/// As when the brain is edited while it is paused. A fire is lost with its neuron, and never goes to another one
#[test]
fn forced_neurons_follow_their_area_through_edits() {
    let mut engine = engine();
    let removed = add_legacy_area(&mut engine, 1.0, 0.0, false);
    let resized = add_legacy_area(&mut engine, 1.0, 0.0, false);
    let behind = add_legacy_area(&mut engine, 1.0, 0.0, false);
    for area in [removed, resized, behind] {
        engine.force_neurons_to_fire(area, &signals(&[(1, FORCED)])).unwrap();
    }
    assert!(block_on_thread(engine.run_connectome_edit(ConnectomeReshapeStepCorticalAreaRemove { area: removed }.into())).is_ok());
    let step = ConnectomeReshapeStepCorticalAreaResize {
        area: resized,
        cortical_area_neurogenesis: legacy_neurogenesis(6, 1.0, 0.0, false),
    };
    assert!(block_on_thread(engine.run_connectome_edit(step.into())).is_ok());
    let added = add_legacy_area(&mut engine, 1.0, 0.0, false);
    assert_eq!(burst(&mut engine, [resized, behind, added]), [NOTHING, &[1], NOTHING]);
    assert_eq!(burst(&mut engine, [resized, behind, added]), [NOTHING, NOTHING, NOTHING]);
}

//endregion
