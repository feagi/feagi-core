//! Removing and resizing areas gives, bit for bit, what it gave when the numbers here were written down. They were made with the code from
//! before a resize could take several areas, so they show that a resize of an area that no memory area watches did not change with it.
//! `state` holds every value of every neuron, synapse, link and memory. A change that is meant to give another result writes them down anew

use super::area_removal_tests::{id, world, Brain, Kind};
use core::fmt::Debug;

#[derive(Clone, Copy, Debug)]
enum Edit {
    Resize(usize, usize),
    Remove(usize),
}

/// FNV-1a of the text of a value, in which two decimals only look the same if their bits are
fn add_to(fingerprint: &mut u64, value: &impl Debug) {
    // The numbers below were written down under the memory model's former type names, which the text holds
    let text = format!("{value:?}").replace("FeagiLegacyMemory", "FeagiLegacyMemory").replace("feagi_legacy_memory", "feagi_legacy_memory");
    for byte in text.bytes() {
        *fingerprint = (*fingerprint ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
}

/// Of the brain right after each edit, of every fire until the next, and of the brain then
fn fingerprint_of(mut brain: Brain, edits: &[Edit]) -> u64 {
    let mut fingerprint = 0xcbf2_9ce4_8422_2325;
    add_to(&mut fingerprint, &brain.run(120));
    for edit in edits {
        match *edit {
            Edit::Resize(area, neurons) => brain.resize(area, neurons),
            Edit::Remove(area) => brain.remove(area),
        }
        brain.check_integrity();
        add_to(&mut fingerprint, &(brain.state(), brain.lengths()));
        add_to(&mut fingerprint, &brain.run(80));
        add_to(&mut fingerprint, &(brain.state(), brain.lengths()));
    }
    fingerprint
}

/// Areas before and behind others, with plain, learning and self connections, a leak that is tuned, and memory areas elsewhere
const RESIZES: [Edit; 8] = [
    Edit::Resize(id::X, 5),
    Edit::Resize(id::HOMEOSTAT_BEFORE, 1),
    Edit::Resize(id::SELF, 40),
    Edit::Resize(id::X, 70),
    Edit::Resize(id::HOMEOSTAT_BEHIND, 6),
    Edit::Resize(id::X, 1),
    Edit::Resize(id::SELF, 2),
    Edit::Resize(id::HOMEOSTAT_BEFORE, 3),
];

/// A memory area with two sources and a twin of each, an area before them and one behind. Without modulators, so every area can go
fn remembering(chance: bool) -> Brain {
    let mut brain = if chance { Brain::new() } else { Brain::without_chance() };
    brain.add(id::X, 3, Kind::Relay, 1.0);
    brain.add(id::INPUT, 2, Kind::Input, 1.0);
    brain.add(id::S, 5, Kind::Relay, 1.0);
    brain.add(id::Q, 3, Kind::Relay, 1.0);
    brain.add_memory(id::MEMORY, 3);
    brain.add_memory_input(id::MEMORY, id::S);
    brain.add_memory_input(id::MEMORY, id::Q);
    brain.add_twin(id::TWIN_S, id::S, id::MEMORY);
    brain.add_twin(id::TWIN_Q, id::Q, id::MEMORY);
    brain.add(id::SELF, 3, Kind::Relay, 1.0);
    brain.link(id::INPUT, id::X);
    brain.learn(id::X, id::S);
    brain.link(id::INPUT, id::S);
    brain.learn(id::INPUT, id::Q);
    brain.link(id::TWIN_Q, id::SELF);
    brain.learn(id::SELF, id::SELF);
    brain
}

/// An ordinary area, a source of a memory area, the memory area itself and a twin it left, with resizes between
const REMOVALS: [Edit; 7] = [
    Edit::Remove(id::X),
    Edit::Resize(id::SELF, 5),
    Edit::Remove(id::S),
    Edit::Resize(id::SELF, 2),
    Edit::Remove(id::MEMORY),
    Edit::Remove(id::TWIN_Q),
    Edit::Remove(id::SELF),
];

#[test]
fn resizes_give_what_they_gave_before() {
    let found = [false, true].map(|chance| fingerprint_of(world(true, chance), &RESIZES));
    assert_eq!(found, [0xc8ae_a315_f78a_3d8e, 0x0fca_9b0f_3654_7d8e], "{found:#018x?}");
}

#[test]
fn removals_give_what_they_gave_before() {
    let found = [false, true].map(|chance| fingerprint_of(remembering(chance), &REMOVALS));
    assert_eq!(found, [0x6191_1e10_14aa_cc11, 0x2f70_9c44_e24f_4259], "{found:#018x?}");
}
