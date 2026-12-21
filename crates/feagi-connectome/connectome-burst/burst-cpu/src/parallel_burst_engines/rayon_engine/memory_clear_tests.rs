//! Resizing areas that memory areas watch, with their twins, in one step. The memory areas forget, and then go on as those of a brain that
//! was made with the new sizes. The helpers are those of the tests of removing and resizing an area, and of learned mappings

use super::area_removal_tests::{compare_runs, memory_neurogenesis, some_fire_everywhere, Brain, Kind, RemoveError};
use super::combined_tests::{modulate, modulator};
use super::learned_links_tests::{links, memories, props, try_learned};
use burst_basis::connectome_reshaping::{ConnectomeReshapeError, ResizeMemories, MOST_AREAS_PER_RESIZE};
use connectome_basis::modulation::{ModulatorKind, ModulatorStrength, ModulatorTiming};
use connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::PlasticityMode;

pub(super) const INPUT: usize = 1;
/// Watched by `FIRST` and `SECOND`, and played back by a twin for each
pub(super) const SOURCE: usize = 2;
/// Watched by `FIRST` too, with a twin, and never resized
pub(super) const OTHER_SOURCE: usize = 3;
pub(super) const FIRST: usize = 4;
pub(super) const SECOND: usize = 5;
pub(super) const TWIN_FIRST: usize = 6;
pub(super) const TWIN_SECOND: usize = 7;
pub(super) const OTHER_TWIN: usize = 8;
pub(super) const ORDINARY: usize = 9;
/// Watches `FIRST` only, and is watched by it if there is a ring
pub(super) const WATCHES_FIRST: usize = 10;
/// Watches an area that has nothing to do with the others
pub(super) const APART: usize = 11;
pub(super) const APART_SOURCE: usize = 12;

pub(super) const LEARNED: [(usize, usize); 4] = [(FIRST, ORDINARY), (FIRST, SECOND), (SECOND, TWIN_FIRST), (APART, APART)];

/// `SOURCE` and its twins have this many neurons. They are the first areas made, or the last, which is where a resize leaves them
fn brain(neurons: usize, are_first: bool, has_ring: bool) -> Brain {
    brain_with_depth(neurons, are_first, has_ring, 3)
}

/// As `brain`, with this temporal depth for `FIRST`
pub(super) fn brain_with_depth(neurons: usize, are_first: bool, has_ring: bool, depth: u16) -> Brain {
    let mut brain = Brain::without_chance();
    let resized = |brain: &mut Brain| {
        brain.add(SOURCE, neurons, Kind::Relay, 1.0);
        // The kind an area played back has, as `add_twin` makes them
        brain.add(TWIN_FIRST, neurons, Kind::Input, 1.0);
        brain.add(TWIN_SECOND, neurons, Kind::Input, 1.0);
    };
    if are_first {
        resized(&mut brain);
    }
    brain.add(INPUT, 3, Kind::Input, 1.0);
    brain.add(OTHER_SOURCE, 4, Kind::Relay, 1.0);
    brain.add(OTHER_TWIN, 4, Kind::Input, 1.0);
    brain.add(ORDINARY, 5, Kind::Relay, 1.0);
    brain.add(APART_SOURCE, 2, Kind::Input, 1.0);
    brain.add_memory(FIRST, depth);
    brain.add_memory(SECOND, 1);
    brain.add_memory(WATCHES_FIRST, 2);
    brain.add_memory(APART, 2);
    if !are_first {
        resized(&mut brain);
    }
    brain.link(INPUT, SOURCE);
    brain.link(INPUT, OTHER_SOURCE);
    brain.link_delayed(TWIN_FIRST, ORDINARY, SynapticDelay::new(3).unwrap());
    brain.learn(TWIN_SECOND, ORDINARY);
    brain.link(OTHER_TWIN, ORDINARY);
    brain.add_memory_input(FIRST, SOURCE);
    brain.add_memory_input(FIRST, OTHER_SOURCE);
    brain.add_memory_input(SECOND, SOURCE);
    brain.add_memory_input(WATCHES_FIRST, FIRST);
    if has_ring {
        brain.add_memory_input(FIRST, WATCHES_FIRST);
    }
    brain.add_memory_input(APART, APART_SOURCE);
    for (twin, source, memory) in [
        (TWIN_FIRST, SOURCE, FIRST),
        (TWIN_SECOND, SOURCE, SECOND),
        (OTHER_TWIN, OTHER_SOURCE, FIRST),
    ] {
        brain.play_back_into(twin, source, memory);
    }
    for (from, to) in LEARNED {
        try_learned(
            &mut brain,
            from,
            to,
            props(3, 1, 2, 1, PlasticityMode::CoFiring),
            SynapticDelay::SHORTEST,
            None,
        )
        .unwrap();
    }
    brain
}

fn all_to(neurons: usize) -> [(usize, usize); 3] {
    [(SOURCE, neurons), (TWIN_FIRST, neurons), (TWIN_SECOND, neurons)]
}

fn refused(brain: &mut Brain, areas: &[(usize, usize)], memories: ResizeMemories, what: &str) -> RemoveError {
    let before = (brain.state(), brain.lengths());
    let error = brain.try_resize_areas(areas, memories).expect_err(what);
    assert!(!error.is_corrupted(), "{what}: {error}");
    assert!((brain.state(), brain.lengths()) == before, "{what}: nothing changed");
    brain.check_integrity();
    error
}

#[test]
fn before_the_first_burst_the_brain_is_the_one_made_with_the_new_sizes() {
    for has_ring in [false, true] {
        for neurons in [1, 3, 7] {
            let what = format!("ring {has_ring}, {neurons} neurons");
            let mut edited = brain(3, true, has_ring);
            let forgotten = edited.try_resize_areas(&all_to(neurons), ResizeMemories::Forget).unwrap();
            assert_eq!(
                forgotten,
                [(FIRST, 0), (SECOND, 0), (WATCHES_FIRST, 0)],
                "{what}: named also without a memory"
            );
            edited.check_integrity();
            let mut fresh = brain(neurons, false, has_ring);
            assert_eq!(edited.state(), fresh.state(), "{what}: before the first burst");
            compare_runs(&edited.run(200), &fresh.run(200), &what);
            assert_eq!(edited.state(), fresh.state(), "{what}: after 200 bursts");
            for (from, to) in LEARNED {
                assert_eq!(
                    links(&mut edited, from, to),
                    links(&mut fresh, from, to),
                    "{what}: links from {from} to {to}"
                );
            }
            edited.check_integrity();
            edited.check_visualization();
        }
    }
}

/// Everything is quiet at the resize, so the rest of the brain is as that of a fresh one, and only what memory kept could make a difference
#[test]
fn a_memory_area_that_forgot_goes_on_as_one_that_never_remembered() {
    for has_ring in [false, true] {
        let mut edited = brain(3, true, has_ring);
        let fires = edited.run(200);
        some_fire_everywhere(
            &fires,
            &[SOURCE, TWIN_FIRST, TWIN_SECOND, OTHER_TWIN, FIRST, SECOND, WATCHES_FIRST, APART],
        );
        for (from, to) in LEARNED {
            assert!(!links(&mut edited, from, to).is_empty(), "links from {from} to {to}");
        }
        edited.run_silent(60);
        let held = [FIRST, SECOND, WATCHES_FIRST].map(|memory| (memory, memories(&edited, memory).len() as u32));
        assert!(held.iter().all(|(_, memories)| *memories > 0), "{held:?}");
        let apart = memories(&edited, APART);
        assert!(!apart.is_empty());

        let forgotten = edited.try_resize_areas(&all_to(6), ResizeMemories::Forget).unwrap();
        assert_eq!(forgotten, held, "what each held");
        edited.check_integrity();
        for (memory, _) in held {
            assert!(memories(&edited, memory).is_empty(), "memory area {memory}");
        }
        for (from, to) in LEARNED {
            assert_eq!(links(&mut edited, from, to).is_empty(), from != APART, "links from {from} to {to}");
        }
        assert_eq!(
            memories(&edited, APART),
            apart,
            "a memory area that watches none of them keeps its memories"
        );

        // The input is a function of the number of the burst, so both get the same from here on
        // Quiet first, as the window of a new engine gets its first burst one burst later than one that ran
        let mut fresh = brain(6, false, has_ring);
        fresh.burst = edited.burst;
        edited.run_silent(5);
        fresh.run_silent(5);
        let (edited_fires, fresh_fires) = (edited.run(200), fresh.run(200));
        let without_apart = |fires: Vec<Vec<(usize, Vec<usize>)>>| -> Vec<Vec<(usize, Vec<usize>)>> {
            fires
                .into_iter()
                .map(|burst| burst.into_iter().filter(|(area, _)| *area != APART).collect())
                .collect()
        };
        compare_runs(&without_apart(edited_fires), &without_apart(fresh_fires), &format!("ring {has_ring}"));
        edited.check_integrity();
        edited.check_visualization();
    }
}

/// In the middle of everything: memories fire, are played back and have fires on their way when they go
#[test]
fn nothing_of_a_forgotten_memory_is_played_back_or_fires() {
    for bursts in 60..75 {
        let mut brain = brain(4, true, true);
        brain.run(bursts);
        brain.try_resize_areas(&all_to(2), ResizeMemories::Forget).unwrap();
        brain.check_integrity();
        // The first burst after may form memories, but none that is played back or fires yet
        for (area, fired) in &brain.run(1)[0] {
            if [FIRST, SECOND, WATCHES_FIRST, TWIN_FIRST, TWIN_SECOND, OTHER_TWIN].contains(area) {
                assert!(fired.is_empty(), "after {bursts} bursts: area {area} fired {fired:?}");
            }
        }
        let fires = brain.run(150);
        some_fire_everywhere(&fires, &[SOURCE, TWIN_FIRST, TWIN_SECOND, FIRST, SECOND, WATCHES_FIRST]);
        brain.check_integrity();
    }
}

#[test]
fn sources_and_twins_are_only_resized_together_and_with_a_go() {
    let mut brain = brain(3, true, false);
    brain.run(80);
    let error = refused(&mut brain, &all_to(5), ResizeMemories::Refuse, "without a go");
    assert!(matches!(error, ConnectomeReshapeError::ResizeAreaFeedsMemory(_)), "{error}");
    let error = refused(&mut brain, &[(SOURCE, 5), (TWIN_FIRST, 5)], ResizeMemories::Forget, "a twin is missing");
    assert!(
        matches!(error, ConnectomeReshapeError::ResizeTwinMissing(area) if area == brain.area(TWIN_SECOND)),
        "{error}"
    );
    let error = refused(&mut brain, &[(TWIN_FIRST, 5)], ResizeMemories::Forget, "a twin alone");
    assert!(
        matches!(error, ConnectomeReshapeError::ResizeTwinAlone(area) if area == brain.area(TWIN_FIRST)),
        "{error}"
    );
    let error = refused(
        &mut brain,
        &[(SOURCE, 5), (TWIN_FIRST, 5), (TWIN_SECOND, 4)],
        ResizeMemories::Forget,
        "another size",
    );
    assert!(
        matches!(error, ConnectomeReshapeError::ResizeTwinDiffers(area) if area == brain.area(TWIN_SECOND)),
        "{error}"
    );
    let error = refused(&mut brain, &[], ResizeMemories::Forget, "no area");
    assert!(matches!(error, ConnectomeReshapeError::ResizeNumberOfAreas), "{error}");
    // A memory area has no size, with or without a go
    let (mut step, _) = brain.resize_areas_step(&[(ORDINARY, 2)], ResizeMemories::Forget, |link| link.delay);
    step.areas = vec![(brain.area(FIRST), memory_neurogenesis(3))];
    step.mappings.clear();
    assert!(matches!(brain.run_resize(step), Err(ConnectomeReshapeError::ResizeAreaFeedsMemory(_))));
    // An area that no memory area watches needs no go, and a go has nothing forget
    assert_eq!(brain.try_resize_areas(&[(ORDINARY, 2)], ResizeMemories::Forget).unwrap(), []);
    brain.check_integrity();
}

/// Everything that can stand in the way of one part, wherever in the chain it is. Nothing is forgotten or resized then
#[test]
fn one_part_that_cannot_be_done_stops_all_of_it() {
    // The memory limit, which counts all areas together
    let mut limited = brain(3, true, true);
    limited.run(80);
    assert!(!memories(&limited, FIRST).is_empty() && !memories(&limited, WATCHES_FIRST).is_empty());
    limited.engine.connectome_allocator.set_most_bytes(0);
    let error = refused(&mut limited, &all_to(400), ResizeMemories::Forget, "the limit");
    let ConnectomeReshapeError::WouldExceedMemory { needed_bytes, .. } = error else {
        panic!("not a refusal by the limit: {error}")
    };
    limited.engine.connectome_allocator.set_most_bytes(needed_bytes - 1);
    refused(&mut limited, &all_to(400), ResizeMemories::Forget, "a byte short");
    limited.engine.connectome_allocator.set_most_bytes(needed_bytes);
    limited.try_resize_areas(&all_to(400), ResizeMemories::Forget).unwrap();
    limited.check_integrity();

    // The last twin drives a modulator
    let mut driving = brain(3, true, false);
    let driver = driving.area(TWIN_SECOND);
    let gain = modulator(
        driver,
        ModulatorKind::TransmissionGain,
        100.0,
        ModulatorStrength::Fixed,
        ModulatorTiming::FollowsDriver,
    );
    let bundle = driving.bundle_of(INPUT, OTHER_SOURCE);
    modulate(&mut driving.engine, vec![(gain, bundle)], None);
    driving.run(80);
    let error = refused(&mut driving, &all_to(5), ResizeMemories::Forget, "a twin drives a modulator");
    assert!(
        matches!(error, ConnectomeReshapeError::ResizeAreaDrivesModulator(area) if area == driver),
        "{error}"
    );

    // A connection of the last twin is not for its new size
    let mut mapped = brain(3, true, false);
    mapped.run(80);
    let before = (mapped.state(), mapped.lengths());
    let (mut step, _) = mapped.resize_areas_step(&all_to(5), ResizeMemories::Forget, |link| link.delay);
    step.mappings.pop();
    assert!(matches!(mapped.run_resize(step), Err(ConnectomeReshapeError::ResizeBundleMissing(_))));
    assert!((mapped.state(), mapped.lengths()) == before, "a connection is missing: nothing changed");

    // One memory area too many at the end of the chain. The state is compared as a whole, so with every memory and link
    let mut crowded = brain(3, true, false);
    let mut last = WATCHES_FIRST;
    for memory in 100..100 + MOST_AREAS_PER_RESIZE - 2 {
        crowded.add_memory(memory, 1);
        crowded.add_memory_input(memory, last);
        last = memory;
    }
    crowded.run(80);
    let error = refused(&mut crowded, &all_to(5), ResizeMemories::Forget, "33 memory areas");
    assert!(matches!(error, ConnectomeReshapeError::ResizeNumberOfAreas), "{error}");
}
