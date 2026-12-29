//! Reading the links of learned mappings out of the engine, and putting saved ones back. Both between bursts

use crate::basis::neurons::CorticalAreaNeuronCount;
use crate::basis::prelude::{QuantizedElementBase, QuantizedUnsignedIntegerTrait};
use crate::burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeResultantLearnedLinksAdd, ConnectomeReshapeResultantLearnedLinksReadOut, ConnectomeReshapeStep,
    ConnectomeReshapeStepHandler, ConnectomeReshapeStepLearnedLinksAdd, ConnectomeReshapeStepLearnedLinksReadOut, LearnedLinksRead,
};
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::learned_link::LearnedLink;
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::learned_links::{LearnedLinkSource, LearnedLinkStore, LearnedLinkVisit};
use crate::burst_cpu::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::connectome::RayonConnectome;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::learned_pieces::LearnedPiece;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::mapping_allocator::number_neurons;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::memory::{with_memory_model, RayonMemoryModel};
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::stored_links::{
    StoredLearnedLink, StoredLearnedSource, StoredLearnedSources,
};
use crate::connectome_basis::neuron_models::neuron_models::NMKind;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticDefinition;
use alloc::vec::Vec;

type Area<FIQ> = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;
type Weight = <SMV2VPlasticFloat32Definition as SMV2VPlasticDefinition>::Weight;
type Neuron<FIQ> = <FIQ as FeagiIndexQuantization>::NeuronIndexCountQuant;
type Synapse<FIQ> = <FIQ as FeagiIndexQuantization>::SynapseIndexCountQuant;

/// What a learned link takes: its record, and at the most one list of a source
fn bytes_per_learned_link<FIQ: FeagiIndexQuantization>() -> usize {
    core::mem::size_of::<LearnedLink<Neuron<FIQ>, Synapse<FIQ>, Weight>>() + core::mem::size_of::<LearnedLinkSource<Synapse<FIQ>>>()
}

/// What the places at one end of a mapping hold
enum Places {
    /// By slot, the birth number of the memory, or None for no memory
    Memories(Vec<Option<u32>>),
    /// An area without memories, with this many neurons. They have no birth number
    Neurons(usize),
}

impl Places {
    /// Whether what a saved link names is still in this place. None: the area has no such place
    fn holds(&self, place: usize, birth: Option<u32>) -> Option<bool> {
        match self {
            Places::Memories(births) => births.get(place).map(|now| birth.is_some() && *now == birth),
            Places::Neurons(count) => (place < *count).then_some(birth.is_none()),
        }
    }
}

fn places<FIQ: FeagiIndexQuantization>(
    allocator: &RayonConnectomeAllocator<FIQ>,
    area: Area<FIQ>,
    data: &RayonConnectome<FIQ>,
) -> Result<Places, ConnectomeReshapeError<FIQ>> {
    let details = allocator.area_details(&area)?;
    let NMKind::FeagiLegacyMemory(kind) = details.neuron_model else {
        return Ok(Places::Neurons(number_neurons(details)));
    };
    let memory = data.memory_areas.find(area).ok_or(ConnectomeReshapeError::UnknownFailure)?;
    let slots = memory.model_neuron_start..memory.model_neuron_start + memory.slots;
    with_memory_model!(kind, NM => {
        let neurons = NM::neurons(&data.neuron_model_data).store().as_slice();
        Ok(Places::Memories(neurons
            .get(slots)
            .ok_or(ConnectomeReshapeError::UnknownFailure)?
            .iter()
            .map(|neuron| neuron.internal.memory.is_in_use().then_some(neuron.internal.memory.birth_number))
            .collect()))
    })
}

impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepLearnedLinksReadOut<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_reshape(
        &mut self,
        step: ConnectomeReshapeStepLearnedLinksReadOut<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeReshapeStepLearnedLinksReadOut<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {
        let mut ranges = Vec::with_capacity(step.ranges.len());
        for range in step.ranges {
            self.area_details(&range.source_index)?;
            let into_memories = matches!(self.area_details(&range.destination_index)?.neuron_model, NMKind::FeagiLegacyMemory(_));
            let mapping = data
                .learned_mappings
                .find_mut(range.source_index, range.destination_index)
                .ok_or(ConnectomeReshapeError::LearnedMappingMissing)?;
            let first = range.first.quant_to_usize();
            let end = first.saturating_add(range.count.quant_to_usize()).min(mapping.source_slots);
            let mut sources = Vec::new();
            let (most_links, mut links_read) = (range.most_links.quant_to_usize(), 0);
            let mut covered = range.count.quant_to_usize();
            for slot in first..end {
                // One entry per birth: a piece may still hold the links of the memory that was in the slot before
                let slot_first = sources.len();
                for piece in &mut mapping.pieces {
                    let LearnedPiece {
                        links, first_free, sources: lists, ..
                    } = piece;
                    let mut store = LearnedLinkStore::new(links, first_free, lists);
                    let Some(list) = store.source(slot as u32).filter(|list| !list.count().is_zero()) else {
                        continue;
                    };
                    let birth = list.birth();
                    let found = sources[slot_first..]
                        .iter()
                        .position(|source: &StoredLearnedSource<Neuron<FIQ>, Weight>| source.birth == birth);
                    let at = match found {
                        Some(at) => slot_first + at,
                        None => {
                            sources.push(StoredLearnedSource {
                                source: Neuron::<FIQ>::quant_from_usize_unchecked(slot),
                                birth,
                                links: Vec::new(),
                            });
                            sources.len() - 1
                        }
                    };
                    let out = &mut sources[at].links;
                    store.visit(slot as u32, |link| {
                        out.push(StoredLearnedLink {
                            destination: link.destination,
                            destination_birth: into_memories.then_some(link.destination_birth),
                            learning: link.learning,
                        });
                        LearnedLinkVisit::Keep
                    });
                }
                links_read += sources[slot_first..].iter().map(|source| source.links.len()).sum::<usize>();
                if links_read >= most_links {
                    covered = slot + 1 - first;
                    break;
                }
            }
            ranges.push(LearnedLinksRead {
                source_slots: CorticalAreaNeuronCount::quant_from_usize_unchecked(mapping.source_slots),
                covered: CorticalAreaNeuronCount::quant_from_usize_unchecked(covered),
                sources: StoredLearnedSources::Float32(sources),
            });
        }
        Ok(ConnectomeReshapeResultantLearnedLinksReadOut { ranges })
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepLearnedLinksAdd<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_reshape(
        &mut self,
        step: ConnectomeReshapeStepLearnedLinksAdd<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeReshapeStepLearnedLinksAdd<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {
        let (source_index, destination_index) = (step.source_index, step.destination_index);
        let StoredLearnedSources::Float32(sources) = step.sources;

        //region Checks, which change nothing
        let source_places = places(self, source_index, data)?;
        let destination_places = places(self, destination_index, data)?;
        let mapping = data
            .learned_mappings
            .find_mut(source_index, destination_index)
            .ok_or(ConnectomeReshapeError::LearnedMappingMissing)?;

        let mut kept: Vec<(usize, u32, StoredLearnedLink<Neuron<FIQ>, Weight>)> = Vec::new();
        let mut links_dropped = 0u32;
        for source in &sources {
            let slot = source.source.quant_to_usize();
            let source_held = source_places.holds(slot, Some(source.birth)).ok_or(ConnectomeReshapeError::LearnedLinkOutsideArea(source_index))?;
            for link in &source.links {
                let destination_held = destination_places
                    .holds(link.destination.quant_to_usize(), link.destination_birth)
                    .ok_or(ConnectomeReshapeError::LearnedLinkOutsideArea(destination_index))?;
                if source_held && destination_held {
                    kept.push((slot, source.birth, *link));
                } else {
                    links_dropped = links_dropped.saturating_add(1);
                }
            }
        }

        let in_use = mapping.links_in_use() as usize;
        if in_use.saturating_add(kept.len()) > mapping.most_links as usize {
            return Err(ConnectomeReshapeError::LearnedLinksOverLimit);
        }

        // Every pair once, among those given and those the mapping holds of the same memories
        let mut pairs: Vec<(usize, usize)> = kept.iter().map(|(slot, _, link)| (*slot, link.destination.quant_to_usize())).collect();
        let mut named: Vec<(usize, u32)> = kept.iter().map(|(slot, birth, _)| (*slot, *birth)).collect();
        named.sort_unstable();
        named.dedup();
        for (slot, birth) in &named {
            for piece in &mut mapping.pieces {
                let LearnedPiece {
                    links, first_free, sources: lists, ..
                } = piece;
                let mut store = LearnedLinkStore::new(links, first_free, lists);
                if store.source(*slot as u32).is_some_and(|list| list.birth() == *birth) {
                    store.visit(*slot as u32, |link| {
                        pairs.push((*slot, link.destination.quant_to_u32_unchecked() as usize));
                        LearnedLinkVisit::Keep
                    });
                }
            }
        }
        pairs.sort_unstable();
        if pairs.windows(2).any(|two| two[0] == two[1]) {
            return Err(ConnectomeReshapeError::LearnedLinkNamedTwice);
        }
        data.estimate_held()
            .items(kept.len(), bytes_per_learned_link::<FIQ>())
            .check::<FIQ>(self.most_bytes())?;
        //endregion

        // Nothing below can fail unless the connectome is already corrupted
        let mapping = data
            .learned_mappings
            .find_mut(source_index, destination_index)
            .ok_or(ConnectomeReshapeError::UnknownFailure)?;
        let most_links = mapping.most_links as usize;
        let share = most_links.div_ceil(mapping.pieces.len());
        let map = mapping.map;
        let mut new_links = vec![0usize; mapping.pieces.len()];
        for (_, _, link) in &kept {
            new_links[map.piece_of(link.destination.quant_to_usize())] += 1;
        }
        for (piece, new) in mapping.pieces.iter_mut().zip(new_links) {
            piece.grow_for(piece.links_in_use as usize + new, share, most_links);
        }
        // In the given order, which is the order each list was made in
        for (slot, birth, link) in kept {
            let piece = &mut mapping.pieces[map.piece_of(link.destination.quant_to_usize())];
            let LearnedPiece {
                links,
                first_free,
                sources: lists,
                has_links,
                links_in_use,
                ..
            } = piece;
            if lists.len() <= slot {
                lists.resize(slot + 1, LearnedLinkSource::EMPTY);
            }
            let mut store = LearnedLinkStore::new(links, first_free, lists);
            // Links of the memory that was in the slot before go first
            if let Some(list) = store.source(slot as u32).filter(|list| list.birth() != birth) {
                *links_in_use -= list.count().quant_to_u32_unchecked();
                store.free_all(slot as u32);
            }
            store.set_birth(slot as u32, birth);
            let added = store.add(slot as u32, LearnedLink::new(link.destination, link.destination_birth.unwrap_or(0), link.learning));
            added.map_err(|_| ConnectomeReshapeError::UnknownFailure)?;
            if let Some(word) = has_links.get_mut(slot / 64) {
                *word |= 1 << (slot % 64);
            }
            *links_in_use += 1;
        }
        Self::count_again(data, source_index);
        Ok(ConnectomeReshapeResultantLearnedLinksAdd { links_dropped })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::basis::neurons::CorticalAreaNeuronLocalIndex;
    use crate::burst_basis::burst_engine::BurstEngine;
    use crate::burst_basis::connectome_editing::{ConnectomeEditEnum, ConnectomeEditError, ConnectomeEditResultantEnum};
    use crate::burst_basis::connectome_reshaping::{ConnectomeReshapeStepResultantEnum, LearnedLinkRange};
    use crate::burst_cpu::parallel_burst_engines::rayon_engine::area_removal_tests::{Brain, Kind};
    use crate::burst_cpu::parallel_burst_engines::rayon_engine::learned_links_tests::{
        learned, links, memories, props, quiet, report, scene, tick, try_learned, LinkRow, MemorySpec, MEM, ORD, UP,
    };
    use crate::burst_cpu::parallel_burst_engines::rayon_engine::plastic_synapses_tests::Fiq;
    use crate::basis::parallelism::block_on_thread;
    use crate::connectome_basis::synapse_models::plasticity::SynapseLearning;
    use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
    use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::PlasticityMode;
    use crate::connectome_basis::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseIndex, SynapseCount};

    type Sources = Vec<StoredLearnedSource<Neuron<Fiq>, Weight>>;
    type Error = ConnectomeReshapeError<Fiq>;
    const DESTINATIONS: [usize; 2] = [MEM, ORD];
    const ORD_NEURONS: usize = 6;

    /// The scene, with memories of three patterns. With `mappings`, links form into the memory area itself and into an ordinary one
    fn brain(mappings: bool) -> Brain {
        let mut brain = scene(MemorySpec::plain());
        brain.add(ORD, ORD_NEURONS, Kind::Input, 1.0);
        if mappings {
            for to in DESTINATIONS {
                learned(&mut brain, MEM, to, props(3, 20, 5, 1, PlasticityMode::CoFiring));
            }
        }
        for round in 0..18 {
            let pattern = [[0, 1], [2, 3], [0, 2]][round % 3];
            tick(&mut brain, &[(UP, pattern[0]), (UP, pattern[1]), (ORD, round % 3), (ORD, 3 + round % 3)]);
            quiet(&mut brain, 1);
        }
        brain
    }

    /// The same memories, and mappings that learned nothing
    fn fresh() -> Brain {
        let mut brain = brain(false);
        for to in DESTINATIONS {
            learned(&mut brain, MEM, to, props(3, 20, 5, 1, PlasticityMode::CoFiring));
        }
        brain
    }

    fn run(brain: &mut Brain, edit: ConnectomeEditEnum<Fiq>) -> Result<ConnectomeEditResultantEnum<Fiq>, Error> {
        match block_on_thread(brain.engine.run_connectome_edit(edit)) {
            Ok(answer) => Ok(answer),
            Err(ConnectomeEditError::ConnectomeReshapingError(error)) => Err(error),
            Err(other) => panic!("another error: {other}"),
        }
    }

    /// One read of a mapping from the memory area
    fn read_range(brain: &mut Brain, to: usize, first: usize, count: usize, most_links: usize) -> LearnedLinksRead<Fiq> {
        let range = LearnedLinkRange::<Fiq> {
            source_index: brain.area(MEM),
            destination_index: brain.area(to),
            first: CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(first),
            count: CorticalAreaNeuronCount::quant_from_usize_unchecked(count),
            most_links: SynapseCount::quant_from_usize_unchecked(most_links),
        };
        let step = ConnectomeReshapeStepLearnedLinksReadOut { ranges: vec![range] };
        let edit: ConnectomeEditEnum<Fiq> = step.into();
        assert!(!edit.pauses_bursting());
        let Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::LearnedLinksReadOut(mut answer))) =
            run(brain, edit)
        else {
            panic!("not read")
        };
        answer.ranges.pop().unwrap()
    }

    /// All links of a mapping, asked for in ranges of `page` source slots
    fn read(brain: &mut Brain, to: usize, page: usize) -> Sources {
        let (mut all, mut first) = (Sources::new(), 0);
        loop {
            let read = read_range(brain, to, first, page, 1_000_000);
            let StoredLearnedSources::Float32(sources) = read.sources;
            all.extend(sources);
            first += read.covered.quant_to_usize();
            if first >= read.source_slots.quant_to_usize() {
                return all;
            }
        }
    }

    /// Puts links into a mapping, and gives how many were left out
    fn put(brain: &mut Brain, to: usize, sources: Sources) -> Result<u32, Error> {
        let step = ConnectomeReshapeStepLearnedLinksAdd::<Fiq> {
            source_index: brain.area(MEM),
            destination_index: brain.area(to),
            sources: StoredLearnedSources::Float32(sources),
        };
        match run(brain, step.into())? {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::LearnedLinksAdd(answer)) => {
                Ok(answer.links_dropped)
            }
            _ => panic!("another answer"),
        }
    }

    fn sorted(mut rows: Vec<LinkRow>) -> Vec<LinkRow> {
        rows.sort_by(|a, b| a.partial_cmp(b).unwrap());
        rows
    }

    #[test]
    fn a_link_to_the_memory_with_birth_number_0_is_not_a_link_outside_memories() {
        let mut from = brain(true);
        let (into_memories, into_neurons) = (read(&mut from, MEM, 100), read(&mut from, ORD, 100));
        let births = |sources: &Sources| sources.iter().flat_map(|source| source.links.iter().map(|link| link.destination_birth)).collect::<Vec<_>>();
        assert!(births(&into_memories).contains(&Some(0)), "{:?}", births(&into_memories));
        assert!(births(&into_memories).iter().all(Option::is_some));
        assert!(!births(&into_neurons).is_empty() && births(&into_neurons).iter().all(Option::is_none));

        let mut onto = fresh();
        for (to, sources) in [(MEM, &into_memories), (ORD, &into_neurons)] {
            assert!(matches!(put(&mut onto, to, sources.clone()), Ok(0)));
            assert_eq!(&read(&mut onto, to, 100), sources);
        }
        // Named the other way round, a link names nothing that is there
        let mut swapped = into_memories.clone();
        swapped[0].links[0].destination_birth = None;
        assert!(matches!(put(&mut fresh(), MEM, swapped), Ok(1)));
        let mut swapped = into_neurons.clone();
        swapped[0].links[0].destination_birth = Some(0);
        assert!(matches!(put(&mut fresh(), ORD, swapped), Ok(1)));
    }

    #[test]
    fn links_read_in_any_ranges_are_put_back_with_the_same_ends_and_weights() {
        let mut old = brain(true);
        for to in DESTINATIONS {
            let expected = sorted(links(&mut old, MEM, to));
            assert!(expected.len() > 2, "links to {to}: {}", expected.len());
            let whole = read(&mut old, to, 1_000);
            for page in [1, 2, 3] {
                assert_eq!(read(&mut old, to, page), whole, "pages of {page}");
            }
            let mut new = fresh();
            assert_eq!(memories(&new, MEM), memories(&old, MEM));
            // Put back in two steps, as pages come
            let (first, second) = whole.split_at(1);
            assert_eq!(put(&mut new, to, first.to_vec()).ok(), Some(0));
            assert_eq!(put(&mut new, to, second.to_vec()).ok(), Some(0));
            assert_eq!(sorted(links(&mut new, MEM, to)), expected);
            assert_eq!(report(&mut new, MEM, to).unwrap().links as usize, expected.len());
            assert_eq!(read(&mut new, to, 2), whole);
            // The memory area counts its links again in the next burst
            quiet(&mut new, 1);
            quiet(&mut old, 1);
        }
        assert_eq!(outgoing_counts(&fresh()).len(), 3);
        let mut new = fresh();
        for to in DESTINATIONS {
            let whole = read(&mut old, to, 1_000);
            assert_eq!(put(&mut new, to, whole).ok(), Some(0));
        }
        assert_ne!(outgoing_counts(&new), outgoing_counts(&old));
        quiet(&mut new, 1);
        assert_eq!(outgoing_counts(&new), outgoing_counts(&old));
    }

    /// What each memory holds as one over the number of links that leave it
    fn outgoing_counts(brain: &Brain) -> Vec<String> {
        let table = brain.engine.rayon_data.table_cortical.cortical_lookups.get(brain.area(MEM)).unwrap();
        let start = table.model_neuron_quant_start.quant_to_usize();
        let neurons = brain.engine.rayon_data.neuron_model_data.feagi_legacy_memory_32_bit.store();
        memories(brain, MEM)
            .into_iter()
            .map(|(slot, ..)| format!("{:?}", neurons[start + slot].inversed_outgoing_connection_count))
            .collect()
    }

    #[test]
    fn links_read_up_to_a_budget_come_in_several_reads() {
        let mut old = brain(true);
        for to in DESTINATIONS {
            let whole = read(&mut old, to, 1_000);
            let total: usize = whole.iter().map(|source| source.links.len()).sum();
            let most_of_a_slot = whole.iter().map(|source| source.links.len()).max().unwrap();
            for budget in [0, 1, total - 1] {
                let (mut all, mut first, mut reads) = (Sources::new(), 0, 0);
                loop {
                    let read = read_range(&mut old, to, first, 1_000 - first, budget);
                    let StoredLearnedSources::Float32(sources) = read.sources;
                    assert!(sources.iter().map(|source| source.links.len()).sum::<usize>() <= budget + most_of_a_slot);
                    all.extend(sources);
                    reads += 1;
                    assert!(read.covered.quant_to_usize() > 0);
                    first += read.covered.quant_to_usize();
                    if first >= read.source_slots.quant_to_usize() {
                        break;
                    }
                }
                assert!(reads > 1, "a budget of {budget}");
                assert_eq!(all, whole);
            }
            // Slots without links are covered, also past the last one
            let empty = whole.last().unwrap().source.quant_to_usize() + 1;
            assert_eq!(read_range(&mut old, to, empty, 5, 1).covered.quant_to_usize(), 5);
            assert_eq!(read_range(&mut old, to, 1_000, 5, 1).covered.quant_to_usize(), 5);
        }
    }

    #[test]
    fn links_are_put_back_into_a_mapping_cut_into_pieces() {
        let mut old = brain(true);
        let whole = read(&mut old, ORD, 1_000);
        let mut new = fresh();
        let (from, to) = (new.area(MEM), new.area(ORD));
        let mapping = new.engine.rayon_data.learned_mappings.find_mut(from, to).unwrap();
        mapping.force_pieces(3, 0, ORD_NEURONS);
        assert_eq!(put(&mut new, ORD, whole).ok(), Some(0));
        assert_eq!(sorted(links(&mut new, MEM, ORD)), sorted(links(&mut old, MEM, ORD)));
        let again = read(&mut new, ORD, 1_000);
        let mut third = fresh();
        assert_eq!(put(&mut third, ORD, again).ok(), Some(0));
        assert_eq!(sorted(links(&mut third, MEM, ORD)), sorted(links(&mut old, MEM, ORD)));
    }

    #[test]
    fn links_of_a_memory_that_is_not_there_are_left_out() {
        let mut old = brain(true);
        for to in DESTINATIONS {
            let whole = read(&mut old, to, 1_000);
            let total: usize = whole.iter().map(|source| source.links.len()).sum();

            // A source born at another time goes with all its links
            let mut other_source = whole.clone();
            other_source[0].birth += 100;
            let lost = whole[0].links.len();
            let mut new = fresh();
            assert_eq!(put(&mut new, to, other_source).ok(), Some(lost as u32));
            assert_eq!(links(&mut new, MEM, to).len(), total - lost);

            // A destination born at another time, which for an ordinary area means any birth number
            let mut other_destination = whole.clone();
            other_destination[0].links[0].destination_birth = Some(other_destination[0].links[0].destination_birth.unwrap_or(0) + 100);
            let mut new = fresh();
            assert_eq!(put(&mut new, to, other_destination).ok(), Some(1));
            assert_eq!(links(&mut new, MEM, to).len(), total - 1);
        }

        // A slot without a memory
        let mut whole = read(&mut old, ORD, 1_000);
        whole.truncate(1);
        whole[0].source = 7;
        let lost = whole[0].links.len() as u32;
        let mut new = fresh();
        assert!(memories(&new, MEM).iter().all(|(slot, ..)| *slot != 7));
        assert_eq!(put(&mut new, ORD, whole).ok(), Some(lost));
        assert!(links(&mut new, MEM, ORD).is_empty());
    }

    #[test]
    fn links_that_can_not_be_are_refused_and_nothing_changes() {
        let mut old = brain(true);
        let whole = read(&mut old, ORD, 1_000);
        let mut new = fresh();
        let (memory, ordinary) = (new.area(MEM), new.area(ORD));

        let mut outside = whole.clone();
        outside[0].source = 1_000;
        assert!(matches!(put(&mut new, ORD, outside), Err(Error::LearnedLinkOutsideArea(area)) if area == memory));
        let mut outside = whole.clone();
        outside.last_mut().unwrap().links[0].destination = ORD_NEURONS as Neuron<Fiq>;
        assert!(matches!(put(&mut new, ORD, outside), Err(Error::LearnedLinkOutsideArea(area)) if area == ordinary));

        let mut twice = whole.clone();
        let again = twice[0].links[0];
        twice[0].links.push(again);
        assert!(matches!(put(&mut new, ORD, twice), Err(Error::LearnedLinkNamedTwice)));
        let mut twice = whole.clone();
        twice.push(whole[0].clone());
        assert!(matches!(put(&mut new, ORD, twice), Err(Error::LearnedLinkNamedTwice)));
        assert!(links(&mut new, MEM, ORD).is_empty());

        // Also against what the mapping holds already
        assert_eq!(put(&mut new, ORD, whole.clone()).ok(), Some(0));
        let held = sorted(links(&mut new, MEM, ORD));
        assert!(matches!(put(&mut new, ORD, whole[..1].to_vec()), Err(Error::LearnedLinkNamedTwice)));
        assert_eq!(sorted(links(&mut new, MEM, ORD)), held);

        // A mapping of 2 links takes no more
        let mut small = brain(false);
        let settings = props(3, 20, 5, 1, PlasticityMode::CoFiring);
        try_learned(&mut small, MEM, ORD, settings, SynapticDelay::SHORTEST, Some(2)).unwrap();
        assert!(held.len() > 2);
        assert!(matches!(put(&mut small, ORD, whole.clone()), Err(Error::LearnedLinksOverLimit)));
        assert!(links(&mut small, MEM, ORD).is_empty());

        // Areas without a mapping
        assert!(matches!(put(&mut brain(false), ORD, whole), Err(Error::LearnedMappingMissing)));
    }

}
