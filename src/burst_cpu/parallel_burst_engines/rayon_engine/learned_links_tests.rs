//! Learned mappings through the whole engine. Expectations come from the rules or the old core's traces, never from engine output.

use super::area_removal_tests::{Brain, Kind, Placed, RemoveError, MEMORY_SLOTS};
use super::connectome::RayonConnectome;
use super::plastic_synapses_tests::{add_cortical_area, fire, run_burst, Area, Fiq};
use crate::burst_basis::burst_engine::BurstEngine;
use crate::burst_basis::connectome_editing::{
    ConnectomeEditError, ConnectomeEditQueryLearnedMapping, ConnectomeEditQueryLearnedSynapseCounts, ConnectomeEditResultantEnum,
    LearnedMappingReport, LEARNED_SYNAPSES_REPLY_CAPACITY,
};
use crate::burst_basis::connectome_reshaping::{ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepLearnedMappingAdd};
use crate::connectome_basis::modulation::{ModulatorIndex, ModulatorKind, ModulatorListIndex, ModulatorStrength, ModulatorTiming};
use crate::connectome_basis::neuron_layout::linear::NeuronLayoutLinear;
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::wrapped as memory_wrapped;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::{
    NMFeagiLegacyMemoryDataCorticalInternal, NMFeagiLegacyMemoryDataCorticalProperties, NMFeagiLegacyMemoryDataCorticalVariance,
    NMFeagiLegacyMemoryDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::connectome_basis::synapse_models::plasticity::{OneSidedFiring, PlasticityRuleSettings, PlasticityWindow};
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    PlasticityMode, SMV2VPlasticDataAxonBundleProperties, SMV2VPlasticQuantEnum,
};
use core::num::{NonZeroU16, NonZeroU32};
use crate::basis::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronPotential};
use crate::basis::parallelism::block_on_thread;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use serde::Deserialize;

//region Building

pub(super) const UP: usize = 1;
pub(super) const MEM: usize = 2;
pub(super) const ORD: usize = 3;
pub(super) const MEM2: usize = 4;
pub(super) const UP2: usize = 5;
pub(super) const TWIN: usize = 6;

/// How a memory area of these tests is made
#[derive(Clone, Copy)]
pub(super) struct MemorySpec {
    pub(super) depth: u16,
    pub(super) slots: usize,
    pub(super) lifespan: u32,
    pub(super) threshold: u32,
    /// If the area sends the same to all its links, and so doesn't divide by their number
    pub(super) uniform: bool,
    /// A neuron may fire two bursts in a row and then rests for 3, so links among its own neurons don't reverberate for ever
    pub(super) damped: bool,
    pub(super) psp: f32,
}

impl MemorySpec {
    pub(super) const fn plain() -> Self {
        Self {
            depth: 1,
            slots: MEMORY_SLOTS,
            lifespan: 1_000,
            threshold: 2_000,
            uniform: true,
            damped: false,
            psp: 1.0,
        }
    }
}

pub(super) fn add_memory_with(brain: &mut Brain, id: usize, spec: MemorySpec) {
    let one = CorticalAreaNeuronPotential::QUANT_ONE;
    let generator = NeurogenesisGeneratorUniformDefault::<Fiq, NMFeagiLegacyMemoryQuantStandard32Bit> {
        universal_properties: NeuronModelUniversalCorticalProperties {
            cortical_level_psp: CorticalAreaNeuronPotential::new(spec.psp),
            is_psp_uniform: spec.uniform,
            is_psp_using_neuron_potential: false,
        },
        neuron_layout: NeuronLayoutLinear::new(CorticalAreaNeuronCount::quant_from_usize_unchecked(spec.slots)),
        cortical_properties: NMFeagiLegacyMemoryDataCorticalProperties::new(
            NonZeroU16::new(spec.depth).unwrap(),
            memory_wrapped::Period::new(spec.lifespan as f32),
            memory_wrapped::Period::new(1.0),
            memory_wrapped::Period::new(spec.threshold as f32),
            None,
            true,
            one,
            one,
            CorticalAreaNeuronPotential::QUANT_ZERO,
            memory_wrapped::Period::new(0.0),
            if spec.damped { 2 } else { 0 },
            memory_wrapped::Period::new(if spec.damped { 3.0 } else { 0.0 }),
        ),
        cortical_internal: NMFeagiLegacyMemoryDataCorticalInternal::default(),
        cortical_variance: NMFeagiLegacyMemoryDataCorticalVariance::new(),
        neuron_internal: NMFeagiLegacyMemoryDataNeuronInternal::default(),
    };
    let area = add_cortical_area(
        &mut brain.engine,
        ConnectomeReshapeStepCorticalAreaAdd {
            cortical_area_neurogenesis: NMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(
                NeurogenesisStorageOrGenerator::Generator(generator),
            )),
        },
    );
    brain.areas.push(Placed {
        id,
        area,
        neurons: spec.slots,
        kind: Kind::Memory,
        psp: spec.psp,
        leak: 0.0,
        homeostat: None,
    });
}

/// The settings of a learned mapping: the step up is `constant * ltp`, the one down `constant * ltd`
pub(super) fn props(window: u16, constant: i64, ltp: i8, ltd: i8, mode: PlasticityMode) -> SMV2VPlasticDataAxonBundleProperties {
    SMV2VPlasticDataAxonBundleProperties {
        start_weight: 0.0,
        is_inhibitory: false,
        mode,
        rule: PlasticityRuleSettings {
            window: PlasticityWindow::new(window).unwrap(),
            constant,
            ltp_multiplier: ltp,
            ltd_multiplier: ltd,
            learning_rate: 1.0,
            trace_decay_bursts: 0,
            max_weight: None,
            one_sided_firing: OneSidedFiring::Weakens,
            is_associative: true,
        },
    }
}

pub(super) fn try_learned(
    brain: &mut Brain,
    from: usize,
    to: usize,
    properties: SMV2VPlasticDataAxonBundleProperties,
    delay: SynapticDelay,
    most_links: Option<u32>,
) -> Result<(), RemoveError> {
    let step = ConnectomeReshapeStepLearnedMappingAdd {
        source_index: brain.area(from),
        destination_index: brain.area(to),
        properties: SMV2VPlasticQuantEnum::Float32(properties),
        delay,
        most_links: most_links.and_then(NonZeroU32::new),
        links_refused: 0,
        was_ever_full: false,
    };
    match block_on_thread(brain.engine.run_connectome_edit(step.into())) {
        Ok(_) => Ok(()),
        Err(ConnectomeEditError::ConnectomeReshapingError(error)) => Err(error),
        Err(other) => panic!("another error: {other}"),
    }
}

pub(super) fn learned(brain: &mut Brain, from: usize, to: usize, properties: SMV2VPlasticDataAxonBundleProperties) {
    try_learned(brain, from, to, properties, SynapticDelay::SHORTEST, None).unwrap_or_else(|error| panic!("{error}"));
}

/// Fires the neurons in the next burst, then runs it
pub(super) fn tick(brain: &mut Brain, fires: &[(usize, usize)]) {
    for (id, neuron) in fires {
        let area = brain.area(*id);
        fire(&mut brain.engine, &area, *neuron);
    }
    run_burst(&mut brain.engine);
    brain.burst += 1;
}

pub(super) fn quiet(brain: &mut Brain, bursts: usize) {
    for _ in 0..bursts {
        tick(brain, &[]);
    }
}

/// What a learned mapping holds, as (source slot, source birth, destination, destination birth, weight, trace)
pub(super) type LinkRow = (u32, u32, u32, u32, f32, f32);

pub(super) fn links(brain: &mut Brain, from: usize, to: usize) -> Vec<LinkRow> {
    let (from, to) = (brain.area(from), brain.area(to));
    brain
        .engine
        .rayon_data
        .learned_links(from, to)
        .expect("the mapping exists")
        .into_iter()
        .map(|link| {
            (
                link.source_slot,
                link.source_birth,
                link.destination,
                link.destination_birth,
                link.weight,
                link.trace,
            )
        })
        .collect()
}

pub(super) fn report(brain: &mut Brain, from: usize, to: usize) -> Option<LearnedMappingReport> {
    let (from, to) = (brain.area(from), brain.area(to));
    report_of(brain, from, to)
}

pub(super) fn report_of(brain: &mut Brain, source: Area, destination: Area) -> Option<LearnedMappingReport> {
    let edit = ConnectomeEditQueryLearnedMapping { source, destination };
    let edit: crate::burst_basis::connectome_editing::ConnectomeEditEnum<Fiq> = edit.into();
    assert!(!edit.pauses_bursting());
    match block_on_thread(brain.engine.run_connectome_edit(edit)) {
        Ok(ConnectomeEditResultantEnum::QueryLearnedMapping(answer)) => answer.0,
        _ => panic!("the engine answered with something else"),
    }
}

fn data(brain: &Brain) -> &RayonConnectome<Fiq> {
    &brain.engine.rayon_data
}

/// Birth numbers and whether they are long-term, of the memories of an area in use, by slot
pub(super) fn memories(brain: &Brain, id: usize) -> Vec<(usize, u32, bool)> {
    let area = brain.area(id);
    let table = data(brain).table_cortical.cortical_lookups.get(area).unwrap();
    let start = table.model_neuron_quant_start.quant_to_usize();
    let slots = brain.placed(id).neurons;
    (0..slots)
        .filter_map(|slot| {
            let neuron = &data(brain).neuron_model_data.feagi_legacy_memory_32_bit.store()[start + slot]
                .internal
                .memory;
            neuron.is_in_use().then(|| (slot, neuron.birth_number, neuron.is_long_term()))
        })
        .collect()
}

/// Which slots of a memory area fired in the burst that ran last
pub(super) fn memory_fires(brain: &Brain, id: usize) -> Vec<usize> {
    super::combined_tests::fired(&brain.engine, brain.area(id))
}

/// The value in the slot of a learned mapping in a neuron of its destination
pub(super) fn input_of(brain: &Brain, destination: usize, neuron: usize, place: usize) -> f32 {
    let data = data(brain);
    let table = data.table_cortical.cortical_lookups.get(brain.area(destination)).unwrap();
    let engine = table.engine_neuron_start.quant_to_usize() + neuron;
    let inputs = data.phase_6_consolidator_dynamics.neuron_inputs.store()[engine];
    data.neuron_input_slots.float_32.store()[inputs.start.quant_to_usize() + place].deref()
}

/// Gives the learned mapping the list with the reward, and sets what the reward is now
pub(super) fn give_reward_list(brain: &mut Brain, from: usize, to: usize) {
    let (from, to) = (brain.area(from), brain.area(to));
    let mapping = brain
        .engine
        .rayon_data
        .learned_mappings
        .mappings
        .iter_mut()
        .find(|m| m.source == from && m.destination == to)
        .unwrap();
    mapping.modulation = ModulatorListIndex::new(1);
}

/// Holds the mapping back in burst `window - 1` (from 0), so learning starts as in the old core. Call before each burst with its number.
pub(super) fn hold_learning_back(brain: &mut Brain, from: usize, to: usize, window: u16, burst: usize) {
    let (from, to) = (brain.area(from), brain.area(to));
    let mapping = brain
        .engine
        .rayon_data
        .learned_mappings
        .mappings
        .iter_mut()
        .find(|m| m.source == from && m.destination == to)
        .unwrap();
    mapping.internal.is_frozen = burst < usize::from(window);
}

pub(super) fn set_reward(brain: &mut Brain, is_given: bool) {
    brain
        .engine
        .rayon_data
        .modulation
        .set_lists_for_tests(&[&[(ModulatorKind::Reward, if is_given { 1.0 } else { 0.0 })]]);
}

/// The usual scene: a source of 4 neurons that fire when told, and a memory area that watches it
pub(super) fn scene(spec: MemorySpec) -> Brain {
    let mut brain = Brain::without_chance();
    brain.add(UP, 4, Kind::Input, 1.0);
    add_memory_with(&mut brain, MEM, spec);
    brain.add_memory_input(MEM, UP);
    brain
}

//endregion

//region The traces of the old core

#[derive(Deserialize)]
struct OldBurst {
    memory: Vec<String>,
    synapses: Option<Vec<String>>,
    fired: std::collections::BTreeMap<String, Vec<String>>,
    input: String,
}

#[derive(Deserialize)]
struct OldTrace {
    name: String,
    bursts: Vec<OldBurst>,
}

#[derive(Deserialize)]
struct OldGolden {
    traces: Vec<OldTrace>,
}

/// `m3 long_term=true ...` as (label, long-term)
fn old_memory(line: &str) -> (u32, bool) {
    let label = line.split_whitespace().next().unwrap().trim_start_matches('m').parse().unwrap();
    (label, line.contains("long_term=true"))
}

/// `m1>m2 w=100 ...` as (from, to, weight)
fn old_link(line: &str) -> (u32, u32, f32) {
    let mut parts = line.split_whitespace();
    let (from, to) = parts.next().unwrap().split_once('>').unwrap();
    let weight = parts.next().unwrap().trim_start_matches("w=").parse().unwrap();
    (
        from.trim_start_matches('m').parse().unwrap(),
        to.trim_start_matches('m').parse().unwrap(),
        weight,
    )
}

/// `m3` as 3, `up2` or `twin0` as the number after the letters
fn old_label(label: &str) -> u32 {
    label.trim_start_matches(|letter: char| letter.is_ascii_alphabetic()).parse().unwrap()
}

/// What the new engine holds after a burst, as the old trace says it: labels count from 1 in the order of birth
type OldState = (Vec<(u32, bool)>, Vec<(u32, u32, f32)>);

fn new_state(brain: &mut Brain) -> OldState {
    let mut memories: Vec<(u32, bool)> = memories(brain, MEM)
        .into_iter()
        .map(|(_, birth, long_term)| (birth + 1, long_term))
        .collect();
    memories.sort();
    let mut rows: Vec<(u32, u32, f32)> = links(brain, MEM, MEM)
        .into_iter()
        .map(|(_, from, _, to, weight, _)| (from + 1, to + 1, weight))
        .collect();
    rows.sort_by(|a, b| a.partial_cmp(b).unwrap());
    (memories, rows)
}

/// Plays an old core trace, comparing long-term memories and links: old burst `b` is new burst `b + 1`. `promoted_late` rows compare
/// with the row before; `twin_rows` is how many rows compare the twin. Applies `hold_learning_back`.
#[allow(clippy::too_many_arguments)]
fn play_old_trace(
    name: &str,
    properties: SMV2VPlasticDataAxonBundleProperties,
    memory: MemorySpec,
    reward_row: Option<usize>,
    promoted_late: &[usize],
    window_edit: Option<(usize, u16)>,
    twin_rows: usize,
) {
    let differences = old_trace_differences(
        name,
        properties,
        SynapticDelay::SHORTEST,
        memory,
        reward_row,
        promoted_late,
        window_edit,
        twin_rows,
    );
    assert!(
        differences.is_empty(),
        "{name}: {} differences: {}",
        differences.len(),
        differences.join("\n")
    );
}

#[allow(clippy::too_many_arguments)]
fn old_trace_differences(
    name: &str,
    properties: SMV2VPlasticDataAxonBundleProperties,
    delay: SynapticDelay,
    memory: MemorySpec,
    reward_row: Option<usize>,
    promoted_late: &[usize],
    window_edit: Option<(usize, u16)>,
    twin_rows: usize,
) -> Vec<String> {
    let golden: OldGolden = serde_json::from_str(include_str!("../../../../crates/feagi-connectome/connectome-burst/burst-cpu/tests/memory_traces/memory_regression.json")).unwrap();
    let trace = golden.traces.iter().find(|trace| trace.name == name).unwrap();
    let mut brain = scene(memory);
    brain.add_twin(TWIN, UP, MEM);
    try_learned(&mut brain, MEM, MEM, properties.clone(), delay, None).unwrap_or_else(|error| panic!("{error}"));
    if reward_row.is_some() {
        give_reward_list(&mut brain, MEM, MEM);
        set_reward(&mut brain, false);
    }
    let pattern = |input: &str| -> Vec<(usize, usize)> {
        match input {
            "A" => vec![(UP, 0), (UP, 1)],
            "B" | "B+reward" => vec![(UP, 2), (UP, 3)],
            _ => vec![],
        }
    };
    let mut old_links: Vec<(u32, u32, f32)> = vec![];
    let mut differences = vec![];
    for (row, old) in trace.bursts.iter().enumerate() {
        if let Some((edit_row, window)) = window_edit {
            // The old core edits the mapping and makes its synapses again, which leaves it without any. The engine has no step for it, so the
            // test does the same to the record
            if row == edit_row + 1 {
                let (from, to) = (brain.area(MEM), brain.area(MEM));
                let mapping = brain
                    .engine
                    .rayon_data
                    .learned_mappings
                    .mappings
                    .iter_mut()
                    .find(|m| m.source == from && m.destination == to)
                    .unwrap();
                mapping.properties.rule.window = PlasticityWindow::new(window).unwrap();
                let slots = mapping.source_slots;
                mapping.empty(slots, slots, slots);
                brain.engine.rayon_data.memory_areas.standard_32_bit.areas[0].count_again = true;
            }
        }
        // The inputs of this row and the reward that the old core had one burst earlier, as the new core runs one burst later
        if let Some(reward_row) = reward_row {
            set_reward(&mut brain, row == reward_row + 1);
        }
        hold_learning_back(&mut brain, MEM, MEM, properties.rule.window.bursts(), row);
        tick(&mut brain, &pattern(&old.input));
        // Compare the state after the burst before, which is the end of row `row - 1` of the old core
        if row >= 1 {
            let (old_row, expected_burst) = (row - 1, &trace.bursts[row - 1]);
            if let Some(list) = &expected_burst.synapses {
                old_links = list.iter().map(|line| old_link(line)).collect();
            }
            let mut expected_links = old_links.clone();
            expected_links.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let mut expected_memory: Vec<(u32, bool)> = expected_burst.memory.iter().map(|line| old_memory(line)).collect();
            if promoted_late.contains(&old_row) {
                let before = &trace.bursts[old_row - 1];
                expected_memory = before.memory.iter().map(|line| old_memory(line)).collect();
                // Memories made in this row are still short-term, as in the row before there were none of them
                for line in &expected_burst.memory {
                    let (label, _) = old_memory(line);
                    if !expected_memory.iter().any(|(known, _)| *known == label) {
                        expected_memory.push((label, false));
                    }
                }
            }
            expected_memory.sort();
            // Which memories fired in this burst of the new engine, as the old trace labels them
            let births: Vec<(usize, u32)> = memories(&brain, MEM).into_iter().map(|(slot, birth, _)| (slot, birth + 1)).collect();
            let mut now_fires: Vec<u32> = memory_fires(&brain, MEM)
                .into_iter()
                .map(|slot| births.iter().find(|(place, _)| *place == slot).expect("a memory that fired is in use").1)
                .collect();
            now_fires.sort_unstable();
            let old_fires = |kind: &str| -> Vec<u32> {
                let mut found: Vec<u32> = expected_burst
                    .fired
                    .get(kind)
                    .map_or_else(Vec::new, |labels| labels.iter().map(|label| old_label(label)).collect());
                found.sort_unstable();
                found
            };
            if now_fires != old_fires("mem") {
                differences.push(format!("row {old_row}: memories fired {now_fires:?} against {:?}", old_fires("mem")));
            }
            if old_row < twin_rows {
                let mut twin_fires: Vec<u32> = memory_fires(&brain, TWIN).into_iter().map(|slot| slot as u32).collect();
                twin_fires.sort_unstable();
                if twin_fires != old_fires("twin") {
                    differences.push(format!("row {old_row}: twin fired {twin_fires:?} against {:?}", old_fires("twin")));
                }
            }
            let (now_memory, now_links) = new_state(&mut brain);
            if now_memory != expected_memory || (now_links != expected_links) {
                differences.push(format!(
                    "row {old_row}: memories {now_memory:?} against {expected_memory:?}, links {now_links:?} against {expected_links:?}"
                ));
            }
        }
    }
    differences
}

#[test]
fn the_old_traces_of_associative_stdp_and_rstdp_match_burst_by_burst() {
    let stdp = |threshold| MemorySpec {
        depth: 1,
        slots: 64,
        lifespan: 80,
        threshold,
        uniform: true,
        damped: true,
        psp: 4.0,
    };
    let mut settings = props(3, 20, 5, 1, PlasticityMode::CoFiring);
    settings.rule.max_weight = Some(100.0);
    // The old core changes `replay_trigger` to `recall_only` at row 23, which the new core has no setting for: the twin counts up to there
    play_old_trace("assoc_stdp", settings, stdp(80), None, &[], Some((37, 2)), 23);

    let mut settings = props(3, 20, 5, 1, PlasticityMode::RewardGated);
    settings.rule.max_weight = Some(100.0);
    settings.rule.trace_decay_bursts = 10;
    play_old_trace("assoc_rstdp", settings, stdp(1000), Some(16), &[16], None, usize::MAX);
}

/// The comparison with the old traces is sharp: a step of learning that is smaller, and sends that arrive one burst late, make it fail
#[test]
fn the_comparison_with_the_old_traces_fails_for_a_changed_step_and_for_sends_one_burst_late() {
    let spec = |threshold| MemorySpec {
        depth: 1,
        slots: 64,
        lifespan: 80,
        threshold,
        uniform: true,
        damped: true,
        psp: 4.0,
    };
    let rule = |multiplier: i8| {
        let mut settings = props(3, 20, multiplier, 1, PlasticityMode::CoFiring);
        settings.rule.max_weight = Some(100.0);
        settings
    };
    let right = old_trace_differences("assoc_stdp", rule(5), SynapticDelay::SHORTEST, spec(80), None, &[], Some((37, 2)), 23);
    assert!(right.is_empty(), "{right:?}");
    for (what, multiplier, delay) in [
        ("a step of 4 x 20", 4, SynapticDelay::SHORTEST),
        ("sends one burst late", 5, SynapticDelay::new(2).unwrap()),
    ] {
        let differences = old_trace_differences("assoc_stdp", rule(multiplier), delay, spec(80), None, &[], Some((37, 2)), 23);
        assert!(!differences.is_empty(), "{what}: the comparison found nothing");
    }
}

/// Rule 21 (design 26.9): a recalled memory counts for a new link only if the mapping's window is longer than its area's temporal depth.
fn recalled_destination_gets_a_link_from_a_new_source(window: u16) -> bool {
    let mut brain = two_memories(MemorySpec::plain(), MemorySpec::plain(), props(window, 1, 3, 1, PlasticityMode::CoFiring));
    // Burst 2: both fire by their patterns, and the first link is made
    tick(&mut brain, &[(UP, 0), (UP2, 0)]);
    quiet(&mut brain, 8);
    // The first source fires again in burst 11, so that the destination memory is recalled in burst 12. In burst 10 a new source is made, which
    // fires in burst 12 by its pattern. Nothing in the last bursts fires the destination memory by its pattern
    tick(&mut brain, &[(UP, 0)]);
    tick(&mut brain, &[(UP, 2)]);
    quiet(&mut brain, 1);
    assert_eq!(memory_fires(&brain, MEM), [0], "the first source fires by its pattern in burst 11");
    quiet(&mut brain, 1);
    assert_eq!(memory_fires(&brain, MEM2), [0], "the destination memory is recalled in burst 12");
    assert_eq!(memory_fires(&brain, MEM), [1], "the new source fires by its pattern in burst 12");
    links(&mut brain, MEM, MEM2).iter().any(|row| (row.1, row.3) == (1, 0))
}

#[test]
fn a_recalled_memory_counts_for_a_new_link_only_if_the_window_is_longer_than_the_depth_of_its_area() {
    // Depth 1: a window of 1 is not longer, so only fires by a pattern count. A window of 2 or 3 is longer, so every fire in it counts
    assert!(!recalled_destination_gets_a_link_from_a_new_source(1));
    assert!(recalled_destination_gets_a_link_from_a_new_source(2));
    assert!(recalled_destination_gets_a_link_from_a_new_source(3));
}

/// With a window of `W` bursts, nothing is made in bursts 1 to `W - 1` and the first link is made in burst `W`.
#[test]
fn learning_starts_in_the_burst_in_which_the_window_is_covered() {
    for window in [3u16, 4, 6, 9] {
        let mut brain = ord_brain(props(window, 1, 3, 1, PlasticityMode::CoFiring));
        for burst in 1..=usize::from(window) + 2 {
            tick(&mut brain, &[(UP, 0), (ORD, 0)]);
            let made = links(&mut brain, MEM, ORD).len();
            if burst < usize::from(window) {
                assert_eq!(made, 0, "window {window}: a link in burst {burst}");
            } else if burst == usize::from(window) {
                assert!(
                    made > 0,
                    "window {window}: no link in burst {burst}, in which the window is first covered"
                );
            }
        }
    }
}

//endregion

//region The rules, one by one

/// A memory area that learns links into an ordinary area of three neurons
fn ord_brain(properties: SMV2VPlasticDataAxonBundleProperties) -> Brain {
    ord_brain_of(MemorySpec::plain(), properties)
}

fn ord_brain_of(spec: MemorySpec, properties: SMV2VPlasticDataAxonBundleProperties) -> Brain {
    let mut brain = scene(spec);
    brain.add(ORD, 3, Kind::Input, 1.0);
    learned(&mut brain, MEM, ORD, properties);
    brain
}

/// The pattern of burst 0 makes its memory fire in burst 2, and `fires` fire then too
fn first_fire(brain: &mut Brain, fires: &[(usize, usize)]) {
    tick(brain, &[(UP, 0)]);
    quiet(brain, 1);
    tick(brain, fires);
    assert_eq!(memory_fires(brain, MEM), [0], "the memory fires two bursts after its pattern");
}

fn destinations(rows: &[LinkRow]) -> Vec<u32> {
    rows.iter().map(|row| row.2).collect()
}

#[test]
fn new_links_start_at_one_step_and_only_to_neurons_that_fired_themselves() {
    // Rule 4: the step up is 1 x 3, a neuron that did not fire gets none, and the trace starts at 0
    let mut brain = ord_brain(props(3, 1, 3, 1, PlasticityMode::CoFiring));
    first_fire(&mut brain, &[(ORD, 0), (ORD, 2)]);
    assert_eq!(links(&mut brain, MEM, ORD), [(0, 0, 0, 0, 3.0, 0.0), (0, 0, 2, 0, 3.0, 0.0)]);
    // A pair that has a link gets no second one, and nothing is made without a fire of a pattern
    quiet(&mut brain, 3);
    assert_eq!(destinations(&links(&mut brain, MEM, ORD)), [0, 2]);

    // A step up of 0 makes none
    let mut brain = ord_brain(props(3, 1, 0, 1, PlasticityMode::CoFiring));
    first_fire(&mut brain, &[(ORD, 0)]);
    assert!(links(&mut brain, MEM, ORD).is_empty());
}

#[test]
fn a_mapping_that_waits_for_reward_makes_links_only_while_the_reward_is_above_0_and_keeps_both_memories() {
    for reward in [false, true] {
        let mut brain = ord_brain(props(3, 1, 3, 1, PlasticityMode::RewardGated));
        give_reward_list(&mut brain, MEM, ORD);
        set_reward(&mut brain, false);
        tick(&mut brain, &[(UP, 0)]);
        quiet(&mut brain, 1);
        set_reward(&mut brain, reward);
        tick(&mut brain, &[(ORD, 1)]);
        quiet(&mut brain, 2);
        let rows = links(&mut brain, MEM, ORD);
        assert_eq!(rows.len(), usize::from(reward), "reward {reward}");
        // Rule 5: the reward that made the link makes the memory at its source long-term, which phase 1 does in the burst after
        assert_eq!(memories(&brain, MEM), [(0, 0, reward)], "reward {reward}");
    }
}

#[test]
fn a_link_into_an_ordinary_area_counts_both_as_fired_when_any_neuron_of_the_area_fired() {
    // Rule 22a, with a window of 1 burst so that only the burst of the fire counts
    let mut brain = ord_brain(props(1, 1, 3, 1, PlasticityMode::CoFiring));
    first_fire(&mut brain, &[(ORD, 0)]);
    assert_eq!(links(&mut brain, MEM, ORD), [(0, 0, 0, 0, 3.0, 0.0)]);
    // Nothing fires: nothing changes, and one-sided firing never weakens
    tick(&mut brain, &[(UP, 0)]);
    assert_eq!(links(&mut brain, MEM, ORD), [(0, 0, 0, 0, 3.0, 0.0)]);
    // The memory fires again, and only another neuron of the area does. The link learns as if its own had
    tick(&mut brain, &[]);
    tick(&mut brain, &[(ORD, 1)]);
    assert_eq!(memory_fires(&brain, MEM), [0]);
    assert_eq!(links(&mut brain, MEM, ORD)[0], (0, 0, 0, 0, 6.0, 1.0));
}

#[test]
fn a_link_sends_with_the_weight_from_before_the_burst_and_inhibiting_links_send_below_0() {
    for is_inhibitory in [false, true] {
        let mut properties = props(3, 1, 3, 1, PlasticityMode::CoFiring);
        properties.is_inhibitory = is_inhibitory;
        let mut brain = ord_brain_of(
            MemorySpec {
                psp: 2.0,
                ..MemorySpec::plain()
            },
            properties,
        );
        first_fire(&mut brain, &[(ORD, 0)]);
        // The memory fires again in burst 5, and the link learns in every burst of the window
        tick(&mut brain, &[(UP, 0)]);
        quiet(&mut brain, 1);
        let before = links(&mut brain, MEM, ORD)[0].4;
        tick(&mut brain, &[(ORD, 0)]);
        assert_eq!(memory_fires(&brain, MEM), [0]);
        // The area sends its strength, 2, times the weight
        let sent = 2.0 * before;
        assert!(sent > 0.0);
        assert_eq!(
            input_of(&brain, ORD, 0, 0),
            if is_inhibitory { -sent } else { sent },
            "inhibitory {is_inhibitory}"
        );
        assert_eq!(input_of(&brain, ORD, 1, 0), 0.0);
        assert_ne!(links(&mut brain, MEM, ORD)[0].4, before, "the link learned in this burst, after it sent");
        // Written in every burst, also with 0
        tick(&mut brain, &[]);
        assert_eq!(input_of(&brain, ORD, 0, 0), 0.0);
    }
}

//endregion

//region Memories at both ends, in reused slots

pub(super) const DRV: usize = 6;

/// Two memory areas that watch a source each, and a learned mapping from the first to the second
pub(super) fn two_memories(source_spec: MemorySpec, destination_spec: MemorySpec, properties: SMV2VPlasticDataAxonBundleProperties) -> Brain {
    let mut brain = scene(source_spec);
    brain.add(UP2, 4, Kind::Input, 1.0);
    add_memory_with(&mut brain, MEM2, destination_spec);
    brain.add_memory_input(MEM2, UP2);
    learned(&mut brain, MEM, MEM2, properties);
    brain
}

fn inverse_of(brain: &Brain, id: usize, slot: usize) -> f32 {
    let table = data(brain).table_cortical.cortical_lookups.get(brain.area(id)).unwrap();
    data(brain).neuron_model_data.feagi_legacy_memory_32_bit.store()[table.model_neuron_quant_start.quant_to_usize() + slot]
        .inversed_outgoing_connection_count
        .deref()
}

#[test]
fn a_destination_memory_replaced_in_its_slot_inherits_no_links_and_gets_nothing_sent() {
    let mut brain = two_memories(
        MemorySpec::plain(),
        MemorySpec {
            slots: 1,
            ..MemorySpec::plain()
        },
        props(3, 1, 3, 1, PlasticityMode::CoFiring),
    );
    // The source fires in every burst from burst 2 on. Both memories are made in burst 1 and fire in burst 2
    tick(&mut brain, &[(UP, 0), (UP2, 0)]);
    tick(&mut brain, &[(UP, 0)]);
    tick(&mut brain, &[(UP, 0)]);
    assert_eq!(links(&mut brain, MEM, MEM2), [(0, 0, 0, 0, 3.0, 0.0)]);
    tick(&mut brain, &[(UP, 0), (UP2, 1)]);
    assert!(input_of(&brain, MEM2, 0, 0) > 0.0, "the link sends to the memory it was made for");
    // The other pattern takes the only slot of the destination in burst 4. The link is freed before anything is sent
    tick(&mut brain, &[(UP, 0)]);
    assert_eq!(memories(&brain, MEM2), [(0, 1, false)], "birth number 1 is in slot 0 now");
    assert_eq!(memory_fires(&brain, MEM), [0]);
    assert_eq!(input_of(&brain, MEM2, 0, 0), 0.0, "nothing is sent to the new memory");
    assert!(links(&mut brain, MEM, MEM2).is_empty());
    // The new memory may get a link of its own
    tick(&mut brain, &[(UP, 0)]);
    assert_eq!(
        links(&mut brain, MEM, MEM2).iter().map(|row| (row.1, row.3)).collect::<Vec<_>>(),
        [(0, 1)]
    );
}

#[test]
fn a_source_memory_replaced_in_its_slot_inherits_no_links_and_no_count() {
    let spec = MemorySpec {
        slots: 1,
        uniform: false,
        ..MemorySpec::plain()
    };
    let mut brain = ord_brain_of(spec, props(3, 1, 3, 1, PlasticityMode::CoFiring));
    first_fire(&mut brain, &[(ORD, 0), (ORD, 1)]);
    assert_eq!(links(&mut brain, MEM, ORD).len(), 2);
    quiet(&mut brain, 1);
    assert_eq!(inverse_of(&brain, MEM, 0), 0.5, "two links leave the neuron");
    // Another pattern takes the slot in burst 4
    tick(&mut brain, &[(UP, 2)]);
    quiet(&mut brain, 1);
    assert_eq!(memories(&brain, MEM), [(0, 1, false)]);
    assert!(links(&mut brain, MEM, ORD).is_empty(), "the links of the memory before it are gone");
    quiet(&mut brain, 1);
    assert_eq!(inverse_of(&brain, MEM, 0), 1.0, "and so is its count");
    // It makes links of its own when it fires, in burst 6
    quiet(&mut brain, 1);
    tick(&mut brain, &[(ORD, 2)]);
    assert_eq!(links(&mut brain, MEM, ORD).iter().map(|row| (row.1, row.2)).collect::<Vec<_>>(), [(1, 2)]);
}

#[test]
fn a_note_that_made_a_memory_long_term_is_not_read_again_by_the_one_in_its_slot_after() {
    let spec = MemorySpec {
        slots: 1,
        ..MemorySpec::plain()
    };
    let mut brain = ord_brain_of(spec, props(3, 1, 3, 1, PlasticityMode::RewardGated));
    give_reward_list(&mut brain, MEM, ORD);
    set_reward(&mut brain, true);
    first_fire(&mut brain, &[(ORD, 0)]);
    quiet(&mut brain, 1);
    assert_eq!(memories(&brain, MEM), [(0, 0, true)], "the reward made it long-term");
    set_reward(&mut brain, false);
    // Another pattern replaces it. A note that was never cleared would make this one long-term too
    tick(&mut brain, &[(UP, 2)]);
    quiet(&mut brain, 4);
    assert_eq!(memories(&brain, MEM), [(0, 1, false)]);
}

#[test]
fn when_a_destination_memory_goes_the_source_still_divides_by_the_old_count_for_one_burst() {
    // Section 25.7: the count changes in phase 1 of the burst after, so in the burst the destination goes, the other link gets a little less
    let source = MemorySpec {
        uniform: false,
        psp: 2.0,
        ..MemorySpec::plain()
    };
    let destination = MemorySpec {
        lifespan: 6,
        ..MemorySpec::plain()
    };
    let mut brain = two_memories(source, destination, props(3, 1, 3, 1, PlasticityMode::CoFiring));
    // The first destination memory is seen once, the second in every burst, and the source in every burst
    tick(&mut brain, &[(UP, 0), (UP2, 0)]);
    let weight_of_second = |brain: &mut Brain| links(brain, MEM, MEM2).iter().find(|row| row.3 == 1).map(|row| row.4);
    let mut found = false;
    for _ in 0..30 {
        let before = weight_of_second(&mut brain);
        let had_two = links(&mut brain, MEM, MEM2).len() == 2;
        tick(&mut brain, &[(UP, 0), (UP2, 1)]);
        if !(had_two && links(&mut brain, MEM, MEM2).len() == 1) {
            continue;
        }
        // The burst in which the first goes. The source sends its strength, 2, divided by the count of the burst before, 2
        assert_eq!(inverse_of(&brain, MEM, 0), 0.5);
        assert_eq!(
            input_of(&brain, MEM2, 1, 0),
            before.unwrap() * 1.0,
            "divided by 2, as there were two links when it fired"
        );
        // One burst later the count is 1
        let before = weight_of_second(&mut brain).unwrap();
        tick(&mut brain, &[(UP, 0), (UP2, 1)]);
        assert_eq!(inverse_of(&brain, MEM, 0), 1.0);
        assert_eq!(input_of(&brain, MEM2, 1, 0), before * 2.0);
        found = true;
        break;
    }
    assert!(found, "the first destination memory went while the other stayed");
}

//endregion

//region Freezing, a full store, several mappings, delays and refusals

fn set_frozen(brain: &mut Brain, id: usize, is_frozen: bool) {
    let start = data(brain)
        .table_cortical
        .cortical_lookups
        .get(brain.area(id))
        .unwrap()
        .model_cortical_quant_start;
    brain
        .engine
        .rayon_data
        .cortical_model_data
        .feagi_legacy_memory_32_bit
        .get_mut(start)
        .unwrap()
        .internal
        .is_learning_frozen = is_frozen;
}

/// A link from the first memory of the source to the first of the destination. Then, if `frozen` names an end, it is frozen, by its switch or
/// by a modulator, and patterns come that would make a link learn and make new ones at that end. Gives the links before and after
fn freeze_case(frozen: Option<usize>, by_modulator: bool) -> (Vec<LinkRow>, Vec<LinkRow>) {
    let mut brain = two_memories(MemorySpec::plain(), MemorySpec::plain(), props(3, 1, 3, 1, PlasticityMode::CoFiring));
    brain.add(DRV, 1, Kind::Input, 1.0);
    tick(&mut brain, &[(UP, 0), (UP2, 0)]);
    quiet(&mut brain, 8);
    let before = links(&mut brain, MEM, MEM2);
    assert_eq!(before.len(), 1);
    let mut driver = vec![];
    if let Some(end) = frozen {
        if by_modulator {
            let modulator = super::combined_tests::modulator(
                brain.area(DRV),
                ModulatorKind::MemoryFreeze,
                100.0,
                ModulatorStrength::Fixed,
                ModulatorTiming::EVERY_FIRE,
            );
            let target = brain.area(end);
            super::combined_tests::modulate(&mut brain.engine, vec![], Some((modulator, target)));
            driver = vec![(DRV, 0)];
            tick(&mut brain, &driver);
            tick(&mut brain, &driver);
        } else {
            set_frozen(&mut brain, end, true);
        }
    }
    // Known patterns at both ends: the link would learn. A new one at the source, and one at the destination: new links would be made
    for fires in [&[(UP, 0), (UP2, 0)][..], &[(UP, 1), (UP2, 0)], &[(UP, 0), (UP2, 1)]] {
        let fires: Vec<_> = fires.iter().copied().chain(driver.iter().copied()).collect();
        tick(&mut brain, &fires);
        for _ in 0..4 {
            tick(&mut brain, &driver);
        }
    }
    (before, links(&mut brain, MEM, MEM2))
}

#[test]
fn a_memory_area_frozen_at_either_end_stops_its_links_learning_and_making_new_ones() {
    let (before, after) = freeze_case(None, false);
    assert_ne!(
        before, after,
        "without a freeze the link learns and others are made, so the case shows something"
    );
    assert!(after.len() > 1);
    for frozen in [MEM, MEM2] {
        for by_modulator in [false, true] {
            let (before, after) = freeze_case(Some(frozen), by_modulator);
            assert_eq!(before, after, "frozen end {frozen}, by modulator {by_modulator}");
        }
    }
}

fn filled(brain: &mut Brain) -> u32 {
    let edit: crate::burst_basis::connectome_editing::ConnectomeEditEnum<Fiq> = crate::burst_basis::connectome_editing::ConnectomeEditQueryMetrics.into();
    match block_on_thread(brain.engine.run_connectome_edit(edit)) {
        Ok(ConnectomeEditResultantEnum::QueryMetrics(metrics)) => metrics.0.learned_mappings_filled,
        _ => panic!("the engine answered with something else"),
    }
}

#[test]
fn a_full_store_refuses_counts_goes_on_learning_and_is_reported_once() {
    let mut brain = scene(MemorySpec::plain());
    brain.add(ORD, 3, Kind::Input, 1.0);
    brain.add(DRV, 3, Kind::Input, 1.0);
    try_learned(
        &mut brain,
        MEM,
        ORD,
        props(3, 1, 3, 1, PlasticityMode::CoFiring),
        SynapticDelay::SHORTEST,
        Some(2),
    )
    .unwrap();
    learned(&mut brain, MEM, DRV, props(3, 1, 3, 1, PlasticityMode::CoFiring));
    assert_eq!(filled(&mut brain), 0);
    first_fire(&mut brain, &[(ORD, 0), (ORD, 1), (ORD, 2), (DRV, 0)]);
    let rows = links(&mut brain, MEM, ORD);
    assert_eq!(rows.len(), 2, "two links fit");
    let first = report(&mut brain, MEM, ORD).unwrap();
    assert_eq!((first.links, first.most_links, first.was_ever_full), (2, 2, true));
    assert_eq!(first.links_refused, 1);
    assert_eq!(filled(&mut brain), 1);
    // A mapping with no limit of its own holds the default
    let other = report(&mut brain, MEM, DRV).unwrap();
    assert_eq!(
        (other.most_links, other.was_ever_full),
        (super::learned_links::DEFAULT_MOST_LEARNED_LINKS, false)
    );
    // The links it has go on learning, the refusals go on being counted, and it is reported once
    tick(&mut brain, &[(UP, 0)]);
    quiet(&mut brain, 1);
    tick(&mut brain, &[(ORD, 0), (ORD, 1), (ORD, 2)]);
    let later = links(&mut brain, MEM, ORD);
    assert_eq!(
        later.iter().map(|row| row.2).collect::<Vec<_>>(),
        rows.iter().map(|row| row.2).collect::<Vec<_>>()
    );
    assert_ne!(later, rows, "the links learned");
    assert!(report(&mut brain, MEM, ORD).unwrap().links_refused > 1);
    assert_eq!(filled(&mut brain), 1);
    // Removing the area does not lower what was counted
    let (memory, ordinary) = (brain.area(MEM), brain.area(ORD));
    brain.remove(ORD);
    assert_eq!(report_of(&mut brain, memory, ordinary), None);
    assert_eq!(filled(&mut brain), 1);
}

/// The destinations in the reply to a range of learned mappings, or how long the range was if the engine refused it
fn counted_destinations(brain: &mut Brain, mappings: core::ops::Range<u32>) -> Result<Vec<Area>, u32> {
    let edit: crate::burst_basis::connectome_editing::ConnectomeEditEnum<Fiq> = ConnectomeEditQueryLearnedSynapseCounts { mappings }.into();
    assert!(!edit.pauses_bursting());
    match block_on_thread(brain.engine.run_connectome_edit(edit)) {
        Ok(ConnectomeEditResultantEnum::QueryLearnedSynapseCounts(reply)) => Ok(reply.0.iter().map(|held| held.destination).collect()),
        Err(ConnectomeEditError::LearnedMappingRangeTooLong(asked)) => Err(asked),
        _ => panic!("the engine answered with something else"),
    }
}

#[test]
fn a_range_of_learned_mappings_is_counted_and_a_range_longer_than_a_reply_is_refused() {
    const FIRST: usize = 100;
    let capacity = LEARNED_SYNAPSES_REPLY_CAPACITY as u32;
    let mut brain = scene(MemorySpec::plain());
    assert_eq!(counted_destinations(&mut brain, 0..capacity), Ok(vec![]), "there is no learned mapping yet");
    for id in FIRST..=FIRST + LEARNED_SYNAPSES_REPLY_CAPACITY {
        brain.add(id, 1, Kind::Input, 1.0);
        learned(&mut brain, MEM, id, props(3, 1, 3, 1, PlasticityMode::CoFiring));
    }
    let added: Vec<Area> = (FIRST..=FIRST + LEARNED_SYNAPSES_REPLY_CAPACITY).map(|id| brain.area(id)).collect();

    assert_eq!(counted_destinations(&mut brain, 0..capacity), Ok(added[..LEARNED_SYNAPSES_REPLY_CAPACITY].to_vec()));
    assert_eq!(counted_destinations(&mut brain, capacity..2 * capacity), Ok(added[LEARNED_SYNAPSES_REPLY_CAPACITY..].to_vec()));
    assert_eq!(counted_destinations(&mut brain, 3..7), Ok(added[3..7].to_vec()));
    assert_eq!(counted_destinations(&mut brain, 7..7), Ok(vec![]));
    assert_eq!(counted_destinations(&mut brain, core::ops::Range { start: 7, end: 3 }), Ok(vec![]));
    assert_eq!(counted_destinations(&mut brain, 10 * capacity..11 * capacity), Ok(vec![]));
    assert_eq!(counted_destinations(&mut brain, u32::MAX - 1..u32::MAX), Ok(vec![]));
    assert_eq!(counted_destinations(&mut brain, 0..capacity + 1), Err(capacity + 1));
}

#[test]
fn two_mappings_from_one_area_share_its_count_and_a_delay_holds_the_arrival_back() {
    let spec = MemorySpec {
        uniform: false,
        ..MemorySpec::plain()
    };
    let mut brain = scene(spec);
    brain.add(ORD, 3, Kind::Input, 1.0);
    brain.add(DRV, 3, Kind::Input, 1.0);
    learned(&mut brain, MEM, ORD, props(3, 1, 3, 1, PlasticityMode::CoFiring));
    learned(&mut brain, MEM, DRV, props(3, 1, 3, 1, PlasticityMode::CoFiring));
    first_fire(&mut brain, &[(ORD, 0), (DRV, 1)]);
    quiet(&mut brain, 1);
    assert_eq!((links(&mut brain, MEM, ORD).len(), links(&mut brain, MEM, DRV).len()), (1, 1));
    assert_eq!(inverse_of(&brain, MEM, 0), 0.5, "the count is the sum over both mappings");

    for delay in [1u8, 3] {
        let mut brain = scene(MemorySpec::plain());
        brain.add(ORD, 3, Kind::Relay, 1.0);
        brain.link(UP, ORD);
        try_learned(
            &mut brain,
            MEM,
            ORD,
            props(3, 1, 3, 1, PlasticityMode::CoFiring),
            SynapticDelay::new(delay).unwrap(),
            None,
        )
        .unwrap();
        // Ordinary synapses and the learned slot into the same neurons: the memory fires again in burst 5
        first_fire(&mut brain, &[(ORD, 0)]);
        tick(&mut brain, &[(UP, 0)]);
        let mut fired_at = vec![];
        for burst in 3..12 {
            if burst > 3 {
                tick(&mut brain, &[]);
            }
            if super::combined_tests::fired(&brain.engine, brain.area(ORD)).contains(&0) {
                fired_at.push(burst);
            }
        }
        // The learned link sends in burst 5 and arrives `delay` bursts later, the neuron fires on it then (and the ordinary synapse made it
        // fire in burst 4)
        let arrival = 5 + usize::from(delay);
        assert!(fired_at.contains(&arrival), "delay {delay}: fired in {fired_at:?}");
        assert!(
            (6..arrival).all(|burst| !fired_at.contains(&burst)),
            "delay {delay}: fired in {fired_at:?}"
        );
    }
}

#[test]
fn the_step_that_adds_a_mapping_checks_everything_before_it_changes_anything() {
    let mut brain = scene(MemorySpec::plain());
    brain.add(ORD, 3, Kind::Input, 1.0);
    let good = props(3, 1, 3, 1, PlasticityMode::CoFiring);
    let delay = SynapticDelay::SHORTEST;
    let slots = |brain: &Brain| {
        brain.engine.connectome_allocator.cortical_areas[brain.area(ORD).quant_to_usize()]
            .as_ref()
            .unwrap()
            .learned_incoming
            .len()
    };
    let error = |brain: &mut Brain, from, to, properties| try_learned(brain, from, to, properties, delay, None).unwrap_err();
    assert!(matches!(
        error(&mut brain, UP, ORD, good.clone()),
        RemoveError::LearnedMappingSourceNotMemory(_)
    ));
    let mut not_associative = good.clone();
    not_associative.rule.is_associative = false;
    assert!(matches!(
        error(&mut brain, MEM, ORD, not_associative),
        RemoveError::LearnedMappingNotAssociative
    ));
    let mut refused = good.clone();
    refused.rule.learning_rate = 0.0;
    assert!(matches!(
        error(&mut brain, MEM, ORD, refused),
        RemoveError::LearnedMappingSettingsRefused(_)
    ));
    assert_eq!(slots(&brain), 0, "nothing was changed");
    learned(&mut brain, MEM, ORD, good.clone());
    assert!(matches!(error(&mut brain, MEM, ORD, good.clone()), RemoveError::LearnedMappingExists));
    assert_eq!(slots(&brain), 1);
    // The memory limit comes before the first change too
    brain.add(DRV, 3, Kind::Input, 1.0);
    let held = brain.engine.rayon_data.estimate_held().needed();
    brain.engine.connectome_allocator.set_most_bytes(held);
    let refusal = error(&mut brain, MEM, DRV, good.clone());
    assert!(matches!(refusal, RemoveError::WouldExceedMemory { .. }), "{refusal}");
    assert!(brain.engine.rayon_data.learned_links(brain.area(MEM), brain.area(DRV)).is_none());
    // A memory area sends only through learned mappings
    brain.engine.connectome_allocator.set_most_bytes(u64::MAX);
    let step = crate::burst_basis::connectome_reshaping::ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
        source_index: brain.area(MEM),
        destination_index: brain.area(ORD),
        synaptogenesis: super::combined_tests::connect_data(MEMORY_SLOTS, 3),
        delay,
    };
    match block_on_thread(brain.engine.run_connectome_edit(step.into())) {
        Err(ConnectomeEditError::ConnectomeReshapingError(RemoveError::MappingSourceIsMemory(_))) => {}
        _ => panic!("an ordinary mapping out of a memory area is refused"),
    }
}

#[test]
fn a_memory_area_with_learned_mappings_takes_a_formation_modulator_and_keeps_its_links() {
    let mut brain = ord_brain(props(3, 1, 3, 1, PlasticityMode::CoFiring));
    brain.add(DRV, 1, Kind::Input, 1.0);
    first_fire(&mut brain, &[(ORD, 0)]);
    let before = links(&mut brain, MEM, ORD);
    assert_eq!(before.len(), 1);
    let modulator = super::combined_tests::modulator(
        brain.area(DRV),
        ModulatorKind::MemoryFormation,
        -100.0,
        ModulatorStrength::Fixed,
        ModulatorTiming::EVERY_FIRE,
    );
    let target = brain.area(MEM);
    super::combined_tests::modulate(&mut brain.engine, vec![], Some((modulator, target)));
    assert_eq!(links(&mut brain, MEM, ORD).len(), 1, "the step leaves the links");
    // While the modulator blocks formation no memory is made, and the links go on sending
    for _ in 0..2 {
        tick(&mut brain, &[(DRV, 0)]);
    }
    tick(&mut brain, &[(DRV, 0), (UP, 1)]);
    tick(&mut brain, &[(DRV, 0), (UP, 0)]);
    tick(&mut brain, &[(DRV, 0)]);
    tick(&mut brain, &[(DRV, 0), (ORD, 0)]);
    assert_eq!(memories(&brain, MEM).len(), 1, "no new memory");
    assert!(input_of(&brain, ORD, 0, 0) > 0.0, "the link sent when its memory fired");
    assert_eq!(links(&mut brain, MEM, ORD).len(), 1);
}

/// A reward given by its driver reaches a learned mapping through the edit, one burst later, as in an axon bundle: without it nothing is learned
#[test]
fn a_learned_mapping_takes_its_reward_from_the_modulators_it_lists() {
    use crate::burst_basis::connectome_reshaping::{ConnectomeReshapeStepModulationReplace, LearnedMappingModulation};
    let run = |is_rewarded: bool| {
        let mut brain = ord_brain(props(3, 1, 3, 1, PlasticityMode::CoFiring));
        brain.add(DRV, 1, Kind::Input, 1.0);
        let reward = super::combined_tests::modulator(
            brain.area(DRV),
            ModulatorKind::Reward,
            100.0,
            ModulatorStrength::Fixed,
            ModulatorTiming::EVERY_FIRE,
        );
        let target = |destination| LearnedMappingModulation {
            source: brain.area(MEM),
            destination,
            list: ModulatorListIndex::new(1),
        };
        let replace = |learned_mappings| ConnectomeReshapeStepModulationReplace {
            modulators: vec![reward],
            lists: vec![vec![ModulatorIndex::new(0)]],
            areas: vec![],
            mappings: vec![],
            learned_mappings,
        };
        let (known, unknown) = (target(brain.area(ORD)), target(brain.area(UP)));
        let mut refusal = |wrong| match crate::basis::parallelism::block_on_thread(brain.engine.run_connectome_edit(replace(wrong).into())) {
            Err(ConnectomeEditError::ConnectomeReshapingError(error)) => error,
            _ => panic!("the engine refuses it"),
        };
        assert!(matches!(refusal(vec![unknown]), RemoveError::ModulationUnknownLearnedMapping(..)));
        assert!(matches!(refusal(vec![known, known]), RemoveError::ModulationTargetNamedTwice));
        super::combined_tests::edit(&mut brain.engine, replace(vec![known]).into());
        // The memory is made while the driver fires or not, and then its neuron and the destination fire together
        for burst in 0..12 {
            let mut fires = vec![];
            fires.extend((burst % 4 == 0).then_some((UP, 0)));
            fires.extend((burst % 4 == 2).then_some((ORD, 0)));
            fires.extend(is_rewarded.then_some((DRV, 0)));
            tick(&mut brain, &fires);
        }
        links(&mut brain, MEM, ORD)
    };
    assert_eq!(run(false), [], "no reward came, so no link was made");
    assert!(!run(true).is_empty());
}

#[test]
fn a_mapping_with_a_list_of_modulators_keeps_its_areas_from_being_removed_or_resized() {
    let mut brain = ord_brain(props(3, 1, 3, 1, PlasticityMode::CoFiring));
    // Only a learned mapping is attached to ORD
    assert!(matches!(brain.try_remove(ORD), Err(RemoveError::CorticalAreaStillConnected(_))));
    give_reward_list(&mut brain, MEM, ORD);
    let step = brain.resize_step(ORD, 5);
    assert!(matches!(brain.run_resize(step), Err(RemoveError::CorticalAreaStillConnected(_))));
    assert_eq!(links(&mut brain, MEM, ORD), []);
}

//endregion

//region Removing and resizing areas around learned mappings

const Y: usize = 8;

/// Learned mappings from two memory areas into ordinary areas, and from the first into the second. `skip` is an area that is left out, with
/// every mapping of it, and `silent` is a memory area that sends nothing, so that whatever happens to it changes no other area
fn world(skip: Option<usize>, silent: Option<usize>) -> Brain {
    let has = |id: usize| skip != Some(id);
    let mut brain = Brain::without_chance();
    brain.add(UP, 4, Kind::Input, 1.0);
    brain.add(UP2, 4, Kind::Input, 1.0);
    if has(ORD) {
        brain.add(ORD, 3, Kind::Input, 1.0);
    }
    brain.add(Y, 3, Kind::Input, 1.0);
    let spec = |id: usize| MemorySpec {
        slots: 16,
        lifespan: 30,
        threshold: 60,
        psp: if silent == Some(id) { 0.0 } else { 1.0 },
        ..MemorySpec::plain()
    };
    let mappings = || props(2, 1, 3, 1, PlasticityMode::CoFiring);
    if has(MEM) {
        add_memory_with(&mut brain, MEM, spec(MEM));
        brain.add_memory_input(MEM, UP);
    }
    if has(MEM2) {
        add_memory_with(&mut brain, MEM2, spec(MEM2));
        brain.add_memory_input(MEM2, UP2);
    }
    if has(MEM) && has(ORD) {
        learned(&mut brain, MEM, ORD, mappings());
    }
    if has(MEM) {
        learned(&mut brain, MEM, Y, mappings());
    }
    if has(MEM2) {
        learned(&mut brain, MEM2, Y, mappings());
    }
    if has(MEM) && has(MEM2) {
        learned(&mut brain, MEM, MEM2, mappings());
    }
    brain
}

fn remaining_mappings(skip: usize) -> Vec<(usize, usize)> {
    [(MEM, ORD), (MEM, Y), (MEM2, Y), (MEM, MEM2)]
        .into_iter()
        .filter(|(from, to)| *from != skip && *to != skip)
        .collect()
}

/// Runs `bursts` and checks, in every burst, that what a mapping into `to` sent is each fired source's weight from before the burst times
/// its strength, added up in the order of the links, in the slot of the mapping
fn run_checking_sends(brain: &mut Brain, bursts: usize, from: usize, to: usize, strength: f32) -> usize {
    let mut sends = 0;
    let place = brain
        .engine
        .rayon_data
        .learned_mappings
        .find(brain.area(from), brain.area(to))
        .unwrap()
        .place;
    for _ in 0..bursts {
        let before = links(brain, from, to);
        brain.run(1);
        let fired = memory_fires(brain, from);
        for neuron in 0..brain.placed(to).neurons {
            let mut expected = 0.0f32;
            for row in before.iter().filter(|row| row.2 as usize == neuron && fired.contains(&(row.0 as usize))) {
                expected += row.4 * strength;
                sends += 1;
            }
            assert_eq!(input_of(brain, to, neuron, place), expected, "neuron {neuron} of area {to}, slot {place}");
        }
    }
    sends
}

fn removal_is_as_if_it_never_was(skip: usize, silent: usize) {
    let mut edited = world(None, Some(silent));
    let mut reference = world(Some(skip), Some(silent));
    let first = edited.run(150);
    let first_reference = reference.run(150);
    let without = |fires: &[(usize, Vec<usize>)]| fires.iter().filter(|(area, _)| *area != skip).cloned().collect::<Vec<_>>();
    // The area that goes changes nothing in the others before it goes
    for (burst, (edited, reference)) in first.iter().zip(&first_reference).enumerate() {
        assert_eq!(without(edited), *reference, "before the removal: burst {burst}");
    }
    edited.remove(skip);
    edited.check_integrity();
    let second = edited.run(150);
    let second_reference = reference.run(150);
    super::area_removal_tests::compare_runs(&second, &second_reference, "after the removal");
    for (from, to) in remaining_mappings(skip) {
        assert_eq!(links(&mut edited, from, to), links(&mut reference, from, to), "links {from} to {to}");
        assert!(
            !links(&mut edited, from, to).is_empty() || (from, to) == (MEM, MEM2),
            "the mapping {from} to {to} learned something"
        );
    }
    for id in [MEM, MEM2] {
        if id != skip {
            assert_eq!(memories(&edited, id), memories(&reference, id));
        }
    }
    assert_eq!(
        edited.state().without(skip).without_inverse().without_spike_trains(),
        reference.state().without_inverse().without_spike_trains()
    );
    // Every mapping that stays sends into the slot it has now
    let mut sends = 0;
    for (from, to) in remaining_mappings(skip) {
        sends += run_checking_sends(&mut edited, 60, from, to, if silent == from { 0.0 } else { 1.0 });
    }
    assert!(sends > 0, "something was sent after the removal");
    edited.check_integrity();
}

#[test]
fn an_ordinary_destination_that_goes_takes_its_mapping_with_it() {
    removal_is_as_if_it_never_was(ORD, MEM);
}

#[test]
fn a_source_memory_that_goes_moves_the_slots_of_the_mappings_behind_it() {
    removal_is_as_if_it_never_was(MEM, MEM);
}

#[test]
fn a_memory_that_is_destination_and_source_goes_with_both() {
    removal_is_as_if_it_never_was(MEM2, MEM2);
}

#[test]
fn a_resized_ordinary_destination_empties_its_stores_and_the_sources_count_again() {
    let mut brain = world(None, None);
    brain.run(150);
    assert!(!links(&mut brain, MEM, ORD).is_empty());
    assert!(!links(&mut brain, MEM, Y).is_empty());
    let on_y = links(&mut brain, MEM, Y).len();
    brain.resize(ORD, 5);
    brain.check_integrity();
    assert!(links(&mut brain, MEM, ORD).is_empty());
    assert_eq!(links(&mut brain, MEM, Y).len(), on_y, "the others stay");
    // Nothing left of the old slots reaches the new neurons, and the sources count what they have left
    for neuron in 0..5 {
        assert_eq!(input_of(&brain, ORD, neuron, 0), 0.0);
    }
    brain.run(1);
    brain.run(150);
    brain.check_integrity();
    assert!(links(&mut brain, MEM, ORD).iter().all(|row| row.2 < 5));
    run_checking_sends(&mut brain, 60, MEM, ORD, 1.0);
}

//endregion

//region Threads

fn fnv(hash: u64, value: u64) -> u64 {
    (hash ^ value).wrapping_mul(0x0000_0100_0000_01b3)
}

/// A brain with several learned mappings and hundreds of memories. Gives what it did: the fires of every burst, the links with their weights
/// and traces, the memories, and the state of every area
type BusyRun = (u64, Vec<Vec<LinkRow>>, Vec<Vec<(usize, u32, bool)>>, String);

fn busy_brain_run() -> BusyRun {
    let mut brain = Brain::without_chance();
    brain.add(UP, 12, Kind::Input, 1.0);
    brain.add(UP2, 12, Kind::Input, 1.0);
    brain.add(ORD, 20, Kind::Input, 1.0);
    let spec = MemorySpec {
        slots: 600,
        lifespan: 200,
        threshold: 400,
        uniform: false,
        ..MemorySpec::plain()
    };
    add_memory_with(&mut brain, MEM, spec);
    add_memory_with(&mut brain, MEM2, MemorySpec { slots: 400, ..spec });
    brain.add_memory_input(MEM, UP);
    brain.add_memory_input(MEM2, UP2);
    let settings = || props(3, 1, 2, 1, PlasticityMode::CoFiring);
    for (from, to) in [(MEM, ORD), (MEM, MEM2), (MEM, MEM), (MEM2, ORD)] {
        try_learned(
            &mut brain,
            from,
            to,
            settings(),
            SynapticDelay::new(if to == ORD { 2 } else { 1 }).unwrap(),
            Some(4_000),
        )
        .unwrap();
    }
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for burst in brain.run(2_000) {
        for (area, neurons) in burst {
            hash = fnv(hash, area as u64);
            for neuron in neurons {
                hash = fnv(hash, neuron as u64);
            }
        }
    }
    let rows: Vec<Vec<LinkRow>> = [(MEM, ORD), (MEM, MEM2), (MEM, MEM), (MEM2, ORD)]
        .iter()
        .map(|(from, to)| links(&mut brain, *from, *to))
        .collect();
    let memories = vec![memories(&brain, MEM), memories(&brain, MEM2)];
    let state = format!("{:?}", brain.state());
    (hash, rows, memories, state)
}

#[test]
fn many_memories_and_mappings_give_the_same_bits_on_any_number_of_threads() {
    let run = |threads| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .build()
            .unwrap()
            .install(busy_brain_run)
    };
    let one = run(1);
    assert!(
        one.1.iter().all(|rows| rows.len() > 20),
        "every mapping learned many links: {:?}",
        one.1.iter().map(Vec::len).collect::<Vec<_>>()
    );
    assert!(one.2[0].len() > 100 && one.2[1].len() > 100, "hundreds of memories");
    for threads in [2, 8] {
        let other = run(threads);
        assert_eq!(one.0, other.0, "fires, {threads} threads");
        assert_eq!(one.1, other.1, "links, weights and traces, {threads} threads");
        assert_eq!(one.2, other.2, "memories, {threads} threads");
        assert!(one.3 == other.3, "charges and the rest of the state, {threads} threads");
    }
}

//endregion
