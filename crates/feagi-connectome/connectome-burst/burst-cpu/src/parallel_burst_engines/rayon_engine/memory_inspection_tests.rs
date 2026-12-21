//! Looking at single memories. What the answers say is checked against scripts whose outcome is known, and against the engine's own data

use super::area_removal_tests::{Brain, Kind};
use super::learned_links_tests::{learned, links, memories, props, quiet, scene, tick, two_memories, MemorySpec, MEM, MEM2, ORD, TWIN, UP, UP2};
use super::plastic_synapses_tests::Fiq;
use burst_basis::burst_engine::BurstEngine;
use burst_basis::connectome_editing::{ConnectomeEditEnum, ConnectomeEditResultantEnum};
use burst_basis::memory_inspection::{
    ConnectomeEditQueryMemories, ConnectomeEditQueryMemory, ConnectomeEditQueryMemoryLinks, ConnectomeEditQueryMemoryNeurons, MemoriesPage,
    MemoryAnswer, MemoryLinkDirection, MemoryLinkEnd, MemoryLinksPage, MemoryNeuronsPage, MemoryReport, MOST_PER_MEMORY_PAGE,
};
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::PlasticityMode;
use feagi_basis::parallelism::block_on_thread;

const PAGE: u32 = MOST_PER_MEMORY_PAGE as u32;

fn ask(brain: &mut Brain, query: ConnectomeEditEnum<Fiq>) -> ConnectomeEditResultantEnum<Fiq> {
    assert!(!query.pauses_bursting());
    match block_on_thread(brain.engine.run_connectome_edit(query)) {
        Ok(answer) => answer,
        Err(error) => panic!("{error}"),
    }
}

fn page(brain: &mut Brain, area: usize, skip: u32, most: u32) -> Option<MemoriesPage> {
    let area = brain.area(area);
    match ask(brain, ConnectomeEditQueryMemories { area, skip, most }.into()) {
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

fn neurons(brain: &mut Brain, area: usize, birth_number: u32, source: usize, skip: u32) -> MemoryAnswer<Option<MemoryNeuronsPage>> {
    let query = ConnectomeEditQueryMemoryNeurons {
        area: brain.area(area),
        birth_number,
        source: brain.area(source),
        skip,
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
    direction: MemoryLinkDirection,
    skip: u32,
) -> MemoryAnswer<MemoryLinksPage> {
    let query = ConnectomeEditQueryMemoryLinks {
        area: brain.area(area),
        birth_number,
        other: brain.area(other),
        direction,
        skip,
    };
    match ask(brain, query.into()) {
        ConnectomeEditResultantEnum::QueryMemoryLinks(answer) => answer.0,
        _ => panic!("the engine answered with something else"),
    }
}

fn found<T: core::fmt::Debug>(answer: MemoryAnswer<T>) -> T {
    match answer {
        MemoryAnswer::Found(found) => found,
        other => panic!("{other:?}"),
    }
}

/// Everything there is, page by page
fn all_links(brain: &mut Brain, area: usize, birth: u32, other: usize, direction: MemoryLinkDirection) -> Vec<(MemoryLinkEnd, f32)> {
    let mut all = Vec::new();
    loop {
        let page = found(linked(brain, area, birth, other, direction, all.len() as u32));
        if page.links.is_empty() {
            assert_eq!(all.len(), page.total as usize);
            return all;
        }
        all.extend(page.links.iter().map(|link| (link.other_end, link.weight)));
    }
}

/// How many memories the area ever formed: the birth numbers up to there are known
fn memories_formed(brain: &mut Brain, area: usize) -> usize {
    (0..).take_while(|birth| memory(brain, area, *birth) != MemoryAnswer::NeverFormed).count()
}

#[test]
fn a_list_has_the_memory_recalled_or_formed_last_first_with_its_ages() {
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
    let first = page(&mut brain, MEM, 0, PAGE).unwrap();
    assert_eq!((first.area.memories, first.area.long_term), (3, 1));
    let rows: Vec<_> = first
        .memories
        .iter()
        .map(|m| (m.birth_number, m.recalls, m.bursts_left.is_none()))
        .collect();
    assert_eq!(rows, [(0, 2, true), (2, 0, false), (1, 0, false)]);
    let [recalled, newest, older] = [0, 1, 2].map(|at| first.memories[at]);
    assert_eq!(recalled.since_formed - recalled.since_last_recall.unwrap(), 10);
    assert_eq!((newest.since_last_recall, older.since_last_recall), (None, None));
    assert_eq!(
        (older.since_formed - newest.since_formed, recalled.since_formed - older.since_formed),
        (3, 4)
    );
    assert_eq!(newest.bursts_left.unwrap() - older.bursts_left.unwrap(), 3);

    // A burst later all are one older, and it is there for exactly the bursts that it had left
    quiet(&mut brain, 1);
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
fn pages_fit_together_and_agree_with_the_engine() {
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
    let mut held: Vec<u32> = memories(&brain, MEM).iter().map(|(_, birth, _)| *birth).collect();
    assert!(held.len() > 2 * MOST_PER_MEMORY_PAGE, "{} memories", held.len());
    for most in [1, 7, PAGE, 1000] {
        let mut all: Vec<MemoryReport> = Vec::new();
        loop {
            let page = page(&mut brain, MEM, all.len() as u32, most).unwrap();
            assert_eq!(page.area.memories as usize, held.len());
            assert!(page.memories.len() <= most as usize);
            if page.memories.is_empty() {
                break;
            }
            all.extend(page.memories.iter().copied());
        }
        let age = |memory: &MemoryReport| memory.since_last_recall.unwrap_or(memory.since_formed);
        assert!(all.windows(2).all(|pair| age(&pair[0]) < age(&pair[1])));
        for report in &all {
            assert_eq!(found(memory(&mut brain, MEM, report.birth_number)), *report);
        }
        let mut listed: Vec<u32> = all.iter().map(|memory| memory.birth_number).collect();
        listed.sort_unstable();
        held.sort_unstable();
        assert_eq!(listed, held);
    }
    assert!(page(&mut brain, MEM, u32::MAX, PAGE).unwrap().memories.is_empty());
    assert!(page(&mut brain, MEM, 0, 0).unwrap().memories.is_empty());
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
    let out = MemoryLinkDirection::Outgoing;
    assert_eq!(memory(&mut brain, MEM, 0), MemoryAnswer::Forgotten);
    assert_eq!(neurons(&mut brain, MEM, 0, UP, 0), MemoryAnswer::Forgotten);
    assert_eq!(linked(&mut brain, MEM, 0, MEM, out, 0), MemoryAnswer::Forgotten);
    assert_eq!(memory(&mut brain, MEM, 2), MemoryAnswer::NeverFormed);
    assert_eq!(memory(&mut brain, MEM, u32::MAX), MemoryAnswer::NeverFormed);

    assert_eq!(memory(&mut brain, UP, 0), MemoryAnswer::NotMemoryArea);
    assert_eq!(neurons(&mut brain, UP, 0, UP, 0), MemoryAnswer::NotMemoryArea);
    assert_eq!(linked(&mut brain, UP, 0, MEM, out, 0), MemoryAnswer::NotMemoryArea);
    assert!(page(&mut brain, UP, 0, PAGE).is_none());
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
        loop {
            let page = found(neurons(&mut brain, MEM, birth, UP, rows.len() as u32)).unwrap();
            if page.neurons.is_empty() {
                assert_eq!(page.total as usize, rows.len());
                break;
            }
            rows.extend(page.neurons.iter().map(|seen| (seen.bursts_before_last, seen.neuron)));
        }
        seen.push(rows);
        // A source without a twin
        assert_eq!(neurons(&mut brain, MEM, birth, UP2, 0), MemoryAnswer::Found(None));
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
            assert_eq!(all_links(&mut brain, MEM, *birth, MEM2, MemoryLinkDirection::Outgoing), wanted);

            let mut wanted: Vec<_> = to_neurons.iter().filter(|row| row.1 == *birth).map(|row| (row.2, row.4)).collect();
            wanted.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            let wanted: Vec<_> = wanted
                .into_iter()
                .map(|(neuron, weight)| (MemoryLinkEnd::Neuron(neuron), weight))
                .collect();
            assert_eq!(all_links(&mut brain, MEM, *birth, ORD, MemoryLinkDirection::Outgoing), wanted);
            assert!(all_links(&mut brain, MEM, *birth, MEM2, MemoryLinkDirection::Incoming).is_empty());
        }
        for (_, birth, _) in &alive {
            let mut wanted: Vec<_> = rows.iter().filter(|row| row.3 == *birth).map(|row| (row.1, row.4)).collect();
            wanted.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            let wanted: Vec<_> = wanted.into_iter().map(|(birth, weight)| (MemoryLinkEnd::Memory(birth), weight)).collect();
            assert_eq!(all_links(&mut brain, MEM2, *birth, MEM, MemoryLinkDirection::Incoming), wanted);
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
        let listed = page(&mut asked, FIRST, 0, PAGE).unwrap();
        for report in &listed.memories {
            memories_seen += 1;
            found(neurons(&mut asked, FIRST, report.birth_number, SOURCE, 0)).unwrap();
            for other in [ORDINARY, SECOND] {
                all_links(&mut asked, FIRST, report.birth_number, other, MemoryLinkDirection::Outgoing);
            }
            all_links(&mut asked, FIRST, report.birth_number, SECOND, MemoryLinkDirection::Incoming);
        }
        assert_eq!(asked.state(), left_alone.state());
    }
    assert!(memories_seen > 100, "{memories_seen}");
    asked.check_integrity();
}
