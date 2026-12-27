//! Neurons that only have a chance to fire, in a whole engine: the same run seed has to give the same fires,
//! however the work is split up and whatever happened before

use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::neuron_models::model_basis::NeuronModel;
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
use crate::burst_basis::burst_engine::BurstEngine;
use crate::burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use crate::burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepResultantEnum, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use crate::burst_basis::multi_engine::BurstEngineIndex;
use crate::burst_basis::visualization::{AllocVisualizationReceiver, AllocVisualizationTransmitter, BurstEngineVisualizationFull};
use crate::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;


type Fiq = FeagiIndexQuantizationStandard;
type Visualization = BurstEngineVisualizationFull<Fiq, AllocVisualizationTransmitter<Fiq>>;
type Engine = CPURayonBurstEngine<Fiq, Visualization>;

/// Enough for threads to split an area up
const NEURONS: usize = 4_000;
const EXCITABILITY: f32 = 0.5;

/// An engine with a power neuron that reaches every neuron of every other area in each burst, so that
/// nothing but chance decides if those fire
struct Circuit {
    engine: Engine,
    receiver: AllocVisualizationReceiver<Fiq>,
    power: EngineCorticalIndex<u16>,
    /// The byte the visualization of each area starts at
    areas: Vec<usize>,
    neurons: usize,
}

impl Circuit {
    /// Runs `idle_bursts` before there is any area, then adds `areas` of them
    fn new(run_seed: u64, idle_bursts: usize, neurons: usize, areas: usize) -> Self {
        Self::in_engine(0, run_seed, idle_bursts, neurons, areas)
    }

    fn in_engine(engine_index: u8, run_seed: u64, idle_bursts: usize, neurons: usize, areas: usize) -> Self {
        let (transmitter, receiver) = FeagiChannelAllocBuilder::create_channels(2);
        let parameters = CPURayonBurstEngineInitParameters { run_seed, ..Default::default() };
        let mut engine = block_on_thread(<Engine as BurstEngine<Fiq, Visualization>>::init_burst_engine(parameters, BurstEngineIndex(engine_index), transmitter)).unwrap();
        for _ in 0..idle_bursts {
            block_on_thread(engine.run_burst(false));
        }
        let generator = NeurogenesisGeneratorUniformDefault {
            universal_properties: universal_properties(),
            neuron_layout: layout(1),
            cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
            cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
            cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
            neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
        };
        let (power, _) = add_area(&mut engine, NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(NeurogenesisStorageOrGenerator::Generator(generator))));
        let mut circuit = Self { engine, receiver, power, areas: Vec::new(), neurons };
        for _ in 0..areas {
            circuit.add_excitable();
        }
        circuit
    }

    /// Adds an area whose neurons fire with a chance of [`EXCITABILITY`] for any input
    fn add_excitable(&mut self) {
        let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
        let generator = NeurogenesisGeneratorUniformDefault {
            universal_properties: universal_properties(),
            neuron_layout: layout(self.neurons),
            cortical_properties: NMFeagiLegacyDataCorticalProperties {
                refractory_period: Period::QUANT_ZERO,
                firing_threshold: CorticalAreaNeuronPotential::QUANT_ONE,
                leak_coefficient: zero,
                leak_variability: zero,
                postsynaptic_current: zero,
                postsynaptic_current_max: zero,
                degeneration: zero,
                firing_threshold_limit: zero,
                excitability: CorticalAreaNeuronPotential::new(EXCITABILITY),
                consecutive_fire_count_max: 0,
                snooze_period: Period::QUANT_ZERO,
                is_accumulating_charge: false,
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
        let (index, first_byte) = add_area(
            &mut self.engine,
            NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(generator))),
        );
        let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout(1), layout(self.neurons), ()).unwrap().into_enum();
        let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper).into_storage_or_generator_enum();
        let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
            source_index: self.power,
            destination_index: index,
            synaptogenesis: SMV2VMultiplierQuantEnum::Float32(synaptogenesis).into(),
            delay: SynapticDelay::SHORTEST,
        };
        assert!(block_on_thread(self.engine.run_connectome_edit(add.into())).is_ok());
        self.areas.push(first_byte);
    }

    /// Which neurons fire in each of the next bursts, for each area
    fn fires(&mut self, bursts: usize) -> Vec<Vec<Vec<bool>>> {
        let mut fires: Vec<Vec<Vec<bool>>> = vec![Vec::new(); self.areas.len()];
        for _ in 0..bursts {
            block_on_thread(self.engine.run_burst(true));
            let data = self.receiver.try_recv().unwrap();
            let bytes = data.bit_data.store();
            for (first_byte, fires) in self.areas.iter().zip(&mut fires) {
                fires.push((0..self.neurons).map(|neuron| bytes[first_byte + neuron / 8] >> (neuron % 8) & 1 == 1).collect());
            }
        }
        fires
    }
}

fn universal_properties<NM: NeuronModel<MembranePotentialQuant = f32>>() -> NeuronModelUniversalCorticalProperties<NM> {
    NeuronModelUniversalCorticalProperties {
        cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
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

/// How many of the neurons and bursts are the same in both, from 0 to 1
fn alike(left: &[Vec<bool>], right: &[Vec<bool>]) -> f64 {
    let pairs = || left.iter().flatten().zip(right.iter().flatten());
    pairs().filter(|(left, right)| left == right).count() as f64 / pairs().count() as f64
}

#[test]
fn fires_do_not_depend_on_the_number_of_threads() {
    let of_threads = |threads| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
        pool.install(|| Circuit::new(1, 0, NEURONS, 2).fires(20))
    };
    let single = of_threads(1);
    assert!(single[0][1..].iter().flatten().any(|fired| *fired), "nothing fires, so this compares nothing");
    for threads in [2, 8] {
        assert!(single == of_threads(threads), "{threads} threads give other fires than one");
    }
}

#[test]
fn fires_do_not_depend_on_bursts_before_there_were_any_areas() {
    assert!(Circuit::new(1, 0, NEURONS, 3).fires(10) == Circuit::new(1, 7, NEURONS, 3).fires(10));
}

#[test]
fn an_area_added_later_fires_as_if_it_had_always_been_there() {
    let expected = Circuit::new(1, 0, NEURONS, 2).fires(20);
    let mut circuit = Circuit::new(1, 0, NEURONS, 1);
    circuit.fires(8);
    circuit.add_excitable();
    let fires = circuit.fires(12);
    // It gets its first input a burst after being added
    assert!(fires[1][1..] == expected[1][9..]);
    assert!(fires[0][..] == expected[0][8..], "adding an area changed the fires of another");
}

#[test]
fn neurons_fire_as_often_as_they_should_and_nothing_fires_together() {
    let fires = Circuit::new(1, 0, NEURONS, 2).fires(51);
    // The first burst still has no input
    let [a, b] = [&fires[0][1..], &fires[1][1..]];
    // Over 4 standard deviations of what independent chances would give, for 200,000 of them
    const MARGIN: f64 = 0.005;
    for area in [a, b] {
        let rate = area.iter().flatten().filter(|fired| **fired).count() as f64 / area.iter().flatten().count() as f64;
        assert!((rate - f64::from(EXCITABILITY)).abs() < MARGIN, "{rate}");
    }
    let are_independent = |what: &str, left: &[Vec<bool>], right: &[Vec<bool>]| {
        let alike = alike(left, right);
        assert!((alike - 0.5).abs() < MARGIN, "{what}: {alike}");
    };
    are_independent("areas", a, b);
    are_independent("bursts", &a[1..], &a[..49]);
    let neighbours = |from: usize| a.iter().map(|burst| burst[from..from + NEURONS - 1].to_vec()).collect::<Vec<_>>();
    are_independent("neurons", &neighbours(0), &neighbours(1));
    are_independent("seeds", a, &Circuit::new(2, 0, NEURONS, 1).fires(51)[0][1..]);
    // Both number their neurons from 0
    are_independent("engines", a, &Circuit::in_engine(1, 1, 0, NEURONS, 1).fires(51)[0][1..]);
}

/// Chance must not come round with a count of two bytes
#[test]
fn fires_do_not_come_round_after_32_769_bursts() {
    const ROUND: usize = 32_769;
    const COMPARED: usize = 500;
    let mut circuit = Circuit::new(1, 0, 100, 1);
    let first = circuit.fires(1 + COMPARED);
    for _ in 0..ROUND - 1 - COMPARED {
        block_on_thread(circuit.engine.run_burst(false));
    }
    let later = circuit.fires(1 + COMPARED);
    let same = alike(&first[0][1..], &later[0][1..]);
    assert!((same - 0.5).abs() < 0.01, "{same} of the fires are the same a round later");
}
