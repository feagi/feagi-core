//! Tests of the pieces of a learned mapping (`17-memory-design.md` 27.9): how many there are, that a mapping cut into pieces does what one
//! piece does, bit for bit, and what the shared room does.

use super::area_removal_tests::{Brain, Kind};
use super::learned_links_tests::{
    add_memory_with, input_of, links, memories, props, report, tick, try_learned, LinkRow, MemorySpec, MEM, MEM2, ORD, UP, UP2,
};
use super::learned_pieces::{pieces_for, LearnedPiece, PieceMap, MOST_PIECES};
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::learned_link::LearnedLink;
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::learned_links::{LearnedLinkSource, LearnedLinkStore, LearnedLinkVisit};
use crate::connectome_basis::synapse_models::plasticity::SynapseLearning;
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::PlasticityMode;
use half::f16;

//region How many pieces

fn map(source_slots: usize, destination_neurons: usize, most_links: u32) -> (usize, usize) {
    let map = pieces_for(source_slots, destination_neurons, most_links);
    (map.pieces, map.block)
}

#[test]
fn the_number_of_pieces_follows_the_pairs_and_the_limit_at_its_edges() {
    // One link, one neuron
    assert_eq!(map(1, 1, 1), (1, 1));
    // As many links as one piece holds, and one more
    assert_eq!(map(65_536, 2, 65_536), (1, 2));
    assert_eq!(map(65_537, 2, 65_537), (2, 1));
    assert_eq!(map(65_537, 2, 65_536), (1, 2));
    // The pairs set the links when they are fewer than the limit, and the limit when they are not
    assert_eq!(map(10, 100, u32::MAX), (1, 16));
    assert_eq!(map(100_000, 100, 70_000), (2, 16));
    // The most pieces, at exactly 64 pieces of links and above
    assert_eq!(map(1_000_000, 1_000_000, 64 * 65_536).0, MOST_PIECES);
    assert_eq!(map(1_000_000, 1_000_000, 64 * 65_536 + 1).0, MOST_PIECES);
    assert_eq!(map(1_000_000, 1_000_000, u32::MAX), (MOST_PIECES, 16));
    // Fewer neurons than pieces: one piece for each neuron at the most, each in a block of 1
    assert_eq!(map(1_000_000, 3, 10_000_000), (3, 1));
    assert_eq!(map(1_000_000, 1, u32::MAX), (1, 1));
    // No neurons: no piece is without a place to be, and nothing divides by 0
    assert_eq!(map(1_000, 0, 1_000), (1, 1));
    assert_eq!(map(0, 0, 0), (1, 1));
    // At least one link for each neuron, as a neuron is one piece's work whatever it holds
    assert_eq!(map(1, 200_000, 1_000), (4, 16));
    // The block is a fair share of the neurons, up to 16
    assert_eq!(map(70_000, 40, 100_000), (2, 16));
    assert_eq!(map(70_000, 6, 100_000), (2, 3));
}

#[test]
fn every_neuron_belongs_to_one_piece_and_the_pieces_list_exactly_their_own() {
    for (pieces, block, neurons) in [
        (1, 1, 0),
        (1, 5, 7),
        (3, 1, 3),
        (3, 2, 17),
        (8, 16, 1_000),
        (64, 16, 5_000),
        (2, 3, 6),
        (7, 4, 29),
    ] {
        let map = PieceMap { pieces, block };
        let mut owner = vec![usize::MAX; neurons];
        for piece in 0..pieces {
            let mut last = None;
            for neuron in map.own_neurons(piece, neurons) {
                assert!(last.is_none_or(|before| before < neuron), "lowest first");
                last = Some(neuron);
                assert_eq!(owner[neuron], usize::MAX, "neuron {neuron} of {pieces} pieces in two lists");
                owner[neuron] = piece;
                assert_eq!(map.piece_of(neuron), piece);
            }
        }
        assert!(
            owner.iter().all(|piece| *piece != usize::MAX),
            "{pieces} pieces of block {block} miss a neuron of {neurons}"
        );
    }
}

//endregion

//region One piece against several

#[derive(Clone, Copy, Debug)]
enum Destination {
    Ordinary,
    Memory,
}

#[derive(Clone, Copy, Debug)]
struct Case {
    destination: Destination,
    /// The temporal depth of the memory areas
    depth: u16,
    window: u16,
    destination_neurons: usize,
    slots: usize,
    lifespan: u32,
    most_links: u32,
}

impl Case {
    const fn new(destination: Destination, depth: u16, window: u16) -> Self {
        Self {
            destination,
            depth,
            window,
            destination_neurons: 24,
            slots: 80,
            lifespan: 40,
            most_links: 100_000,
        }
    }

    fn pairs(&self) -> Vec<(usize, usize)> {
        match self.destination {
            Destination::Ordinary => vec![(MEM, ORD)],
            Destination::Memory => vec![(MEM, MEM2), (MEM, MEM)],
        }
    }

    fn destination_id(&self) -> usize {
        match self.destination {
            Destination::Ordinary => ORD,
            Destination::Memory => MEM2,
        }
    }
}

/// A brain whose memories come and go in few slots, with the mappings of a case. `pieces` forces the number of pieces, else the mapping
/// has the number its size gives it
fn brain_of(case: Case, pieces: Option<usize>) -> Brain {
    let mut brain = Brain::without_chance();
    brain.add(UP, 12, Kind::Input, 1.0);
    brain.add(UP2, 12, Kind::Input, 1.0);
    let spec = MemorySpec {
        depth: case.depth,
        slots: case.slots,
        lifespan: case.lifespan,
        threshold: 80,
        uniform: false,
        ..MemorySpec::plain()
    };
    add_memory_with(&mut brain, MEM, spec);
    match case.destination {
        Destination::Ordinary => brain.add(ORD, case.destination_neurons, Kind::Input, 1.0),
        Destination::Memory => {
            add_memory_with(
                &mut brain,
                MEM2,
                MemorySpec {
                    slots: case.destination_neurons,
                    ..spec
                },
            );
            brain.add_memory_input(MEM2, UP2);
        }
    }
    brain.add_memory_input(MEM, UP);
    for (from, to) in case.pairs() {
        let delay = SynapticDelay::new(if to == ORD { 2 } else { 1 }).unwrap();
        try_learned(
            &mut brain,
            from,
            to,
            props(case.window, 1, 2, 1, PlasticityMode::CoFiring),
            delay,
            Some(case.most_links),
        )
        .unwrap();
    }
    if let Some(pieces) = pieces {
        force_pieces(&mut brain, pieces);
    }
    brain
}

fn force_pieces(brain: &mut Brain, pieces: usize) {
    let sizes: Vec<_> = brain
        .areas
        .iter()
        .map(|placed| (placed.area, placed.neurons, placed.kind == Kind::Memory))
        .collect();
    for mapping in &mut brain.engine.rayon_data.learned_mappings.mappings {
        let (_, neurons, is_memory) = sizes.iter().find(|(area, _, _)| *area == mapping.destination).copied().unwrap();
        mapping.force_pieces(pieces, if is_memory { neurons } else { 0 }, neurons);
    }
}

fn piece_counts(brain: &Brain) -> Vec<usize> {
    brain
        .engine
        .rayon_data
        .learned_mappings
        .mappings
        .iter()
        .map(|mapping| mapping.pieces.len())
        .collect()
}

/// The rule of a piece: its bit of a source is set exactly while it has links of that source, and the count of its links is what its lists say
fn check_bits_and_counts(brain: &Brain, burst: usize) {
    for mapping in &brain.engine.rayon_data.learned_mappings.mappings {
        for (number, piece) in mapping.pieces.iter().enumerate() {
            let mut held = 0;
            for slot in 0..mapping.source_slots {
                let count = piece.sources.get(slot).map_or(0, |source| source.count());
                let bit = piece.has_links.get(slot / 64).is_some_and(|word| word >> (slot % 64) & 1 == 1);
                assert_eq!(
                    bit,
                    count > 0,
                    "burst {burst}, piece {number}, source slot {slot}: its bit and its count of links"
                );
                held += count;
            }
            assert_eq!(
                held, piece.links_in_use,
                "burst {burst}, piece {number}: the lists hold what the piece counts"
            );
        }
    }
}

/// What a burst did, as far as anyone can see it: the fires, every neuron's state, the links by source and destination, the memories with
/// their long-term flag, the counts of the mappings and the slots they send into
fn seen(brain: &mut Brain, case: Case, fires: &[(usize, Vec<usize>)]) -> String {
    let mut seen = format!("{fires:?}\n{:?}\n", brain.state());
    for (from, to) in case.pairs() {
        let mut rows: Vec<LinkRow> = links(brain, from, to);
        rows.sort_by_key(|row| (row.0, row.2));
        seen += &format!("{from}-{to} {rows:?} {:?}\n", report(brain, from, to));
        let place = brain
            .engine
            .rayon_data
            .learned_mappings
            .find(brain.area(from), brain.area(to))
            .unwrap()
            .place;
        let inputs: Vec<u32> = (0..brain.placed(to).neurons)
            .map(|neuron| input_of(brain, to, neuron, place).to_bits())
            .collect();
        seen += &format!("inputs {inputs:?}\n");
    }
    let destination_memories = match case.destination {
        Destination::Memory => memories(brain, case.destination_id()),
        Destination::Ordinary => Vec::new(),
    };
    seen += &format!("{:?} {destination_memories:?}\n", memories(brain, MEM));
    seen
}

/// Runs two brains of one case side by side and compares everything after every burst. Gives how many links the first held at the end
fn compare(case: Case, one: Option<usize>, other: Option<usize>, bursts: usize) -> (usize, u32) {
    let (mut first, mut second) = (brain_of(case, one), brain_of(case, other));
    let mut most_links = 0;
    let mut highest_birth = 0;
    for burst in 0..bursts {
        let (a, b) = (first.run(1).remove(0), second.run(1).remove(0));
        check_bits_and_counts(&first, burst);
        check_bits_and_counts(&second, burst);
        let (a, b) = (seen(&mut first, case, &a), seen(&mut second, case, &b));
        if a != b {
            let line = a.lines().zip(b.lines()).position(|(x, y)| x != y).unwrap_or(0);
            panic!(
                "{case:?}, {one:?} against {other:?} pieces, burst {burst}: line {line} differs\n{}\n{}",
                a.lines().nth(line).unwrap_or_default().chars().take(600).collect::<String>(),
                b.lines().nth(line).unwrap_or_default().chars().take(600).collect::<String>(),
            );
        }
        most_links = most_links.max(
            case.pairs()
                .iter()
                .map(|(from, to)| report(&mut first, *from, *to).unwrap().links as usize)
                .sum(),
        );
        highest_birth = highest_birth.max(memories(&first, MEM).iter().map(|(_, birth, _)| *birth).max().unwrap_or(0));
    }
    (most_links, highest_birth)
}

fn in_threads<R: Send>(threads: usize, run: impl FnOnce() -> R + Send) -> R {
    rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap().install(run)
}

/// Every case: an ordinary destination and a memory one, a window within the temporal depth (only fires made by a pattern count for a new
/// link) and one beyond it (recalled fires count too)
const CASES: [Case; 4] = [
    Case::new(Destination::Ordinary, 3, 2),
    Case::new(Destination::Ordinary, 3, 6),
    Case::new(Destination::Memory, 3, 2),
    Case::new(Destination::Memory, 3, 6),
];

#[test]
fn a_mapping_cut_into_several_pieces_does_what_one_piece_does_burst_by_burst() {
    for case in CASES {
        for threads in [1, 2, 8] {
            let (most, highest_birth) = in_threads(threads, || {
                let pieces = if matches!(case.destination, Destination::Ordinary) { 8 } else { 5 };
                compare(case, Some(1), Some(pieces), 520)
            });
            // The case is worth something: many links, and slots used again, so a memory at either end was replaced while links to it lived
            assert!(most > 40, "{case:?}: the mapping held at most {most} links");
            assert!(
                highest_birth > case.slots as u32,
                "{case:?}: a slot was used again (birth {highest_birth})"
            );
        }
    }
}

#[test]
fn a_mapping_of_its_own_number_of_pieces_gives_the_same_bits_on_any_number_of_threads() {
    // 120 source slots and 550 neurons are 66,000 pairs: two pieces. The memories live 20 bursts, so the slots are used again
    let case = Case {
        slots: 120,
        destination_neurons: 550,
        lifespan: 20,
        ..Case::new(Destination::Ordinary, 3, 6)
    };
    assert_eq!(piece_counts(&brain_of(case, None)), vec![2]);
    for threads in [1, 2, 8] {
        let (most, highest_birth) = in_threads(threads, || compare(case, None, Some(1), 180));
        assert!(most > 100, "{threads} threads: {most} links");
        assert!(
            highest_birth > case.slots as u32,
            "{threads} threads: the slots of the source were used again (birth {highest_birth})"
        );
    }
    // The same brain run on one thread and on eight gives the same bits, with the natural number of pieces on both
    let run = |threads| {
        in_threads(threads, || {
            let mut brain = brain_of(case, None);
            let fires = brain.run(100);
            seen(&mut brain, case, fires.last().unwrap())
        })
    };
    let one = run(1);
    assert_eq!(one, run(2));
    assert_eq!(one, run(8));
}

//endregion

//region The shared room

fn full_brain(pieces: usize, most_links: u32) -> Brain {
    let case = Case {
        most_links,
        destination_neurons: 20,
        ..Case::new(Destination::Ordinary, 3, 3)
    };
    brain_of(case, Some(pieces))
}

#[test]
fn the_room_is_shared_out_exactly_as_the_limit_says_whatever_the_number_of_pieces() {
    for pieces in [1, 2, 4, 7] {
        let mut brain = full_brain(pieces, 25);
        let mut refused_before = 0;
        for burst in 0..300 {
            brain.run(1);
            let answer = report(&mut brain, MEM, ORD).unwrap();
            let held: u32 = brain.engine.rayon_data.learned_mappings.mappings[0]
                .pieces
                .iter()
                .map(|piece| piece.links_in_use)
                .sum();
            assert_eq!(held, answer.links, "{pieces} pieces, burst {burst}: the pieces hold what the report says");
            assert!(
                answer.links <= 25,
                "{pieces} pieces, burst {burst}: {} links over the limit of 25",
                answer.links
            );
            assert!(answer.links_refused >= refused_before, "refused never goes down");
            refused_before = answer.links_refused;
            let rows = links(&mut brain, MEM, ORD);
            assert_eq!(
                rows.len(),
                answer.links as usize,
                "{pieces} pieces, burst {burst}: every link counted is there"
            );
        }
        let answer = report(&mut brain, MEM, ORD).unwrap();
        // Memories die and come, so the links go and are made again, and the mapping is at its limit when it has refused something
        assert!(answer.was_ever_full && answer.links_refused > 0, "{pieces} pieces: {answer:?}");
        let mut most = 0;
        for _ in 0..40 {
            brain.run(1);
            most = most.max(report(&mut brain, MEM, ORD).unwrap().links);
        }
        assert_eq!(most, 25, "{pieces} pieces: the room is used up to the last link");
    }
}

#[test]
fn a_small_limit_makes_the_same_number_of_links_and_refusals_in_one_piece_and_in_many_in_the_first_burst_it_runs_out() {
    // Until the room runs out nothing differs. Then the pieces may hold other links, but at the burst in which it ends, the numbers match
    let first_full = |pieces: usize| {
        let mut brain = full_brain(pieces, 25);
        for burst in 0..300 {
            brain.run(1);
            let answer = report(&mut brain, MEM, ORD).unwrap();
            if answer.was_ever_full {
                return (burst, answer.links, answer.links_refused);
            }
        }
        panic!("{pieces} pieces never ran out of room");
    };
    let one = first_full(1);
    for pieces in [2, 4, 7] {
        assert_eq!(first_full(pieces), one, "{pieces} pieces against one");
    }
}

/// Whether a neuron fires in a burst, one time in `one_in`, by a mix of the burst, the neuron and a salt
fn mixed(burst: usize, neuron: usize, salt: usize, one_in: usize) -> bool {
    (burst.wrapping_mul(2_654_435_761) ^ neuron.wrapping_mul(40_503) ^ salt.wrapping_mul(97))
        .rotate_left(7)
        .is_multiple_of(one_in)
}

#[test]
fn when_only_the_neurons_of_one_piece_fire_that_piece_takes_all_the_room_and_the_numbers_are_those_of_one_piece() {
    const LIMIT: u32 = 25;
    let case = Case {
        destination_neurons: 64,
        most_links: LIMIT,
        ..Case::new(Destination::Ordinary, 1, 3)
    };
    // 64 neurons in 4 pieces: blocks of 16, so the neurons 0 to 15 are piece 0 and are the only ones that fire. Each source wants up to 16
    // links, and 25 is no multiple of that. A fair share of the limit is 7 links, so the pool of the piece must grow past it
    let (mut many, mut one) = (brain_of(case, Some(4)), brain_of(case, Some(1)));
    assert_eq!(many.engine.rayon_data.learned_mappings.mappings[0].map, PieceMap { pieces: 4, block: 16 });
    let mut first_refusal = None;
    for burst in 0..400 {
        let mut fires: Vec<(usize, usize)> = (0..12).filter(|neuron| mixed(burst, *neuron, 1, 3)).map(|neuron| (UP, neuron)).collect();
        fires.extend((0..16).filter(|neuron| mixed(burst, *neuron, 2, 2)).map(|neuron| (ORD, neuron)));
        tick(&mut many, &fires);
        tick(&mut one, &fires);
        let (a, b) = (report(&mut many, MEM, ORD).unwrap(), report(&mut one, MEM, ORD).unwrap());
        let pieces = &many.engine.rayon_data.learned_mappings.mappings[0].pieces;
        assert!(
            pieces[1..].iter().all(|piece| piece.links_in_use == 0 && piece.links.is_empty()),
            "burst {burst}: only piece 0 holds links"
        );
        assert!(
            pieces[0].links.len() <= LIMIT as usize,
            "burst {burst}: the pool of the piece is {} long",
            pieces[0].links.len()
        );
        assert!(a.links <= LIMIT);
        if first_refusal.is_none() {
            // Up to and including the first burst that refuses, both give the same numbers
            assert_eq!(
                (a.links, a.links_refused, a.was_ever_full),
                (b.links, b.links_refused, b.was_ever_full),
                "burst {burst}"
            );
            assert_eq!(links(&mut many, MEM, ORD).len(), a.links as usize);
            if a.links_refused > 0 {
                first_refusal = Some(burst);
                assert_eq!(
                    a.links, LIMIT,
                    "the room ended inside a source candidate and the mapping holds exactly the limit"
                );
                assert!(a.was_ever_full);
            }
        }
    }
    assert!(first_refusal.is_some(), "the room ran out");
    assert_eq!(report(&mut many, MEM, ORD).unwrap().links, LIMIT, "the mapping is at its limit");
}

//endregion

//region Slots and sizes

#[test]
fn old_links_are_gone_in_every_piece_when_a_slot_is_used_again() {
    for case in [CASES[1], CASES[3]] {
        let mut brain = brain_of(case, Some(6));
        for burst in 0..400 {
            brain.run(1);
            // Every link names the memory that is in its slots now, at both ends
            let source = memories(&brain, MEM);
            let destination = memories(&brain, case.destination_id());
            for (from, to) in case.pairs() {
                for (slot, birth, destination_slot, destination_birth, _, _) in links(&mut brain, from, to) {
                    let alive = |memories: &[(usize, u32, bool)], slot: u32, birth: u32| {
                        memories.iter().any(|(at, born, _)| *at == slot as usize && *born == birth)
                    };
                    assert!(
                        alive(&source, slot, birth),
                        "{case:?} burst {burst}: a link of a memory that is gone from slot {slot}"
                    );
                    if matches!(case.destination, Destination::Memory) {
                        let memories = if to == MEM { &source } else { &destination };
                        assert!(
                            alive(memories, destination_slot, destination_birth),
                            "{case:?} burst {burst}: a link to a memory that is gone"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn an_ordinary_destination_resized_across_a_piece_boundary_gets_the_pieces_its_size_gives_and_nothing_from_before() {
    let case = Case {
        slots: 300,
        destination_neurons: 10,
        lifespan: 90,
        most_links: 200_000,
        ..Case::new(Destination::Ordinary, 3, 3)
    };
    let mut brain = brain_of(case, None);
    assert_eq!(piece_counts(&brain), vec![1]);
    brain.run(150);
    assert!(!links(&mut brain, MEM, ORD).is_empty());
    // 300 slots and 300 neurons are 90,000 pairs
    brain.resize(ORD, 300);
    assert_eq!(piece_counts(&brain), vec![2], "the number of pieces follows the new size");
    assert!(links(&mut brain, MEM, ORD).is_empty(), "nothing is left from before");
    assert_eq!(report(&mut brain, MEM, ORD).unwrap().links, 0);
    for neuron in 0..300 {
        assert_eq!(input_of(&brain, ORD, neuron, 0), 0.0);
    }
    brain.run(1);
    brain.run(200);
    assert!(!links(&mut brain, MEM, ORD).is_empty(), "it learns again");
    let mapping = &brain.engine.rayon_data.learned_mappings.mappings[0];
    assert!(mapping.pieces.iter().all(|piece| piece.links_in_use > 0), "the links are in both pieces");
    // And back to a size that needs one
    brain.resize(ORD, 10);
    assert_eq!(piece_counts(&brain), vec![1]);
    assert!(links(&mut brain, MEM, ORD).is_empty());
    brain.run(150);
    assert!(links(&mut brain, MEM, ORD).iter().all(|row| row.2 < 10));
}

//endregion

//region The fingerprint of a watched area (phase 2c)

#[test]
fn a_source_of_many_chunks_has_the_fingerprint_of_the_plain_sum_on_any_number_of_threads() {
    use super::memory::{ByPlace, RayonMemorySource};
    use super::plastic_synapses_tests::Fiq;
    use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::pattern::FiringFingerprint;
    use crate::burst_cpu::shared_structs::PerNeuronUbiquitousFlags;
    use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

    // Chunks of 4,096 neurons: a source of several, the last one not full, placed after other neurons and followed by some
    for (before, neurons) in [(0usize, 4_096usize), (10, 4_097), (0, 5 * 4_096 + 123), (77, 9 * 4_096), (3, 1)] {
        let mut flags = vec![PerNeuronUbiquitousFlags::default(); before + neurons + 50];
        let mut plain = FiringFingerprint::default();
        for local in 0..neurons {
            // Every kind of neuron fires in some places: all at the start of a chunk, the last of the source, and others by a mix
            let fires = local % 4_096 == 0 || local + 1 == neurons || (local as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 59 == 3;
            flags[before + local].set_scratch_is_firing(fires);
            if fires {
                plain.add(local as u64);
            }
        }
        // A neuron of another area next to it fires too, which the source must not see
        flags[before + neurons].set_scratch_is_firing(true);
        let source = RayonMemorySource::<Fiq> {
            cortical_index: crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex::quant_from_usize_unchecked(0),
            engine_neurons: before..before + neurons,
            memory: None,
        };
        assert!(!plain.is_silent());
        for threads in [1, 2, 8] {
            let found = in_threads(threads, || source.fingerprint(&flags, &ByPlace));
            assert_eq!(found, plain, "{neurons} neurons after {before}, {threads} threads");
        }
    }
}

//endregion

//region Weights of another quantization

/// A piece keeps the weights in the type it is made for, without going through `f32`
#[test]
fn a_piece_holds_weights_of_16_bits() {
    let mut piece = LearnedPiece::<u16, u16, f16>::new(4, 0);
    piece.grow_for(3, 3, 3);
    piece.sources.resize(4, LearnedLinkSource::EMPTY);
    // The number next to 1, the largest and the smallest
    let weights = [f16::from_bits(0x3C01), f16::MAX, f16::from_bits(1)];
    let mut store = LearnedLinkStore::new(&mut piece.links, &mut piece.first_free, &mut piece.sources);
    store.set_birth(2, 7);
    for (destination, weight) in weights.into_iter().enumerate() {
        assert!(store
            .add(2, LearnedLink::new(destination as u16, 0, SynapseLearning::new(weight)))
            .is_ok());
    }
    let mut found = Vec::new();
    store.visit(2, |link| {
        found.push((link.destination, link.learning.weight));
        LearnedLinkVisit::Keep
    });
    found.sort_by_key(|link| link.0);
    assert_eq!(found, [(0, weights[0]), (1, weights[1]), (2, weights[2])]);
    assert_eq!(
        (size_of::<LearnedLink<u16, u16, f16>>(), size_of::<LearnedLink<u32, u32, f32>>()),
        (16, 20)
    );
}

//endregion
