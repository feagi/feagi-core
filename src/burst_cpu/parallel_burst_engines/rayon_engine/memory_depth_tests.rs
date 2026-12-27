//! Another temporal depth for a memory area that has a twin, learned mappings and a memory area behind it. It forgets, and then goes on as
//! one that was made with the new depth. The memory area behind it forgets by being given the depth it has. The brain is that of the tests of forgetting

use super::area_removal_tests::{compare_runs, memory_neurogenesis, some_fire_everywhere, Brain, RemoveError};
use super::learned_links_tests::{links, memories};
use super::memory_clear_tests::{
    brain_with_depth, APART, FIRST, LEARNED, ORDINARY, OTHER_SOURCE, OTHER_TWIN, SECOND, SOURCE, TWIN_FIRST, WATCHES_FIRST,
};
use super::plastic_synapses_tests::Fiq;
use crate::burst_basis::burst_engine::BurstEngine;
use crate::burst_basis::connectome_editing::{ConnectomeEditEnum, ConnectomeEditError, ConnectomeEditResultantEnum};
use crate::burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeStepMemoryTemporalDepthSet, ConnectomeReshapeStepResultantEnum,
};
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelEditableCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::basis::parallelism::block_on_thread;

/// Shorter and longer than the 3 the area has, and longer than one word of a spike train
const DEPTHS: [u16; 5] = [1, 2, 4, 5, 40];

/// Gives how many memories the area held, which are gone
fn try_depth(brain: &mut Brain, id: usize, depth: u16, may_forget: bool) -> Result<u32, RemoveError> {
    let NMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(made))) =
        memory_neurogenesis(depth)
    else {
        panic!("a memory area is made by a generator")
    };
    let properties = NeuronModelEditableCorticalProperties {
        universal_properties: made.universal_properties,
        cortical_properties: made.cortical_properties,
        cortical_variance: made.cortical_variance,
    };
    let step = ConnectomeReshapeStepMemoryTemporalDepthSet::<Fiq> {
        memory_area: brain.area(id),
        new_properties: NMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(properties)),
        may_forget,
    };
    let edit: ConnectomeEditEnum<Fiq> = step.into();
    match block_on_thread(brain.engine.run_connectome_edit(edit)) {
        Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::MemoryTemporalDepthSet(set))) => Ok(set.memories),
        Err(ConnectomeEditError::ConnectomeReshapingError(error)) => Err(error),
        _ => panic!("the engine answered with something else"),
    }
}

fn refused(brain: &mut Brain, id: usize, depth: u16, may_forget: bool, what: &str) -> RemoveError {
    let before = (brain.state(), brain.lengths());
    let error = try_depth(brain, id, depth, may_forget).expect_err(what);
    assert!(!error.is_corrupted(), "{what}: {error}");
    assert!((brain.state(), brain.lengths()) == before, "{what}: nothing changed");
    brain.check_integrity();
    error
}

#[test]
fn an_area_without_memories_takes_a_new_depth_without_a_go() {
    for has_ring in [false, true] {
        for depth in DEPTHS {
            let what = format!("ring {has_ring}, depth {depth}");
            let mut edited = brain_with_depth(3, true, has_ring, 3);
            assert_eq!(try_depth(&mut edited, FIRST, depth, false).unwrap(), 0, "{what}");
            edited.check_integrity();
            let mut fresh = brain_with_depth(3, true, has_ring, depth);
            // Spike trains never get shorter
            let state = |brain: &Brain| brain.state().without_spike_trains();
            assert_eq!(state(&edited), state(&fresh), "{what}: before the first burst");
            compare_runs(&edited.run(200), &fresh.run(200), &what);
            assert_eq!(state(&edited), state(&fresh), "{what}: after 200 bursts");
            for (from, to) in LEARNED {
                assert_eq!(
                    links(&mut edited, from, to),
                    links(&mut fresh, from, to),
                    "{what}: links from {from} to {to}"
                );
            }
        }
    }
}

/// Everything is quiet at the change, so only what memory kept could make a difference to a brain made with the new depth
#[test]
fn an_area_that_forgot_goes_on_as_one_made_with_the_new_depth() {
    for has_ring in [false, true] {
        for depth in DEPTHS {
            let what = format!("ring {has_ring}, depth {depth}");
            let mut edited = brain_with_depth(3, true, has_ring, 3);
            edited.run(200);
            edited.run_silent(60);
            let held = [FIRST, WATCHES_FIRST].map(|memory| (memory, memories(&edited, memory).len() as u32));
            assert!(held.iter().all(|(_, memories)| *memories > 0), "{held:?}");
            let others = [SECOND, APART].map(|memory| memories(&edited, memory));
            assert!(others.iter().all(|memories| !memories.is_empty()));
            let learned: Vec<_> = LEARNED.iter().map(|(from, to)| links(&mut edited, *from, *to)).collect();
            let counts: Vec<_> = learned.iter().map(|links| links.len()).collect();
            // In a ring the memories come and go too fast for those of `FIRST`
            assert!(
                counts[2..].iter().all(|links| *links > 0) && (has_ring || counts[..2].iter().all(|links| *links > 0)),
                "{what}: {counts:?}"
            );

            let error = refused(&mut edited, FIRST, depth, false, &what);
            assert!(
                matches!(error, ConnectomeReshapeError::TemporalDepthForgetsMemories(area) if area == edited.area(FIRST)),
                "{error}"
            );
            let behind = memories(&edited, WATCHES_FIRST);
            assert_eq!(try_depth(&mut edited, FIRST, depth, true).unwrap(), held[0].1, "{what}: what it held");
            assert!(memories(&edited, WATCHES_FIRST) == behind, "{what}: the step looks at no other area");
            // As the genome does next, with the depth it has
            let error = refused(&mut edited, WATCHES_FIRST, 2, false, &what);
            assert!(matches!(error, ConnectomeReshapeError::TemporalDepthForgetsMemories(_)), "{error}");
            assert_eq!(try_depth(&mut edited, WATCHES_FIRST, 2, true).unwrap(), held[1].1, "{what}: what it held");
            edited.check_integrity();
            for (memory, _) in held {
                assert!(memories(&edited, memory).is_empty(), "{what}: memory area {memory}");
            }
            assert_eq!(
                [SECOND, APART].map(|memory| memories(&edited, memory)),
                others,
                "{what}: the others keep their memories"
            );
            for ((from, to), before) in LEARNED.into_iter().zip(learned) {
                let now = links(&mut edited, from, to);
                if from == FIRST {
                    assert!(now.is_empty(), "{what}: links from {from} to {to}");
                } else {
                    assert_eq!(now, before, "{what}: links from {from} to {to}");
                }
            }

            // The input is a function of the number of the burst, so both get the same from here on. Quiet first, for longer
            // than the window, as that of a new engine gets its first burst one burst later than one that ran
            let mut fresh = brain_with_depth(3, true, has_ring, depth);
            fresh.burst = edited.burst;
            let quiet = usize::from(depth) + 5;
            edited.run_silent(quiet);
            fresh.run_silent(quiet);
            // `SECOND` still knows what the fresh one never saw, and reaches the other areas
            let of_the_area = |fires: Vec<Vec<(usize, Vec<usize>)>>| -> Vec<Vec<(usize, Vec<usize>)>> {
                let is_of_it = |area: usize| [SOURCE, OTHER_SOURCE, FIRST, WATCHES_FIRST, OTHER_TWIN].contains(&area);
                fires
                    .into_iter()
                    .map(|burst| burst.into_iter().filter(|(area, _)| is_of_it(*area)).collect())
                    .collect()
            };
            let (edited_fires, fresh_fires) = (of_the_area(edited.run(300)), of_the_area(fresh.run(300)));
            compare_runs(&edited_fires, &fresh_fires, &what);
            some_fire_everywhere(&edited_fires, &[FIRST, WATCHES_FIRST, OTHER_TWIN]);
            edited.check_integrity();
            edited.check_visualization();
        }
    }
}

/// In the middle of everything: memories fire, are played back and have fires on their way when they go. New ones hold only what fired since,
/// so none is there before as many bursts as the new depth
#[test]
fn memories_formed_right_after_the_change_hold_only_what_fired_since() {
    for bursts in 60..75 {
        for depth in [1, 2, 5, 40] {
            let what = format!("after {bursts} bursts, depth {depth}");
            let mut brain = brain_with_depth(4, true, true, 3);
            brain.run(bursts);
            try_depth(&mut brain, FIRST, depth, true).unwrap();
            for burst in 1..depth {
                brain.run(1);
                assert!(memories(&brain, FIRST).is_empty(), "{what}: a memory after {burst} bursts");
            }
            let fires = brain.run(150);
            some_fire_everywhere(&fires, &[TWIN_FIRST, FIRST, WATCHES_FIRST]);
            assert!(!memories(&brain, FIRST).is_empty(), "{what}");
            brain.check_integrity();
        }
    }
}

#[test]
fn an_area_without_memories_is_left_as_it_is_unless_it_may_forget() {
    let mut brain = brain_with_depth(3, true, false, 3);
    brain.run(80);
    assert!(try_depth(&mut brain, WATCHES_FIRST, 2, true).unwrap() > 0, "it had remembered");
    let before = (brain.state(), brain.lengths());
    assert_eq!(try_depth(&mut brain, WATCHES_FIRST, 2, false).unwrap(), 0);
    assert!((brain.state(), brain.lengths()) == before);
    // It may still forget the bursts it has seen
    assert_eq!(try_depth(&mut brain, WATCHES_FIRST, 2, true).unwrap(), 0);
    brain.check_integrity();
}

#[test]
fn a_depth_that_cannot_be_set_changes_nothing() {
    // The spike trains of the area and of its two sources with a twin have to fit the memory limit
    let mut limited = brain_with_depth(3, true, true, 3);
    limited.run(80);
    limited.engine.connectome_allocator.set_most_bytes(0);
    let error = refused(&mut limited, FIRST, 1_000, true, "the limit");
    let ConnectomeReshapeError::WouldExceedMemory { needed_bytes, .. } = error else {
        panic!("not a refusal by the limit: {error}")
    };
    limited.engine.connectome_allocator.set_most_bytes(needed_bytes - 1);
    refused(&mut limited, FIRST, 1_000, true, "a byte short");
    limited.engine.connectome_allocator.set_most_bytes(needed_bytes);
    try_depth(&mut limited, FIRST, 1_000, true).unwrap();
    limited.check_integrity();
    // What the memories took counts too, as they are there until the trains are longer
    assert!(limited.engine.rayon_data.estimate_held().needed() < needed_bytes);
    // A brain that is over the limit can still have a shorter depth
    limited.engine.connectome_allocator.set_most_bytes(0);
    try_depth(&mut limited, FIRST, 2, true).unwrap();

    // Without memories the number is exact
    let mut empty = brain_with_depth(3, true, true, 3);
    empty.engine.connectome_allocator.set_most_bytes(0);
    let error = refused(&mut empty, FIRST, 1_000, false, "the limit, without memories");
    let ConnectomeReshapeError::WouldExceedMemory { needed_bytes, .. } = error else {
        panic!("not a refusal by the limit: {error}")
    };
    empty.engine.connectome_allocator.set_most_bytes(needed_bytes);
    try_depth(&mut empty, FIRST, 1_000, false).unwrap();
    assert_eq!(
        empty.engine.rayon_data.estimate_held().needed(),
        needed_bytes,
        "it holds what it said it would"
    );

    let mut other = brain_with_depth(3, true, false, 3);
    other.run(80);
    let error = refused(&mut other, ORDINARY, 2, true, "not a memory area");
    assert!(
        matches!(error, ConnectomeReshapeError::TemporalDepthAreaNotMemory(area) if area == other.area(ORDINARY)),
        "{error}"
    );
}
