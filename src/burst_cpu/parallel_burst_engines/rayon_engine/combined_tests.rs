//! Tests of where two features of the one engine meet; each feature has tests of its own elsewhere.

use super::plastic_synapses_tests::{
    burst_index_before_end,
    add_area, add_area_with, add_cortical_area, add_mapping, add_plastic_mapping, all_to_all, fire, layout, new_engine, run_burst, Area, Engine, Fiq,
};
use crate::burst_basis::burst_engine::BurstEngine;
use crate::burst_basis::connectome_editing::{ConnectomeEditEnum, ConnectomeEditQueryMetrics, ConnectomeEditResultantEnum, ConnectomeEditTimeBudget};
use crate::burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepMemoryInputAdd, ConnectomeReshapeStepMemoryReplayAdd,
    ConnectomeReshapeStepModulationReplace, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd, ModulatorPlacement,
};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::wrapped as memory_wrapped;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::{
    LeakHomeostatSettings, LeakRule, LeakSetPoint, LeakTarget, SilentNeurons,
};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use super::leak_regulation_tests::{leak_edit, neuron_state};
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy::leak_regulation::{homeostat_burst, leak_charge, leak_homeostat, new_leak_state, step_leak_homeostat};
use crate::connectome_basis::modulation::{
    ModulatorIndex, ModulatorKind, ModulatorListIndex, ModulatorSettings, ModulatorStrength, ModulatorTiming,
};
use crate::burst_cpu::modulator_dynamics::ModulatedStrength;
use crate::connectome_basis::neuron_layout::linear::NeuronLayoutLinear;
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineNeuronIndex;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::{
    NMFeagiLegacyMemoryDataCorticalInternal, NMFeagiLegacyMemoryDataCorticalProperties, NMFeagiLegacyMemoryDataCorticalVariance,
    NMFeagiLegacyMemoryDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::connectome_basis::synapse_models::plasticity::{OneSidedFiring, PlasticityRuleSettings, PlasticityWindow};
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{PlasticityMode, SMV2VPlasticDataAxonBundleProperties};
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::connectome_basis::synapse_models::voxel_to_voxel::{EngineAxonBundleIndex, SynapseV2VModelDefinition};
use core::num::{NonZeroU16, NonZeroU32};
use core::time::Duration;
use crate::basis::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronPotential};
use crate::basis::parallelism::block_on_thread;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

type Bundle = EngineAxonBundleIndex<u32>;

/// Bursts from a source firing to the neuron of its memory area firing, and from there to its twin
const MEMORY_DELAY: usize = 2;
const TWIN_DELAY: usize = 1;

//region Building

pub(super) fn edit(engine: &mut Engine, edit: ConnectomeEditEnum<Fiq>) -> ConnectomeEditResultantEnum<Fiq> {
    block_on_thread(engine.run_connectome_edit(edit)).expect("the engine takes the edit")
}

pub(super) fn connect(engine: &mut Engine, (source, sources): (Area, usize), (destination, destinations): (Area, usize)) -> Bundle {
    add_mapping(
        engine,
        ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
            source_index: source,
            destination_index: destination,
            synaptogenesis: connect_data(sources, destinations),
            delay: SynapticDelay::SHORTEST,
        },
    )
}

/// The synapses of a plain mapping from all neurons to all
pub(super) fn connect_data(
    sources: usize,
    destinations: usize,
) -> crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData<
    crate::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<Fiq>,
> {
    let synaptogenesis =
        SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(all_to_all(sources, destinations)).into_storage_or_generator_enum();
    SMV2VMultiplierQuantEnum::Float32(synaptogenesis).into()
}

/// A neuron that fires in every burst it gets an input of 1 in
fn add_follower(engine: &mut Engine, psp: f32) -> Area {
    add_area_with(engine, 1, psp, |properties| {
        properties.firing_threshold = CorticalAreaNeuronPotential::QUANT_ONE;
        properties.is_accumulating_charge = false;
    })
}

/// Remembers patterns of one burst, in up to 8 neurons that don't go away during a test
pub(super) fn add_memory(engine: &mut Engine, source: Area) -> Area {
    let one = CorticalAreaNeuronPotential::QUANT_ONE;
    let generator = NeurogenesisGeneratorUniformDefault::<Fiq, NMFeagiLegacyMemoryQuantStandard32Bit> {
        universal_properties: NeuronModelUniversalCorticalProperties {
            cortical_level_psp: one,
            is_psp_uniform: true,
            is_psp_using_neuron_potential: false,
        },
        neuron_layout: NeuronLayoutLinear::new(CorticalAreaNeuronCount::quant_from_usize_unchecked(8)),
        cortical_properties: NMFeagiLegacyMemoryDataCorticalProperties::new(
            NonZeroU16::MIN,
            memory_wrapped::Period::new(1_000.0),
            memory_wrapped::Period::new(1.0),
            memory_wrapped::Period::new(2_000.0),
            None,
            true,
            one,
            one,
            CorticalAreaNeuronPotential::QUANT_ZERO,
            memory_wrapped::Period::new(0.0),
            0,
            memory_wrapped::Period::new(0.0),
        ),
        cortical_internal: NMFeagiLegacyMemoryDataCorticalInternal::default(),
        cortical_variance: NMFeagiLegacyMemoryDataCorticalVariance::new(),
        neuron_internal: NMFeagiLegacyMemoryDataNeuronInternal::default(),
    };
    let memory = add_cortical_area(
        engine,
        ConnectomeReshapeStepCorticalAreaAdd {
            cortical_area_neurogenesis: NMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(
                NeurogenesisStorageOrGenerator::Generator(generator),
            )),
        },
    );
    let input = ConnectomeReshapeStepMemoryInputAdd {
        source_index: source,
        memory_index: memory,
        source_key: 7,
    };
    edit(engine, input.into());
    memory
}

/// Plays back what `memory` saw in `source`. Nothing else can make it fire
pub(super) fn add_twin(engine: &mut Engine, source: (Area, usize), memory: Area) -> Area {
    let twin = add_area(engine, source.1, 1.0);
    let replay = ConnectomeReshapeStepMemoryReplayAdd {
        source_index: source.0,
        memory_index: memory,
        twin_index: twin,
    };
    edit(engine, replay.into());
    twin
}

pub(super) fn modulator(driver: Area, kind: ModulatorKind, magnitude: f32, strength: ModulatorStrength, timing: ModulatorTiming) -> ModulatorPlacement<Fiq> {
    ModulatorPlacement {
        settings: ModulatorSettings::new(kind, magnitude, strength, timing).unwrap(),
        driver: Some(driver),
        previous: None,
    }
}

/// One modulator per mapping, and then one for the memory area, if there is one
pub(super) fn modulate(engine: &mut Engine, of_mappings: Vec<(ModulatorPlacement<Fiq>, Bundle)>, of_memory: Option<(ModulatorPlacement<Fiq>, Area)>) {
    // One list per target, from list 1 on
    let mut lists = vec![];
    let mut modulators = vec![];
    let mut new_list = |modulator| {
        lists.push(vec![ModulatorIndex::new(modulators.len() as u32)]);
        modulators.push(modulator);
        ModulatorListIndex::new(lists.len() as u32)
    };
    let mappings = of_mappings.into_iter().map(|(modulator, mapping)| (mapping, new_list(modulator))).collect();
    let areas = of_memory.into_iter().map(|(modulator, memory)| (memory, new_list(modulator))).collect();
    let replace = ConnectomeReshapeStepModulationReplace {
        modulators,
        lists,
        areas,
        mappings,
        learned_mappings: vec![],
    };
    edit(engine, replace.into());
}

pub(super) fn learns() -> SMV2VPlasticDataAxonBundleProperties {
    SMV2VPlasticDataAxonBundleProperties {
        start_weight: 100.0,
        is_inhibitory: false,
        mode: PlasticityMode::CoFiring,
        rule: PlasticityRuleSettings {
            window: PlasticityWindow::SHORTEST,
            constant: 1,
            ltp_multiplier: 3,
            ltd_multiplier: 1,
            learning_rate: 1.0,
            trace_decay_bursts: 0,
            max_weight: None,
            one_sided_firing: OneSidedFiring::Weakens,
            is_associative: false,
        },
    }
}

//endregion

//region Looking

/// The neurons of an area that fired in the burst that ran last
pub(super) fn fired(engine: &Engine, area: Area) -> Vec<usize> {
    let data = &engine.rayon_data;
    let neurons = data.phase_2_neuron_dynamics.neuron_indexes_dynamics.store().iter().enumerate();
    let mut neurons = neurons.filter(|(_, of)| **of == area).map(|(neuron, _)| neuron);
    let Some(first) = neurons.next() else { return vec![] };
    core::iter::once(first)
        .chain(neurons)
        .filter(|neuron| {
            let flags = &data.phase_2_neuron_dynamics.neuron_flags;
            flags
                .get(EngineNeuronIndex::quant_from_usize_unchecked(*neuron))
                .unwrap()
                .scratch_is_firing()
        })
        .map(|neuron| neuron - first)
        .collect()
}

/// The bursts in which any neuron of the area fired
fn bursts_of(fires: &[Vec<usize>]) -> Vec<usize> {
    (0..fires.len()).filter(|burst| !fires[*burst].is_empty()).collect()
}

fn delayed(bursts: &[usize], delay: usize, end: usize) -> Vec<usize> {
    bursts.iter().map(|burst| burst + delay).filter(|burst| *burst < end).collect()
}

//endregion

/// A driver fires as its input makes it, not for as long as the effect of its modulator lasts, and not less while that pauses. The synapse
/// that ends at it learns from what it did
#[test]
fn a_modulator_does_not_change_what_its_driver_fires_or_what_a_synapse_learns_from_it() {
    const BURSTS: usize = 24;
    let source_fires = |burst: usize| burst % 7 != 3;
    let input_fires = |burst: usize| burst % 6 != 4;

    let (fires, learned) = {
        let mut engine = new_engine();
        let input = add_area(&mut engine, 1, 1.0);
        // Sends 0, so that the synapse itself makes nothing fire
        let source = add_area(&mut engine, 1, 0.0);
        let driver = add_follower(&mut engine, 0.0);
        let spare = add_area(&mut engine, 1, 0.0);
        connect(&mut engine, (input, 1), (driver, 1));
        let modulated = connect(&mut engine, (driver, 1), (spare, 1));
        let mapping = add_plastic_mapping(&mut engine, (source, 1), (driver, 1), learns(), |_| 100.0);
        let timing = ModulatorTiming {
            duration_bursts: 2,
            pause_bursts: 3,
        };
        let gate = modulator(driver, ModulatorKind::Gate, 100.0, ModulatorStrength::Fixed, timing);
        modulate(&mut engine, vec![(gate, modulated)], None);
        let mut fires = vec![];
        let mut learned = vec![];
        for burst in 0..BURSTS {
            if input_fires(burst) {
                fire(&mut engine, &input, 0);
            }
            if source_fires(burst) {
                fire(&mut engine, &source, 0);
            }
            run_burst(&mut engine);
            fires.push(!fired(&engine, driver).is_empty());
            learned.push(mapping.synapses(&engine)[0]);
        }
        (fires, learned)
    };
    // Its input reaches it one burst later. With 2 bursts of effect and 3 of pause it would look different if the modulator decided
    let expected: Vec<bool> = (0..BURSTS).map(|burst| burst >= 1 && input_fires(burst - 1)).collect();
    assert_eq!(fires, expected);

    // The same fires without any modulator
    let learned_from = |fires: &dyn Fn(usize) -> bool| {
        let mut engine = new_engine();
        let (source, destination) = (add_area(&mut engine, 1, 0.0), add_area(&mut engine, 1, 0.0));
        let mapping = add_plastic_mapping(&mut engine, (source, 1), (destination, 1), learns(), |_| 100.0);
        (0..BURSTS)
            .map(|burst| {
                if source_fires(burst) {
                    fire(&mut engine, &source, 0);
                }
                if fires(burst) {
                    fire(&mut engine, &destination, 0);
                }
                run_burst(&mut engine);
                mapping.synapses(&engine)[0]
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(learned, learned_from(&|burst| fires[burst]));
    let as_the_effect = |burst: usize| burst >= 1 && (burst - 1) % 5 < 2;
    assert_ne!(learned, learned_from(&as_the_effect), "what the synapse learns shows what the driver did");
}

/// A neuron that may fire 2 times in a row and then rests for 2 bursts, with a leak that tunes itself. The bursts it rests in are
/// silent ones for its leak, and it leaks in them once, as in all others
#[test]
fn a_leak_that_tunes_itself_counts_the_bursts_in_which_a_fire_limit_makes_a_neuron_rest() {
    const FIRE_LIMIT: u32 = 2;
    const SNOOZE: u32 = 2;
    const INPUT: f32 = 1.2;
    const LEAK: f32 = 0.1;
    const CONSTANT_LEAK: f32 = 0.05;
    let homeostat = LeakHomeostatSettings {
        rule: LeakRule::Proportional,
        target: LeakTarget::Coefficient,
        set_point: LeakSetPoint::Area,
        silent_neurons: SilentNeurons::OneSided,
        target_firing_per_burst: 0.3,
        rate_ema_tau_bursts: 5.0,
        gain: 0.1,
        min: 0.0,
        max: 0.5,
        update_every_n_bursts: 1.0,
        arm_bursts: 1.0,
        arm_tau_bursts: None,
        min_target_firing_per_burst: 0.001,
        leak_levels: 2.0,
        counter_timeout_bursts: 1.0,
    };
    let mut engine = new_engine();
    let input = add_area(&mut engine, 1, INPUT);
    let area = add_area_with(&mut engine, 1, 1.0, |properties| {
        properties.firing_threshold = CorticalAreaNeuronPotential::QUANT_ONE;
        properties.is_accumulating_charge = true;
        properties.leak_coefficient = CorticalAreaNeuronPotential::new(LEAK);
        properties.consecutive_fire_count_max = FIRE_LIMIT;
        properties.snooze_period = Period::new(SNOOZE as f32);
    });
    connect(&mut engine, (input, 1), (area, 1));
    let step = leak_edit(&engine.rayon_data, area, CONSTANT_LEAK, Some(homeostat));
    edit(&mut engine, step.into());

    // The same by hand: the neuron decides, then its homeostat takes that in, then it leaks, then it gets its input
    let homeostat = leak_homeostat(&homeostat, LEAK).unwrap();
    let mut neuron = new_leak_state::<NMFeagiLegacyQuantStandard32Bit>(&homeostat);
    let mut leak = LEAK;
    let (mut charge, mut fires_in_a_row, mut rest) = (0.0f32, 0, 0);
    let mut number_rests = 0;
    // The engine's state takes a burst in before the next one, so it is that of the burst before
    let mut held = (0.0, LEAK);
    for burst in 1..=80 {
        let is_resting = rest > 0;
        let fires = !is_resting && charge >= 1.0;
        if is_resting {
            number_rests += 1;
            rest -= 1;
            charge = 0.0;
        }
        fires_in_a_row = if fires { fires_in_a_row + 1 } else { 0 };
        if fires_in_a_row == FIRE_LIMIT {
            (fires_in_a_row, rest) = (0, SNOOZE);
        }
        leak = step_leak_homeostat(&homeostat, &homeostat_burst(&homeostat, burst), &mut neuron, fires);
        charge = leak_charge(if fires { 0.0 } else { charge }, leak, CONSTANT_LEAK, 1) + INPUT;

        fire(&mut engine, &input, 0);
        run_burst(&mut engine);
        assert_eq!(!fired(&engine, area).is_empty(), fires, "burst {burst}");
        assert_eq!(neuron_state(&engine.rayon_data, area, 0), Some(held), "burst {burst}");
        held = (neuron.average.deref(), leak);
    }
    assert!(number_rests > 30, "it rests often: {number_rests}");
    assert_ne!(leak, LEAK, "its leak moved");
}

/// The source pauses after 3 fires in a row. The memory area sees the fires and the pauses, and its twin fires without
/// any input, which the legacy model alone would not let it
#[test]
fn a_memory_area_and_its_twin_follow_a_source_with_a_fire_limit() {
    const BURSTS: usize = 40;
    let mut engine = new_engine();
    let input = add_area(&mut engine, 1, 1.0);
    let source = add_area_with(&mut engine, 1, 1.0, |properties| {
        properties.firing_threshold = CorticalAreaNeuronPotential::QUANT_ONE;
        properties.is_accumulating_charge = false;
        properties.consecutive_fire_count_max = 3;
        properties.snooze_period = Period::new(2.0);
    });
    connect(&mut engine, (input, 1), (source, 1));
    let memory = add_memory(&mut engine, source);
    let twin = add_twin(&mut engine, (source, 1), memory);

    let mut fires = [vec![], vec![], vec![]];
    for _ in 0..BURSTS {
        fire(&mut engine, &input, 0);
        run_burst(&mut engine);
        for (area, fires) in [source, memory, twin].into_iter().zip(&mut fires) {
            fires.push(fired(&engine, area));
        }
    }
    let [source, memory, twin] = fires.map(|fires| bursts_of(&fires));
    let expected: Vec<usize> = (1..BURSTS).filter(|burst| (burst - 1) % 5 < 3).collect();
    assert_eq!(source, expected, "3 fires, then a pause of 2");
    assert_eq!(memory, delayed(&source, MEMORY_DELAY, BURSTS));
    assert_eq!(twin, delayed(&memory, TWIN_DELAY, BURSTS));
}

/// A twin gets the charge it fires with at the start of the burst, from its memory area. A graded modulator that the
/// twin drives has to look after that
#[test]
fn a_graded_modulator_takes_the_charge_a_replay_gives_its_driver() {
    const FULL_SCALE: f32 = 2.0;
    let mut engine = new_engine();
    let source = add_area(&mut engine, 1, 1.0);
    let memory = add_memory(&mut engine, source);
    let twin = add_twin(&mut engine, (source, 1), memory);
    let spare = add_area(&mut engine, 1, 1.0);
    let modulated = connect(&mut engine, (source, 1), (spare, 1));
    let strength = ModulatorStrength::Graded { full_scale: FULL_SCALE };
    let gain = modulator(twin, ModulatorKind::TransmissionGain, 100.0, strength, ModulatorTiming::EVERY_FIRE);
    modulate(&mut engine, vec![(gain, modulated)], None);

    let first = 2;
    let twin_burst = first + MEMORY_DELAY + TWIN_DELAY;
    for burst in 0..twin_burst + 3 {
        if burst == first {
            fire(&mut engine, &source, 0);
        }
        run_burst(&mut engine);
        assert_eq!(!fired(&engine, twin).is_empty(), burst == twin_burst, "burst {burst}");
        let level = engine
            .rayon_data
            .modulation
            .levels()
            .mapping(ModulatorListIndex::<u32>::new(1))
            .transmission();
        // A replay gives a charge of 1, half of the full scale
        let expected = if burst == twin_burst {
            ModulatedStrength::Scaled(1.5)
        } else {
            ModulatedStrength::Open
        };
        assert_eq!(level, expected, "after burst {burst}");
    }
}

/// A memory area looks at a burst at the start of the next one, and has to use the modulators of the burst it looks at
#[test]
fn a_modulator_keeps_a_memory_area_from_learning_what_fires_together_with_its_driver() {
    let mut engine = new_engine();
    let source = add_area(&mut engine, 3, 1.0);
    let driver = add_area(&mut engine, 1, 1.0);
    let memory = add_memory(&mut engine, source);
    let blocks = modulator(
        driver,
        ModulatorKind::MemoryFormation,
        -100.0,
        ModulatorStrength::Fixed,
        ModulatorTiming::EVERY_FIRE,
    );
    modulate(&mut engine, vec![], Some((blocks, memory)));

    // Pattern 0 is new with the driver, then new without it, then known with it. Pattern 1 is new right after the driver fired,
    // pattern 2 right before
    let source_fires = [(2, 0), (6, 0), (10, 0), (11, 1), (14, 2)];
    let driver_fires = [2, 10, 15];
    let fires: Vec<Vec<usize>> = (0..20)
        .map(|burst| {
            for (_, neuron) in source_fires.iter().filter(|(at, _)| *at == burst) {
                fire(&mut engine, &source, *neuron);
            }
            if driver_fires.contains(&burst) {
                fire(&mut engine, &driver, 0);
            }
            run_burst(&mut engine);
            fired(&engine, memory)
        })
        .collect();
    let expected: Vec<usize> = [6, 10, 11, 14].into_iter().map(|burst| burst + MEMORY_DELAY).collect();
    assert_eq!(bursts_of(&fires), expected);
    assert_eq!(fires[6 + MEMORY_DELAY], fires[10 + MEMORY_DELAY], "a known pattern has the same neuron");
}

/// One brain with all of it: a source that pauses, a memory area with a twin, synapses that learn behind a gate, a driver
/// with a timing of its own, a memory area that stops learning at times, and neurons that fire by chance
fn run_everything(threads: usize, asks: bool) -> (Vec<Vec<Vec<usize>>>, Vec<u32>) {
    run_everything_with(threads, asks, 0.5, None)
}

/// [`run_everything`], with the chance of the source to fire, and the burst before which the burst index is set close
/// to its end
fn run_everything_with(threads: usize, asks: bool, excitability: f32, near_the_end_from: Option<usize>) -> (Vec<Vec<Vec<usize>>>, Vec<u32>) {
    const BURSTS: usize = 120;
    let run = || {
        let mut engine = new_engine();
        let input = add_area(&mut engine, 1, 1.0);
        let source = add_area_with(&mut engine, 5, 1.0, |properties| {
            properties.firing_threshold = CorticalAreaNeuronPotential::QUANT_ONE;
            properties.is_accumulating_charge = false;
            properties.excitability = CorticalAreaNeuronPotential::new(excitability);
            properties.consecutive_fire_count_max = 3;
            properties.snooze_period = Period::new(2.0);
        });
        let driver = add_follower(&mut engine, 1.0);
        let memory = add_memory(&mut engine, source);
        let twin = add_twin(&mut engine, (source, 5), memory);
        let sums = add_area_with(&mut engine, 3, 1.0, |properties| {
            properties.firing_threshold = CorticalAreaNeuronPotential::new(900.0);
            properties.leak_coefficient = CorticalAreaNeuronPotential::new(0.1);
        });
        connect(&mut engine, (input, 1), (source, 5));
        connect(&mut engine, (input, 1), (driver, 1));
        let learning = add_plastic_mapping(&mut engine, (source, 5), (sums, 3), learns(), |place| 90.0 + place as f32);
        let replayed = connect(&mut engine, (twin, 5), (sums, 3));
        let timing = ModulatorTiming {
            duration_bursts: 4,
            pause_bursts: 3,
        };
        let gate = modulator(driver, ModulatorKind::Gate, 100.0, ModulatorStrength::Fixed, timing);
        let graded = ModulatorStrength::Graded { full_scale: 2.0 };
        // An area of 5 neurons that the memory area plays into, as a driver without a timing
        let gain = modulator(twin, ModulatorKind::TransmissionGain, 100.0, graded, ModulatorTiming::EVERY_FIRE);
        let blocks = modulator(
            sums,
            ModulatorKind::MemoryFormation,
            -100.0,
            ModulatorStrength::Fixed,
            ModulatorTiming::EVERY_FIRE,
        );
        modulate(&mut engine, vec![(gate, learning.axon_bundle), (gain, replayed)], Some((blocks, memory)));

        let mut fires = vec![];
        for burst in 0..BURSTS {
            if asks {
                // So short that every burst is late
                edit(&mut engine, ConnectomeEditTimeBudget(Duration::from_nanos(1)).into());
                let ConnectomeEditResultantEnum::QueryMetrics(answer) = edit(&mut engine, ConnectomeEditQueryMetrics.into()) else {
                    panic!("the engine answered with something else");
                };
                assert_eq!((answer.0.bursts, answer.0.late_bursts), (burst as u32, burst as u32));
            }
            if near_the_end_from == Some(burst) {
                engine.rayon_data.burst_index = burst_index_before_end(3);
            }
            if burst % 11 != 10 {
                fire(&mut engine, &input, 0);
            }
            run_burst(&mut engine);
            fires.push([source, driver, memory, twin, sums].map(|area| fired(&engine, area)).to_vec());
        }
        let weights = learning.synapses(&engine).iter().map(|synapse| synapse.weight.to_bits()).collect();
        (fires, weights)
    };
    rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap().install(run)
}

#[test]
fn everything_at_once_is_the_same_on_any_number_of_threads_and_while_it_is_measured() {
    let expected = run_everything(1, false);
    for area in 0..5 {
        let active = expected.0.iter().filter(|burst| !burst[area].is_empty()).count();
        assert!(
            (1..expected.0.len()).contains(&active),
            "area {area} fires in {active} bursts, so it shows nothing"
        );
    }
    assert!(expected.1.iter().any(|weight| *weight != expected.1[0]));
    for (threads, asks) in [(1, true), (2, false), (8, false), (8, true)] {
        assert_eq!(run_everything(threads, asks), expected, "{threads} threads, asks: {asks}");
    }
}

/// Delays, modulators, a memory area with its twin and learning go on as before when the burst index starts over. Without
/// chance, as that goes round with the index
#[test]
fn everything_goes_on_across_the_turn_of_the_burst_index() {
    let expected = run_everything_with(1, false, 1.0, None);
    assert_eq!(run_everything_with(1, false, 1.0, Some(60)), expected);
}
