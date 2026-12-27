//! Putting one area to rest, and having one memory area forget, while every other area stays as it was

use super::area_removal_tests::{Brain, BrainState, Kind, Placed};
use super::learned_links_tests::{links, memories, props, quiet, tick, two_memories, MemorySpec, MEM, MEM2, UP, UP2};
use super::plastic_synapses_tests::{add_cortical_area, area_neurogenesis_with, fire, Fiq};
use crate::burst_cpu::neuron_model_dynamics::{CPUParallelNeuronDynamics, NeuronCPUParallelDynamics};
use crate::burst_basis::burst_engine::BurstEngine;
use crate::burst_basis::connectome_editing::{ConnectomeEditAreaReset, ConnectomeEditEnum, ConnectomeEditError, ConnectomeEditResultantEnum};
use crate::burst_basis::connectome_reshaping::ConnectomeReshapeStepCorticalAreaAdd;
use crate::burst_basis::connectome_reshaping::{ConnectomeReshapeError, ConnectomeReshapeStepMemoriesForget, ConnectomeReshapeStepResultantEnum};
use crate::connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::quant_standard_32_bit::NMFeagiAdvancedQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_advanced::quantizations::NMFeagiAdvancedQuantKind;
use crate::connectome_basis::neuron_models::neuron_models::feagi_advanced::{wrapped as advanced, NMFeagiAdvancedDataNeuronInternal};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantKind;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::{wrapped::Period, NMFeagiLegacyDataNeuronInternal};
use crate::connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::quant_standard_32_bit::NMFeagiSimpleQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_simple::quantizations::NMFeagiSimpleQuantKind;
use crate::connectome_basis::neuron_models::neuron_models::feagi_simple::{wrapped as simple, NMFeagiSimpleDataNeuronInternal};
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::PlasticityMode;
use crate::basis::neurons::CorticalAreaNeuronPotential;
use crate::basis::parallelism::block_on_thread;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

const INPUT: usize = 1;
/// Feeds itself, so it goes on firing without any input
const LOOP: usize = 2;
const SOURCE: usize = 3;
const DOWN: usize = 4;
const MEMORY: usize = 5;
/// Plays back what `MEMORY` saw in `SOURCE`
const TWIN: usize = 9;

fn brain() -> Brain {
    let mut brain = Brain::without_chance();
    brain.add(INPUT, 3, Kind::Input, 1.0);
    brain.add(LOOP, 5, Kind::Relay, 1.0);
    brain.add(SOURCE, 4, Kind::Relay, 1.0);
    brain.add(DOWN, 4, Kind::Relay, 1.0);
    brain.add_memory(MEMORY, 2);
    brain.link_delayed(INPUT, LOOP, SynapticDelay::new(3).unwrap());
    brain.link(LOOP, LOOP);
    brain.link(LOOP, DOWN);
    brain.link(INPUT, SOURCE);
    brain.learn(SOURCE, DOWN);
    brain.add_memory_input(MEMORY, SOURCE);
    brain.set_homeostat(LOOP);
    brain
}

fn reset(brain: &mut Brain, id: usize) -> Result<usize, ConnectomeEditError<Fiq>> {
    let edit: ConnectomeEditEnum<Fiq> = ConnectomeEditAreaReset { area: brain.area(id) }.into();
    assert!(edit.pauses_bursting());
    match block_on_thread(brain.engine.run_connectome_edit(edit))? {
        ConnectomeEditResultantEnum::AreaReset(answer) => Ok(answer.neurons.quant_to_usize()),
        _ => panic!("the engine answered with something else"),
    }
}

fn forget(brain: &mut Brain, id: usize) -> Result<u32, ConnectomeEditError<Fiq>> {
    let edit: ConnectomeEditEnum<Fiq> = ConnectomeReshapeStepMemoriesForget { memory_area: brain.area(id) }.into();
    assert!(edit.pauses_bursting());
    match block_on_thread(brain.engine.run_connectome_edit(edit))? {
        ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::MemoriesForget(answer)) => Ok(answer.memories),
        _ => panic!("the engine answered with something else"),
    }
}

fn fires_of(bursts: &[Vec<(usize, Vec<usize>)>], id: usize) -> usize {
    bursts
        .iter()
        .flatten()
        .filter(|(area, _)| *area == id)
        .map(|(_, neurons)| neurons.len())
        .sum()
}

fn silent(brain: &mut Brain, bursts: usize) -> Vec<Vec<(usize, Vec<usize>)>> {
    (0..bursts)
        .map(|_| {
            brain.run_silent(1);
            brain.fires()
        })
        .collect()
}

/// Fires by one input, then rests
const RESTING: usize = 6;
/// Keeps what it gets, and never fires
const CHARGING: usize = 7;
/// Gets its input some bursts late
const LATE: usize = 8;

fn add_with(brain: &mut Brain, id: usize, threshold: f32, is_accumulating: bool, rest: f32) {
    let cortical_area_neurogenesis = area_neurogenesis_with(3, 1.0, |properties| {
        properties.firing_threshold = CorticalAreaNeuronPotential::new(threshold);
        properties.is_accumulating_charge = is_accumulating;
        properties.refractory_period = Period::new(rest);
        properties.excitability = CorticalAreaNeuronPotential::QUANT_ONE;
    });
    let area = add_cortical_area(&mut brain.engine, ConnectomeReshapeStepCorticalAreaAdd { cortical_area_neurogenesis });
    brain.areas.push(Placed {
        id,
        area,
        neurons: 3,
        kind: Kind::Relay,
        psp: 1.0,
        leak: 0.0,
        homeostat: None,
    });
}

/// An input that has just reached `RESTING` and `CHARGING`, and is on its way to `LATE`
fn busy_brain() -> Brain {
    let mut brain = Brain::without_chance();
    brain.add(INPUT, 3, Kind::Input, 1.0);
    add_with(&mut brain, RESTING, 1.0, false, 20.0);
    add_with(&mut brain, CHARGING, 100.0, true, 0.0);
    add_with(&mut brain, LATE, 1.0, false, 0.0);
    brain.link(INPUT, RESTING);
    brain.link(INPUT, CHARGING);
    brain.link_delayed(INPUT, LATE, SynapticDelay::new(6).unwrap());
    let input = brain.area(INPUT);
    for neuron in 0..3 {
        fire(&mut brain.engine, &input, neuron);
    }
    brain.run_silent(2);
    brain
}

fn countdowns(brain: &Brain, id: usize) -> Vec<Period<f32>> {
    let data = &brain.engine.rayon_data;
    let start = data
        .table_cortical
        .cortical_lookups
        .get(brain.area(id))
        .unwrap()
        .model_neuron_quant_start
        .quant_to_usize();
    data.neuron_model_data.feagi_legacy_32_bit.store()[start..start + 3]
        .iter()
        .map(|neuron| neuron.internal.refractory_countdown)
        .collect()
}

fn set_all_marks(brain: &mut Brain, id: usize) {
    let area = brain.area(id);
    let data = &mut brain.engine.rayon_data;
    let start = data
        .table_cortical
        .cortical_lookups
        .get(area)
        .unwrap()
        .engine_neuron_start
        .quant_to_usize();
    for flags in &mut data.phase_2_neuron_dynamics.neuron_flags.store_mut()[start..start + 3] {
        flags.set_scratch_is_firing(true);
        flags.set_scratch_is_getting_incoming_fire(true);
        flags.set_scratch_is_forced_to_fire(true);
        flags.set_scratch_is_held_silent(true);
    }
}

#[test]
fn a_resting_and_a_charged_area_are_put_to_rest() {
    let mut brain = busy_brain();
    assert!(countdowns(&brain, RESTING).iter().all(|countdown| *countdown > Period::QUANT_ZERO));
    let state = brain.state();
    let (_, charging) = state.areas.iter().find(|(id, _)| *id == CHARGING).unwrap();
    assert!(
        charging.charges.iter().all(|charge| f32::from_bits(*charge) > 0.0),
        "{:?}",
        charging.charges
    );
    for id in [RESTING, CHARGING] {
        set_all_marks(&mut brain, id);
        reset(&mut brain, id).unwrap();
    }
    assert_eq!(countdowns(&brain, RESTING), [Period::QUANT_ZERO; 3]);
    let state = brain.state();
    for (id, area) in state.areas.iter().filter(|(id, _)| [RESTING, CHARGING].contains(id)) {
        assert!(area.charges.iter().all(|charge| f32::from_bits(*charge) == 0.0), "area {id}");
        assert!(
            area.flags.iter().all(|flags| !flags.scratch_is_firing()
                && !flags.scratch_is_getting_incoming_fire()
                && !flags.scratch_is_forced_to_fire()
                && !flags.scratch_is_held_silent()),
            "area {id}"
        );
    }
}

#[test]
fn what_is_still_on_its_way_to_a_reset_area_never_arrives() {
    let (mut edited, mut left_alone) = (busy_brain(), busy_brain());
    reset(&mut edited, LATE).unwrap();
    assert_eq!(fires_of(&silent(&mut left_alone, 10), LATE), 3);
    assert_eq!(fires_of(&silent(&mut edited, 10), LATE), 0);
}

#[test]
fn every_model_with_a_rest_ends_it() {
    let mut legacy = NMFeagiLegacyDataNeuronInternal::<NMFeagiLegacyQuantStandard32Bit>::new(Period::new(3.0));
    <CPUParallelNeuronDynamics<Fiq, NMFeagiLegacyQuantKind> as NeuronCPUParallelDynamics<Fiq, NMFeagiLegacyQuantStandard32Bit>>::rest_neuron(
        &mut legacy,
    );
    assert_eq!(legacy.refractory_countdown, Period::QUANT_ZERO);
    let mut simple = NMFeagiSimpleDataNeuronInternal::<NMFeagiSimpleQuantStandard32Bit> {
        refractory_countdown: simple::Period::new(3.0),
    };
    <CPUParallelNeuronDynamics<Fiq, NMFeagiSimpleQuantKind> as NeuronCPUParallelDynamics<Fiq, NMFeagiSimpleQuantStandard32Bit>>::rest_neuron(
        &mut simple,
    );
    assert_eq!(simple.refractory_countdown, simple::Period::QUANT_ZERO);
    let mut advanced = NMFeagiAdvancedDataNeuronInternal::<NMFeagiAdvancedQuantStandard32Bit> {
        refractory_countdown: advanced::Period::new(3.0),
    };
    <CPUParallelNeuronDynamics<Fiq, NMFeagiAdvancedQuantKind> as NeuronCPUParallelDynamics<Fiq, NMFeagiAdvancedQuantStandard32Bit>>::rest_neuron(
        &mut advanced,
    );
    assert_eq!(advanced.refractory_countdown, advanced::Period::QUANT_ZERO);
}

#[test]
fn learned_links_and_the_other_memory_area_stay() {
    let mut brain = two_memories(MemorySpec::plain(), MemorySpec::plain(), props(3, 1, 3, 1, PlasticityMode::CoFiring));
    tick(&mut brain, &[(UP, 0), (UP2, 0)]);
    quiet(&mut brain, 8);
    let (learned, source) = (links(&mut brain, MEM, MEM2), memories(&brain, MEM));
    assert_eq!(learned.len(), 1);
    reset(&mut brain, UP).unwrap();
    assert_eq!((links(&mut brain, MEM, MEM2), memories(&brain, MEM)), (learned, source.clone()));
    assert!(forget(&mut brain, MEM2).unwrap() > 0);
    assert_eq!(memories(&brain, MEM), source);
    assert!(links(&mut brain, MEM, MEM2).is_empty());
}

/// A twin fires by what its memory area plays back, so resetting it and the area it is a twin of doesn't end a playback under way. The
/// memory area forgetting does, but for one more: it can store a pattern from before the reset, and plays that back once
#[test]
fn a_twin_fires_on_until_its_memory_area_forgets() {
    let fires_after = |reset_twin: bool, forget_too: bool| {
        let mut brain = brain();
        brain.add_twin(TWIN, SOURCE, MEMORY);
        brain.run(60);
        if reset_twin {
            reset(&mut brain, SOURCE).unwrap();
            reset(&mut brain, TWIN).unwrap();
        }
        if forget_too {
            forget(&mut brain, MEMORY).unwrap();
        }
        // How many of the twin's neurons fire in each of 20 silent bursts
        let bursts = silent(&mut brain, 20);
        bursts.chunks(1).map(|burst| fires_of(burst, TWIN)).collect::<Vec<_>>()
    };
    let in_the_first = |bursts: [usize; 4]| {
        let mut all = bursts.to_vec();
        all.resize(20, 0);
        all
    };
    // At most the fire delay of a memory (2) and, for this memory of depth 2, one burst before and after it
    assert_eq!(fires_after(false, false), in_the_first([4, 4, 4, 4]));
    assert_eq!(fires_after(true, false), in_the_first([4, 4, 4, 4]));
    assert_eq!(fires_after(true, true), in_the_first([0, 0, 0, 4]));
}

/// Everything but the charges and one-burst marks of `LOOP`, which is all that a reset may change here: these neurons never rest
fn without_what_a_reset_takes(mut state: BrainState) -> BrainState {
    for (id, area) in &mut state.areas {
        if *id == LOOP {
            area.charges.clear();
            area.flags.clear();
        }
    }
    state
}

#[test]
fn a_reset_area_stops_firing_and_nothing_else_is_touched() {
    let (mut edited, mut left_alone) = (brain(), brain());
    edited.run(60);
    left_alone.run(60);
    assert!(fires_of(&silent(&mut left_alone, 10), LOOP) > 0, "the loop goes on by itself");

    let before = edited.state();
    assert_eq!(reset(&mut edited, LOOP).unwrap(), 5);
    let after = edited.state();
    let (_, of_loop) = after.areas.iter().find(|(id, _)| *id == LOOP).unwrap();
    assert!(
        of_loop.charges.iter().all(|charge| f32::from_bits(*charge) == 0.0),
        "{:?}",
        of_loop.charges
    );
    assert!(of_loop
        .flags
        .iter()
        .all(|flags| !flags.scratch_is_firing() && !flags.scratch_is_forced_to_fire()));
    // Weights, spike trains, what the homeostat measured, memories and every other area
    assert_eq!(without_what_a_reset_takes(after), without_what_a_reset_takes(before));
    edited.check_integrity();

    assert_eq!(fires_of(&silent(&mut edited, 10), LOOP), 0, "what was on its way is gone too");
}

#[test]
fn a_reset_twice_is_a_reset_once() {
    let mut brain = brain();
    brain.run(60);
    reset(&mut brain, LOOP).unwrap();
    let once = brain.state();
    reset(&mut brain, LOOP).unwrap();
    assert_eq!(brain.state(), once);
}

#[test]
fn a_memory_area_forgets_and_the_ordinary_areas_do_not_notice() {
    let mut brain = brain();
    brain.run(60);
    assert!(!memories(&brain, MEMORY).is_empty());
    let before = brain.state();
    assert!(forget(&mut brain, MEMORY).unwrap() > 0);
    assert!(memories(&brain, MEMORY).is_empty());
    let after = brain.state();
    for ((id, after), (_, before)) in after.areas.iter().zip(&before.areas) {
        if *id != MEMORY {
            assert_eq!(
                (&after.charges, &after.neurons, &after.flags),
                (&before.charges, &before.neurons, &before.flags),
                "area {id}"
            );
        }
    }
    assert_eq!(after.links, before.links, "weights");
    brain.check_integrity();
}

#[test]
fn the_wrong_step_for_an_area_is_refused_and_changes_nothing() {
    let mut brain = brain();
    brain.run(60);
    let before = brain.state();

    let refused = reset(&mut brain, MEMORY).unwrap_err();
    assert!(
        matches!(refused, ConnectomeEditError::MismatchedNeuronModel(_)) && !refused.is_connectome_corrupted(),
        "{refused:?}"
    );

    let refused = forget(&mut brain, LOOP).unwrap_err();
    assert!(
        matches!(
            refused,
            ConnectomeEditError::ConnectomeReshapingError(ConnectomeReshapeError::MemoriesForgetAreaNotMemory(_))
        ) && !refused.is_connectome_corrupted(),
        "{refused:?}"
    );
    assert_eq!(brain.state(), before);
}
