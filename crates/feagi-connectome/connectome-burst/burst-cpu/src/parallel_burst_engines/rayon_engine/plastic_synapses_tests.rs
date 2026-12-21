//! Runs what the previous burst engine was made to fire on a whole new engine, and compares every weight and
//! trace after every burst. All recorded plays run side by side in one engine, each with axon bundles,
//! areas and modulators of its own. So anything that mixes up the data of two of them shows

#[path = "plastic_synapses_tests/recorded.rs"]
pub(super) mod recorded;

use super::connectome::{RayonSynapseElement, MIN_SYNAPSES_PER_TASK};
use super::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use burst_basis::burst_engine::BurstEngine;
use burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepResultantEnum, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use burst_basis::multi_engine::BurstEngineIndex;
use connectome_basis::modulation::{
    step_modulators, DriverCommand, DriverFiring, LevelsMut, MappingModulation, MappingModulationIndex, MemoryModulation, ModulatorIndex,
    ModulatorKind, ModulatorSettings, ModulatorState, ModulatorStrength, ModulatorTiming, NeuronModulation, Subscription,
};
use connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, EngineNeuronIndex};
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use connectome_basis::neuron_models::neuron_models::NMEnum;
use connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use connectome_basis::synapse_models::plasticity::{step_size, OneSidedFiring, PlasticityRuleSettings, PlasticityWindow, SynapseLearning};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::known_list::{
    ConnectivityRuleKnownListParameters, ConnectivityRuleMapperKnownList,
};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapper, ConnectivityRuleMapperEnum};
use connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    plastic_generator_parameters, PlasticityMode, SMV2VPlasticDataAxonBundleProperties, SMV2VPlasticQuantEnum,
};
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::storage::{
    VoxelToVoxelSynapseInternalStorage, VoxelToVoxelSynaptogenesisStorage, VoxelToVoxelSynaptogenesisStorageParameters,
};
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::{VoxelToVoxelSynaptogenesis, VoxelToVoxelSynaptogenesisStorageOrGenerator};
use connectome_basis::synapse_models::voxel_to_voxel::{EngineAxonBundleIndex, SynapseModelSynapseQuantIndex, SynapseV2VModelDefinition};
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

pub(super) type Fiq = FeagiIndexQuantizationLegacy;
pub(super) type Engine = CPURayonBurstEngine<Fiq, ()>;
pub(super) type Area = EngineCorticalIndex<u32>;

/// Fires are a letter per burst, `x` for a fire
pub struct Play {
    pub name: &'static str,
    pub window: u16,
    pub step_up: u8,
    pub step_down: u8,
    pub learning_rate: f32,
    pub trace_decay_bursts: u32,
    pub max_weight: Option<f32>,
    pub ignores_one_sided_firing: bool,
    pub is_associative: bool,
    pub needs_reward: bool,
    /// Taken in turn by the synapses, source by source
    pub start_weights: &'static [f32],
    pub sources: &'static [&'static str],
    pub destinations: &'static [&'static str],
    pub reward_drivers: &'static [&'static str],
    pub learning_rate_drivers: &'static [&'static str],
    pub reward_percents: &'static [f32],
    pub learning_rate_percents: &'static [f32],
    pub frozen: &'static str,
    /// Of all weights and traces after each burst
    pub digests: &'static [u64],
}

fn happens(line: &str, burst: usize) -> bool {
    line.as_bytes()[burst] == b'x'
}

/// FNV-1a over the bits of every weight and trace, synapse after synapse, as in the recording
fn digest(synapses: &[SynapseLearning<f32>]) -> u64 {
    synapses
        .iter()
        .flat_map(|synapse| {
            let (weight, trace) = (synapse.weight.to_bits().to_le_bytes(), synapse.trace.to_bits().to_le_bytes());
            weight.into_iter().chain(trace)
        })
        .fold(0xcbf2_9ce4_8422_2325, |digest, byte| {
            (digest ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
        })
}

/// The constant and the two multipliers that give both steps of a recorded play: the constant is the greatest
/// common divisor of the steps, or 1 if both are 0
fn numbers_of_steps(step_up: u8, step_down: u8) -> (i64, i8, i8) {
    fn gcd(a: u8, b: u8) -> u8 {
        if b == 0 { a } else { gcd(b, a % b) }
    }
    let constant = gcd(step_up, step_down).max(1);
    let ltp_multiplier = i8::try_from(step_up / constant).expect("the multiplier fits");
    let ltd_multiplier = i8::try_from(step_down / constant).expect("the multiplier fits");
    assert_eq!(step_size(i64::from(constant), ltp_multiplier), step_up);
    assert_eq!(step_size(i64::from(constant), ltd_multiplier), step_down);
    (i64::from(constant), ltp_multiplier, ltd_multiplier)
}

impl Play {
    pub(super) fn properties(&self) -> SMV2VPlasticDataAxonBundleProperties {
        let (constant, ltp_multiplier, ltd_multiplier) = numbers_of_steps(self.step_up, self.step_down);
        SMV2VPlasticDataAxonBundleProperties {
            start_weight: 1.0,
            is_inhibitory: false,
            mode: if self.needs_reward {
                PlasticityMode::RewardGated
            } else {
                PlasticityMode::CoFiring
            },
            rule: PlasticityRuleSettings {
                window: PlasticityWindow::new(self.window).unwrap(),
                constant,
                ltp_multiplier,
                ltd_multiplier,
                learning_rate: self.learning_rate,
                trace_decay_bursts: self.trace_decay_bursts,
                max_weight: self.max_weight,
                one_sided_firing: if self.ignores_one_sided_firing {
                    OneSidedFiring::IsIgnored
                } else {
                    OneSidedFiring::Weakens
                },
                is_associative: self.is_associative,
            },
        }
    }

    /// The modulators of the mapping in their order, and the fires of their drivers
    fn modulators(&self) -> Vec<(ModulatorSettings, &'static str)> {
        let of_kind = |kind, percents: &'static [f32], drivers: &'static [&'static str]| {
            percents.iter().zip(drivers).map(move |(percent, driver)| {
                let settings = ModulatorSettings::new(kind, *percent, ModulatorStrength::Fixed, ModulatorTiming::FollowsDriver, None);
                (settings.unwrap(), *driver)
            })
        };
        of_kind(ModulatorKind::Reward, self.reward_percents, self.reward_drivers)
            .chain(of_kind(
                ModulatorKind::LearningRate,
                self.learning_rate_percents,
                self.learning_rate_drivers,
            ))
            .collect()
    }
}

//region Engine

pub(super) fn new_engine() -> Engine {
    new_engine_with(CPURayonBurstEngineInitParameters::default())
}

pub(super) fn new_engine_with(parameters: CPURayonBurstEngineInitParameters) -> Engine {
    block_on_thread(<Engine as BurstEngine<Fiq, ()>>::init_burst_engine(
        parameters,
        BurstEngineIndex(0),
        (),
    ))
    .unwrap()
}

pub(super) fn layout(neurons: usize) -> NeuronLayoutVoxel<Fiq> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([
        neurons, 1, 1, 1,
    ]))
}

/// Neurons that never fire on their own, and keep whatever potential they are sent
pub(super) fn add_area(engine: &mut Engine, neurons: usize, psp: f32) -> Area {
    add_area_with(engine, neurons, psp, |_| {})
}

/// As [`add_area`], with other properties where `change` sets them
pub(super) fn add_area_with(
    engine: &mut Engine,
    neurons: usize,
    psp: f32,
    change: impl FnOnce(&mut NMFeagiLegacyDataCorticalProperties<NMFeagiLegacyQuantStandard32Bit>),
) -> Area {
    let add = ConnectomeReshapeStepCorticalAreaAdd { cortical_area_neurogenesis: area_neurogenesis_with(neurons, psp, change) };
    add_cortical_area(engine, add)
}

/// What [`add_area_with`] adds, for a resize to give too
pub(super) fn area_neurogenesis_with(
    neurons: usize,
    psp: f32,
    change: impl FnOnce(&mut NMFeagiLegacyDataCorticalProperties<NMFeagiLegacyQuantStandard32Bit>),
) -> NMEnum<connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag<Fiq>> {
    let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
    let mut cortical_properties = NMFeagiLegacyDataCorticalProperties {
        refractory_period: Period::QUANT_ZERO,
        firing_threshold: CorticalAreaNeuronPotential::new(f32::MAX),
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
    };
    change(&mut cortical_properties);
    let generator = NeurogenesisGeneratorUniformDefault {
        universal_properties: NeuronModelUniversalCorticalProperties {
            cortical_level_psp: CorticalAreaNeuronPotential::new(psp),
            is_psp_uniform: true,
            is_psp_using_neuron_potential: false,
        },
        neuron_layout: layout(neurons),
        cortical_properties,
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
    NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(
        generator,
    )))
}

pub(super) fn add_cortical_area(engine: &mut Engine, add: ConnectomeReshapeStepCorticalAreaAdd<Fiq>) -> Area {
    match block_on_thread(engine.run_connectome_edit(add.into())).unwrap() {
        ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaAdd(added)) => added.new_cortical_index,
        _ => panic!("the engine answered with something else"),
    }
}

pub(super) fn all_to_all(sources: usize, destinations: usize) -> ConnectivityRuleMapperEnum<Fiq> {
    ConnectivityRuleMapperAllToAll::init_generator(layout(sources), layout(destinations), ())
        .unwrap()
        .into_enum()
}

pub(super) fn add_mapping(engine: &mut Engine, add: ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd<Fiq>) -> EngineAxonBundleIndex<u32> {
    match block_on_thread(engine.run_connectome_edit(add.into())).unwrap() {
        ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::VoxelToVoxelMappingEntryAdd(added)) => {
            added.mapping_axon_index
        }
        _ => panic!("the engine answered with something else"),
    }
}

/// From all neurons to all. `weights` by source, then destination
pub(super) fn add_plastic_mapping(
    engine: &mut Engine,
    source: (Area, usize),
    destination: (Area, usize),
    properties: SMV2VPlasticDataAxonBundleProperties,
    weights: impl Fn(usize) -> f32,
) -> PlasticMapping {
    add_plastic_mapping_by(
        engine,
        source.0,
        destination,
        all_to_all(source.1, destination.1),
        properties,
        SynapticDelay::SHORTEST,
        weights,
    )
}

pub(super) fn add_plastic_mapping_by(
    engine: &mut Engine,
    source_index: Area,
    (destination_index, destinations): (Area, usize),
    mapper: ConnectivityRuleMapperEnum<Fiq>,
    properties: SMV2VPlasticDataAxonBundleProperties,
    delay: SynapticDelay,
    weights: impl Fn(usize) -> f32,
) -> PlasticMapping {
    let (synaptogenesis, place_of_synapse) = plastic_mapping_data(destinations, mapper, properties, weights);
    let axon_bundle = add_mapping(
        engine,
        ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
            source_index,
            destination_index,
            synaptogenesis,
            delay,
        },
    );
    PlasticMapping {
        axon_bundle,
        place_of_synapse,
    }
}

/// The synapses of a learning mapping and where each is by source, then destination
pub(super) fn plastic_mapping_data(
    destinations: usize,
    mapper: ConnectivityRuleMapperEnum<Fiq>,
    properties: SMV2VPlasticDataAxonBundleProperties,
    weights: impl Fn(usize) -> f32,
) -> (
    connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData<
        connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<Fiq>,
    >,
    Vec<usize>,
) {
    let mut place_of_synapse = vec![];
    mapper.for_each_synapse(|synapse| {
        place_of_synapse.push(synapse.source_neuron_index.quant_to_usize() * destinations + synapse.destination_neuron_index.quant_to_usize());
    });
    let parameters = plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(properties).unwrap();
    let storage = VoxelToVoxelSynaptogenesisStorage::new(
        mapper,
        VoxelToVoxelSynaptogenesisStorageParameters {
            synapse_internal_data: VoxelToVoxelSynapseInternalStorage(
                place_of_synapse.iter().map(|place| SynapseLearning::new(weights(*place))).collect(),
            ),
            axon_bundle_properties: parameters.axon_bundle_properties,
            axon_bundle_internal: parameters.axon_bundle_internal,
            axon_bundle_scratch: parameters.axon_bundle_scratch,
            axon_bundle_variance: parameters.axon_bundle_variance,
        },
    );
    let synaptogenesis = SMV2VPlasticQuantEnum::Float32(VoxelToVoxelSynaptogenesisStorageOrGenerator::Storage(storage)).into();
    (synaptogenesis, place_of_synapse)
}

pub(super) struct PlasticMapping {
    pub(super) axon_bundle: EngineAxonBundleIndex<u32>,
    /// By the order of the rule, where a synapse goes in an order by source, then destination
    pub(super) place_of_synapse: Vec<usize>,
}

impl PlasticMapping {
    /// By source, then destination
    pub(super) fn synapses(&self, engine: &Engine) -> Vec<SynapseLearning<f32>> {
        let data = &engine.rayon_data;
        let start = data
            .table_axon_bundle
            .axon_bundle_lookups
            .get(self.axon_bundle)
            .unwrap()
            .model_synapse_quant_start
            .quant_to_usize();
        let mut synapses = vec![SynapseLearning::new(f32::NAN); self.place_of_synapse.len()];
        for (number, place) in self.place_of_synapse.iter().enumerate() {
            let index = SynapseModelSynapseQuantIndex::quant_from_usize_unchecked(start + number);
            synapses[*place] = data.synapse_model_data.voxel_plastic_float_32.get(index).unwrap().internal;
        }
        synapses
    }

    fn set_frozen(&self, engine: &mut Engine, is_frozen: bool) {
        let data = &mut engine.rayon_data;
        let index = data
            .table_axon_bundle
            .axon_bundle_lookups
            .get(self.axon_bundle)
            .unwrap()
            .model_axon_bundle_quant_start;
        data.axon_bundle_model_data
            .voxel_plastic_float_32
            .get_mut(index)
            .unwrap()
            .internal
            .is_frozen = is_frozen;
    }
}

/// Makes a neuron fire in the next burst
pub(super) fn fire(engine: &mut Engine, area: &Area, neuron: usize) {
    let data = &mut engine.rayon_data;
    let start = data
        .table_cortical
        .cortical_lookups
        .get(*area)
        .unwrap()
        .engine_neuron_start
        .quant_to_usize();
    let flags = data
        .phase_2_neuron_dynamics
        .neuron_flags
        .get_mut(EngineNeuronIndex::quant_from_usize_unchecked(start + neuron));
    flags.unwrap().set_scratch_is_forced_to_fire(true);
}

pub(super) fn run_burst(engine: &mut Engine) {
    block_on_thread(engine.run_burst(false));
}

//endregion

/// Digests of every play after every burst. `idle_bursts` run before, in which nothing fires
fn run_all_plays() -> Vec<Vec<u64>> {
    let mut engine = new_engine();
    // So that nothing of the plays starts at 0
    let spare = (add_area(&mut engine, 5, 1.0), add_area(&mut engine, 70, 1.0));
    let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(all_to_all(5, 70)).into_storage_or_generator_enum();
    let fixed = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
        source_index: spare.0,
        destination_index: spare.1,
        synaptogenesis: SMV2VMultiplierQuantEnum::Float32(synaptogenesis).into(),
        delay: SynapticDelay::SHORTEST,
    };
    add_mapping(&mut engine, fixed);

    let mut mappings = vec![];
    let mut modulators = vec![];
    let mut subscriptions = vec![];
    for (number, play) in recorded::PLAYS.iter().enumerate() {
        // Sending 0, so that the synapses themselves make nothing fire, as in the recording
        let destination = add_area(&mut engine, play.destinations.len(), 0.0);
        let source = add_area(&mut engine, play.sources.len(), 0.0);
        let ends = ((source, play.sources.len()), (destination, play.destinations.len()));
        let weights = |place: usize| play.start_weights[place % play.start_weights.len()];
        let mapping = add_plastic_mapping(&mut engine, ends.0, ends.1, play.properties(), weights);

        let list = number as u32 + 1;
        engine
            .rayon_data
            .table_axon_bundle
            .axon_bundle_lookups
            .get_mut(mapping.axon_bundle)
            .unwrap()
            .modulation = MappingModulationIndex::new(list);
        for modulator in play.modulators() {
            subscriptions.push(Subscription {
                list,
                modulator: ModulatorIndex::new(modulators.len() as u32),
            });
            modulators.push(modulator);
        }
        mappings.push((play, source, destination, mapping));
    }

    let settings: Vec<ModulatorSettings> = modulators.iter().map(|(settings, _)| *settings).collect();
    let mut states = vec![ModulatorState::IDLE; settings.len()];
    let mut commands = vec![DriverCommand::Free; settings.len()];
    let mut step = |fired: &dyn Fn(&str) -> bool| {
        let firing: Vec<DriverFiring> = modulators
            .iter()
            .map(|(_, driver)| DriverFiring {
                fired: fired(driver),
                potential: 1.0,
            })
            .collect();
        let mut levels = vec![MappingModulation::NONE; recorded::PLAYS.len() + 1];
        let (mut of_neurons, mut of_memory) = ([NeuronModulation::NONE], [MemoryModulation::NONE]);
        let tables = LevelsMut::new(&mut levels, &mut of_neurons, &mut of_memory);
        step_modulators(&settings, &mut states, &firing, &subscriptions, tables, &mut commands);
        levels
    };

    let bursts = recorded::PLAYS[0].digests.len();
    let mut digests = vec![vec![]; recorded::PLAYS.len()];
    engine.rayon_data.modulation.set_mapping_levels(step(&|_| false));
    for burst in 0..bursts {
        for (play, source, destination, mapping) in &mappings {
            for (area, lines) in [(source, play.sources), (destination, play.destinations)] {
                (0..lines.len())
                    .filter(|neuron| happens(lines[*neuron], burst))
                    .for_each(|neuron| fire(&mut engine, area, neuron));
            }
            mapping.set_frozen(&mut engine, happens(play.frozen, burst));
        }
        run_burst(&mut engine);
        for ((_, _, _, mapping), digests) in mappings.iter().zip(&mut digests) {
            digests.push(digest(&mapping.synapses(&engine)));
        }
        // What fires in a burst counts from the next one on
        engine.rayon_data.modulation.set_mapping_levels(step(&|driver| happens(driver, burst)));
    }
    digests
}

#[test]
fn synapses_learn_what_they_did_in_the_previous_engine_on_any_number_of_threads() {
    assert!(recorded::PLAYS.len() >= 16);
    for threads in [1, 2, 8] {
        let digests = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(run_all_plays);
        for (play, digests) in recorded::PLAYS.iter().zip(digests) {
            let first_difference = digests.iter().zip(play.digests).position(|(new, old)| new != old);
            assert_eq!(first_difference, None, "{}, {threads} threads: differs from this burst on", play.name);
            assert_eq!(digests.len(), play.digests.len());
        }
    }
}

/// A neuron that fires in every burst sends to three that never do
#[test]
fn a_synapse_sends_with_its_weight_from_before_this_burst_and_never_turns_around() {
    for is_inhibitory in [false, true] {
        let mut engine = new_engine();
        let source = add_area(&mut engine, 1, 2.0);
        let destination = add_area(&mut engine, 3, 1.0);
        let properties = SMV2VPlasticDataAxonBundleProperties {
            start_weight: 0.0,
            is_inhibitory,
            mode: PlasticityMode::CoFiring,
            rule: PlasticityRuleSettings {
                window: PlasticityWindow::new(1).unwrap(),
                constant: 1,
                ltp_multiplier: 1,
                ltd_multiplier: 1,
                learning_rate: 1.0,
                trace_decay_bursts: 0,
                max_weight: None,
                one_sided_firing: OneSidedFiring::Weakens,
                is_associative: false,
            },
        };
        let mapping = add_plastic_mapping(&mut engine, (source, 1), (destination, 3), properties, |place| [3.0, 1.0, 0.0][place]);
        // Keeps the sum of all inputs above 0, as neurons that accumulate charge ignore any below
        let raises = 16.0;
        let raising_source = add_area(&mut engine, 1, raises);
        let synaptogenesis =
            SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(all_to_all(1, 3)).into_storage_or_generator_enum();
        let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
            source_index: raising_source,
            destination_index: destination,
            synaptogenesis: SMV2VMultiplierQuantEnum::Float32(synaptogenesis).into(),
            delay: SynapticDelay::SHORTEST,
        };
        add_mapping(&mut engine, add);
        let sign = if is_inhibitory { -1.0 } else { 1.0 };
        // Firing alone takes 1 off a weight in each burst, after it sent
        for (burst, (weights, sent)) in [
            ([2.0, 0.0, 0.0], [6.0, 2.0, 0.0]),
            ([1.0, 0.0, 0.0], [10.0, 2.0, 0.0]),
            ([0.0, 0.0, 0.0], [12.0, 2.0, 0.0]),
            ([0.0, 0.0, 0.0], [12.0, 2.0, 0.0]),
        ]
        .into_iter()
        .enumerate()
        {
            fire(&mut engine, &source, 0);
            fire(&mut engine, &raising_source, 0);
            run_burst(&mut engine);
            let learned: Vec<f32> = mapping.synapses(&engine).iter().map(|synapse| synapse.weight).collect();
            assert_eq!(learned, weights, "weights after burst {burst}");
            let start = engine
                .rayon_data
                .table_cortical
                .cortical_lookups
                .get(destination)
                .unwrap()
                .model_neuron_quant_start
                .quant_to_usize();
            let potentials = engine.rayon_data.neuron_potentials.feagi_legacy_32_bit.store();
            let kept: Vec<f32> = potentials[start..start + 3].iter().map(|potential| potential.deref()).collect();
            let raised = raises * (burst + 1) as f32;
            assert_eq!(kept, sent.map(|sent| raised + sent * sign), "what arrived by burst {burst}");
        }
    }
}

/// The burst index of the engine and that of the neuron history start over at different times here, and both
/// do so while the mapping learns
#[test]
fn learning_does_not_notice_that_burst_indexes_start_over() {
    let run = |idle_bursts: usize| {
        let mut engine = new_engine();
        let (source, destination) = (add_area(&mut engine, 2, 0.0), add_area(&mut engine, 2, 0.0));
        let play = &recorded::PLAYS[0];
        let mapping = add_plastic_mapping(
            &mut engine,
            (source, 2),
            (destination, 2),
            {
                let mut properties = play.properties();
                properties.mode = PlasticityMode::CoFiring;
                properties
            },
            |_| 5.0,
        );
        (0..idle_bursts).for_each(|_| run_burst(&mut engine));
        (0..play.digests.len())
            .map(|burst| {
                for neuron in 0..2 {
                    if happens(play.sources[neuron], burst) {
                        fire(&mut engine, &source, neuron);
                    }
                    if happens(play.destinations[neuron], burst) {
                        fire(&mut engine, &destination, neuron);
                    }
                }
                run_burst(&mut engine);
                mapping.synapses(&engine)
            })
            .collect::<Vec<_>>()
    };
    let expected = run(100);
    assert!(expected.windows(2).filter(|bursts| bursts[0] != bursts[1]).count() > 50);
    assert_eq!(run(32_700), expected);
}

/// One neuron sends to this many of the first neurons of an area that is larger
const SIZES: [usize; 12] = [
    1,
    MIN_SYNAPSES_PER_TASK,
    0,
    MIN_SYNAPSES_PER_TASK - 1,
    7 * MIN_SYNAPSES_PER_TASK + 3,
    0,
    MIN_SYNAPSES_PER_TASK + 1,
    2,
    2 * MIN_SYNAPSES_PER_TASK,
    0,
    5 * MIN_SYNAPSES_PER_TASK,
    3,
];

/// Axon bundles next to each other, of sizes around those at which their synapses are split up between
/// threads. Every other one learns. If a range was off by one anywhere, a synapse would run twice, as one of
/// another model, or not at all
#[test]
fn axon_bundles_of_any_size_run_each_of_their_synapses_once() {
    let weight = |bundle: usize, neuron: usize| 1.0 + bundle as f32 + (neuron % 97) as f32 / 4.0;
    let run = || {
        let mut engine = new_engine();
        let source = add_area(&mut engine, 1, 2.0);
        let mut ends = vec![];
        for (bundle, size) in SIZES.into_iter().enumerate() {
            let destination = add_area(&mut engine, size + 2, 1.0);
            let pairs = (0..size).map(|neuron| {
                (
                    CorticalAreaNeuronLocalIndex::QUANT_ZERO,
                    CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron),
                )
            });
            let mapper =
                ConnectivityRuleMapperKnownList::init_generator(layout(1), layout(size + 2), ConnectivityRuleKnownListParameters(pairs.collect()));
            let mapper = mapper.unwrap().into_enum();
            let mapping = if bundle % 2 == 0 {
                let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper).into_storage_or_generator_enum();
                let synaptogenesis = SMV2VMultiplierQuantEnum::Float32(synaptogenesis).into();
                let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
                    source_index: source,
                    destination_index: destination,
                    synaptogenesis,
                    delay: SynapticDelay::SHORTEST,
                };
                add_mapping(&mut engine, add);
                None
            } else {
                // Weakens by 1 in every burst in which the source fires alone
                let mut properties = recorded::PLAYS[0].properties();
                properties.mode = PlasticityMode::CoFiring;
                properties.rule = PlasticityRuleSettings {
                    window: PlasticityWindow::SHORTEST,
                    learning_rate: 1.0,
                    trace_decay_bursts: 0,
                    max_weight: None,
                    ..properties.rule
                };
                Some(add_plastic_mapping_by(
                    &mut engine,
                    source,
                    (destination, size + 2),
                    mapper,
                    properties,
                    SynapticDelay::SHORTEST,
                    |neuron| weight(bundle, neuron),
                ))
            };
            ends.push((destination, mapping));
        }

        // Nothing is sent in the second burst, so whatever still arrives is a slot that wasn't cleared
        for fires in [true, false, true] {
            if fires {
                fire(&mut engine, &source, 0);
            }
            run_burst(&mut engine);
        }
        ends.iter()
            .zip(SIZES)
            .map(|((destination, mapping), size)| {
                let start = engine
                    .rayon_data
                    .table_cortical
                    .cortical_lookups
                    .get(*destination)
                    .unwrap()
                    .model_neuron_quant_start
                    .quant_to_usize();
                let potentials = &engine.rayon_data.neuron_potentials.feagi_legacy_32_bit.store()[start..start + size + 2];
                let learned = mapping.as_ref().map(|mapping| {
                    mapping.synapses(&engine)[..size]
                        .iter()
                        .map(|synapse| synapse.weight)
                        .collect::<Vec<f32>>()
                });
                (potentials.iter().map(|potential| potential.deref()).collect::<Vec<f32>>(), learned)
            })
            .collect::<Vec<_>>()
    };

    for threads in [1, 8] {
        let found = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap().install(run);
        for (bundle, (size, (arrived, learned))) in SIZES.into_iter().zip(found).enumerate() {
            for (neuron, arrived) in arrived.into_iter().enumerate() {
                // A potential of 2, sent twice
                let expected = match (neuron < size, bundle % 2 == 0) {
                    (false, _) => 0.0,
                    (true, true) => 4.0,
                    (true, false) => 2.0 * weight(bundle, neuron) + 2.0 * (weight(bundle, neuron) - 1.0),
                };
                assert_eq!(arrived, expected, "neuron {neuron} of axon bundle {bundle}, {threads} threads");
            }
            let expected = (bundle % 2 == 1).then(|| (0..size).map(|neuron| weight(bundle, neuron) - 2.0).collect::<Vec<f32>>());
            assert_eq!(learned, expected, "weights of axon bundle {bundle}, {threads} threads");
        }
    }
}

/// The sizes in the design. Fixed synapses must not pay for those that learn
#[test]
fn synapses_take_the_bytes_they_are_meant_to() {
    use super::connectome::RayonDataSynapseModelElement;
    let slot = size_of::<CorticalAreaNeuronPotential<f32>>();
    let of_every_synapse = size_of::<RayonSynapseElement<Fiq>>() + slot;
    assert_eq!(
        of_every_synapse + size_of::<RayonDataSynapseModelElement<SMV2VMultiplierFloat32Definition>>(),
        16
    );
    let only_of_learning = size_of::<RayonDataSynapseModelElement<SMV2VPlasticFloat32Definition>>() + size_of::<EngineNeuronIndex<u32>>();
    assert_eq!(of_every_synapse + only_of_learning, 28);

    let mut engine = new_engine();
    let (source, destination) = (add_area(&mut engine, 5, 1.0), add_area(&mut engine, 7, 1.0));
    let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(all_to_all(5, 7)).into_storage_or_generator_enum();
    let synaptogenesis = SMV2VMultiplierQuantEnum::Float32(synaptogenesis).into();
    add_mapping(
        &mut engine,
        ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
            source_index: source,
            destination_index: destination,
            synaptogenesis,
            delay: SynapticDelay::SHORTEST,
        },
    );
    run_burst(&mut engine);
    let data = &engine.rayon_data;
    assert!(data.phase_4_axon_bundle_dynamics.axon_bundle_indexes_dynamics.is_empty());
    assert!(data.synapse_model_data.voxel_plastic_float_32_destination_neurons.is_empty());
    assert!((0..data.table_cortical.cortical_lookups.len()).all(|area| !data.firing.has_spike_trains(&EngineCorticalIndex::new(area as u32))));
}
