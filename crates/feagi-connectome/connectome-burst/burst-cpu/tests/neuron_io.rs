//! Input from outside reaches neurons like input through synapses, and the firing of watched areas comes back

use burst_basis::burst_engine::BurstEngine;
use burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepCorticalAreaRemove, ConnectomeReshapeStepCorticalAreaResize, ConnectomeReshapeStepResultantEnum, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use burst_basis::multi_engine::BurstEngineIndex;
use burst_basis::neuron_io::{BurstEngineNeuronIo, NeuronIoError, NeuronSignal};
use burst_basis::visualization::{AllocVisualizationTransmitter, BurstEngineVisualizationFull};
use burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::neuron_models::model_basis::NeuronModel;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use connectome_basis::neuron_models::neuron_models::NMEnum;
use connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
use connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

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
    let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
    let generator = NeurogenesisGeneratorUniformDefault {
        universal_properties: universal_properties(1.0),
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
            is_accumulating_charge: keeps_charge,
        },
        cortical_internal: Default::default(),
        cortical_variance: NMFeagiLegacyDataCorticalVariance {
            firing_threshold_increment_x: zero,
            firing_threshold_increment_y: zero,
            firing_threshold_increment_z: zero,
        },
        neuron_internal: NMFeagiLegacyDataNeuronInternal {
            refractory_countdown: Period::QUANT_ZERO,
        },
    };
    NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(generator)))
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
        CPURayonBurstEngineInitParameters { run_seed: 1, ..Default::default() },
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
        let step = ConnectomeReshapeStepCorticalAreaResize { area: resized, cortical_area_neurogenesis: legacy_neurogenesis(neurons, 1.0, 0.0, false), mappings: vec![] };
        assert!(block_on_thread(engine.run_connectome_edit(step.into())).is_ok());
        // Neurons of the new size take input, and the next one does not
        assert_eq!(engine.add_neuron_input(resized, &signals(&[(neurons, 5.0)])), Err(NeuronIoError::UnknownNeuron));
        engine.add_neuron_input(resized, &signals(&[(neurons - 1, 5.0)])).unwrap();
        engine.add_neuron_input(behind, &signals(&[(0, 5.0)])).unwrap();
        let [fired_resized, fired_behind] = burst(&mut engine, [resized, behind]);
        assert_eq!(fired_resized, vec![neurons - 1], "the last neuron of the area as it is now");
        assert_eq!(fired_behind, vec![0], "the area behind kept its own neurons");
        assert_eq!(burst(&mut engine, [resized, behind]), [NOTHING, NOTHING], "nothing else was set off");
    }
}
