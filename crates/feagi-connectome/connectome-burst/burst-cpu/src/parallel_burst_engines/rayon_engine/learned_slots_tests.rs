//! Input slots of learned mappings, and a memory slot that is used again. The slots are checked by where they are, and by what arrives
//! through them: a value written by hand into slot `k` of a neuron must reach it in the burst the delay of entry `k` says, and add up with
//! what ordinary synapses send. All values are whole numbers below 2^24, so the sums are exact and the expected ones are worked out from
//! nothing but the meaning of a delay

use super::area_removal_tests::{memory_neurogenesis, Brain, Kind, Placed, MEMORY_SLOTS};
use super::plastic_synapses_tests::{add_cortical_area, fire, run_burst, Area};
use crate::spike_train::fired_within;
use burst_basis::connectome_reshaping::{ConnectomeReshapeError, ConnectomeReshapeStepCorticalAreaAdd};
use connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineNeuronIndex;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::NMMemoryFireHashingQuantEnum;
use connectome_basis::neuron_models::neuron_models::NMEnum;
use connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use feagi_basis::neurons::CorticalAreaNeuronPotential;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

fn delay(bursts: usize) -> SynapticDelay {
    SynapticDelay::new(bursts as u8).unwrap()
}

//region A destination with learned and ordinary inputs

const UNRELATED: usize = 5;
const FIRST: usize = 1;
const SECOND: usize = 2;
const DESTINATION: usize = 3;
const THIRD: usize = 4;

/// What an ordinary source sends through its all to all mapping, and the delay of that mapping. Each fire adds the strength to every
/// neuron of the destination
const SOURCES: [(usize, f32, usize); 3] = [(FIRST, 1.0, 1), (SECOND, 16.0, 3), (THIRD, 256.0, 2)];

/// Something sent in a burst that reaches a neuron, or all neurons, once the delay is over
struct Sent {
    burst: usize,
    delay: usize,
    /// None: every neuron of the destination
    neuron: Option<usize>,
    value: f32,
}

struct Rig {
    brain: Brain,
    /// The delay of each learned mapping into the destination, in the order of its slots
    entries: Vec<usize>,
    sent: Vec<Sent>,
    /// The sources that have a mapping into the destination now
    linked: Vec<usize>,
    burst: usize,
}

fn charge_of(rig: &Rig, neuron: usize) -> f32 {
    let area = rig.brain.area(DESTINATION);
    let start = rig
        .brain
        .engine
        .rayon_data
        .table_cortical
        .cortical_lookups
        .get(area)
        .unwrap()
        .model_neuron_quant_start
        .quant_to_usize();
    rig.brain.engine.rayon_data.neuron_potentials.feagi_legacy_32_bit.store()[start + neuron].deref()
}

impl Rig {
    /// An unrelated area first, then the sources, the destination with 3 neurons, and the last source. The sources have mappings into the
    /// destination and no learned mapping yet
    fn new() -> Self {
        let mut brain = Brain::without_chance();
        brain.add(UNRELATED, 2, Kind::Input, 1.0);
        brain.add(FIRST, 2, Kind::Input, 1.0);
        brain.add(SECOND, 1, Kind::Input, 16.0);
        brain.add(DESTINATION, 3, Kind::Input, 1.0);
        brain.add(THIRD, 2, Kind::Input, 256.0);
        for (source, _, bursts) in SOURCES {
            brain.link_delayed(source, DESTINATION, delay(bursts));
        }
        Self {
            brain,
            entries: vec![],
            sent: vec![],
            linked: SOURCES.map(|(source, _, _)| source).to_vec(),
            burst: 0,
        }
    }

    fn area(&self) -> Area {
        self.brain.area(DESTINATION)
    }

    fn add_entry(&mut self, bursts: usize) {
        let area = self.area();
        let place = self
            .brain
            .engine
            .connectome_allocator
            .add_learned_incoming(&area, delay(bursts), &mut self.brain.engine.rayon_data)
            .unwrap();
        assert_eq!(place, self.entries.len(), "an entry goes behind the others");
        self.entries.push(bursts);
    }

    fn remove_entry(&mut self, place: usize) {
        let area = self.area();
        self.brain
            .engine
            .connectome_allocator
            .remove_learned_incoming(&area, place, &mut self.brain.engine.rayon_data)
            .unwrap();
        self.entries.remove(place);
    }

    /// The input slots of neuron `neuron` of the destination: where they start, and how many
    fn slots_of(&self, neuron: usize) -> (usize, usize) {
        let data = &self.brain.engine.rayon_data;
        let start = data
            .table_cortical
            .cortical_lookups
            .get(self.area())
            .unwrap()
            .engine_neuron_start
            .quant_to_usize();
        let slots = data
            .phase_6_consolidator_dynamics
            .neuron_inputs
            .get(EngineNeuronIndex::quant_from_usize_unchecked(start + neuron))
            .unwrap();
        (slots.start.quant_to_usize(), slots.count.quant_to_usize())
    }

    fn neurons(&self) -> usize {
        self.brain.placed(DESTINATION).neurons
    }

    fn set_slot(&mut self, slot: usize, value: f32) {
        let slots = &mut self.brain.engine.rayon_data.neuron_input_slots.float_32;
        *slots
            .get_mut(crate::shared_structs::NeuronInputSlotIndex::quant_from_usize_unchecked(slot))
            .unwrap() = CorticalAreaNeuronPotential::new(value);
    }

    /// Where everything is: the entries, and the slots of every neuron. Slot `k` of a neuron is its `start + k`, the synapses are behind
    /// them, and nothing else uses a slot of the area
    fn check_layout(&self) {
        let details = self.brain.engine.connectome_allocator.cortical_areas[self.area().quant_to_usize()]
            .as_ref()
            .unwrap();
        let listed: Vec<usize> = details.learned_incoming.iter().map(|entry| usize::from(entry.bursts())).collect();
        assert_eq!(listed, self.entries);
        let ordinary: usize = self.linked.iter().map(|source| self.brain.placed(*source).neurons).sum();
        let mut next = details.occupied_input_slots.start;
        let mut free_for_synapses = std::collections::BTreeSet::new();
        for neuron in 0..self.neurons() {
            let (start, count) = self.slots_of(neuron);
            assert_eq!(
                count,
                self.entries.len() + ordinary,
                "neuron {neuron}: a slot for each entry and each synapse"
            );
            assert_eq!(start, next, "neuron {neuron}: slots follow each other");
            next += count;
            free_for_synapses.extend(start + self.entries.len()..start + count);
        }
        assert_eq!(next - details.occupied_input_slots.start, details.occupied_input_slots.len());
        // The synapses entering the area use the slots behind the learned ones, each once
        let data = &self.brain.engine.rayon_data;
        let mut used = std::collections::BTreeSet::new();
        for bundle in &details.incoming_axon_bundles {
            let table = data.table_axon_bundle.axon_bundle_lookups.get(*bundle).unwrap();
            let first = table.engine_synapse_start.quant_to_usize();
            for synapse in &data.phase_5_synapse_dynamics.synapses.store()[first..first + table.number_synapses.quant_to_usize()] {
                assert!(used.insert(synapse.output_slot.quant_to_usize()), "no two synapses share a slot");
            }
        }
        assert_eq!(
            used, free_for_synapses,
            "the synapses use the slots behind the learned ones, and all of them"
        );
    }

    fn zero_learned_slots(&mut self) {
        for neuron in 0..self.neurons() {
            let (start, _) = self.slots_of(neuron);
            for entry in 0..self.entries.len() {
                self.set_slot(start + entry, 0.0);
            }
        }
    }

    /// One burst: the sources in `fires` fire, and `writes` (entry, neuron, value) go into learned slots by hand. Then every learned slot
    /// is zero again, as the phase that will write them does
    fn burst(&mut self, fires: &[(usize, usize)], writes: &[(usize, usize, f32)]) {
        // What a slot holds is only meaningful once whatever writes it has written it in this burst. A slot that a new lay-out gave to
        // another place holds what the one before it held, so a test that writes by hand starts from zero, as the phase that will write them
        self.zero_learned_slots();
        for (source, neuron) in fires {
            let Some((_, strength, bursts)) = SOURCES.iter().copied().find(|(id, _, _)| id == source) else {
                continue;
            };
            if !self.linked.contains(source) {
                // Fires, but nothing leaves it for the destination
                continue;
            }
            let area = self.brain.area(*source);
            fire(&mut self.brain.engine, &area, *neuron);
            self.sent.push(Sent {
                burst: self.burst,
                delay: bursts,
                neuron: None,
                value: strength,
            });
        }
        for (entry, neuron, value) in writes {
            let (start, _) = self.slots_of(*neuron);
            self.set_slot(start + entry, *value);
            self.sent.push(Sent {
                burst: self.burst,
                delay: self.entries[*entry],
                neuron: Some(*neuron),
                value: *value,
            });
        }
        run_burst(&mut self.brain.engine);
        self.zero_learned_slots();
        // By the end of a burst, neurons hold what arrives in the next one
        let burst = self.burst;
        for neuron in 0..self.neurons() {
            let expected: f32 = self
                .sent
                .iter()
                .filter(|sent| sent.burst + sent.delay <= burst + 1 && sent.neuron.is_none_or(|only| only == neuron))
                .map(|sent| sent.value)
                .sum();
            assert_eq!(
                charge_of(self, neuron),
                expected,
                "neuron {neuron} after burst {burst}, entries {:?}",
                self.entries
            );
        }
        self.burst += 1;
    }

    /// Some bursts of an irregular script. Every source fires now and then, and every entry gets values for different neurons
    fn run(&mut self, bursts: usize) {
        for _ in 0..bursts {
            let burst = self.burst;
            let fires: Vec<(usize, usize)> = SOURCES
                .iter()
                .filter(|(source, _, _)| self.brain.areas.iter().any(|placed| placed.id == *source))
                .flat_map(|(source, _, _)| (0..self.brain.placed(*source).neurons).map(move |neuron| (*source, neuron)))
                .filter(|(source, neuron)| (burst * 5 + source * 3 + neuron * 7).is_multiple_of(6))
                .collect();
            let writes: Vec<(usize, usize, f32)> = (0..self.entries.len())
                .flat_map(|entry| (0..self.neurons()).map(move |neuron| (entry, neuron)))
                .filter(|(entry, neuron)| (burst * 3 + entry * 5 + neuron * 2).is_multiple_of(7))
                .map(|(entry, neuron)| (entry, neuron, (4096u32 << entry) as f32 * (neuron + 1) as f32))
                .collect();
            self.burst(&fires, &writes);
        }
    }
}

#[test]
fn learned_slots_come_first_and_the_synapses_follow() {
    let mut rig = Rig::new();
    rig.check_layout();
    for (place, bursts) in [1, 2, 4].into_iter().enumerate() {
        rig.add_entry(bursts);
        assert_eq!(rig.entries.len(), place + 1);
        rig.check_layout();
    }
    // Slot k of every neuron, as the design says: the neuron's first slot plus k
    for neuron in 0..3 {
        let (start, count) = rig.slots_of(neuron);
        assert_eq!(count, 3 + 5);
        assert!(start + 2 < start + count);
    }
}

#[test]
fn values_in_learned_slots_arrive_in_the_burst_of_their_delay_and_add_up_with_the_synapses() {
    for threads in [1, 8] {
        rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap().install(|| {
            let mut rig = Rig::new();
            for bursts in [1, 2, 4] {
                rig.add_entry(bursts);
            }
            rig.run(60);
        });
    }
}

#[test]
fn a_single_learned_entry_of_delay_one_adds_to_the_charge_of_the_same_burst() {
    let mut rig = Rig::new();
    rig.add_entry(1);
    rig.burst(&[], &[(0, 1, 1024.0)]);
    assert_eq!(charge_of(&rig, 1), 1024.0);
    assert_eq!(charge_of(&rig, 0), 0.0);
}

#[test]
fn removing_an_entry_moves_the_ones_behind_it_up_and_what_is_on_its_way_arrives() {
    let mut rig = Rig::new();
    for bursts in [1, 2, 4] {
        rig.add_entry(bursts);
    }
    rig.run(14);
    // The one with the delay of 2 goes, the one with 4 is slot 1 now, with values still on their way to the neurons
    rig.remove_entry(1);
    rig.check_layout();
    rig.run(20);
    // And an entry can be added to an area that runs, with a delay longer than any it had
    rig.add_entry(6);
    rig.check_layout();
    rig.run(30);
    rig.remove_entry(0);
    rig.remove_entry(0);
    rig.remove_entry(0);
    rig.check_layout();
    assert!(rig.entries.is_empty());
    rig.run(20);
}

#[test]
fn removing_another_area_a_bundle_and_resizing_keep_the_slots() {
    let mut rig = Rig::new();
    for bursts in [1, 2, 4] {
        rig.add_entry(bursts);
    }
    rig.run(10);

    // An area that lies before the destination goes, so its neurons move
    rig.brain.remove(UNRELATED);
    rig.check_layout();
    rig.run(10);

    // A source goes. What it sent stays on its way
    rig.brain.remove(THIRD);
    rig.linked.retain(|source| *source != THIRD);
    rig.check_layout();
    rig.run(10);

    // One bundle goes: the link of the second source, which is the second of the brain's links now
    rig.brain.remove_bundle_of_link(1);
    rig.linked.retain(|source| *source != SECOND);
    rig.check_layout();
    rig.run(10);

    // A source gets more neurons, so the destination is laid out again
    rig.brain.resize(FIRST, 4);
    rig.check_layout();
    rig.run(10);

    // The destination itself gets more neurons. What was on its way to the old ones is gone
    rig.brain.resize(DESTINATION, 5);
    rig.sent.clear();
    rig.check_layout();
    assert_eq!(rig.slots_of(4).1, 3 + 4);
    rig.run(20);

    // And fewer, with the entries still there
    rig.brain.resize(DESTINATION, 2);
    rig.sent.clear();
    rig.check_layout();
    rig.run(20);
}

#[test]
fn an_edit_that_is_refused_changes_nothing() {
    let mut rig = Rig::new();
    rig.add_entry(3);
    let area = rig.area();
    let snapshot = |rig: &Rig| {
        let details = rig.brain.engine.connectome_allocator.cortical_areas[rig.area().quant_to_usize()]
            .as_ref()
            .unwrap();
        (
            details.learned_incoming.clone(),
            details.occupied_input_slots.clone(),
            rig.brain.engine.rayon_data.neuron_input_slots.float_32.len(),
            (0..rig.neurons()).map(|neuron| rig.slots_of(neuron)).collect::<Vec<_>>(),
        )
    };
    let before = snapshot(&rig);

    // An entry that is not there
    let error = rig
        .brain
        .engine
        .connectome_allocator
        .remove_learned_incoming(&area, 1, &mut rig.brain.engine.rayon_data)
        .unwrap_err();
    assert!(matches!(error, ConnectomeReshapeError::UnknownFailure));
    assert!(snapshot(&rig) == before);

    // No room for the slots: the limit is what the arrays hold now
    let held = rig.brain.engine.rayon_data.estimate_held().needed();
    let most = rig.brain.engine.connectome_allocator.most_bytes();
    rig.brain.engine.connectome_allocator.set_most_bytes(held);
    let error = rig
        .brain
        .engine
        .connectome_allocator
        .add_learned_incoming(&area, delay(9), &mut rig.brain.engine.rayon_data)
        .unwrap_err();
    assert!(matches!(error, ConnectomeReshapeError::WouldExceedMemory { .. }), "{error}");
    assert!(snapshot(&rig) == before);
    // The same with a delay that would need rings, in an area that has none
    let error = rig
        .brain
        .engine
        .connectome_allocator
        .add_learned_incoming(&area, delay(255), &mut rig.brain.engine.rayon_data)
        .unwrap_err();
    assert!(matches!(error, ConnectomeReshapeError::WouldExceedMemory { .. }), "{error}");
    assert!(snapshot(&rig) == before);

    rig.brain.engine.connectome_allocator.set_most_bytes(most);
    rig.add_entry(9);
    rig.check_layout();
    rig.run(20);
}

//endregion

//region A memory slot that is used again

/// A memory area that holds one neuron, so a second pattern takes the slot of the first
fn add_single_neuron_memory(brain: &mut Brain, id: usize, source: usize) {
    let NMEnum::MemoryFireHashing(NMMemoryFireHashingQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(mut generator))) =
        memory_neurogenesis(1)
    else {
        panic!("the memory area of these tests is made by a generator");
    };
    generator.cortical_properties.most_neurons = core::num::NonZeroU32::new(1);
    let cortical_area_neurogenesis = NMEnum::MemoryFireHashing(NMMemoryFireHashingQuantEnum::Standard32Bit(
        NeurogenesisStorageOrGenerator::Generator(generator),
    ));
    let area = add_cortical_area(&mut brain.engine, ConnectomeReshapeStepCorticalAreaAdd { cortical_area_neurogenesis });
    brain.areas.push(Placed {
        id,
        area,
        neurons: MEMORY_SLOTS,
        kind: Kind::Memory,
        psp: 1.0,
        leak: 0.0,
    });
    brain.add_memory_input(id, source);
}

const PATTERNS: usize = 10;
const MEMORY: usize = 11;
const LATE: usize = 12;

/// The memory neuron of a slot: its birth number, and if it is in use
fn memory_neuron(brain: &Brain, slot: usize) -> (u32, bool) {
    let start = brain
        .engine
        .rayon_data
        .table_cortical
        .cortical_lookups
        .get(brain.area(MEMORY))
        .unwrap()
        .model_neuron_quant_start
        .quant_to_usize();
    let neuron = &brain.engine.rayon_data.neuron_model_data.memory_fire_hashing_32_bit.store()[start + slot]
        .internal
        .memory;
    (neuron.birth_number, neuron.is_in_use())
}

fn memory_charge(brain: &Brain, slot: usize) -> (f32, bool) {
    let table = brain.engine.rayon_data.table_cortical.cortical_lookups.get(brain.area(MEMORY)).unwrap();
    let potential =
        brain.engine.rayon_data.neuron_potentials.memory_fire_hashing_32_bit.store()[table.model_neuron_quant_start.quant_to_usize() + slot].deref();
    let flags = brain.engine.rayon_data.phase_2_neuron_dynamics.neuron_flags.store()[table.engine_neuron_start.quant_to_usize() + slot];
    (potential, flags.scratch_is_getting_incoming_fire())
}

/// Two patterns, one after the other, in a memory area that holds one neuron
fn two_patterns() -> Brain {
    let mut brain = Brain::without_chance();
    brain.add(PATTERNS, 2, Kind::Input, 1.0);
    add_single_neuron_memory(&mut brain, MEMORY, PATTERNS);
    brain
}

#[test]
fn a_memory_in_a_reused_slot_has_an_empty_spike_train() {
    let mut brain = two_patterns();
    let memory = brain.area(MEMORY);
    brain.engine.rayon_data.firing.keep_spike_trains(memory, MEMORY_SLOTS, 8);
    let patterns = brain.area(PATTERNS);

    // The first pattern makes the neuron of slot 0, which fires two bursts later
    fire(&mut brain.engine, &patterns, 0);
    for _ in 0..4 {
        run_burst(&mut brain.engine);
    }
    assert_eq!(memory_neuron(&brain, 0), (0, true));
    assert!(
        fired_within(brain.engine.rayon_data.firing.spike_train(&memory, 0), 8),
        "the first memory fired"
    );

    // The second pattern takes its place: the area is full, so the first goes and the new one is made in the same slot
    fire(&mut brain.engine, &patterns, 1);
    run_burst(&mut brain.engine);
    run_burst(&mut brain.engine);
    assert_eq!(memory_neuron(&brain, 0), (1, true), "the slot holds a new memory");
    assert!(
        !fired_within(brain.engine.rayon_data.firing.spike_train(&memory, 0), 8),
        "the new memory has not fired, and must not read as if the old one had"
    );

    // And it fires on its own account later
    for _ in 0..3 {
        run_burst(&mut brain.engine);
    }
    assert!(fired_within(brain.engine.rayon_data.firing.spike_train(&memory, 0), 8));
}

#[test]
fn input_on_its_way_to_a_removed_memory_does_not_reach_the_new_one_in_its_slot() {
    let mut brain = two_patterns();
    brain.add(LATE, 1, Kind::Input, 1.0);
    brain.link_delayed(LATE, MEMORY, delay(3));
    let (patterns, late) = (brain.area(PATTERNS), brain.area(LATE));

    // Burst 0: the first pattern. Burst 1 makes its memory, and the late source sends, to arrive in burst 3
    fire(&mut brain.engine, &patterns, 0);
    run_burst(&mut brain.engine);
    fire(&mut brain.engine, &late, 0);
    run_burst(&mut brain.engine);
    assert_eq!(memory_neuron(&brain, 0), (0, true));
    // Burst 2: the second pattern. Burst 3 starts by replacing the memory of slot 0
    fire(&mut brain.engine, &patterns, 1);
    run_burst(&mut brain.engine);
    run_burst(&mut brain.engine);
    assert_eq!(memory_neuron(&brain, 0), (1, true), "the slot holds a new memory");

    // The input arrived in this burst, at the slots that were not replaced
    assert_eq!(memory_charge(&brain, 1), (1.0, true), "the input arrives where it was sent");
    assert_eq!(memory_charge(&brain, 0), (0.0, false), "and does not reach the memory that took the slot");
}

//endregion
