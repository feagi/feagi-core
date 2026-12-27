//! Looking at single memories. What the answers say is checked against scripts whose outcome is known, and against the engine's own data

use super::area_removal_tests::{Brain, Kind};
use super::learned_links_tests::{learned, links, memories, props, quiet, scene, tick, two_memories, MemorySpec, MEM, MEM2, ORD, TWIN, UP, UP2};
use super::plastic_synapses_tests::Fiq;
use crate::burst_basis::burst_engine::BurstEngine;
use crate::burst_basis::connectome_editing::{ConnectomeEditEnum, ConnectomeEditError, ConnectomeEditResultantEnum};
use crate::burst_basis::memory_inspection::{
    ConnectomeEditQueryMemories, ConnectomeEditQueryMemory, ConnectomeEditQueryMemoryLinks, ConnectomeEditQueryMemoryNeurons, MemoriesInSlots,
    MemoryAnswer, MemoryLinkEnd, MemoryLinkRange, MemoryLinksInRange, MemoryLinksQuantEnum, MemoryNeuronsInRange, MemoryReport,
    MEMORIES_REPLY_CAPACITY, MEMORY_LINKS_REPLY_CAPACITY, MEMORY_NEURONS_REPLY_CAPACITY,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::PlasticityMode;
use core::cmp::Reverse;
use core::ops::Range;
use crate::basis::parallelism::block_on_thread;

const FULL: u32 = MEMORIES_REPLY_CAPACITY as u32;

/// Which way the links go that are asked for
#[derive(Clone, Copy, PartialEq)]
enum Way {
    Out,
    In,
}

/// Slots, or places of links and neurons. Written out, so that a test can also ask for one that ends before it starts
fn range(start: u32, end: u32) -> Range<u32> {
    Range { start, end }
}

fn try_ask(brain: &mut Brain, query: ConnectomeEditEnum<Fiq>) -> Result<ConnectomeEditResultantEnum<Fiq>, ConnectomeEditError<Fiq>> {
    assert!(!query.pauses_bursting());
    block_on_thread(brain.engine.run_connectome_edit(query))
}

fn ask(brain: &mut Brain, query: ConnectomeEditEnum<Fiq>) -> ConnectomeEditResultantEnum<Fiq> {
    match try_ask(brain, query) {
        Ok(answer) => answer,
        Err(error) => panic!("{error}"),
    }
}

/// How long the range of a query was, which the engine must refuse
fn refused(brain: &mut Brain, query: ConnectomeEditEnum<Fiq>) -> u32 {
    match try_ask(brain, query) {
        Err(ConnectomeEditError::MemoryRangeTooLong(asked)) => asked,
        _ => panic!("not refused"),
    }
}

fn in_slots(brain: &mut Brain, area: usize, slots: Range<u32>) -> Option<MemoriesInSlots> {
    let area = brain.area(area);
    match ask(brain, ConnectomeEditQueryMemories { area, slots }.into()) {
        ConnectomeEditResultantEnum::QueryMemories(answer) => answer.0,
        _ => panic!("the engine answered with something else"),
    }
}

fn memory(brain: &mut Brain, area: usize, birth_number: u32) -> MemoryAnswer<MemoryReport> {
    let area = brain.area(area);
    match ask(brain, ConnectomeEditQueryMemory { area, birth_number }.into()) {
        ConnectomeEditResultantEnum::QueryMemory(answer) => answer.0,
        _ => panic!("the engine answered with something else"),
    }
}

fn neurons(brain: &mut Brain, area: usize, birth_number: u32, source: usize, places: Range<u32>) -> MemoryAnswer<Option<MemoryNeuronsInRange<u32>>> {
    let query = ConnectomeEditQueryMemoryNeurons {
        area: brain.area(area),
        birth_number,
        source: brain.area(source),
        neurons: places,
    };
    match ask(brain, query.into()) {
        ConnectomeEditResultantEnum::QueryMemoryNeurons(answer) => answer.0,
        _ => panic!("the engine answered with something else"),
    }
}

fn linked(
    brain: &mut Brain,
    area: usize,
    birth_number: u32,
    other: usize,
    way: Way,
    places: Range<u32>,
) -> MemoryAnswer<MemoryLinksInRange<u32, f32>> {
    let query = ConnectomeEditQueryMemoryLinks {
        area: brain.area(area),
        birth_number,
        other: brain.area(other),
        links: match way {
            Way::Out => MemoryLinkRange::Outgoing(places),
            Way::In => MemoryLinkRange::Incoming(places),
        },
    };
    match ask(brain, query.into()) {
        ConnectomeEditResultantEnum::QueryMemoryLinks(answer) => match answer.0 {
            MemoryAnswer::Found(Some(MemoryLinksQuantEnum::Float32(links))) => MemoryAnswer::Found(links),
            MemoryAnswer::Found(None) => MemoryAnswer::Found(MemoryLinksInRange {
                places: 0,
                links: heapless::Vec::new(),
            }),
            MemoryAnswer::Forgotten => MemoryAnswer::Forgotten,
            MemoryAnswer::NeverFormed => MemoryAnswer::NeverFormed,
            MemoryAnswer::NotMemoryArea => MemoryAnswer::NotMemoryArea,
        },
        _ => panic!("the engine answered with something else"),
    }
}

fn found<T: core::fmt::Debug>(answer: MemoryAnswer<T>) -> T {
    match answer {
        MemoryAnswer::Found(found) => found,
        other => panic!("{other:?}"),
    }
}

/// Every link there is, asked for `step` places at a time, the strongest first
fn all_links(brain: &mut Brain, area: usize, birth: u32, other: usize, way: Way, step: u32) -> Vec<(MemoryLinkEnd<u32>, f32)> {
    let mut all = Vec::new();
    let mut start = 0;
    loop {
        let reply = found(linked(brain, area, birth, other, way, range(start, start + step)));
        assert!(reply.links.len() <= step as usize, "more links than places");
        all.extend(reply.links.iter().map(|link| (link.other_end, link.weight)));
        start += step;
        if start >= reply.places {
            assert!(found(linked(brain, area, birth, other, way, range(start, start + step))).links.is_empty());
            break;
        }
    }
    let place = |end: MemoryLinkEnd<u32>| match end {
        MemoryLinkEnd::Memory(place) | MemoryLinkEnd::Neuron(place) => place,
    };
    all.sort_by(|a, b| b.1.total_cmp(&a.1).then(place(a.0).cmp(&place(b.0))));
    all
}

/// How many memories the area ever formed: the birth numbers up to there are known
fn memories_formed(brain: &mut Brain, area: usize) -> usize {
    (0..).take_while(|birth| memory(brain, area, *birth) != MemoryAnswer::NeverFormed).count()
}

#[test]
fn the_memories_in_a_range_of_slots_come_with_their_ages() {
    let mut brain = scene(MemorySpec {
        lifespan: 20,
        threshold: 21,
        ..MemorySpec::plain()
    });
    // Memory 0 twice in a row, which makes it long-term, then 1 and 2, then 0 again
    tick(&mut brain, &[(UP, 0)]);
    for neuron in [0, 1, 2, 0] {
        tick(&mut brain, &[(UP, neuron)]);
        quiet(&mut brain, 2);
    }
    let first = in_slots(&mut brain, MEM, 0..FULL).unwrap();
    assert_eq!((first.area.memories, first.area.long_term, first.places), (3, 1, 3));
    let rows: Vec<_> = first
        .memories
        .iter()
        .map(|m| (m.birth_number, m.recalls, m.bursts_left.is_none()))
        .collect();
    assert_eq!(rows, [(0, 2, true), (1, 0, false), (2, 0, false)]);
    let [recalled, older, newest] = [0, 1, 2].map(|at| first.memories[at]);
    assert_eq!(recalled.since_formed - recalled.since_last_recall.unwrap(), 10);
    assert_eq!((newest.since_last_recall, older.since_last_recall), (None, None));
    assert_eq!(
        (older.since_formed - newest.since_formed, recalled.since_formed - older.since_formed),
        (3, 4)
    );
    assert_eq!(newest.bursts_left.unwrap() - older.bursts_left.unwrap(), 3);

    let clock = first.clock;
    // A burst later all are one older, and it is there for exactly the bursts that it had left
    quiet(&mut brain, 1);
    assert_eq!(in_slots(&mut brain, MEM, 0..1).unwrap().clock, clock + 1);
    let next = found(memory(&mut brain, MEM, 1));
    assert_eq!(
        (next.since_formed, next.bursts_left),
        (older.since_formed + 1, older.bursts_left.map(|left| left - 1))
    );
    for _ in 1..next.bursts_left.unwrap() {
        quiet(&mut brain, 1);
        found(memory(&mut brain, MEM, 1));
    }
    quiet(&mut brain, 1);
    assert_eq!(memory(&mut brain, MEM, 1), MemoryAnswer::Forgotten);
    found(memory(&mut brain, MEM, 0));
}

#[test]
fn ranges_of_slots_fit_together_and_agree_with_the_engine() {
    let mut brain = scene(MemorySpec {
        depth: 2,
        slots: 256,
        ..MemorySpec::plain()
    });
    let mut random = 7u32;
    for _ in 0..300 {
        random ^= random << 13;
        random ^= random >> 17;
        random ^= random << 5;
        let fires: Vec<_> = (0..4).filter(|neuron| random >> neuron & 1 == 1).map(|neuron| (UP, neuron)).collect();
        tick(&mut brain, &fires);
    }
    let mut held = memories(&brain, MEM);
    held.sort_unstable_by_key(|(slot, _, _)| *slot);
    let births: Vec<u32> = held.iter().map(|(_, birth, _)| *birth).collect();
    assert!(births.len() > MEMORIES_REPLY_CAPACITY, "{} memories", births.len());
    for step in [1, 7, FULL] {
        let mut all: Vec<MemoryReport> = Vec::new();
        for start in (0..256).step_by(step as usize) {
            let reply = in_slots(&mut brain, MEM, start..start + step).unwrap();
            assert_eq!(reply.area.memories as usize, births.len());
            assert!(reply.places as usize >= births.len() && reply.places <= 256);
            assert!(start < reply.places || reply.memories.is_empty());
            all.extend(reply.memories.iter().copied());
        }
        for report in &all {
            assert_eq!(found(memory(&mut brain, MEM, report.birth_number)), *report);
        }
        assert_eq!(all.iter().map(|memory| memory.birth_number).collect::<Vec<_>>(), births);
    }
    for nothing in [range(0, 0), range(7, 3), range(u32::MAX - 1, u32::MAX)] {
        assert!(in_slots(&mut brain, MEM, nothing).unwrap().memories.is_empty());
    }
}

#[test]
fn a_range_longer_than_a_reply_is_refused() {
    let mut brain = scene(MemorySpec::plain());
    learned(&mut brain, MEM, MEM, props(3, 1, 3, 1, PlasticityMode::CoFiring));
    tick(&mut brain, &[(UP, 0)]);
    quiet(&mut brain, 1);
    let (area, source) = (brain.area(MEM), brain.area(UP));
    let too_long = FULL + 1;
    assert_eq!(refused(&mut brain, ConnectomeEditQueryMemories { area, slots: 0..too_long }.into()), too_long);
    let too_long = MEMORY_NEURONS_REPLY_CAPACITY as u32 + 1;
    let query = ConnectomeEditQueryMemoryNeurons { area, birth_number: 0, source, neurons: 0..too_long };
    assert_eq!(refused(&mut brain, query.into()), too_long);
    let too_long = MEMORY_LINKS_REPLY_CAPACITY as u32 + 1;
    for links in [MemoryLinkRange::Outgoing(0..too_long), MemoryLinkRange::Incoming(0..too_long)] {
        let query = ConnectomeEditQueryMemoryLinks { area, birth_number: 0, other: area, links };
        assert_eq!(refused(&mut brain, query.into()), too_long);
    }
}

/// Every edit has room for the largest reply, so a reply that grows is noticed here
#[test]
fn a_reply_stays_small() {
    let size = size_of::<ConnectomeEditResultantEnum<Fiq>>();
    println!("{size} bytes, {} of them memories", size_of::<MemoriesInSlots>());
    assert!(size <= 4096, "{size} bytes");
}

/// Another memory takes the place of the first
#[test]
fn a_forgotten_memory_is_never_taken_for_the_one_in_its_place() {
    let mut brain = scene(MemorySpec {
        slots: 1,
        lifespan: 4,
        ..MemorySpec::plain()
    });
    learned(&mut brain, MEM, MEM, props(3, 1, 3, 1, PlasticityMode::CoFiring));
    assert_eq!(memory(&mut brain, MEM, 0), MemoryAnswer::NeverFormed);
    tick(&mut brain, &[(UP, 0)]);
    quiet(&mut brain, 1);
    found(memory(&mut brain, MEM, 0));
    quiet(&mut brain, 6);
    tick(&mut brain, &[(UP, 1)]);
    quiet(&mut brain, 1);
    assert_eq!(
        memories(&brain, MEM).iter().map(|(slot, birth, _)| (*slot, *birth)).collect::<Vec<_>>(),
        [(0, 1)]
    );
    found(memory(&mut brain, MEM, 1));
    assert_eq!(memory(&mut brain, MEM, 0), MemoryAnswer::Forgotten);
    assert_eq!(neurons(&mut brain, MEM, 0, UP, 0..1), MemoryAnswer::Forgotten);
    assert_eq!(linked(&mut brain, MEM, 0, MEM, Way::Out, 0..1), MemoryAnswer::Forgotten);
    assert_eq!(memory(&mut brain, MEM, 2), MemoryAnswer::NeverFormed);
    assert_eq!(memory(&mut brain, MEM, u32::MAX), MemoryAnswer::NeverFormed);

    assert_eq!(memory(&mut brain, UP, 0), MemoryAnswer::NotMemoryArea);
    assert_eq!(neurons(&mut brain, UP, 0, UP, 0..1), MemoryAnswer::NotMemoryArea);
    assert_eq!(linked(&mut brain, UP, 0, MEM, Way::Out, 0..1), MemoryAnswer::NotMemoryArea);
    assert!(in_slots(&mut brain, UP, 0..FULL).is_none());
}

#[test]
fn a_memory_tells_which_neurons_it_saw_where_the_engine_keeps_them() {
    const MANY: usize = 40;
    let mut brain = Brain::without_chance();
    brain.add(UP, MANY, Kind::Input, 1.0);
    brain.add(UP2, 4, Kind::Input, 1.0);
    brain.add(TWIN, MANY, Kind::Input, 1.0);
    brain.add_memory(MEM, 3);
    brain.add_memory_input(MEM, UP2);
    brain.add_memory_input(MEM, UP);
    brain.play_back_into(TWIN, UP, MEM);
    tick(&mut brain, &[(UP, 7), (UP, 3), (UP2, 1)]);
    tick(&mut brain, &[(UP2, 0)]);
    let all: Vec<_> = (0..MANY).rev().map(|neuron| (UP, neuron)).collect();
    tick(&mut brain, &all);
    quiet(&mut brain, 1);

    // The memory of all three bursts
    let births: Vec<u32> = memories(&brain, MEM).iter().map(|(_, birth, _)| *birth).collect();
    let expected: Vec<(u16, u32)> = [(2, 3), (2, 7)].into_iter().chain((0..MANY as u32).map(|neuron| (0, neuron))).collect();
    let mut seen = Vec::new();
    for birth in births {
        let mut rows = Vec::new();
        for start in (0..).step_by(7) {
            let reply = found(neurons(&mut brain, MEM, birth, UP, start..start + 7)).unwrap();
            rows.extend(reply.neurons.iter().map(|seen| (seen.bursts_before_last, seen.neuron)));
            if start >= reply.places {
                assert_eq!(reply.places as usize, rows.len());
                break;
            }
        }
        rows.sort_unstable_by_key(|(before, neuron)| (Reverse(*before), *neuron));
        seen.push(rows);
        // A source without a twin
        assert_eq!(neurons(&mut brain, MEM, birth, UP2, 0..1), MemoryAnswer::Found(None));
    }
    assert!(seen.contains(&expected), "{seen:?}");
}

#[test]
fn a_memory_tells_its_links_both_ways_and_none_to_a_memory_that_is_gone() {
    let mut brain = two_memories(
        MemorySpec::plain(),
        MemorySpec {
            lifespan: 30,
            ..MemorySpec::plain()
        },
        props(3, 1, 3, 1, PlasticityMode::CoFiring),
    );
    brain.add(ORD, 4, Kind::Relay, 1.0);
    brain.link(UP, ORD);
    learned(&mut brain, MEM, ORD, props(3, 1, 3, 1, PlasticityMode::CoFiring));
    let (mut outgoing, mut left_out) = (0, 0);
    let mut lost = 0;
    for step in 0..60usize {
        tick(&mut brain, &[(UP, step * 7 % 4), (UP2, step * step % 3 + usize::from(step > 40))]);
        quiet(&mut brain, step % 3);
        let sources = memories(&brain, MEM);
        let alive = memories(&brain, MEM2);
        lost = memories_formed(&mut brain, MEM2) - alive.len();
        let is_alive = |birth: u32| alive.iter().any(|(_, known, _)| *known == birth);
        let rows = links(&mut brain, MEM, MEM2);
        let to_neurons = links(&mut brain, MEM, ORD);
        for (_, birth, _) in &sources {
            let mut wanted: Vec<_> = rows
                .iter()
                .filter(|row| row.1 == *birth && is_alive(row.3))
                .map(|row| (row.3, row.4))
                .collect();
            left_out += rows.iter().filter(|row| row.1 == *birth && !is_alive(row.3)).count();
            wanted.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            let wanted: Vec<_> = wanted.into_iter().map(|(birth, weight)| (MemoryLinkEnd::Memory(birth), weight)).collect();
            outgoing += wanted.len();
            assert_eq!(all_links(&mut brain, MEM, *birth, MEM2, Way::Out, 3), wanted);

            let mut wanted: Vec<_> = to_neurons.iter().filter(|row| row.1 == *birth).map(|row| (row.2, row.4)).collect();
            wanted.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            let wanted: Vec<_> = wanted
                .into_iter()
                .map(|(neuron, weight)| (MemoryLinkEnd::Neuron(neuron), weight))
                .collect();
            assert_eq!(all_links(&mut brain, MEM, *birth, ORD, Way::Out, 1), wanted);
            assert!(all_links(&mut brain, MEM, *birth, MEM2, Way::In, 5).is_empty());
            // There is no learned mapping that way, and the engine says so
            let query = ConnectomeEditQueryMemoryLinks {
                area: brain.area(MEM),
                birth_number: *birth,
                other: brain.area(MEM2),
                links: MemoryLinkRange::Incoming(0..5),
            };
            match ask(&mut brain, query.into()) {
                ConnectomeEditResultantEnum::QueryMemoryLinks(answer) => assert!(matches!(answer.0, MemoryAnswer::Found(None))),
                _ => panic!("the engine answered with something else"),
            }
        }
        for (_, birth, _) in &alive {
            let mut wanted: Vec<_> = rows.iter().filter(|row| row.3 == *birth).map(|row| (row.1, row.4)).collect();
            wanted.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            let wanted: Vec<_> = wanted.into_iter().map(|(birth, weight)| (MemoryLinkEnd::Memory(birth), weight)).collect();
            assert_eq!(all_links(&mut brain, MEM2, *birth, MEM, Way::In, 5), wanted);
            // A memory has one link to another at the most, so a slot never gives two
            assert_eq!(all_links(&mut brain, MEM2, *birth, MEM, Way::In, 1), wanted);
        }
    }
    assert!(outgoing > 100, "{outgoing} links seen");
    println!("{outgoing} links seen, {left_out} to the {lost} memories that were gone");
    assert!(lost > 0);
}

/// A brain that is asked everything after each burst does the same as one that is never asked
#[test]
fn looking_changes_nothing() {
    use super::memory_clear_tests::{brain_with_depth, FIRST, ORDINARY, SECOND, SOURCE};
    let mut asked = brain_with_depth(4, true, true, 2);
    let mut left_alone = brain_with_depth(4, true, true, 2);
    let mut memories_seen = 0;
    for _ in 0..60 {
        assert_eq!(asked.run(1), left_alone.run(1));
        let listed = in_slots(&mut asked, FIRST, 0..FULL).unwrap();
        for report in &listed.memories {
            memories_seen += 1;
            found(neurons(&mut asked, FIRST, report.birth_number, SOURCE, 0..MEMORY_NEURONS_REPLY_CAPACITY as u32)).unwrap();
            for other in [ORDINARY, SECOND] {
                all_links(&mut asked, FIRST, report.birth_number, other, Way::Out, MEMORY_LINKS_REPLY_CAPACITY as u32);
            }
            all_links(&mut asked, FIRST, report.birth_number, SECOND, Way::In, MEMORY_LINKS_REPLY_CAPACITY as u32);
        }
        assert_eq!(asked.state(), left_alone.state());
    }
    assert!(memories_seen > 100, "{memories_seen}");
    asked.check_integrity();
}
