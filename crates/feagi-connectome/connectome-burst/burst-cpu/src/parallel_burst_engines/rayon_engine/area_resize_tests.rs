//! Area resize tests: a brain after a resize must behave and hold the same as one made with the new size.

use super::area_resize::most_bytes_per_read_out;
use super::plastic_synapses_tests::{add_mapping, add_plastic_mapping_by, layout};
use connectome_basis::synapse_models::plasticity::SynapseLearning;
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepAxonBundleReadOut, ConnectomeReshapeStepCorticalAreaReadOut,
    ReadOutPage,
};
use connectome_basis::neuron_models::model_basis::NeuronModel;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::known_list::{ConnectivityRuleKnownListParameters, ConnectivityRuleMapperKnownList};
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use connectome_basis::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseIndex, SynapseV2VModelDefinition};
use super::area_removal_tests::{
    compare_runs, id, memory_neurogenesis, mix, neurogenesis_of, small, some_fire_everywhere, world, Brain, BrainState, Kind, Link, Neurogenesis, Placed,
    RemoveError, Rng, Twin,
};
use super::combined_tests::{connect_data, learns};
use super::plastic_synapses_tests::{add_cortical_area, all_to_all, plastic_mapping_data, Area, Engine, Fiq, PlasticMapping};
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticQuantEnum;
use burst_basis::burst_engine::BurstEngine;
use burst_basis::connectome_editing::{ConnectomeEditEnum, ConnectomeEditError, ConnectomeEditResultantEnum};
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeResultantVisualizationMoved, ConnectomeReshapeStepAxonBundleRemove, ConnectomeReshapeStepCorticalAreaAdd,
    ConnectomeReshapeStepCorticalAreaResize, ConnectomeReshapeStepLearnedMappingAdd, ConnectomeReshapeStepLearnedMappingRemove,
    ConnectomeReshapeStepMemoryInputAdd, ConnectomeReshapeStepMemoryInputRemove, ConnectomeReshapeStepMemoryReplayAdd,
    ConnectomeReshapeStepMemoryTemporalDepthSet, ConnectomeReshapeStepResultantEnum, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use connectome_basis::neuron_models::model_basis::model_data::NeuronModelEditableCorticalProperties;
use connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantEnum;
use connectome_basis::neuron_models::neuron_models::NMEnum;
use connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use core::num::NonZeroU32;
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

type ResizeStep = ConnectomeReshapeStepCorticalAreaResize<Fiq>;
type Moved = ConnectomeReshapeResultantVisualizationMoved<Fiq>;

//region Resizing a brain made from a list

/// What was taken off the resized areas, to be put back
pub(super) struct Detached {
    /// Numbers of the links, in the order they are added again: by destination area, then by axon bundle index
    links: Vec<usize>,
    learned: Vec<ConnectomeReshapeStepLearnedMappingAdd<Fiq>>,
}

impl Brain {
    /// The step that gives area `id` this many neurons
    pub(super) fn resize_step(&self, id: usize, neurons: usize) -> ResizeStep {
        let placed = self.placed(id);
        let cortical_area_neurogenesis = neurogenesis_of(placed.kind, neurons, placed.psp, placed.leak, placed.homeostat, self.chance);
        ResizeStep { area: placed.area, cortical_area_neurogenesis }
    }

    /// The command alone, which the engine refuses while anything is attached to the area
    pub(super) fn run_resize(&mut self, step: ResizeStep) -> Result<Moved, RemoveError> {
        let edit: ConnectomeEditEnum<Fiq> = step.into();
        match block_on_thread(self.engine.run_connectome_edit(edit)) {
            Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaResize(resized))) => Ok(resized.moved),
            Err(ConnectomeEditError::ConnectomeReshapingError(error)) => Err(error),
            _ => panic!("the engine answered with something else"),
        }
    }

    /// Takes off what is attached to the areas, in the reverse of the order it is added again, as the genome does, so that every axon bundle
    /// gets its index again. All inputs of a memory area that watches one of them go, so that they keep their order
    pub(super) fn detach_for_resize(&mut self, is_resized: impl Fn(usize) -> bool) -> Detached {
        let mut links: Vec<usize> = (0..self.links.len()).filter(|number| is_resized(self.links[*number].from) || is_resized(self.links[*number].to)).collect();
        links.sort_by_key(|number| (self.area(self.links[*number].to).quant_to_usize(), self.links[*number].bundle.quant_to_usize()));
        let bundles = links.iter().rev().map(|number| self.links[*number].bundle).collect();
        edit(&mut self.engine, ConnectomeReshapeStepAxonBundleRemove { bundles }.into());

        let areas: Vec<Area> = self.areas.iter().filter(|placed| is_resized(placed.id)).map(|placed| placed.area).collect();
        let learned: Vec<ConnectomeReshapeStepLearnedMappingAdd<Fiq>> = self
            .engine
            .rayon_data
            .learned_mappings
            .mappings
            .iter()
            .filter(|mapping| areas.contains(&mapping.destination))
            .map(|mapping| ConnectomeReshapeStepLearnedMappingAdd {
                source_index: mapping.source,
                destination_index: mapping.destination,
                properties: SMV2VPlasticQuantEnum::Float32(mapping.properties.clone()),
                delay: mapping.delay,
                most_links: NonZeroU32::new(mapping.most_links),
                links_refused: mapping.links_refused,
                was_ever_full: mapping.was_ever_full,
            })
            .collect();
        for add in &learned {
            let step = ConnectomeReshapeStepLearnedMappingRemove { source_index: add.source_index, destination_index: add.destination_index };
            edit(&mut self.engine, step.into());
        }

        for (memory, source) in self.inputs.clone() {
            if self.is_watching(memory, &is_resized) {
                let step = ConnectomeReshapeStepMemoryInputRemove { source_index: self.area(source), memory_index: self.area(memory) };
                edit(&mut self.engine, step.into());
            }
        }
        Detached { links, learned }
    }

    fn is_watching(&self, memory: usize, is_resized: &impl Fn(usize) -> bool) -> bool {
        self.inputs.iter().any(|(watching, source)| *watching == memory && is_resized(*source))
    }

    pub(super) fn attach_after_resize(
        &mut self,
        detached: Detached,
        is_resized: impl Fn(usize) -> bool,
        delay_of: impl Fn(&Link) -> SynapticDelay,
    ) -> Result<(), RemoveError> {
        for (memory, source) in self.inputs.clone() {
            if self.is_watching(memory, &is_resized) {
                let step = ConnectomeReshapeStepMemoryInputAdd {
                    source_index: self.area(source),
                    memory_index: self.area(memory),
                    source_key: 7 + source as u64,
                };
                try_edit(&mut self.engine, step.into())?;
            }
        }
        for number in 0..self.twins.len() {
            let Twin { twin, source, memory } = self.twins[number];
            if self.is_watching(memory, &is_resized) {
                let step = ConnectomeReshapeStepMemoryReplayAdd {
                    source_index: self.area(source),
                    memory_index: self.area(memory),
                    twin_index: self.area(twin),
                };
                try_edit(&mut self.engine, step.into())?;
            }
        }

        // Everything into one destination together, the learned mappings first
        let mut destinations: Vec<Area> = detached.links.iter().map(|number| self.area(self.links[*number].to)).collect();
        destinations.extend(detached.learned.iter().map(|add| add.destination_index));
        destinations.sort_by_key(|area| area.quant_to_usize());
        destinations.dedup();
        let mut learned = detached.learned;
        for destination in destinations {
            while let Some(place) = learned.iter().position(|add| add.destination_index == destination) {
                try_edit(&mut self.engine, learned.remove(place).into())?;
            }
            for number in detached.links.iter().copied() {
                let link = &self.links[number];
                if self.area(link.to) != destination {
                    continue;
                }
                let (from, to) = (self.placed(link.from).neurons, self.placed(link.to).neurons);
                let (delay, is_plastic) = (delay_of(link), link.plastic.is_some());
                let (synaptogenesis, place_of_synapse) = if is_plastic {
                    plastic_mapping_data(to, all_to_all(from, to), learns(), |place| 90.0 + place as f32)
                } else {
                    (connect_data(from, to), vec![])
                };
                let step = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
                    source_index: self.area(link.from),
                    destination_index: destination,
                    synaptogenesis,
                    delay,
                };
                let ConnectomeReshapeStepResultantEnum::VoxelToVoxelMappingEntryAdd(added) = try_edit(&mut self.engine, step.into())? else {
                    panic!("the engine answered with something else")
                };
                let link = &mut self.links[number];
                assert_eq!(added.mapping_axon_index, link.bundle, "the axon bundle has its index again");
                link.delay = delay;
                link.plastic = is_plastic.then_some(PlasticMapping { axon_bundle: link.bundle, place_of_synapse });
            }
        }
        Ok(())
    }

    /// Resizes areas as the genome does: takes off what is attached, resizes one after the other, and puts it back with new synapses. An
    /// error leaves what was taken off where it is
    fn try_resize_areas_with(&mut self, areas: &[(usize, usize)], delay_of: impl Fn(&Link) -> SynapticDelay) -> Result<(), RemoveError> {
        let is_resized = |area: usize| areas.iter().any(|(id, _)| *id == area);
        let detached = self.detach_for_resize(is_resized);
        for (id, neurons) in areas {
            self.try_resize_detached(self.resize_step(*id, *neurons), *id, *neurons)?;
        }
        self.attach_after_resize(detached, is_resized, delay_of)
    }

    /// The command, with what it answers checked against where the areas start in the visualization
    pub(super) fn try_resize_detached(&mut self, step: ResizeStep, id: usize, neurons: usize) -> Result<Moved, RemoveError> {
        let start_of = |brain: &Self, id: usize| {
            let table = brain.engine.rayon_data.table_cortical.cortical_lookups.get(brain.area(id)).unwrap();
            table.visualization_start.map(|start| start.quant_to_usize())
        };
        let others: Vec<(usize, Option<usize>)> =
            self.areas.iter().filter(|placed| placed.id != id).map(|placed| (placed.id, start_of(self, placed.id))).collect();
        let moved = self.run_resize(step)?;
        for (other, start) in others {
            let expected = start.map(|start| {
                if start > moved.freed_start.quant_to_usize() { start - moved.freed_bytes.quant_to_usize() } else { start }
            });
            assert_eq!(start_of(self, other), expected, "where area {other} starts in the visualization");
        }
        let table = self.engine.rayon_data.table_cortical.cortical_lookups.get(self.area(id)).unwrap();
        assert!(moved.new_start.is_some() && moved.new_start == table.visualization_start, "a resize says where the area starts now");
        // The area lies at the end of its neurons now
        let position = self.areas.iter().position(|placed| placed.id == id).unwrap();
        let mut placed: Placed = self.areas.remove(position);
        placed.neurons = neurons;
        self.areas.push(placed);
        Ok(moved)
    }

    pub(super) fn try_resize_with(&mut self, id: usize, neurons: usize, delay_of: impl Fn(&Link) -> SynapticDelay) -> Result<(), RemoveError> {
        self.try_resize_areas_with(&[(id, neurons)], delay_of)
    }

    /// Forgets as the genome does after a resize, by giving each of these memory areas its own depth again. Gives the areas
    /// that forgot, by id, with how many memories each held
    pub(super) fn forget_memories_of(&mut self, watchers: &[(usize, u16)]) -> Vec<(usize, u32)> {
        let mut forgotten = vec![];
        for (memory, depth) in watchers {
            let NMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(made))) =
                memory_neurogenesis(*depth)
            else {
                panic!("a memory area is made by a generator")
            };
            let properties = NeuronModelEditableCorticalProperties {
                universal_properties: made.universal_properties,
                cortical_properties: made.cortical_properties,
                cortical_variance: made.cortical_variance,
            };
            let step = ConnectomeReshapeStepMemoryTemporalDepthSet::<Fiq> {
                memory_area: self.area(*memory),
                new_properties: NMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(properties)),
                may_forget: true,
            };
            let ConnectomeReshapeStepResultantEnum::MemoryTemporalDepthSet(set) = try_edit(&mut self.engine, step.into()).unwrap() else {
                panic!("the engine answered with something else")
            };
            if set.memories > 0 {
                forgotten.push((*memory, set.memories));
            }
        }
        forgotten.sort_unstable();
        forgotten
    }

    /// Resizes a source and its twins together
    pub(super) fn resize_areas(&mut self, areas: &[(usize, usize)]) {
        self.try_resize_areas_with(areas, |link| link.delay).unwrap_or_else(|error| panic!("areas {areas:?} were not resized: {error}"));
    }

    pub(super) fn resize(&mut self, id: usize, neurons: usize) {
        self.resize_areas(&[(id, neurons)]);
    }

    pub(super) fn resize_with(&mut self, id: usize, neurons: usize, delay_of: impl Fn(&Link) -> SynapticDelay) {
        self.try_resize_with(id, neurons, delay_of).unwrap_or_else(|error| panic!("area {id} was not resized: {error}"));
    }
}

fn try_edit(engine: &mut Engine, edit: ConnectomeEditEnum<Fiq>) -> Result<ConnectomeReshapeStepResultantEnum<Fiq>, RemoveError> {
    match block_on_thread(engine.run_connectome_edit(edit)) {
        Ok(ConnectomeEditResultantEnum::EditConnectomeStep(result)) => Ok(result),
        Err(ConnectomeEditError::ConnectomeReshapingError(error)) => Err(error),
        _ => panic!("the engine answered with something else"),
    }
}

fn edit(engine: &mut Engine, edit: ConnectomeEditEnum<Fiq>) {
    try_edit(engine, edit).unwrap_or_else(|error| panic!("{error}"));
}

/// How many bytes the main arrays hold, summed by hand
fn bytes_by_hand(brain: &Brain) -> u64 {
    let data = &brain.engine.rayon_data;
    let sized = |length: usize, each: usize| (length * each) as u64;
    sized(data.phase_2_neuron_dynamics.neuron_indexes_dynamics.len(), core::mem::size_of::<EngineCorticalIndex<u32>>())
        + sized(data.phase_2_neuron_dynamics.neuron_flags.len(), core::mem::size_of::<crate::shared_structs::PerNeuronUbiquitousFlags>())
        + sized(data.phase_6_consolidator_dynamics.neuron_inputs.len(), core::mem::size_of::<crate::shared_structs::NeuronInputSlots<Fiq>>())
        + sized(data.neuron_model_data.feagi_legacy_32_bit.len(), core::mem::size_of_val(&data.neuron_model_data.feagi_legacy_32_bit.store()[0]))
        + sized(data.neuron_potentials.feagi_legacy_32_bit.len(), 4)
        + sized(data.phase_5_synapse_dynamics.synapses.len(), core::mem::size_of::<super::connectome::RayonSynapseElement<Fiq>>())
        + sized(data.synapse_model_data.voxel_plastic_float_32.len(), core::mem::size_of_val(&data.synapse_model_data.voxel_plastic_float_32.store().first()))
        + sized(data.synapse_model_data.voxel_plastic_float_32_destination_neurons.len(), 4)
        + sized(data.neuron_input_slots.float_32.len(), 4)
        + firing_by_hand(brain)
}

/// The groups, the words of who fired in each, and the words of the spike trains
fn firing_by_hand(brain: &Brain) -> u64 {
    let data = &brain.engine.rayon_data;
    let (groups, fired) = data.firing.groups_for_tests();
    (groups.len() * core::mem::size_of::<super::firing::NeuronGroup<Fiq>>() + fired * 4 + data.firing.words_for_tests() * 4) as u64
}

fn held(brain: &Brain) -> u64 {
    brain.engine.rayon_data.estimate_held().needed()
}

//endregion

//region Resized against fresh

#[derive(Clone, Copy, Debug)]
enum Op {
    Area { id: usize, neurons: usize, kind: Kind, leak: f32 },
    Link { from: usize, to: usize, learns: bool, delay: SynapticDelay },
    Remove { id: usize },
    /// `redelay` gives the connections of the area other delays, from this number
    Resize { id: usize, neurons: usize, redelay: Option<u64> },
    Homeostat { id: usize },
}

/// The delay of a connection, from a number: the shortest, or up to 5 bursts
fn delay_from(number: u64) -> SynapticDelay {
    SynapticDelay::new(1 + (number % 5) as u8).unwrap()
}

/// Half of the seeds have connections with delays
fn random_ops(seed: u64) -> Vec<Op> {
    let delayed = seed % 2 == 1;
    let mut rng = Rng(seed);
    let mut live: Vec<usize> = vec![];
    let mut next_id = 0;
    let mut ops = vec![];
    for _ in 0..40 {
        let choice = rng.below(100);
        if live.len() < 3 || choice < 25 {
            let kind = if rng.below(10) < 3 { Kind::Input } else { Kind::Relay };
            let leak = if kind == Kind::Relay && rng.below(4) == 0 { 0.1 } else { 0.0 };
            ops.push(Op::Area { id: next_id, neurons: 1 + rng.below(4), kind, leak });
            live.push(next_id);
            next_id += 1;
        } else if choice < 55 {
            let (from, to, learns) = (live[rng.below(live.len())], live[rng.below(live.len())], rng.below(10) < 3);
            let delay = if delayed && rng.below(2) == 0 { delay_from(rng.next()) } else { SynapticDelay::SHORTEST };
            ops.push(Op::Link { from, to, learns, delay });
        } else if choice < 80 {
            let (id, neurons) = (live[rng.below(live.len())], 1 + rng.below(6));
            let redelay = (delayed && rng.below(3) == 0).then(|| rng.next());
            ops.push(Op::Resize { id, neurons, redelay });
        } else if choice < 85 {
            ops.push(Op::Homeostat { id: live[rng.below(live.len())] });
        } else {
            let place = rng.below(live.len());
            ops.push(Op::Remove { id: live.remove(place) });
        }
    }
    ops
}

/// An area that was resized may keep spike trains reaching further than a fresh one, as an area keeps what it was asked for until it goes.
/// So the trains are compared as far as both reach, and a fresh area with trains must have them in the edited brain too
fn assert_trains_agree(edited: &BrainState, fresh: &BrainState, context: &str) {
    for (id, fresh_area) in &fresh.areas {
        let Some(fresh_trains) = &fresh_area.spike_trains else { continue };
        let edited_area = &edited.areas.iter().find(|(known, _)| known == id).unwrap().1;
        let edited_trains = edited_area.spike_trains.as_ref().unwrap_or_else(|| panic!("{context}: area {id} lost its spike trains"));
        assert_eq!(edited_trains.len(), fresh_trains.len(), "{context}: area {id} trains of every neuron");
        for (neuron, (edited_words, fresh_words)) in edited_trains.iter().zip(fresh_trains).enumerate() {
            let common = edited_words.len().min(fresh_words.len());
            assert_eq!(edited_words[..common], fresh_words[..common], "{context}: area {id} neuron {neuron}");
        }
    }
}

fn edited_matches_fresh(seed: u64) {
    let mut edited = Brain::new();
    let mut homeostats = vec![];
    for op in random_ops(seed) {
        match op {
            Op::Area { id, neurons, kind, leak } => edited.add_leaking(id, neurons, kind, 1.0, leak),
            Op::Link { from, to, learns: true, delay } => edited.learn_delayed(from, to, delay),
            Op::Link { from, to, learns: false, delay } => edited.link_delayed(from, to, delay),
            Op::Remove { id } => {
                edited.remove(id);
                homeostats.retain(|known| *known != id);
            }
            Op::Resize { id, neurons, redelay: None } => edited.resize(id, neurons),
            Op::Resize { id, neurons, redelay: Some(number) } => {
                edited.resize_with(id, neurons, |link| delay_from(number ^ (link.bundle.quant_to_usize() as u64).wrapping_mul(0x9E37_79B9)))
            }
            Op::Homeostat { id } => {
                edited.set_homeostat(id);
                if !homeostats.contains(&id) {
                    homeostats.push(id);
                }
            }
        }
    }
    edited.check_integrity();

    // The areas in the order they lie in the engine, and the connections in the order they were made
    let mut fresh = Brain::new();
    for placed in &edited.areas {
        fresh.add_leaking(placed.id, placed.neurons, placed.kind, placed.psp, placed.leak);
    }
    for link in &edited.links {
        if link.plastic.is_some() {
            fresh.learn_delayed(link.from, link.to, link.delay);
        } else {
            fresh.link_delayed(link.from, link.to, link.delay);
        }
    }
    for id in &homeostats {
        fresh.set_homeostat(*id);
    }
    let edited_fires = edited.run(300);
    let fresh_fires = fresh.run(300);
    compare_runs(&edited_fires, &fresh_fires, &format!("seed {seed}"));
    let (edited_state, fresh_state) = (edited.state(), fresh.state());
    assert_trains_agree(&edited_state, &fresh_state, &format!("seed {seed}"));
    assert_eq!(edited_state.without_spike_trains(), fresh_state.without_spike_trains(), "seed {seed}");
    edited.check_integrity();
    edited.check_visualization();
}

#[test]
fn a_brain_resized_before_its_first_burst_is_the_brain_made_with_the_new_sizes() {
    for seed in 0..50u64 {
        edited_matches_fresh(seed);
    }
}

#[test]
fn the_same_holds_with_one_two_and_eight_threads() {
    for threads in [1, 2, 8] {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
        for seed in 100..110u64 {
            pool.install(|| edited_matches_fresh(seed));
        }
    }
}

//endregion

//region What is left stays as it was

/// With chance, the neurons behind the area have other numbers in the engine after it, so they fire by chance in other bursts: only what
/// the brain holds right after the resize is compared. Without chance, the brain goes on as the one that never had the resize
fn area_before_others_grows_and_shrinks(chance: bool) {
    let mut edited = world(true, chance);
    let mut reference = world(true, chance);
    let first = edited.run(500);
    let first_reference = reference.run(500);
    compare_runs(&first, &first_reference, "before");
    some_fire_everywhere(&first, &[id::R, id::S, id::Q, id::MEMORY, id::TWIN_S]);

    for neurons in [7, 2, 3] {
        let before = edited.state().without(id::X).without_inverse();
        edited.resize(id::X, neurons);
        edited.check_integrity();
        edited.check_visualization();
        let after = edited.state().without(id::X).without_inverse();
        assert_eq!(before, after, "everything that stays is as it was after the resize to {neurons}");
        for ((id, before), (_, after)) in before.areas.iter().zip(&after.areas) {
            assert_eq!(before, after, "area {id}");
        }
    }

    let second = edited.run(500);
    edited.check_integrity();
    edited.check_visualization();
    if !chance {
        let second_reference = reference.run(500);
        let without_x = |fires: &[Vec<(usize, Vec<usize>)>]| -> Vec<Vec<(usize, Vec<usize>)>> {
            fires.iter().map(|burst| burst.iter().filter(|(area, _)| *area != id::X).cloned().collect()).collect()
        };
        compare_runs(&without_x(&second), &without_x(&second_reference), "after the resize");
        assert_eq!(edited.state().without(id::X).without_inverse(), reference.state().without(id::X).without_inverse());
    }
}

#[test]
fn what_is_left_is_what_it_was_when_an_area_before_it_is_resized() {
    area_before_others_grows_and_shrinks(true);
}

#[test]
fn without_chance_the_rest_goes_on_as_the_brain_that_was_never_resized() {
    area_before_others_grows_and_shrinks(false);
}

//endregion

//region Self connections, learning connections, and what stays the same

/// An area with a connection to itself, learning connections in and out, and another that connects to nothing
fn knotted() -> Brain {
    let mut brain = Brain::new();
    small(&mut brain);
    brain.learn(21, 22);
    brain.link(22, 21);
    brain.add(23, 3, Kind::Relay, 1.0);
    brain
}

fn lists_of(brain: &Brain, id: usize) -> (Vec<usize>, Vec<usize>) {
    let details = brain.engine.connectome_allocator.cortical_areas[brain.area(id).quant_to_usize()].as_ref().unwrap();
    let mut outgoing: Vec<usize> = details.outgoing_axon_bundles.iter().map(|bundle| bundle.quant_to_usize()).collect();
    // Only the order of what comes in matters. A bundle that is added again is at the end of what goes out
    outgoing.sort_unstable();
    (details.incoming_axon_bundles.iter().map(|bundle| bundle.quant_to_usize()).collect(), outgoing)
}

#[test]
fn an_area_keeps_its_index_and_its_axon_bundles_keep_their_indexes_and_places() {
    let mut brain = knotted();
    brain.run(40);
    let (area, other) = (brain.area(21), brain.area(22));
    let bundles: Vec<_> = brain.links.iter().map(|link| link.bundle).collect();
    let (lists_21, lists_22) = (lists_of(&brain, 21), lists_of(&brain, 22));
    for neurons in [5, 1, 4, 3] {
        brain.resize(21, neurons);
        brain.check_integrity();
        brain.check_visualization();
        assert_eq!(brain.area(21), area, "the index of the area");
        assert_eq!(brain.area(22), other);
        assert_eq!(brain.links.iter().map(|link| link.bundle).collect::<Vec<_>>(), bundles, "the indexes of the axon bundles");
        assert_eq!(lists_of(&brain, 21), lists_21, "the place of each incoming axon bundle of the area");
        assert_eq!(lists_of(&brain, 22), lists_22, "the place of each incoming axon bundle of the other area");
        brain.run(10);
    }
    // The learning connections start from their start weights again, whatever they learned
    let learned = brain.links.iter().find(|link| link.from == 21 && link.to == 22).unwrap();
    let weights: Vec<f32> = learned.plastic.as_ref().unwrap().synapses(&brain.engine).iter().map(|synapse| synapse.weight).collect();
    assert!(weights.iter().any(|weight| *weight >= 90.0), "weights {weights:?}");
}

#[test]
fn what_a_resized_area_remembers_of_its_neurons_starts_fresh() {
    let mut brain = Brain::new();
    brain.add(1, 2, Kind::Input, 1.0);
    brain.add_leaking(2, 3, Kind::Relay, 1.0, 0.1);
    brain.link(1, 2);
    brain.learn(2, 2);
    brain.set_homeostat(2);
    brain.run(80);
    let used = brain.state();
    let trains_before = used.areas.iter().find(|(id, _)| *id == 2).unwrap().1.spike_trains.clone().expect("the area keeps spike trains for its learning connection");
    assert!(trains_before.iter().flatten().any(|word| *word != 0), "the area fired");
    brain.resize(2, 3);

    // A brain made at once with the same areas, that never ran
    let mut fresh = Brain::new();
    fresh.add(1, 2, Kind::Input, 1.0);
    fresh.add_leaking(2, 3, Kind::Relay, 1.0, 0.1);
    fresh.link(1, 2);
    fresh.learn(2, 2);
    fresh.set_homeostat(2);
    let after = brain.state();
    let reference = fresh.state();
    let (_, resized) = after.areas.iter().find(|(id, _)| *id == 2).unwrap();
    let (_, new) = reference.areas.iter().find(|(id, _)| *id == 2).unwrap();
    assert_eq!(resized.charges, new.charges, "charges");
    assert_eq!(resized.neurons, new.neurons, "neuron values");
    assert_eq!(resized.flags, new.flags, "flags");
    // The trains come back for the new count of neurons, as long as before, and silent
    let trains = resized.spike_trains.as_ref().expect("the resized area keeps spike trains");
    assert_eq!(trains.len(), 3, "a train for each new neuron");
    assert!(trains.iter().all(|words| words.len() == trains_before[0].len()), "as long as before");
    assert!(trains.iter().flatten().all(|word| *word == 0), "every train starts silent: {trains:?}");
    assert_eq!(resized.spike_trains, new.spike_trains, "as in a brain that never ran");
    assert_eq!(resized.homeostats, new.homeostats, "the homeostat starts over");
    assert!(resized.homeostats.iter().all(Option::is_some), "the leak settings stay");
    assert_eq!(after.links.iter().find(|link| link.from == 2 && link.to == 2).unwrap().learned, reference.links.iter().find(|link| link.from == 2 && link.to == 2).unwrap().learned);
}

#[test]
fn slots_do_not_grow_over_two_hundred_resizes() {
    let mut brain = knotted();
    let mut rng = Rng(11);
    let most = [1, 5];
    let (areas, bundles) = (brain.engine.rayon_data.table_cortical.cortical_lookups.len(), brain.engine.rayon_data.table_axon_bundle.axon_bundle_lookups.len());
    let model_areas = brain.engine.rayon_data.cortical_model_data.feagi_legacy_32_bit.len();
    let model_bundles = (
        brain.engine.rayon_data.axon_bundle_model_data.voxel_plastic_float_32.len(),
        brain.engine.rayon_data.axon_bundle_model_data.voxel_multiplier_float_32.len(),
    );
    let mut most_inputs = 0;
    for round in 0..200 {
        let id = [20, 21, 22, 23][rng.below(4)];
        brain.resize(id, most[0] + rng.below(most[1]));
        let inputs: usize = brain.links.iter().map(|link| brain.placed(link.from).neurons * brain.placed(link.to).neurons).sum();
        most_inputs = most_inputs.max(inputs);
        let data = &brain.engine.rayon_data;
        assert_eq!(data.table_cortical.cortical_lookups.len(), areas, "round {round}: slots of areas");
        assert_eq!(data.table_axon_bundle.axon_bundle_lookups.len(), bundles, "round {round}: slots of axon bundles");
        assert_eq!(data.cortical_model_data.feagi_legacy_32_bit.len(), model_areas);
        assert_eq!(
            (data.axon_bundle_model_data.voxel_plastic_float_32.len(), data.axon_bundle_model_data.voxel_multiplier_float_32.len()),
            model_bundles
        );
        assert!(data.neuron_input_slots.float_32.len() <= 2 * most_inputs, "round {round}: input slots {} for at most {most_inputs}", data.neuron_input_slots.float_32.len());
        let neurons: usize = brain.areas.iter().map(|placed| placed.neurons).sum();
        assert_eq!(data.phase_2_neuron_dynamics.neuron_indexes_dynamics.len(), neurons);
        if round % 20 == 19 {
            brain.check_integrity();
            brain.run(3);
            brain.check_visualization();
        }
    }
}

#[test]
fn an_area_without_connections_is_resized_and_the_area_made_after_it_is_the_one_a_fresh_brain_has() {
    let mut brain = Brain::new();
    brain.add(1, 3, Kind::Relay, 1.0);
    brain.add(2, 3, Kind::Relay, 1.0);
    brain.resize(1, 6);
    brain.add(3, 2, Kind::Relay, 1.0);
    let mut fresh = Brain::new();
    fresh.add(2, 3, Kind::Relay, 1.0);
    fresh.add(1, 6, Kind::Relay, 1.0);
    fresh.add(3, 2, Kind::Relay, 1.0);
    brain.check_integrity();
    brain.check_visualization();
    assert_eq!(brain.state(), fresh.state());
    compare_runs(&brain.run(20), &fresh.run(20), "an area without connections");
}

//endregion

//region Refusals

fn same_after_refusal(brain: &mut Brain, step: ResizeStep, what: &str) -> RemoveError {
    let before = (brain.state(), brain.lengths());
    let error = brain.run_resize(step).expect_err(what);
    assert!(!error.is_corrupted(), "{what}: {error}");
    assert_eq!((brain.state(), brain.lengths()), before, "{what}: nothing changed");
    brain.check_integrity();
    error
}

#[test]
fn every_refusal_changes_nothing() {
    let mut brain = Brain::new();
    brain.add(1, 2, Kind::Input, 1.0);
    brain.add(2, 3, Kind::Relay, 1.0);
    brain.add(3, 2, Kind::Relay, 1.0);
    brain.add_memory(7, 1);
    brain.add_memory_input(7, 1);
    brain.link(1, 2);
    brain.run(10);

    let mut step = brain.resize_step(3, 3);
    step.area = EngineCorticalIndex::quant_from_usize_unchecked(999);
    assert!(matches!(same_after_refusal(&mut brain, step, "missing"), ConnectomeReshapeError::InvalidCorticalAreaIndex(_)));
    // What can be attached to an area is tried one by one in the tests of removing, which refuses the same
    let step = brain.resize_step(2, 4);
    assert!(matches!(same_after_refusal(&mut brain, step, "connected"), ConnectomeReshapeError::CorticalAreaStillConnected(_)));
    let memory = ResizeStep { area: brain.area(7), cortical_area_neurogenesis: memory_neurogenesis(1) };
    brain.inputs.clear();
    let input = ConnectomeReshapeStepMemoryInputRemove { source_index: brain.area(1), memory_index: brain.area(7) };
    edit(&mut brain.engine, input.into());
    assert!(matches!(same_after_refusal(&mut brain, memory, "memory area"), ConnectomeReshapeError::ResizeMemoryArea(_)));
    let mut step = brain.resize_step(3, 3);
    step.cortical_area_neurogenesis = memory_neurogenesis(1);
    assert!(matches!(same_after_refusal(&mut brain, step, "other neuron model"), ConnectomeReshapeError::ResizeOtherNeuronModel(_)));
    let step = brain.resize_step(3, u32::MAX as usize);
    assert!(matches!(same_after_refusal(&mut brain, step, "too many neurons"), ConnectomeReshapeError::ResizeTooManyNeurons(_)));
    let step = brain.resize_step(3, 40);
    brain.engine.connectome_allocator.set_most_bytes(1000);
    assert!(matches!(same_after_refusal(&mut brain, step, "limit"), ConnectomeReshapeError::WouldExceedMemory { most_bytes: 1000, .. }));
}

//endregion

//region The memory limit

fn needed_of(error: RemoveError) -> u64 {
    match error {
        ConnectomeReshapeError::WouldExceedMemory { needed_bytes, most_bytes: _ } => needed_bytes,
        other => panic!("not a refusal by the limit: {other}"),
    }
}

fn within_five_percent(estimate: u64, real: u64, what: &str) {
    assert!(estimate.abs_diff(real) * 20 <= real, "{what}: estimated {estimate}, real {real}");
}

fn try_add(brain: &mut Brain, id: usize, neurons: usize) -> Result<(), RemoveError> {
    let step = ConnectomeReshapeStepCorticalAreaAdd { cortical_area_neurogenesis: neurogenesis_of(Kind::Relay, neurons, 1.0, 0.0, None, true) };
    let edit: ConnectomeEditEnum<Fiq> = step.into();
    match block_on_thread(brain.engine.run_connectome_edit(edit)) {
        Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaAdd(added))) => {
            brain.areas.push(Placed { id, area: added.new_cortical_index, neurons, kind: Kind::Relay, psp: 1.0, leak: 0.0, homeostat: None });
            Ok(())
        }
        Err(ConnectomeEditError::ConnectomeReshapingError(error)) => Err(error),
        _ => panic!("the engine answered with something else"),
    }
}

fn try_link(brain: &mut Brain, from: usize, to: usize) -> Result<(), RemoveError> {
    use burst_basis::connectome_reshaping::ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd;
    let (a, b) = (brain.placed(from).neurons, brain.placed(to).neurons);
    let step = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd { source_index: brain.area(from), destination_index: brain.area(to), synaptogenesis: connect_data(a, b), delay: SynapticDelay::SHORTEST };
    let edit: ConnectomeEditEnum<Fiq> = step.into();
    match block_on_thread(brain.engine.run_connectome_edit(edit)) {
        Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::VoxelToVoxelMappingEntryAdd(_))) => Ok(()),
        Err(ConnectomeEditError::ConnectomeReshapingError(error)) => Err(error),
        _ => panic!("the engine answered with something else"),
    }
}

fn limit(brain: &mut Brain, most_bytes: u64) {
    brain.engine.connectome_allocator.set_most_bytes(most_bytes);
}

fn base() -> Brain {
    let mut brain = Brain::new();
    small(&mut brain);
    brain.add(30, 400, Kind::Relay, 1.0);
    brain.add(31, 300, Kind::Relay, 1.0);
    brain.run(5);
    brain
}

#[test]
fn the_default_limit_is_four_gigabytes() {
    assert_eq!(super::CPURayonBurstEngineInitParameters::default().most_bytes, 4 * 1024 * 1024 * 1024);
    assert_eq!(super::DEFAULT_MOST_BYTES, 4 * 1024 * 1024 * 1024);
}

#[test]
fn an_area_just_over_the_limit_is_refused_and_just_under_is_taken() {
    let mut brain = base();
    let before = (brain.state(), brain.lengths());
    limit(&mut brain, 0);
    let needed = needed_of(try_add(&mut brain, 40, 3000).unwrap_err());
    limit(&mut brain, needed - 1);
    assert_eq!(needed_of(try_add(&mut brain, 40, 3000).unwrap_err()), needed);
    assert_eq!((brain.state(), brain.lengths()), before, "nothing changed");
    limit(&mut brain, needed);
    try_add(&mut brain, 40, 3000).unwrap();
    within_five_percent(needed, bytes_by_hand(&brain), "an area against the arrays summed by hand");
    within_five_percent(needed, held(&brain), "an area");
    brain.check_integrity();
}

#[test]
fn a_mapping_just_over_the_limit_is_refused_and_just_under_is_taken() {
    let mut brain = base();
    let before = (brain.state(), brain.lengths());
    limit(&mut brain, 0);
    let needed = needed_of(try_link(&mut brain, 30, 31).unwrap_err());
    limit(&mut brain, needed - 1);
    assert_eq!(needed_of(try_link(&mut brain, 30, 31).unwrap_err()), needed);
    assert_eq!((brain.state(), brain.lengths()), before, "nothing changed");
    limit(&mut brain, needed);
    try_link(&mut brain, 30, 31).unwrap();
    within_five_percent(needed, bytes_by_hand(&brain), "a mapping against the arrays summed by hand");
    within_five_percent(needed, held(&brain), "a mapping");
}

/// The command counts the new neurons, and not the old ones, which are gone by then
#[test]
fn a_resize_just_over_the_limit_is_refused_and_just_under_is_taken() {
    let mut brain = Brain::new();
    brain.add(1, 20, Kind::Input, 1.0);
    brain.add(2, 400, Kind::Relay, 1.0);
    brain.run(5);
    let before = (brain.state(), brain.lengths());
    limit(&mut brain, 0);
    let step = brain.resize_step(2, 1000);
    let needed = needed_of(brain.run_resize(step).unwrap_err());
    limit(&mut brain, needed - 1);
    let step = brain.resize_step(2, 1000);
    assert_eq!(needed_of(brain.run_resize(step).unwrap_err()), needed);
    assert_eq!((brain.state(), brain.lengths()), before, "nothing changed");
    limit(&mut brain, needed);
    brain.resize(2, 1000);
    assert_eq!(needed, held(&brain), "what the brain holds after it");
}

#[test]
fn an_area_without_connections_shrinks_at_the_limit() {
    let mut brain = Brain::new();
    brain.add(1, 20, Kind::Input, 1.0);
    brain.add(2, 400, Kind::Relay, 1.0);
    brain.run(5);
    let most = held(&brain);
    limit(&mut brain, most);
    brain.resize(2, 100);
    assert!(held(&brain) < most);
    brain.check_integrity();
}

#[test]
fn a_connected_area_shrinks_at_the_limit() {
    let mut brain = Brain::new();
    brain.add(1, 20, Kind::Input, 1.0);
    brain.add(2, 400, Kind::Relay, 1.0);
    brain.link(1, 2);
    brain.learn(2, 1);
    brain.run(5);
    let most = held(&brain);
    limit(&mut brain, most);
    brain.resize(2, 100);
    assert!(held(&brain) < most);
    brain.check_integrity();
}

//endregion

//region One pass

/// Areas around one that has `connections` connections, half of them in, half out, some that learn
fn crowd(with_middle: bool) -> Brain {
    let mut brain = Brain::without_chance();
    brain.add(0, 3, Kind::Input, 1.0);
    for area in 1..=30 {
        brain.add(area, 2 + area % 3, Kind::Relay, 1.0);
        brain.link(0, area);
        if area == 10 && with_middle {
            // Sends nothing, so the rest does not notice it, though it is connected to 30 areas in both ways
            brain.add(100, 4, Kind::Relay, 0.0);
        }
    }
    if with_middle {
        for area in 1..=30 {
            if area % 4 == 0 {
                brain.learn(100, area);
            } else {
                brain.link(100, area);
            }
            if area % 5 == 0 {
                brain.learn(area, 100);
            } else {
                brain.link(area, 100);
            }
        }
    }
    brain
}

#[test]
fn an_area_with_sixty_connections_goes_in_one_pass_and_leaves_the_brain_of_one_that_never_had_it() {
    let mut edited = crowd(true);
    let mut reference = crowd(false);
    assert_eq!(edited.links.len(), reference.links.len() + 60);
    compare_runs(&edited.run(100).iter().map(|burst| burst.iter().filter(|(area, _)| *area != 100).cloned().collect()).collect::<Vec<_>>(), &reference.run(100), "before");
    edited.remove(100);
    edited.check_integrity();
    edited.check_visualization();
    assert_eq!(edited.lengths(), reference.lengths());
    compare_runs(&edited.run(100), &reference.run(100), "after");
    assert_eq!(edited.state().without_spike_trains(), reference.state().without_spike_trains());
}

#[test]
fn an_area_with_sixty_connections_is_resized_and_the_rest_goes_on_as_if_it_never_was() {
    let mut edited = crowd(true);
    let mut reference = crowd(true);
    compare_runs(&edited.run(50), &reference.run(50), "before");
    edited.resize(100, 7);
    edited.check_integrity();
    edited.check_visualization();
    let without_middle = |fires: Vec<Vec<(usize, Vec<usize>)>>| -> Vec<Vec<(usize, Vec<usize>)>> {
        fires.into_iter().map(|burst| burst.into_iter().filter(|(area, _)| *area != 100).collect()).collect()
    };
    compare_runs(&without_middle(edited.run(100)), &without_middle(reference.run(100)), "after");
    assert_eq!(edited.state().without(100).without_inverse(), reference.state().without(100).without_inverse());
}

//endregion

//region Delays: what is on its way when an area is resized

/// A brain with area `X` (2), a delayed connection in and one out. After resize, what was on its way to `X` is gone, what `X` sent before still
/// arrives, and new `X` gets what is sent from the resize on, with its new delay.
struct InFlight {
    din_old: usize,
    din_new: usize,
    dout_old: usize,
    dout_new: usize,
    x_new: usize,
}

const S: usize = 1;
const X: usize = 2;
const B: usize = 3;
const UNTOUCHED_SOURCE: usize = 4;
const UNTOUCHED: usize = 5;
const UNTOUCHED_DELAY: usize = 3;
/// Another source of `B`, that nothing touches. What it has on its way to `B` is not dropped
const OTHER_SOURCE: usize = 6;
const OTHER_DELAY: usize = 4;

fn script_fires(burst: usize, id: usize, neurons: usize) -> Vec<usize> {
    (0..neurons).filter(|neuron| mix(burst as u64, id as u64, *neuron as u64).is_multiple_of(3)).collect()
}

fn in_flight_brain(case: &InFlight) -> Brain {
    let mut brain = Brain::without_chance();
    brain.add(S, 2, Kind::Input, 1.0);
    brain.add(X, 3, Kind::Relay, 1.0);
    brain.add(B, 3, Kind::Relay, 1.0);
    brain.add(UNTOUCHED_SOURCE, 1, Kind::Input, 1.0);
    brain.add(UNTOUCHED, 2, Kind::Relay, 1.0);
    brain.link_delayed(S, X, SynapticDelay::new(case.din_old as u8).unwrap());
    brain.link_delayed(X, B, SynapticDelay::new(case.dout_old as u8).unwrap());
    brain.add(OTHER_SOURCE, 1, Kind::Input, 1.0);
    brain.link_delayed(OTHER_SOURCE, B, SynapticDelay::new(OTHER_DELAY as u8).unwrap());
    brain.link_delayed(UNTOUCHED_SOURCE, UNTOUCHED, SynapticDelay::new(UNTOUCHED_DELAY as u8).unwrap());
    brain
}

impl InFlight {
    fn s_fires(burst: usize) -> bool {
        !script_fires(burst, S, 2).is_empty()
    }

    /// If `X` fires in a burst, when it was resized before burst `at`
    fn x_fires(&self, burst: usize, at: usize) -> bool {
        if burst < at {
            return burst >= self.din_old && Self::s_fires(burst - self.din_old);
        }
        burst >= self.din_new && burst - self.din_new >= at && Self::s_fires(burst - self.din_new)
    }

    fn b_fires(&self, burst: usize, at: usize) -> bool {
        let from_old = burst >= self.dout_old && burst - self.dout_old < at && self.x_fires(burst - self.dout_old, at);
        let from_new = burst >= self.dout_new && burst - self.dout_new >= at && self.x_fires(burst - self.dout_new, at);
        let from_other = burst >= OTHER_DELAY && !script_fires(burst - OTHER_DELAY, OTHER_SOURCE, 1).is_empty();
        from_old || from_new || from_other
    }

    /// What the areas fire in a burst
    fn expected(&self, burst: usize, at: usize) -> Vec<(usize, Vec<usize>)> {
        let x_neurons = if burst < at { 3 } else { self.x_new };
        let when = |fires: bool, neurons: usize| if fires { (0..neurons).collect() } else { vec![] };
        vec![
            (S, script_fires(burst, S, 2)),
            (X, when(self.x_fires(burst, at), x_neurons)),
            (B, when(self.b_fires(burst, at), 3)),
            (UNTOUCHED_SOURCE, script_fires(burst, UNTOUCHED_SOURCE, 1)),
            (UNTOUCHED, when(burst >= UNTOUCHED_DELAY && !script_fires(burst - UNTOUCHED_DELAY, UNTOUCHED_SOURCE, 1).is_empty(), 2)),
            (OTHER_SOURCE, script_fires(burst, OTHER_SOURCE, 1)),
        ]
    }

    /// The first burst, from 20, before which something is on its way to `X` and from it, so that the test is about dropping it
    fn resized_before(&self) -> usize {
        (20..60)
            .find(|at| {
                let to_x = (0..*at).any(|sent| Self::s_fires(sent) && sent + self.din_old >= *at);
                let from_x = (0..*at).any(|sent| self.x_fires(sent, usize::MAX) && sent + self.dout_old > *at);
                let from_other = (0..*at).any(|sent| !script_fires(sent, OTHER_SOURCE, 1).is_empty() && sent + OTHER_DELAY > *at);
                to_x && from_x && from_other
            })
            .unwrap()
    }

    fn run(&self) {
        let at = self.resized_before();
        let mut edited = in_flight_brain(self);
        let mut reference = in_flight_brain(self);
        let mut fires = edited.run(at);
        let reference_fires = reference.run(at);
        compare_runs(&fires, &reference_fires, "before");
        edited.check_integrity();
        let untouched = |brain: &Brain| -> Vec<_> {
            brain.state().areas.into_iter().filter(|(id, _)| [UNTOUCHED, UNTOUCHED_SOURCE, OTHER_SOURCE].contains(id)).collect()
        };
        let before = untouched(&edited);

        let (x_new, din_new, dout_new) = (self.x_new, self.din_new, self.dout_new);
        edited.resize_with(X, x_new, |link| match (link.from, link.to) {
            (S, X) => SynapticDelay::new(din_new as u8).unwrap(),
            (X, B) => SynapticDelay::new(dout_new as u8).unwrap(),
            _ => link.delay,
        });
        edited.check_integrity();
        edited.check_visualization();
        assert_eq!(untouched(&edited), before, "what nothing touched is as it was");

        fires.extend(edited.run(300));
        let mut reference_all = reference_fires;
        reference_all.extend(reference.run(300));
        for (burst, row) in fires.iter().enumerate() {
            assert_eq!(*row, self.expected(burst, at), "burst {burst}, resized before burst {at}, delays {:?}", (self.din_old, self.din_new, self.dout_old, self.dout_new));
        }
        // The areas nothing touched are as in the brain that was not resized, bit for bit
        assert_eq!(untouched(&edited), untouched(&reference));
        edited.check_integrity();
        edited.check_visualization();
    }
}

#[test]
fn what_is_on_its_way_to_a_resized_area_is_dropped_and_what_it_sent_arrives() {
    for (din_old, din_new, dout_old, dout_new, x_new) in [
        // Both delays stay, the area grows and shrinks
        (5, 5, 6, 6, 5),
        (5, 5, 6, 6, 1),
        // The delay into the area gets shorter, so its rings stay as long as they were
        (5, 2, 6, 6, 3),
        // One bundle gets another delay
        (5, 5, 6, 3, 3),
        // Longer ones, so the rings grow
        (5, 8, 6, 9, 4),
        // The shortest on one side, which has nothing on its way
        (1, 4, 3, 1, 2),
    ] {
        InFlight { din_old, din_new, dout_old, dout_new, x_new }.run();
    }
}

/// An area that has delayed inputs and sends through a delay to itself
#[test]
fn an_area_with_a_delay_to_itself_starts_with_nothing_on_its_way_after_a_resize() {
    let mut brain = Brain::without_chance();
    brain.add(1, 2, Kind::Input, 1.0);
    brain.add(2, 3, Kind::Relay, 1.0);
    brain.link_delayed(1, 2, SynapticDelay::new(4).unwrap());
    brain.link_delayed(2, 2, SynapticDelay::new(3).unwrap());
    let mut fired_before = false;
    for _ in 0..40 {
        fired_before |= brain.run(1)[0].iter().any(|(id, fired)| *id == 2 && !fired.is_empty());
    }
    assert!(fired_before, "the area fired, so something is on its way");
    // Stops the script, so only what is on its way could set the new neurons off
    brain.areas.iter_mut().filter(|placed| placed.id == 1).for_each(|placed| placed.kind = Kind::Relay);
    brain.resize(2, 4);
    brain.check_integrity();
    let fires = brain.run(60);
    assert!(fires.iter().all(|row| row.iter().filter(|(id, _)| *id == 2).all(|(_, fired)| fired.is_empty())), "nothing on its way arrived at the new neurons");
    brain.check_integrity();
}

//endregion

/// What rings hold counts for the limit, and a resize that lengthens them counts the new ones
#[test]
fn the_rings_of_delays_count_for_the_limit() {
    let build = |bursts: u8| {
        let mut brain = Brain::without_chance();
        brain.add(1, 400, Kind::Input, 1.0);
        brain.add(2, 400, Kind::Relay, 1.0);
        brain.link_delayed(1, 2, SynapticDelay::new(bursts).unwrap());
        brain
    };
    let (short, long) = (build(1), build(9));
    // A place in a ring holds a potential and a flag, for every neuron and every burst of the delay
    assert!(held(&long) >= held(&short) + (400 * 9 * 5) as u64, "{} against {}", held(&long), held(&short));

    // The least limit a resize of the area takes, with a delay on the connection
    let least = |bursts: u8| {
        let (mut low, mut high) = (0u64, held(&build(1)) + 10_000_000);
        while low + 1 < high {
            let middle = (low + high) / 2;
            let mut brain = build(1);
            limit(&mut brain, middle);
            match brain.try_resize_with(2, 400, |_| SynapticDelay::new(bursts).unwrap()) {
                Ok(()) => high = middle,
                Err(ConnectomeReshapeError::WouldExceedMemory { .. }) => low = middle,
                Err(other) => panic!("{other}"),
            }
        }
        high
    };
    assert!(least(9) >= least(1) + (400 * 9 * 5) as u64, "rings of a resize count: {} against {}", least(9), least(1));
}

/// Every word of a spike train counts, for what is kept and for what a resize makes anew
#[test]
fn the_limit_counts_every_word_of_the_spike_trains() {
    let mut brain = Brain::without_chance();
    brain.add(1, 100, Kind::Relay, 1.0);
    let area = brain.area(1);
    let before = held(&brain);
    brain.engine.rayon_data.firing.keep_spike_trains(area, 100, 64);
    assert_eq!(held(&brain) - before, 100 * 2 * 4, "two words for each of 100 neurons");
    assert_eq!(firing_by_hand(&brain), held(&brain) - before + firing_before_trains(), "as summed by hand");
    brain.engine.rayon_data.firing.keep_spike_trains(area, 100, 160);
    assert_eq!(held(&brain) - before, 100 * 5 * 4, "trains that get longer count in full");
}

/// What the groups of the area of `the_limit_counts_every_word_of_the_spike_trains` hold: 4 groups of 16 bytes and a word each
fn firing_before_trains() -> u64 {
    4 * (core::mem::size_of::<super::firing::NeuronGroup<Fiq>>() as u64 + 4)
}

#[test]
fn the_new_spike_trains_of_a_resize_count_for_the_limit() {
    let build = |bursts: usize| {
        let mut brain = Brain::without_chance();
        brain.add(2, 400, Kind::Relay, 1.0);
        if bursts > 0 {
            let area = brain.area(2);
            brain.engine.rayon_data.firing.keep_spike_trains(area, 400, bursts);
        }
        brain
    };
    let least = |bursts: usize| {
        let (mut low, mut high) = (0u64, held(&build(bursts)) + 10_000_000);
        while low + 1 < high {
            let middle = (low + high) / 2;
            let mut brain = build(bursts);
            limit(&mut brain, middle);
            let step = brain.resize_step(2, 400);
            match brain.run_resize(step).map(|_| ()) {
                Ok(()) => high = middle,
                Err(ConnectomeReshapeError::WouldExceedMemory { .. }) => low = middle,
                Err(other) => panic!("{other}"),
            }
        }
        high
    };
    // 1,024 bursts are 32 words of 4 bytes for each of 400 neurons. The old trains are gone when the new are made
    assert_eq!(least(1024), least(0) + 400 * 32 * 4);
}

//region Resized with another setting for the psp

/// Neurons of an area that send their `psp`, as set by the area or by the neuron or as the potential it fires with
fn neurogenesis_psp(neurons: usize, psp: f32, is_uniform: bool, uses_potential: bool) -> Neurogenesis {
    let mut neurogenesis = neurogenesis_of(Kind::Relay, neurons, psp, 0.0, None, false);
    if let NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(generator))) = &mut neurogenesis {
        generator.universal_properties.is_psp_uniform = is_uniform;
        generator.universal_properties.is_psp_using_neuron_potential = uses_potential;
    } else {
        panic!("the area is not a generator of legacy neurons");
    }
    neurogenesis
}

/// A source, the area that sends with these settings, and the area that sums what it sends
fn psp_brain(neurons: usize, psp: f32, is_uniform: bool, uses_potential: bool) -> Brain {
    let mut brain = Brain::without_chance();
    brain.add(1, 2, Kind::Input, 2.5);
    let area = add_cortical_area(&mut brain.engine, ConnectomeReshapeStepCorticalAreaAdd { cortical_area_neurogenesis: neurogenesis_psp(neurons, psp, is_uniform, uses_potential) });
    brain.areas.push(Placed { id: 2, area, neurons, kind: Kind::Relay, psp, leak: 0.0, homeostat: None });
    brain.add_leaking(3, 2, Kind::Relay, 1.0, 0.1);
    brain.link(1, 2);
    brain.link(2, 3);
    brain
}

#[test]
fn an_area_resized_with_another_psp_setting_sends_as_one_made_with_it() {
    let settings = [(true, false), (true, true), (false, false), (false, true)];
    let mut sums = vec![];
    for (is_uniform, uses_potential) in settings {
        let mut fresh = psp_brain(4, 0.3, is_uniform, uses_potential);
        let fresh_fires = fresh.run(60);
        sums.push(fresh_fires.clone());
        for (was_uniform, was_using) in settings {
            let mut edited = psp_brain(3, 1.5, was_uniform, was_using);
            let detached = edited.detach_for_resize(|area| area == 2);
            let mut step = edited.resize_step(2, 4);
            step.cortical_area_neurogenesis = neurogenesis_psp(4, 0.3, is_uniform, uses_potential);
            edited.try_resize_detached(step, 2, 4).unwrap();
            edited.areas.last_mut().unwrap().psp = 0.3;
            edited.attach_after_resize(detached, |area| area == 2, |link| link.delay).unwrap();
            edited.check_integrity();
            let edited_fires = edited.run(60);
            compare_runs(&edited_fires, &fresh_fires, &format!("from {:?} to {:?}", (was_uniform, was_using), (is_uniform, uses_potential)));
            assert_eq!(edited.state().without_spike_trains(), fresh.state().without_spike_trains(), "from {:?} to {:?}", (was_uniform, was_using), (is_uniform, uses_potential));
        }
    }
    sums.sort();
    sums.dedup();
    assert!(sums.len() > 1, "the settings make a difference, or the test says nothing: {sums:?}");
}

//endregion

//region Times, not under test

/// Prints how long removing and resizing an area with 20 connections takes in a brain of about a million neurons and ten million
/// synapses. Not a number from a quiet machine
#[test]
#[ignore]
fn time_of_removing_and_resizing_an_area_with_twenty_connections_in_a_large_brain() {
    // Each edit is timed on a brain of its own
    fn build() -> Brain {
        let mut brain = Brain::without_chance();
        // The oldest area, so that everything behind it moves
        brain.add(500, 10_000, Kind::Relay, 1.0);
        brain.add(0, 1_000, Kind::Input, 1.0);
        for area in 1..=96 {
            brain.add(area, 10_000, Kind::Relay, 1.0);
        }
        for neighbour in 1001..=1020 {
            brain.add(neighbour, 10, Kind::Relay, 1.0);
            if neighbour % 2 == 0 {
                brain.link(500, neighbour);
            } else {
                brain.link(neighbour, 500);
            }
        }
        // Synapses of other areas, behind the one that is edited: eight connections of a million synapses
        for chain in 2000..=2008 {
            brain.add(chain, 1_000, Kind::Relay, 1.0);
            if chain > 2000 {
                brain.link(chain - 1, chain);
            }
        }
        brain
    }
    let mut brain = build();
    let neurons: usize = brain.areas.iter().map(|placed| placed.neurons).sum();
    let synapses = brain.engine.rayon_data.phase_5_synapse_dynamics.synapses.len();
    println!("{neurons} neurons, {synapses} synapses, {} connections to the area", brain.links.iter().filter(|link| link.from == 500 || link.to == 500).count());
    let started = std::time::Instant::now();
    brain.resize(500, 12_000);
    println!("resize to 12,000 neurons: {:?}", started.elapsed());
    let mut brain = build();
    let started = std::time::Instant::now();
    brain.remove(500);
    println!("remove: {:?}", started.elapsed());
}

//endregion

//region A resized area before others

/// Areas that learn from each other, the one in the middle resized from and to sizes around the edges of groups and bytes
fn crossing() -> Brain {
    let mut brain = Brain::new();
    brain.add(1, 40, Kind::Input, 1.0);
    brain.add(2, 33, Kind::Relay, 1.0);
    brain.add(3, 70, Kind::Relay, 1.0);
    brain.add(4, 9, Kind::Relay, 1.0);
    brain.link(1, 2);
    brain.learn(2, 3);
    brain.learn(3, 2);
    brain.learn(2, 2);
    brain.link(3, 4);
    brain
}

/// Where each area starts in the visualization, by id, as BV keeps it: from where each was added, moved by what each edit answered
fn starts_of(brain: &Brain) -> Vec<(usize, usize)> {
    let data = &brain.engine.rayon_data;
    brain
        .areas
        .iter()
        .map(|placed| (placed.id, data.table_cortical.cortical_lookups.get(placed.area).unwrap().visualization_start.unwrap().quant_to_usize()))
        .collect()
}

#[test]
fn an_area_resized_before_others_leaves_their_groups_trains_and_visualization_right() {
    let mut brain = crossing();
    brain.run(60);
    brain.check_integrity();
    let mut bv = starts_of(&brain);
    for neurons in [70, 3, 33, 64, 1] {
        let (others_before, counter_before) = (brain.state(), brain.engine.rayon_data.phase_3_visualization.change_counter().0);
        let detached = brain.detach_for_resize(|area| area == 2);
        let step = brain.resize_step(2, neurons);
        let moved = brain.try_resize_detached(step, 2, neurons).unwrap();
        // The step answered what BV needs: the bytes the others lose, and where the area starts now
        for (id, start) in &mut bv {
            if *id == 2 {
                *start = moved.new_start.unwrap().quant_to_usize();
            } else if *start > moved.freed_start.quant_to_usize() {
                *start -= moved.freed_bytes.quant_to_usize();
            }
        }
        brain.attach_after_resize(detached, |area| area == 2, |link| link.delay).unwrap();
        assert_eq!(moved.visualization_change_counter.0, brain.engine.rayon_data.phase_3_visualization.change_counter().0, "the counter in the answer");
        assert_eq!(moved.visualization_change_counter.0, counter_before.wrapping_add(2), "the area went out and came in");
        brain.check_integrity();
        brain.check_visualization();

        // A brain made with the same areas in the same order has the same groups and starts
        let mut fresh = Brain::new();
        for placed in &brain.areas {
            fresh.add(placed.id, placed.neurons, placed.kind, placed.psp);
        }
        let (edited_data, fresh_data) = (&brain.engine.rayon_data, &fresh.engine.rayon_data);
        for placed in &brain.areas {
            let (edited_table, fresh_table) = (
                edited_data.table_cortical.cortical_lookups.get(placed.area).unwrap(),
                fresh_data.table_cortical.cortical_lookups.get(fresh.area(placed.id)).unwrap(),
            );
            assert_eq!(edited_table.first_group, fresh_table.first_group, "first group of area {}", placed.id);
            assert_eq!(edited_table.visualization_start, fresh_table.visualization_start, "start of area {}", placed.id);
        }
        assert_eq!(starts_of(&fresh), { let mut known = bv.clone(); known.sort_by_key(|(id, _)| brain.areas.iter().position(|placed| placed.id == *id)); known }, "what BV keeps is what a fresh brain has");
        assert_eq!(edited_data.firing.groups_for_tests().0.len(), fresh_data.firing.groups_for_tests().0.len());

        // The trains of the resized area are silent and one for each new neuron, and those of the others are what they were
        let after = brain.state();
        let trains = |state: &BrainState, id: usize| state.areas.iter().find(|(known, _)| *known == id).unwrap().1.spike_trains.clone();
        let resized = trains(&after, 2).expect("the resized area keeps spike trains for its connections");
        assert_eq!(resized.len(), neurons);
        assert!(resized.iter().flatten().all(|word| *word == 0), "silent: {resized:?}");
        assert_eq!(resized[0].len(), trains(&others_before, 2).unwrap()[0].len(), "as far back as before");
        for id in [3, 4, 1] {
            assert_eq!(trains(&after, id), trains(&others_before, id), "the trains of area {id}");
        }
        brain.run(20);
    }
}

//endregion

/// An area keeps its trains until it goes, also when no learning connection of it is left to ask for them. A resize gives it new ones
#[test]
fn a_resized_area_gets_spike_trains_again_even_if_no_connection_asks_for_them() {
    let mut brain = Brain::without_chance();
    brain.add(1, 40, Kind::Input, 1.0);
    brain.add(2, 33, Kind::Relay, 1.0);
    brain.link(1, 2);
    let area = brain.area(2);
    brain.engine.rayon_data.firing.keep_spike_trains(area, 33, 64);
    brain.run(40);
    for neurons in [70, 5] {
        brain.resize(2, neurons);
        brain.check_integrity();
        assert_eq!(brain.engine.rayon_data.firing.spike_train_bursts(&area), 64, "as far back as before");
        let trains = brain.state().areas.iter().find(|(id, _)| *id == 2).unwrap().1.spike_trains.clone().expect("trains are kept again");
        assert_eq!(trains.len(), neurons);
        assert!(trains.iter().all(|words| words.len() == 2 && words.iter().all(|word| *word == 0)), "silent: {trains:?}");
    }
}

/// The words a new window is packed into grow with the source. 4 neurons take one word, 200 take seven
#[test]
fn a_twin_of_a_resized_source_plays_all_of_the_larger_source() {
    const SOURCE: usize = 1;
    const MEMORY: usize = 2;
    const TWIN: usize = 3;
    let mut brain = Brain::without_chance();
    brain.add(SOURCE, 4, Kind::Input, 1.0);
    brain.add_memory(MEMORY, 1);
    brain.add_memory_input(MEMORY, SOURCE);
    brain.add_twin(TWIN, SOURCE, MEMORY);
    brain.run(10);
    brain.resize_areas(&[(SOURCE, 200), (TWIN, 200)]);
    assert_eq!(brain.forget_memories_of(&[(MEMORY, 1)]).len(), 1, "it had remembered");
    let fires = brain.run(12);
    let of = |burst: usize, id: usize| fires[burst].iter().find(|(area, _)| *area == id).unwrap().1.clone();
    for burst in 3..12 {
        assert!(of(burst - 3, SOURCE).iter().any(|neuron| *neuron >= 32));
        assert_eq!(of(burst, TWIN), of(burst - 3, SOURCE), "burst {burst}");
    }
}

//region Read out

/// How many areas one read out step copied
fn areas_copied(brain: &mut Brain, ids: &[usize]) -> usize {
    let step = ConnectomeReshapeStepCorticalAreaReadOut::<Fiq> { areas: ids.iter().map(|id| brain.area(*id)).collect() };
    match block_on_thread(brain.engine.run_connectome_edit(step.into())) {
        Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaReadOut(read))) => read.areas.len(),
        _ => panic!("the engine answered with something else"),
    }
}

/// Of each bundle one step copied from: its synapses in all, those copied, and if it was finished. And where the next step starts
fn pages_copied(brain: &mut Brain, links: &[usize], first: usize) -> (Vec<(usize, usize, bool)>, usize) {
    let step = ConnectomeReshapeStepAxonBundleReadOut::<Fiq> {
        bundles: links.iter().map(|link| brain.links[*link].bundle).collect(),
        first: AxonBundleLocalSynapseIndex::quant_from_usize_unchecked(first),
    };
    let read = match block_on_thread(brain.engine.run_connectome_edit(step.into())) {
        Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::AxonBundleReadOut(read))) => read,
        _ => panic!("the engine answered with something else"),
    };
    let pages = read
        .bundles
        .iter()
        .map(|copied| {
            let (synapses, is_finished) = match &copied.page {
                SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(page)) => (page.synapses.len(), page.axon_bundle.is_some()),
                SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(page)) => (page.synapses.len(), page.axon_bundle.is_some()),
            };
            (copied.total.quant_to_usize(), synapses, is_finished)
        })
        .collect();
    (pages, read.next.quant_to_usize())
}

/// How many synapses that learn one step copies
fn synapses_per_read_out() -> usize {
    most_bytes_per_read_out() / size_of::<SynapseLearning<f32>>()
}

/// The weights of a plastic bundle, read out in one step
fn weights_read(brain: &mut Brain, bundle_from: usize, bundle_to: usize) -> Vec<f32> {
    let step = ConnectomeReshapeStepAxonBundleReadOut::<Fiq> {
        bundles: vec![brain.bundle_of(bundle_from, bundle_to)],
        first: AxonBundleLocalSynapseIndex::quant_from_usize_unchecked(0),
    };
    let Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::AxonBundleReadOut(read))) =
        block_on_thread(brain.engine.run_connectome_edit(step.into()))
    else {
        panic!("the engine answered with something else")
    };
    let SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(page)) = &read.bundles[0].page else {
        panic!("not a plastic bundle")
    };
    page.synapses.iter().map(|synapse| synapse.weight).collect()
}

/// The neurons of each area, read out in one step
fn neurons_read(brain: &mut Brain, ids: &[usize]) -> Vec<usize> {
    let step = ConnectomeReshapeStepCorticalAreaReadOut::<Fiq> { areas: ids.iter().map(|id| brain.area(*id)).collect() };
    let Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaReadOut(read))) =
        block_on_thread(brain.engine.run_connectome_edit(step.into()))
    else {
        panic!("the engine answered with something else")
    };
    read.areas
        .iter()
        .map(|area| match area {
            NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(data)) => data.neurons.len(),
            _ => panic!("not a legacy area"),
        })
        .collect()
}

#[test]
fn keeps_learned_forms_a_read_out_finds_what_moved_after_a_removal_and_a_resize() {
    let mut brain = Brain::new();
    for (id, neurons) in [(0, 5), (1, 6), (2, 7), (3, 8)] {
        brain.add(id, neurons, Kind::Relay, 1.0);
    }
    // Weights of their own for each bundle, so that reading at an old place shows
    for (from, to, base) in [(0, 1, 1000.0), (1, 2, 2000.0), (2, 3, 3000.0)] {
        let (source, sources) = (brain.area(from), brain.placed(from).neurons);
        let (destination, destinations) = (brain.area(to), brain.placed(to).neurons);
        let mapper = all_to_all(sources, destinations);
        let mapping = add_plastic_mapping_by(&mut brain.engine, source, (destination, destinations), mapper, learns(), SynapticDelay::SHORTEST, |place| base + place as f32);
        brain.links.push(Link { from, to, bundle: mapping.axon_bundle, plastic: Some(mapping), delay: SynapticDelay::SHORTEST });
    }
    brain.remove(0);
    brain.resize(3, 11);
    assert_eq!(neurons_read(&mut brain, &[1, 2, 3]), vec![6, 7, 11]);
    assert_eq!(weights_read(&mut brain, 1, 2), (0..6 * 7).map(|place| 2000.0 + place as f32).collect::<Vec<_>>());
    let rebuilt = brain.links.iter().find(|link| link.from == 2).unwrap().plastic.as_ref().unwrap();
    let held: Vec<f32> = rebuilt.synapses(&brain.engine).iter().map(|synapse| synapse.weight).collect();
    assert_eq!(held.len(), 7 * 11);
    assert_eq!(weights_read(&mut brain, 2, 3), held);
}

/// Neurons that are two fifths of what one step copies, so two areas of them fit and three don't
fn two_fifths_of_a_read_out() -> usize {
    let per_neuron = size_of::<<NMFeagiLegacyQuantStandard32Bit as NeuronModel>::NeuronDataInternal>();
    most_bytes_per_read_out() / per_neuron * 2 / 5
}

#[test]
fn keeps_learned_forms_several_areas_in_one_read_out_stop_at_the_limit() {
    let mut brain = Brain::new();
    for id in 0..3 {
        brain.add(id, two_fifths_of_a_read_out(), Kind::Relay, 1.0);
    }
    assert_eq!(areas_copied(&mut brain, &[0, 1, 2]), 2);
    assert_eq!(areas_copied(&mut brain, &[2]), 1);
}

#[test]
fn keeps_learned_forms_an_area_larger_than_one_read_out_goes_alone() {
    let mut brain = Brain::new();
    brain.add(0, two_fifths_of_a_read_out() * 3, Kind::Relay, 1.0);
    brain.add(1, 2, Kind::Relay, 1.0);
    assert_eq!(areas_copied(&mut brain, &[0, 1]), 1);
    assert_eq!(areas_copied(&mut brain, &[1, 0]), 1);
}

#[test]
fn keeps_learned_forms_a_bundle_read_out_goes_on_across_bundles_to_a_full_page() {
    let mut brain = Brain::new();
    brain.add(0, 400, Kind::Relay, 1.0);
    brain.add(1, 400, Kind::Relay, 1.0);
    brain.learn(0, 1);
    brain.learn(1, 0);
    let each = 400 * 400;
    // What is left for the second bundle after the first and its own fixed cost
    let rest = synapses_per_read_out() - each - size_of::<ReadOutPage<Fiq>>().div_ceil(size_of::<SynapseLearning<f32>>());
    let (pages, next) = pages_copied(&mut brain, &[0, 1], 0);
    assert_eq!(pages, vec![(each, each, true), (each, rest, false)]);
    assert_eq!(next, rest);
    let (pages, next) = pages_copied(&mut brain, &[1], next);
    assert_eq!(pages, vec![(each, each - rest, true)]);
    assert_eq!(next, 0);
}

#[test]
fn keeps_learned_forms_a_bundle_exactly_at_the_limit_is_one_page() {
    let mut brain = Brain::new();
    brain.add(0, 512, Kind::Relay, 1.0);
    brain.add(1, 512, Kind::Relay, 1.0);
    brain.learn(0, 1);
    brain.learn(1, 0);
    let full = 512 * 512;
    assert_eq!(full, synapses_per_read_out());
    assert_eq!(pages_copied(&mut brain, &[0, 1], 0), (vec![(full, full, true)], 0));
}

#[test]
fn keeps_learned_forms_synapses_without_data_take_no_room_in_a_read_out() {
    let mut brain = Brain::new();
    brain.add(0, 600, Kind::Relay, 1.0);
    brain.add(1, 600, Kind::Relay, 1.0);
    brain.link(0, 1);
    brain.link(1, 0);
    let each = 600 * 600;
    assert!(each > synapses_per_read_out());
    assert_eq!(pages_copied(&mut brain, &[0, 1], 0), (vec![(each, each, true), (each, each, true)], 0));
}

#[test]
fn keeps_learned_forms_many_tiny_bundles_are_bounded_in_a_read_out() {
    let mut brain = Brain::new();
    brain.add(0, 1, Kind::Relay, 1.0);
    brain.add(1, 1, Kind::Relay, 1.0);
    brain.link(0, 1);
    // The same bundle stands for many
    let most = most_bytes_per_read_out().div_ceil(size_of::<ReadOutPage<Fiq>>());
    let (pages, next) = pages_copied(&mut brain, &vec![0; most + 1], 0);
    assert_eq!((pages.len(), next), (most, 0));
}

#[test]
fn keeps_learned_forms_empty_bundles_are_passed_by_a_read_out() {
    let mut brain = Brain::new();
    brain.add(0, 4, Kind::Relay, 1.0);
    brain.add(1, 4, Kind::Relay, 1.0);
    for _ in 0..2 {
        let mapper = ConnectivityRuleMapperKnownList::init_generator(layout(4), layout(4), ConnectivityRuleKnownListParameters(Vec::new()))
            .unwrap()
            .into_enum();
        let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper).into_storage_or_generator_enum();
        let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
            source_index: brain.area(0),
            destination_index: brain.area(1),
            synaptogenesis: SMV2VMultiplierQuantEnum::Float32(synaptogenesis).into(),
            delay: SynapticDelay::SHORTEST,
        };
        let bundle = add_mapping(&mut brain.engine, add);
        brain.links.push(Link { from: 0, to: 1, bundle, plastic: None, delay: SynapticDelay::SHORTEST });
    }
    brain.link(0, 1);
    assert_eq!(pages_copied(&mut brain, &[0, 1, 2], 0), (vec![(0, 0, true), (0, 0, true), (16, 16, true)], 0));
    assert_eq!(pages_copied(&mut brain, &[1], 0), (vec![(0, 0, true)], 0));
}

//endregion
