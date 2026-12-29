//! Learned mappings in the burst: phase 5b per mapping, 5c per piece (send, learn, count links), 5d makes new links.
//! A piece names neurons only by slot in their area and birth number, never by engine index.

use crate::burst_cpu::parallel_burst_engines::rayon_engine::connectome::{
    with_neuron_model, RayonConnectome, RayonDataCorticalModelCollection, RayonDataNeuronInputSlotsCollection,
    RayonDataNeuronMembranePotentialsCollection, RayonDataNeuronModelCollection, RayonDataNeuronModelElement, RayonInputSlotQuant, RayonNeuronModel,
    RayonTableCorticalCollection, RayonTableCorticalElement,
};
use crate::burst_cpu::parallel_burst_engines::rayon_engine::firing::RayonFiring;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::learned_pieces::{pieces_for, Candidate, LearnedBurst, LearnedPiece, PieceMap};
use crate::burst_cpu::parallel_burst_engines::rayon_engine::memory::{is_learning_frozen, with_memory_model, RayonMemoryAreas, RayonMemoryModel};
use crate::burst_cpu::parallel_burst_engines::rayon_engine::modulation::{scale_output, RayonModulation};
use crate::burst_cpu::shared_structs::{NeuronInputSlots, PerNeuronUbiquitousFlags};
use crate::burst_cpu::synapse_cpu_parallel_dynamics::{CPUParallelSynapseDynamics, SynapseCPUParallelDynamics};
use crate::burst_cpu::synapse_cpu_parallel_dynamics::voxel_plastic::SMV2VPlasticCPUDefinition;
use crate::burst_cpu::synapse_cpu_parallel_dynamics::plasticity::{
    learn_synapse, saw_fire, weight_of_new_synapse, AssociativePairs, AxonBundleLearningInputs, BurstLearning, BurstSignal, FiredInWindow,
    LearningSynapseCPUParallelDynamics, PlasticBundleState, Punished, Rewarded, TracesOnly,
};
use crate::burst_basis::connectome_editing::LearnedMappingReport;
use crate::connectome_basis::modulation::ModulatorListIndex;
use crate::burst_cpu::modulator_dynamics::ModulatedStrength;
use crate::connectome_basis::neuron_layout::{NeuronLayoutEnum, NeuronLayoutParameters};
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, EngineNeuronIndex};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantKind;
use crate::connectome_basis::neuron_models::neuron_models::NMKind;
use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};
use crate::connectome_basis::spike_train::SpikeTrain;
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::learned_links::{LearnedLinkSource, LearnedLinkStore, LearnedLinkVisit};
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::learned_link::LearnedLink;
use crate::connectome_basis::synapse_models::plasticity::{PlasticityWindow, SynapseLearning};
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    PlasticityMode, SMV2VPlasticDataAxonBundleInternal, SMV2VPlasticDataAxonBundleProperties,
    SMV2VPlasticDefinition, SMV2VPlasticQuantDefinition,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::AxonBundleLocalSynapseIndex;
use crate::basis::collections::quant_indexed::quant_indexed::QuantIndexedVector;
use crate::basis::neurons::CorticalAreaNeuronPotential;
use crate::basis::prelude::{QuantizedDecimalUnwrappedTrait, QuantizedElementBase, QuantizedUnsignedIntegerTrait};
use crate::basis::BurstIndex;
use rayon::iter::{IndexedParallelIterator, IntoParallelRefMutIterator, ParallelIterator};
use rayon::slice::ParallelSliceMut;

// The link limit of a learned mapping when the genome sets none. Links are not covered by the engine's `most_bytes` while a brain runs,
// so this limit bounds them (up to 20 MB per mapping), plus source lists per piece.
pub use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::stored_links::DEFAULT_MOST_LEARNED_LINKS;

/// Words of 64 neurons a task looks at in the least, when it works out who fired in the window
const MIN_WORDS_PER_TASK: usize = 16;
/// Candidates a list needs before it is sorted by more than one thread
const MIN_CANDIDATES_TO_SORT_IN_PARALLEL: usize = 8192;

type Area<FIQ> = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;
type PlasticDynamics<FIQ> = CPUParallelSynapseDynamics<FIQ, SMV2VPlasticQuantDefinition>;

//region Data

/// What a mapping tells the memory areas at its ends, one bit per slot. Its pieces write them in phases 5c and 5d, and phase 1 of the next burst reads them
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct LearnedNotes {
    /// Memories of the source that a reward made worth keeping
    pub(super) long_term_source: Vec<u64>,
    /// The same at the destination, if it is a memory area. Empty otherwise
    pub(super) long_term_destination: Vec<u64>,
    /// Sources whose number of links changed
    pub(super) count_changed: Vec<u64>,
}

impl LearnedNotes {
    /// Notes for a source of `source_slots` slots, and a destination that is a memory area of `destination_slots`, or 0
    pub(super) fn new(source_slots: usize, destination_slots: usize) -> Self {
        Self {
            long_term_source: vec![0; source_slots.div_ceil(64)],
            long_term_destination: vec![0; destination_slots.div_ceil(64)],
            count_changed: vec![0; source_slots.div_ceil(64)],
        }
    }

    pub(super) fn bytes_held(&self) -> usize {
        (self.long_term_source.len() + self.long_term_destination.len() + self.count_changed.len()) * core::mem::size_of::<u64>()
    }
}

fn set_bit(bits: &mut [u64], slot: u32) {
    if let Some(word) = bits.get_mut(slot as usize / 64) {
        *word |= 1 << (slot % 64);
    }
}

/// Empties the words that cover the first `slots` bits
fn clear_bits(bits: &mut [u64], slots: usize) {
    let words = slots.div_ceil(64).min(bits.len());
    bits[..words].fill(0);
}

/// What a mapping keeps between its phases of a burst and only ever grows, so that no burst allocates once they have grown
#[derive(Debug, Default, Clone)]
pub(super) struct LearnedScratch {
    /// Who fired in the window, a bit per neuron: the source (if it makes new links and its recalled fires count) and the destination (an
    /// ordinary one, or a memory area whose recalled fires count)
    pub(super) source_words: Vec<u64>,
    pub(super) destination_words: Vec<u64>,
    /// The memories of the source that may get a new link, sorted by birth number
    pub(super) source: Vec<Candidate>,
    /// The memories of a memory destination that may get one, if only fires made by a pattern count. Sorted by birth number
    pub(super) destination_ring: Vec<Candidate>,
}

/// One learned mapping
pub(super) struct RayonLearnedMapping<FIQ: FeagiIndexQuantization, SM: SMV2VPlasticDefinition> {
    /// Both by area index, never by the place of a neuron: places move when an area is removed
    pub(super) source: Area<FIQ>,
    pub(super) destination: Area<FIQ>,
    /// Also kept in the entry of the destination area, which is what the bursts read
    pub(super) delay: SynapticDelay,
    /// Its slot among the learned slots of every neuron of the destination
    pub(super) place: usize,
    pub(super) properties: SMV2VPlasticDataAxonBundleProperties,
    pub(super) internal: SMV2VPlasticDataAxonBundleInternal,
    pub(super) engine_state: PlasticBundleState<SM::Weight>,
    /// Which list of modulators it uses. `NONE` for no modulators. Set by the edit that replaces the modulators
    pub(super) modulation: ModulatorListIndex<FIQ::AxonBundleIndexCountQuant>,
    pub(super) source_slots: usize,
    /// Which piece a destination neuron belongs to
    pub(super) map: PieceMap,
    pub(super) pieces: Vec<Piece<FIQ, SM>>,
    pub(super) most_links: u32,
    pub(super) links_refused: u32,
    /// Set when a new link is first refused for lack of room, not when the last room is used
    pub(super) was_ever_full: bool,
    /// The step of the burst, from phase 5b, for 5c and 5d. None if 5b did not run for it
    pub(super) burst: Option<LearnedBurst<SM::Weight>>,
    /// Phase 5c found a piece that lacks a link
    lacks_links: bool,
    scratch_candidates: LearnedScratch,
}

impl<FIQ: FeagiIndexQuantization, SM: SMV2VPlasticDefinition> RayonLearnedMapping<FIQ, SM> {
    /// A mapping without links
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        source: Area<FIQ>,
        destination: Area<FIQ>,
        delay: SynapticDelay,
        place: usize,
        properties: SMV2VPlasticDataAxonBundleProperties,
        most_links: u32,
        source_slots: usize,
        destination_slots: usize,
        destination_neurons: usize,
    ) -> Self {
        // A link is named by a synapse index, so a mapping holds no more links than that counts
        let most_links = u32::try_from(<FIQ::SynapseIndexCountQuant as QuantizedUnsignedIntegerTrait>::QUANT_MAX_USIZE).map_or(most_links, |most| most_links.min(most));
        let map = pieces_for(source_slots, destination_neurons, most_links);
        Self {
            source,
            destination,
            delay,
            place,
            properties,
            internal: SMV2VPlasticDataAxonBundleInternal::default(),
            engine_state: PlasticBundleState::default(),
            modulation: ModulatorListIndex::NONE,
            source_slots,
            map,
            pieces: (0..map.pieces).map(|_| Piece::<FIQ, SM>::new(source_slots, destination_slots)).collect(),
            most_links,
            links_refused: 0,
            was_ever_full: false,
            burst: None,
            lacks_links: false,
            scratch_candidates: LearnedScratch::default(),
        }
    }

    /// Takes every link and what was noted, as a mapping that never ran. Keeps the room it has, if the number of pieces stays. The destination
    /// may have another number of neurons now. The source areas must count again
    pub(super) fn empty(&mut self, source_slots: usize, destination_slots: usize, destination_neurons: usize) {
        let map = pieces_for(source_slots, destination_neurons, self.most_links);
        self.source_slots = source_slots;
        self.map = map;
        self.burst = None;
        if self.pieces.len() == map.pieces {
            for piece in &mut self.pieces {
                piece.empty(source_slots, destination_slots);
            }
        } else {
            self.pieces = (0..map.pieces).map(|_| Piece::<FIQ, SM>::new(source_slots, destination_slots)).collect();
        }
    }

    /// For tests: cuts the mapping, which must be empty, into `pieces` pieces whatever its size
    #[cfg(test)]
    pub(super) fn force_pieces(&mut self, pieces: usize, destination_slots: usize, destination_neurons: usize) {
        let pieces = pieces.clamp(1, destination_neurons.max(1));
        self.map = PieceMap {
            pieces,
            block: (destination_neurons / pieces).clamp(1, 16),
        };
        self.pieces = (0..pieces).map(|_| Piece::<FIQ, SM>::new(self.source_slots, destination_slots)).collect();
    }

    /// How many links the mapping holds
    pub(super) fn links_in_use(&self) -> u32 {
        self.pieces.iter().map(|piece| piece.links_in_use).fold(0, u32::saturating_add)
    }

    /// What the mapping holds in bytes: its record, its pieces and the lists that phase 5b makes
    pub(super) fn bytes_held(&self) -> usize {
        core::mem::size_of::<Self>() + self.pieces.iter().map(Piece::<FIQ, SM>::bytes_held).sum::<usize>()
    }

    /// What a mapping always takes, whatever links it holds: its record and, for each piece, its bits and its notes
    pub(super) fn bytes_always(source_slots: usize, destination_slots: usize, destination_neurons: usize, most_links: u32) -> usize {
        let pieces = pieces_for(source_slots, destination_neurons, most_links).pieces;
        core::mem::size_of::<Self>() + pieces * Piece::<FIQ, SM>::bytes_always(source_slots, destination_slots)
    }

    pub(super) fn report(&self) -> LearnedMappingReport {
        LearnedMappingReport {
            links: self.links_in_use(),
            most_links: self.most_links,
            links_refused: self.links_refused,
            was_ever_full: self.was_ever_full,
            is_learning_frozen: self.internal.is_frozen,
        }
    }

    /// Gives every link the weight of a new one, and no trace. Gives how many links there are, and that weight
    pub(super) fn reset_weights(&mut self) -> (u64, SM::Weight) {
        let weight = weight_of_new_synapse(&self.properties.rule);
        let mut links = 0;
        for piece in &mut self.pieces {
            let number_sources = piece.sources.len() as u32;
            let mut store = LearnedLinkStore::new(&mut piece.links, &mut piece.first_free, &mut piece.sources);
            for source in 0..number_sources {
                store.visit(source, |link| {
                    link.learning = SynapseLearning::new(weight);
                    links += 1;
                    LearnedLinkVisit::Keep
                });
            }
        }
        (links, weight)
    }
}

/// A piece of a learned mapping at the quantization of the brain and of its synapse model
pub(super) type Piece<FIQ, SM> = LearnedPiece<
    <FIQ as FeagiIndexQuantization>::NeuronIndexCountQuant,
    <FIQ as FeagiIndexQuantization>::SynapseIndexCountQuant,
    <SM as SMV2VPlasticDefinition>::Weight,
>;

/// All learned mappings of the connectome, in the order they were added
pub struct RayonLearnedMappings<FIQ: FeagiIndexQuantization> {
    pub(super) mappings: Vec<RayonLearnedMapping<FIQ, SMV2VPlasticFloat32Definition>>,
    /// Mappings that had refused a new link, which is when one is found full, and are gone, so what `learned_mappings_filled` counts never goes down
    pub(super) filled_removed: u32,
}

impl<FIQ: FeagiIndexQuantization> Default for RayonLearnedMappings<FIQ> {
    fn default() -> Self {
        Self {
            mappings: Vec::new(),
            filled_removed: 0,
        }
    }
}

/// The set bits of a word, lowest first, as places in it
fn bits_of(mut word: u64) -> impl Iterator<Item = u32> {
    core::iter::from_fn(move || {
        if word == 0 {
            return None;
        }
        let bit = word.trailing_zeros();
        word &= word - 1;
        Some(bit)
    })
}

impl<FIQ: FeagiIndexQuantization> RayonLearnedMappings<FIQ> {
    pub(super) fn bytes_held(&self) -> usize {
        self.mappings.iter().map(RayonLearnedMapping::bytes_held).sum()
    }

    /// How many times a mapping became full for the first time
    pub(super) fn filled_total(&self) -> u32 {
        self.mappings
            .iter()
            .fold(self.filled_removed, |sum, mapping| sum.saturating_add(u32::from(mapping.was_ever_full)))
    }

    pub(super) fn find(&self, source: Area<FIQ>, destination: Area<FIQ>) -> Option<&RayonLearnedMapping<FIQ, SMV2VPlasticFloat32Definition>> {
        self.mappings
            .iter()
            .find(|mapping| mapping.source == source && mapping.destination == destination)
    }

    pub(super) fn find_mut(
        &mut self,
        source: Area<FIQ>,
        destination: Area<FIQ>,
    ) -> Option<&mut RayonLearnedMapping<FIQ, SMV2VPlasticFloat32Definition>> {
        self.mappings
            .iter_mut()
            .find(|mapping| mapping.source == source && mapping.destination == destination)
    }

    pub(super) fn report_of(&self, source: Area<FIQ>, destination: Area<FIQ>) -> Option<LearnedMappingReport> {
        self.find(source, destination).map(RayonLearnedMapping::report)
    }

    /// Slots of memories that the mappings of an area noted as worth keeping, at either end. Per mapping, the notes of its source first and
    /// then those of its destination, each lowest slot first. A word of 64 slots at a time, combined over the pieces
    pub(super) fn for_each_long_term_note(&self, area: Area<FIQ>, mut on_slot: impl FnMut(u32)) {
        for mapping in &self.mappings {
            if mapping.source == area {
                let words = mapping.pieces.iter().map(|piece| piece.notes.long_term_source.len()).max().unwrap_or(0);
                for word in 0..words {
                    let noted = mapping
                        .pieces
                        .iter()
                        .fold(0u64, |noted, piece| noted | piece.notes.long_term_source.get(word).copied().unwrap_or(0));
                    bits_of(noted).for_each(|bit| on_slot(word as u32 * 64 + bit));
                }
            }
            if mapping.destination == area {
                let words = mapping
                    .pieces
                    .iter()
                    .map(|piece| piece.notes.long_term_destination.len())
                    .max()
                    .unwrap_or(0);
                for word in 0..words {
                    let noted = mapping.pieces.iter().fold(0u64, |noted, piece| {
                        noted | piece.notes.long_term_destination.get(word).copied().unwrap_or(0)
                    });
                    bits_of(noted).for_each(|bit| on_slot(word as u32 * 64 + bit));
                }
            }
        }
    }

    /// Calls with each source slot below `high_water` and its link count over all mappings leaving the area, lowest first.
    /// With `everything` all slots, else only those a piece noted.
    pub(super) fn for_each_count(&self, area: Area<FIQ>, high_water: usize, everything: bool, mut on_count: impl FnMut(u32, u32)) {
        // Over the mappings directly: this runs in every burst for every memory area, and a list of them would be a heap allocation
        let pieces = || {
            self.mappings
                .iter()
                .filter(|mapping| mapping.source == area)
                .flat_map(|mapping| mapping.pieces.iter())
        };
        let words = high_water.div_ceil(64);
        for word in 0..words {
            let noted = if everything {
                u64::MAX
            } else {
                pieces().fold(0u64, |noted, piece| noted | piece.notes.count_changed.get(word).copied().unwrap_or(0))
            };
            for bit in bits_of(noted) {
                let slot = word * 64 + bit as usize;
                if slot >= high_water {
                    break;
                }
                let sum = pieces()
                    .map(|piece| piece.sources.get(slot).map_or(0, |source| source.count().quant_to_u32_unchecked()))
                    .fold(0u32, u32::saturating_add);
                on_count(slot as u32, sum);
            }
        }
    }
}

/// The links of a learned mapping, as `RayonConnectome::learned_links` lists them
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LearnedLinkReport<W: QuantizedDecimalUnwrappedTrait> {
    pub source_slot: u32,
    /// Birth number of the memory in the source slot the links belong to
    pub source_birth: u32,
    pub destination: u32,
    /// Birth number of the destination memory. 0 if the destination is not a memory area
    pub destination_birth: u32,
    pub weight: W,
    pub trace: W,
}

//endregion

//region Rule 22a

/// Old core rule 22a: a link ending at an ordinary area counts as "both fired" once any neuron of that area fired in the window.
/// `this_neuron_fired_in_the_window` answers for the link's own neuron and is asked only by a rule that needs it.
fn ordinary_destination_counts_as_fired(
    any_neuron_of_the_area_fired_in_the_window: bool,
    _this_neuron_fired_in_the_window: impl FnOnce() -> bool,
) -> bool {
    any_neuron_of_the_area_fired_in_the_window
}

/// Whether recalled fires make a memory a candidate for a new link: old core rule, only if the window is longer than the area's temporal depth.
fn counts_recalled_fires(window: PlasticityWindow, temporal_depth: u16) -> bool {
    window.bursts() > temporal_depth
}

//endregion

//region Phases 5b, 5c and 5d

/// Everything a work item of the phases reads. Nothing in here is written while a phase runs, except the input slots, through `write_input`
struct LearnedReads<'a, FIQ: FeagiIndexQuantization> {
    table: &'a RayonTableCorticalCollection<FIQ>,
    flags: &'a QuantIndexedVector<EngineNeuronIndex<FIQ::NeuronIndexCountQuant>, PerNeuronUbiquitousFlags>,
    inputs: &'a QuantIndexedVector<EngineNeuronIndex<FIQ::NeuronIndexCountQuant>, NeuronInputSlots<FIQ>>,
    slots: &'a RayonDataNeuronInputSlotsCollection<FIQ>,
    firing: &'a RayonFiring<FIQ>,
    neurons: &'a RayonDataNeuronModelCollection<FIQ>,
    potentials: &'a RayonDataNeuronMembranePotentialsCollection<FIQ>,
    cortical: &'a RayonDataCorticalModelCollection<FIQ>,
    memory_areas: &'a RayonMemoryAreas<FIQ>,
    modulation: &'a RayonModulation,
    bursts_recorded: u32,
    current_burst: &'a BurstIndex,
}

/// How many neurons a layout has
fn layout_neurons<FIQ: FeagiIndexQuantization>(layout: &NeuronLayoutEnum<FIQ>) -> usize {
    match layout {
        NeuronLayoutEnum::Linear(layout) => layout.get_number_neurons_to_allocate_for().quant_to_usize(),
        NeuronLayoutEnum::Voxel(layout) => layout.get_number_neurons_to_allocate_for().quant_to_usize(),
    }
}

/// The quantization of a memory area. None if the area isn't one
fn memory_kind<FIQ: FeagiIndexQuantization>(table: &RayonTableCorticalElement<FIQ>) -> Option<NMFeagiLegacyMemoryQuantKind> {
    match table.neuron_model_quant_identifier {
        NMKind::FeagiLegacyMemory(kind) => Some(kind),
        _ => None,
    }
}

/// What phase 5b reads of a memory area, whatever its quantization
struct MemoryAreaNow {
    /// No slot from here on was ever used
    high_water: usize,
    temporal_depth: u16,
    clock: u32,
    is_learning_frozen: bool,
}

/// The neurons a learned mapping starts from or ends at. Which kind they are is settled once per mapping and phase
trait MappingEnd: Sync {
    /// The birth number of what is in this place now, or None if nothing is
    fn birth(&self, place: usize) -> Option<u32>;
}

/// The slots of a memory area
struct MemorySlots<'a, NM: RayonMemoryModel> {
    neurons: &'a [RayonDataNeuronModelElement<NM>],
    potentials: &'a [CorticalAreaNeuronPotential<NM::MembranePotentialQuant>],
}

impl<NM: RayonMemoryModel> MappingEnd for MemorySlots<'_, NM>
where
    RayonDataNeuronModelElement<NM>: Sync,
{
    fn birth(&self, place: usize) -> Option<u32> {
        let memory = &self.neurons[place].internal.memory;
        memory.is_in_use().then_some(memory.birth_number)
    }
}

/// The neurons of any other area: always there, and links to them have the birth number 0
struct OrdinaryNeurons;

impl MappingEnd for OrdinaryNeurons {
    fn birth(&self, _place: usize) -> Option<u32> {
        Some(0)
    }
}

/// Links or neurons a work item of phases 5c and 5d goes over, at the least. Below this, a work item for one more piece takes longer than the
/// piece. Like `MIN_SYNAPSES_PER_TASK` it is a guess that the benchmark `learned_links` checks (1,000 links in 16 nearly empty pieces)
const WORK_PER_TASK: usize = 4096;

/// How many pieces one work item takes, from the work they have to do all in all
fn pieces_per_item(work: usize, pieces: usize) -> usize {
    let tasks = work.div_ceil(WORK_PER_TASK).clamp(1, pieces.max(1));
    pieces.div_ceil(tasks).max(1)
}

fn bit_is_set(words: &[u64], neuron: usize) -> bool {
    words.get(neuron / 64).is_some_and(|word| word >> (neuron % 64) & 1 == 1)
}

fn sort_by_key(found: &mut [Candidate]) {
    if found.len() >= MIN_CANDIDATES_TO_SORT_IN_PARALLEL {
        found.par_sort_unstable_by_key(|candidate| candidate.key);
    } else {
        found.sort_unstable_by_key(|candidate| candidate.key);
    }
}

impl<FIQ: FeagiIndexQuantization> RayonConnectome<FIQ> {
    /// Runs one of the phases of learned links: borrows what they read, and gives the mappings, which they write
    fn with_learned_reads(
        &mut self,
        current_burst: &BurstIndex,
        run: impl FnOnce(&mut Vec<RayonLearnedMapping<FIQ, SMV2VPlasticFloat32Definition>>, &LearnedReads<'_, FIQ>),
    ) {
        let bursts_recorded = self.bursts_fired();
        let RayonConnectome {
            learned_mappings,
            table_cortical,
            phase_2_neuron_dynamics,
            phase_6_consolidator_dynamics,
            neuron_input_slots,
            firing,
            neuron_model_data,
            neuron_potentials,
            cortical_model_data,
            memory_areas,
            modulation,
            ..
        } = self;
        let reads = LearnedReads {
            table: &*table_cortical,
            flags: &phase_2_neuron_dynamics.neuron_flags,
            inputs: &phase_6_consolidator_dynamics.neuron_inputs,
            slots: &*neuron_input_slots,
            firing: &*firing,
            neurons: &*neuron_model_data,
            potentials: &*neuron_potentials,
            cortical: &*cortical_model_data,
            memory_areas: &*memory_areas,
            modulation: &*modulation,
            bursts_recorded,
            current_burst,
        };
        run(&mut learned_mappings.mappings, &reads);
    }

    /// Phase 5b: each learned mapping works out the burst step, who fired in the window and candidate memories, for 5c and 5d.
    /// Must run after the phase 5 synapses and before the modulators' level step, as it reads last burst's levels.
    pub(super) fn burst_phase_5b_learned_links(&mut self, current_burst: &BurstIndex) {
        // Brains without learned mappings stop here
        if self.learned_mappings.mappings.is_empty() {
            return;
        }
        self.with_learned_reads(current_burst, |mappings, reads| {
            mappings.par_iter_mut().for_each(|mapping| reads.prepare(mapping));
        });
    }

    /// Phase 5c: in every piece of every learned mapping, send through its links, learn, free the links that lost their destination, and count
    /// the links it lacks. Writes the pieces and their input slot in every neuron of their own destination neurons
    pub(super) fn burst_phase_5c_learned_links(&mut self, current_burst: &BurstIndex) {
        if self.learned_mappings.mappings.is_empty() {
            return;
        }
        self.with_learned_reads(current_burst, |mappings, reads| {
            mappings.par_iter_mut().for_each(|mapping| reads.run_pieces(mapping));
        });
    }

    /// Phase 5d: every learned mapping shares its free room out and its pieces make the links they were given. Does nothing if no mapping
    /// lacks a link
    pub(super) fn burst_phase_5d_learned_links(&mut self) {
        let mappings = &mut self.learned_mappings.mappings;
        if !mappings.iter().any(|mapping| mapping.lacks_links) {
            return;
        }
        mappings
            .par_iter_mut()
            .filter(|mapping| mapping.lacks_links)
            .for_each(|mapping| mapping.make_new_links());
    }
}

impl<FIQ: FeagiIndexQuantization> LearnedReads<'_, FIQ> {
    fn tables<SM: SMV2VPlasticDefinition>(
        &self,
        mapping: &RayonLearnedMapping<FIQ, SM>,
    ) -> Option<(&RayonTableCorticalElement<FIQ>, &RayonTableCorticalElement<FIQ>)> {
        Some((
            self.table.cortical_lookups.get(mapping.source)?,
            self.table.cortical_lookups.get(mapping.destination)?,
        ))
    }

    fn memory_slots<NM: RayonMemoryModel>(&self, table: &RayonTableCorticalElement<FIQ>) -> MemorySlots<'_, NM> {
        let start = table.model_neuron_quant_start.quant_to_usize();
        MemorySlots {
            neurons: &NM::neurons(self.neurons).store().as_slice()[start..],
            potentials: &NM::potentials(self.potentials).store().as_slice()[start..],
        }
    }

    /// None if the area is not a memory area
    fn memory_area_now(&self, table: &RayonTableCorticalElement<FIQ>) -> Option<MemoryAreaNow> {
        let kind = memory_kind(table)?;
        with_memory_model!(kind, NM => {
            let saved = NM::cortical_data(self.cortical);
            let element = saved.get(table.model_cortical_quant_start).expect("a memory area has its cortical data");
            Some(MemoryAreaNow {
                high_water: element.internal.counters.slots_high_water as usize,
                temporal_depth: element.properties.temporal_depth.get(),
                clock: element.internal.counters.clock,
                is_learning_frozen: is_learning_frozen::<FIQ, NM>(table, saved, &self.modulation.levels()),
            })
        })
    }

    fn fired_now(&self, table: &RayonTableCorticalElement<FIQ>, neuron: usize) -> bool {
        let index = EngineNeuronIndex::<FIQ::NeuronIndexCountQuant>::quant_from_usize_unchecked(table.engine_neuron_start.quant_to_usize() + neuron);
        self.flags.get(index).expect("every neuron has flags").scratch_is_firing()
    }

    fn train(&self, area: &Area<FIQ>, neuron: usize) -> SpikeTrain<'_> {
        self.firing.spike_train(area, neuron)
    }

    /// Calls `change` with the input slot of this mapping in a neuron of its destination
    fn write_input<DQ: RayonInputSlotQuant>(
        &self,
        destination: &RayonTableCorticalElement<FIQ>,
        place: usize,
        neuron: usize,
        change: impl FnOnce(&mut CorticalAreaNeuronPotential<DQ>),
    ) {
        let engine =
            EngineNeuronIndex::<FIQ::NeuronIndexCountQuant>::quant_from_usize_unchecked(destination.engine_neuron_start.quant_to_usize() + neuron);
        let inputs = self.inputs.get(engine).expect("every neuron has input slots");
        let slot = crate::burst_cpu::shared_structs::NeuronInputSlotIndex::<FIQ::SynapseIndexCountQuant>::quant_from_usize_unchecked(
            inputs.start.quant_to_usize() + place,
        );
        // SAFETY: slot `place` of every neuron of the destination belongs to this mapping alone: the layout (`learned_slots.rs`) gives each
        // learned mapping a slot of its own ahead of the slots of the synapses, and no synapse, other mapping or other task writes it. A
        // neuron belongs to one piece of the mapping (`PieceMap::piece_of`), and a piece only writes the neurons it owns and holds links to
        // (checked in `PieceRun::step`), so two work items never write the same slot, and phases 5 and 6, which write and read the other slots,
        // don't run now
        change(unsafe { DQ::input_slots(self.slots).get_mut_par(slot) });
    }

    /// Who fired in the window among the first `scope` neurons of an area, a bit each. In a memory area only the slots in use count. True if
    /// anyone did. Words of 64 neurons are worked out in parallel, and the answer is one reduce over them
    fn window_words(&self, area: Area<FIQ>, neurons: &impl MappingEnd, scope: usize, window: PlasticityWindow, words: &mut Vec<u64>) -> bool {
        words.resize(scope.div_ceil(64), 0);
        words
            .par_iter_mut()
            .enumerate()
            .with_min_len(MIN_WORDS_PER_TASK)
            .map(|(place, word)| {
                let mut bits = 0u64;
                for neuron in place * 64..(place * 64 + 64).min(scope) {
                    if neurons.birth(neuron).is_some() && saw_fire(window, self.train(&area, neuron)) {
                        bits |= 1 << (neuron % 64);
                    }
                }
                *word = bits;
                bits != 0
            })
            .reduce(|| false, |one, other| one || other)
    }

    /// The memories of a memory area whose fire counts, from the words of who fired in the window: the memories in use, sorted by birth number
    fn candidates_from_words(slots: &impl MappingEnd, words: &[u64], found: &mut Vec<Candidate>) {
        found.clear();
        for (place, word) in words.iter().enumerate() {
            for bit in bits_of(*word) {
                let slot = place as u32 * 64 + bit;
                if let Some(birth) = slots.birth(slot as usize) {
                    found.push(Candidate { key: birth, slot, birth });
                }
            }
        }
        sort_by_key(found);
    }

    /// The memories of a memory area that a pattern made fire in the window, from the ring the area keeps, sorted by birth number and still
    /// the same memory. A fire that a probe suppressed is not in the spike train and does not count
    fn ring_candidates(&self, area: Area<FIQ>, slots: &impl MappingEnd, clock: u32, window: PlasticityWindow, found: &mut Vec<Candidate>) {
        found.clear();
        let Some(memory) = self.memory_areas.find(area) else {
            return;
        };
        let ring = &memory.pattern_fires;
        // The ring is one longer than the longest window, so every age of the window has its own place
        for age in 0..usize::from(window.bursts()).min(ring.len().saturating_sub(1)) {
            let wanted = clock.wrapping_sub(age as u32);
            let entry = ring[wanted as usize % ring.len()];
            if !entry.is_at(wanted) {
                continue;
            }
            if slots.birth(entry.slot as usize) == Some(entry.birth) && self.train(&area, entry.slot as usize).fired_ago(age as u32) {
                found.push(Candidate {
                    key: entry.birth,
                    slot: entry.slot,
                    birth: entry.birth,
                });
            }
        }
        sort_by_key(found);
        found.dedup_by_key(|candidate| candidate.key);
    }

    /// Phase 5b for one mapping
    fn prepare<SM: SMV2VPlasticCPUDefinition>(&self, mapping: &mut RayonLearnedMapping<FIQ, SM>) {
        mapping.burst = None;
        mapping.lacks_links = false;
        let Some((source, destination)) = self.tables(mapping) else {
            return;
        };
        let levels = self.modulation.levels();
        let (source_area, destination_area) = (mapping.source, mapping.destination);
        let Some(source_now) = self.memory_area_now(source) else {
            return;
        };
        let destination_now = self.memory_area_now(destination);
        let destination_is_memory = destination_now.is_some();

        //region The step of this burst. Learning stops at a frozen memory area at either end
        let is_frozen = source_now.is_learning_frozen || destination_now.as_ref().is_some_and(|now| now.is_learning_frozen);
        let learning = AxonBundleLearningInputs {
            modulation: levels.mapping(mapping.modulation),
            bursts_recorded: self.bursts_recorded,
        };
        let mut internal = mapping.internal;
        internal.is_frozen |= is_frozen;
        <PlasticDynamics<FIQ> as SynapseCPUParallelDynamics<FIQ, SM>>::process_model_axon_bundle_dynamics(
            self.current_burst,
            &mapping.properties,
            &mut internal,
            &mut (),
            &mut mapping.engine_state,
        );
        <PlasticDynamics<FIQ> as LearningSynapseCPUParallelDynamics<FIQ, SM>>::prepare_model_learning(
            &learning,
            &mapping.properties,
            &internal,
            &mut (),
            &mut mapping.engine_state,
        );
        let has_step = mapping.engine_state.learning != BurstLearning::Rests;
        let window = mapping.properties.rule.window;
        let step_up = mapping.engine_state.step_up;
        // Waiting for reward: the mode asks for it, or a reward modulator is listed
        let needs_reward = mapping.properties.mode == PlasticityMode::RewardGated || learning.modulation.reward().is_some();
        let signal = learning
            .modulation
            .learning_signal(mapping.properties.mode == PlasticityMode::RewardGated);
        let transmission = self.modulation.transmission(mapping.modulation);
        //endregion

        let source_high = source_now.high_water.min(mapping.source_slots);
        let destination_neurons = layout_neurons(&destination.neuron_layout_enum);
        let destination_high = destination_now
            .as_ref()
            .map_or(destination_neurons, |now| now.high_water.min(destination_neurons));
        // New links. Only while the mapping learns, a new link would not start at 0, and a mapping that waits for reward has some
        let makes_links = has_step && step_up > SM::Weight::QUANT_ZERO && signal > 0.0;
        let destination_from_words = destination_now
            .as_ref()
            .is_none_or(|now| counts_recalled_fires(window, now.temporal_depth));

        let candidates = &mut mapping.scratch_candidates;
        // Rule 22a, once for the whole mapping: did any neuron of an ordinary destination fire in the window. Its words are also the
        // destination candidates. A memory destination needs them only for new links, and only if its recalled fires count
        let mut area_fired_in_window = false;
        candidates.destination_words.clear();
        candidates.destination_ring.clear();
        candidates.source.clear();
        match destination_now.zip(memory_kind(destination)) {
            None if has_step => {
                let words = &mut candidates.destination_words;
                area_fired_in_window = self.window_words(destination_area, &OrdinaryNeurons, destination_high, window, words);
            }
            Some((now, kind)) if makes_links => with_memory_model!(kind, NM => {
                let slots = self.memory_slots::<NM>(destination);
                if destination_from_words {
                    self.window_words(destination_area, &slots, destination_high, window, &mut candidates.destination_words);
                } else {
                    self.ring_candidates(destination_area, &slots, now.clock, window, &mut candidates.destination_ring);
                }
            }),
            _ => {}
        }
        if let Some(kind) = memory_kind(source).filter(|_| makes_links) {
            with_memory_model!(kind, NM => {
                let slots = self.memory_slots::<NM>(source);
                if counts_recalled_fires(window, source_now.temporal_depth) {
                    self.window_words(source_area, &slots, source_high, window, &mut candidates.source_words);
                    Self::candidates_from_words(&slots, &candidates.source_words, &mut candidates.source);
                } else {
                    self.ring_candidates(source_area, &slots, source_now.clock, window, &mut candidates.source);
                }
            });
        }
        mapping.burst = Some(LearnedBurst {
            internal,
            window,
            step_up,
            needs_reward,
            transmission,
            area_fired_in_window,
            destination_is_memory,
            makes_links,
            destination_from_words,
            source_high,
            destination_high,
        });
    }

    /// Phase 5c for one mapping: its pieces in parallel
    fn run_pieces<SM: SMV2VPlasticCPUDefinition>(&self, mapping: &mut RayonLearnedMapping<FIQ, SM>) {
        let (Some(burst), Some((source, destination))) = (mapping.burst, self.tables(mapping)) else {
            return;
        };
        let Some(kind) = memory_kind(source) else {
            return;
        };
        with_memory_model!(kind, Src => self.run_pieces_from(mapping, source, destination, burst, &self.memory_slots::<Src>(source)));
        mapping.lacks_links = mapping
            .pieces
            .iter()
            .any(|piece| piece.scratch.missing.last().is_some_and(|missing| *missing > 0));
    }

    /// Settles what the mapping ends at
    fn run_pieces_from<SM: SMV2VPlasticCPUDefinition, Src: RayonMemoryModel>(
        &self,
        mapping: &mut RayonLearnedMapping<FIQ, SM>,
        source: &RayonTableCorticalElement<FIQ>,
        destination: &RayonTableCorticalElement<FIQ>,
        burst: LearnedBurst<SM::Weight>,
        from: &MemorySlots<'_, Src>,
    ) where
        RayonDataNeuronModelElement<Src>: Sync,
    {
        if let Some(kind) = memory_kind(destination) {
            return with_memory_model!(kind, NM => {
                let to = self.memory_slots::<NM>(destination);
                self.run_pieces_into::<SM, Src, _, <NM as MembranePotentialQuantization>::MembranePotentialQuant>(
                    mapping, source, destination, burst, from, &to,
                )
            });
        }
        with_neuron_model!(
            destination.neuron_model_quant_identifier,
            NM => self.run_pieces_into::<SM, Src, _, <NM as MembranePotentialQuantization>::MembranePotentialQuant>(
                mapping, source, destination, burst, from, &OrdinaryNeurons,
            ),
            _ => panic!("Unsupported QuantKind")
        );
    }

    fn run_pieces_into<SM: SMV2VPlasticCPUDefinition, Src: RayonMemoryModel, Dst: MappingEnd, DQ: RayonInputSlotQuant>(
        &self,
        mapping: &mut RayonLearnedMapping<FIQ, SM>,
        source: &RayonTableCorticalElement<FIQ>,
        destination: &RayonTableCorticalElement<FIQ>,
        burst: LearnedBurst<SM::Weight>,
        from: &MemorySlots<'_, Src>,
        to: &Dst,
    ) where
        RayonDataNeuronModelElement<Src>: Sync,
    {
        let RayonLearnedMapping {
            source: source_area,
            destination: destination_area,
            place,
            properties,
            engine_state,
            map,
            pieces,
            scratch_candidates,
            ..
        } = mapping;
        let run: PieceRun<'_, FIQ, SM, Src, Dst> = PieceRun {
            reads: self,
            source,
            destination,
            from,
            to,
            source_area: *source_area,
            destination_area: *destination_area,
            place: *place,
            properties: &*properties,
            state: &*engine_state,
            map: *map,
            burst,
            candidates: &*scratch_candidates,
        };
        // Pieces that hold little go together in one work item. This changes the scheduling only, never a result: the pieces and what each does
        // stay as they are. The work is what the pieces hold and the neurons they clear. One item goes over about `WORK_PER_TASK` links or
        // neurons at the least, so it is never a large loop, and a full piece gets an item of its own
        let work = pieces.iter().map(|piece| piece.links_in_use as usize).sum::<usize>() + burst.destination_high + run.candidates.source.len();
        let per_item = pieces_per_item(work, pieces.len());
        // Which signal it is goes into the code of the loop. Links learn as associative synapses
        match run.state.learning {
            BurstLearning::Rests => run.step_pieces::<DQ, TracesOnly, false>(pieces, per_item),
            BurstLearning::TracesOnly => run.step_pieces::<DQ, TracesOnly, true>(pieces, per_item),
            BurstLearning::Reward => run.step_pieces::<DQ, Rewarded, true>(pieces, per_item),
            BurstLearning::Punishment => run.step_pieces::<DQ, Punished, true>(pieces, per_item),
        }
    }
}

/// What the pieces of a mapping share in phase 5c, and read only
struct PieceRun<'a, FIQ: FeagiIndexQuantization, SM: SMV2VPlasticCPUDefinition, Src: RayonMemoryModel, Dst: MappingEnd> {
    reads: &'a LearnedReads<'a, FIQ>,
    source: &'a RayonTableCorticalElement<FIQ>,
    destination: &'a RayonTableCorticalElement<FIQ>,
    from: &'a MemorySlots<'a, Src>,
    to: &'a Dst,
    source_area: Area<FIQ>,
    destination_area: Area<FIQ>,
    place: usize,
    properties: &'a SMV2VPlasticDataAxonBundleProperties,
    state: &'a PlasticBundleState<SM::Weight>,
    map: PieceMap,
    burst: LearnedBurst<SM::Weight>,
    candidates: &'a LearnedScratch,
}

impl<FIQ: FeagiIndexQuantization, SM: SMV2VPlasticCPUDefinition, Src: RayonMemoryModel, Dst: MappingEnd> PieceRun<'_, FIQ, SM, Src, Dst>
where
    RayonDataNeuronModelElement<Src>: Sync,
{
    fn step_pieces<DQ: RayonInputSlotQuant, S: BurstSignal, const LEARNS: bool>(&self, pieces: &mut [Piece<FIQ, SM>], per_item: usize) {
        pieces
            .par_iter_mut()
            .enumerate()
            .with_min_len(per_item)
            .for_each(|(index, piece)| self.step::<DQ, S, LEARNS>(index, piece));
    }

    /// Phase 5c for one piece: for each source that has links in it, free, send and learn, in this order for each link. Then the count of the
    /// links it lacks. It writes its own piece and the input slots of its own neurons. Without `LEARNS` the links only send
    fn step<DQ: RayonInputSlotQuant, S: BurstSignal, const LEARNS: bool>(&self, index: usize, piece: &mut Piece<FIQ, SM>) {
        let (reads, burst) = (self.reads, &self.burst);
        let window = burst.window;
        piece.scratch.missing.clear();
        piece.scratch.destination.clear();
        piece.give_below = 0;
        piece.give_at = 0;
        {
            let LearnedPiece {
                links,
                first_free,
                sources,
                has_links,
                links_in_use,
                notes,
                ..
            } = piece;
            clear_bits(&mut notes.long_term_source, burst.source_high);
            clear_bits(&mut notes.count_changed, burst.source_high);
            clear_bits(&mut notes.long_term_destination, burst.destination_high);

            // Written in every burst, also with 0: what a neuron got in the burst before must not stay
            self.map.for_each_own_block(index, burst.destination_high, |block| {
                for neuron in block {
                    reads.write_input::<DQ>(self.destination, self.place, neuron, |slot| {
                        *slot = CorticalAreaNeuronPotential::QUANT_ZERO
                    });
                }
            });

            // The sources that have links here, lowest slot first, as the sum in a neuron is added up in this order
            'words: for place in 0..has_links.len().min(burst.source_high.div_ceil(64)) {
                for bit in bits_of(has_links[place]) {
                    let slot32 = place as u32 * 64 + bit;
                    let slot = slot32 as usize;
                    if slot >= burst.source_high {
                        break 'words;
                    }
                    let mut store = LearnedLinkStore::new(links, first_free, sources);
                    let Some(entry) = store.source(slot32).copied() else { continue };
                    // A slot that holds another memory now, or none, lost all its links
                    if self.from.birth(slot) != Some(entry.birth()) {
                        *links_in_use -= entry.count().quant_to_u32_unchecked();
                        store.free_all(slot32);
                        has_links[place] &= !(1 << bit);
                        set_bit(&mut notes.count_changed, slot32);
                        continue;
                    }

                    let is_firing = reads.fired_now(self.source, slot);
                    let source_fired_in_window = LEARNS && saw_fire(window, reads.train(&self.source_area, slot));
                    let source_potential = is_firing.then(|| &self.from.potentials[slot]);
                    store.visit(slot32, |link| {
                        let destination = link.destination.quant_to_usize();
                        debug_assert_eq!(
                            self.map.piece_of(destination),
                            index,
                            "a piece holds links to its own neurons only"
                        );
                        // The destination memory is gone: freed before anything is sent to it
                        if self.to.birth(destination) != Some(link.destination_birth) {
                            *links_in_use -= 1;
                            set_bit(&mut notes.count_changed, slot32);
                            return LearnedLinkVisit::Free;
                        }
                        // Send with the weight from before this burst
                        if let Some(source_potential) = source_potential.filter(|_| !burst.transmission.is_closed()) {
                            let mut passed = CorticalAreaNeuronPotential::<DQ>::QUANT_ZERO;
                            <PlasticDynamics<FIQ> as SynapseCPUParallelDynamics<FIQ, SM>>::process_model_synapse_dynamics(
                                source_potential,
                                &mut passed,
                                reads.current_burst,
                                &AxonBundleLocalSynapseIndex::quant_from_usize_unchecked(0),
                                self.properties,
                                &burst.internal,
                                &(),
                                self.state,
                                &mut link.learning,
                                &mut (),
                                &(),
                            );
                            if let ModulatedStrength::Scaled(_) = burst.transmission {
                                scale_output(&mut passed, burst.transmission);
                            }
                            reads.write_input::<DQ>(self.destination, self.place, destination, |slot| *slot += passed);
                        }
                        // Then learn
                        if LEARNS {
                            let destination_fired_in_window = if burst.destination_is_memory {
                                saw_fire(window, reads.train(&self.destination_area, destination))
                            } else {
                                ordinary_destination_counts_as_fired(burst.area_fired_in_window, || {
                                    saw_fire(window, reads.train(&self.destination_area, destination))
                                })
                            };
                            let result = learn_synapse::<SM, AssociativePairs, S>(
                                self.state,
                                &mut link.learning,
                                FiredInWindow::new(source_fired_in_window, destination_fired_in_window),
                            );
                            if result.was_strengthened && burst.needs_reward {
                                set_bit(&mut notes.long_term_source, slot32);
                                if burst.destination_is_memory {
                                    set_bit(&mut notes.long_term_destination, destination as u32);
                                }
                            }
                        }
                        LearnedLinkVisit::Keep
                    });
                    if store.source(slot32).is_some_and(|entry| entry.count().is_zero()) {
                        has_links[place] &= !(1 << bit);
                    }
                }
            }
        }

        // What the piece lacks. Under the same conditions as for making links: nothing if there is nobody to link
        if !burst.makes_links || self.candidates.source.is_empty() {
            return;
        }
        let by_birth = burst.destination_is_memory;
        if burst.destination_from_words {
            let found = &mut piece.scratch.destination;
            self.map.for_each_own_block(index, burst.destination_high, |block| {
                for neuron in block {
                    if !bit_is_set(&self.candidates.destination_words, neuron) {
                        continue;
                    }
                    if let Some(birth) = self.to.birth(neuron) {
                        let key = if by_birth { birth } else { neuron as u32 };
                        found.push(Candidate {
                            key,
                            slot: neuron as u32,
                            birth,
                        });
                    }
                }
            });
            if by_birth {
                sort_by_key(&mut piece.scratch.destination);
            }
        } else {
            let own = self
                .candidates
                .destination_ring
                .iter()
                .filter(|candidate| self.map.piece_of(candidate.slot as usize) == index);
            piece.scratch.destination.extend(own);
        }
        if piece.scratch.destination.is_empty() {
            return;
        }
        let mut running = 0u64;
        for candidate in &self.candidates.source {
            running += piece.count_missing(candidate.slot, by_birth);
            piece.scratch.missing.push(running);
        }
    }
}

impl<FIQ: FeagiIndexQuantization, SM: SMV2VPlasticDefinition> RayonLearnedMapping<FIQ, SM> {
    /// Phase 5d for one mapping: room is the limit minus links in use. If short, source candidates are served oldest first, then pieces in order.
    fn make_new_links(&mut self) {
        let Some(burst) = self.burst else {
            return;
        };
        let candidates = self.scratch_candidates.source.len();
        let in_use: u64 = self.pieces.iter().map(|piece| u64::from(piece.links_in_use)).sum();
        let room = u64::from(self.most_links).saturating_sub(in_use);
        let total: u64 = self.pieces.iter().map(|piece| piece.scratch.missing.last().copied().unwrap_or(0)).sum();
        let running = |piece: &Piece<FIQ, SM>, at: usize| piece.scratch.missing.get(at).copied().unwrap_or(0);
        if total <= room {
            for piece in &mut self.pieces {
                piece.give_below = candidates;
                piece.give_at = 0;
            }
        } else {
            self.links_refused = self.links_refused.saturating_add(u32::try_from(total - room).unwrap_or(u32::MAX));
            self.was_ever_full = true;
            let sum_at = |pieces: &[Piece<FIQ, SM>], at: usize| -> u64 { pieces.iter().map(|piece| running(piece, at)).sum() };
            // The first candidate that the room does not reach to the end of. The total is above the room, so there is one
            let (mut low, mut high) = (0, candidates - 1);
            while low < high {
                let middle = (low + high) / 2;
                if sum_at(&self.pieces, middle) > room {
                    high = middle;
                } else {
                    low = middle + 1;
                }
            }
            let before = if low == 0 { 0 } else { sum_at(&self.pieces, low - 1) };
            let mut remaining = room - before;
            for piece in &mut self.pieces {
                let own = running(piece, low) - if low == 0 { 0 } else { running(piece, low - 1) };
                let given = own.min(remaining);
                remaining -= given;
                piece.give_below = low;
                piece.give_at = given;
            }
        }
        let share = (self.most_links as usize).div_ceil(self.pieces.len());
        let most_links = self.most_links as usize;
        let RayonLearnedMapping {
            pieces, scratch_candidates, ..
        } = self;
        let sources = scratch_candidates.source.as_slice();
        // As in phase 5c, pieces that were given little go together in one work item: scheduling only
        let work: usize = pieces.iter().map(|piece| piece.granted() as usize).sum();
        let per_item = pieces_per_item(work, pieces.len());
        pieces
            .par_iter_mut()
            .with_min_len(per_item)
            .for_each(|piece| piece.make_links(sources, &burst, share, most_links));
    }
}

impl<N: QuantizedUnsignedIntegerTrait, S: QuantizedUnsignedIntegerTrait, W: QuantizedDecimalUnwrappedTrait> LearnedPiece<N, S, W> {
    /// How many links phase 5d gave this piece. A piece without destination candidates has counted nothing and was given nothing
    fn granted(&self) -> u64 {
        (if self.give_below == 0 {
            0
        } else {
            self.scratch.missing.get(self.give_below - 1).copied().unwrap_or(0)
        }) + self.give_at
    }

    /// Makes the links phase 5d gave this piece: all those of the source candidates before `give_below`, and `give_at` of those of the one at
    /// it, each source's new links in the order of the destination candidates
    fn make_links(&mut self, sources: &[Candidate], burst: &LearnedBurst<W>, share: usize, most_links: usize) {
        if self.give_below == 0 && self.give_at == 0 {
            return;
        }
        let granted = self.granted();
        if granted == 0 {
            return;
        }
        self.grow_for(self.links_in_use as usize + granted as usize, share, most_links);
        let by_birth = burst.destination_is_memory;
        let mut made_in_all = 0u64;
        for (place, candidate) in sources.iter().enumerate().take(self.give_below + 1) {
            let limit = if place < self.give_below { u64::MAX } else { self.give_at };
            if limit == 0 {
                break;
            }
            // Marks the destinations the source reaches already
            self.count_missing(candidate.slot, by_birth);
            let Self {
                links,
                first_free,
                sources: lists,
                has_links,
                links_in_use,
                notes,
                scratch,
                ..
            } = self;
            let mut made = 0u64;
            for (target, was_reached) in scratch.destination.iter().zip(scratch.reached.iter()) {
                if made >= limit {
                    break;
                }
                if *was_reached {
                    continue;
                }
                if lists.len() <= candidate.slot as usize {
                    lists.resize(candidate.slot as usize + 1, LearnedLinkSource::<S>::EMPTY);
                }
                let mut store = LearnedLinkStore::new(links, first_free, lists);
                if store.source(candidate.slot).is_some_and(|entry| entry.count().is_zero()) {
                    store.set_birth(candidate.slot, candidate.birth);
                }
                let link = LearnedLink::new(N::from_quantization_unchecked(target.slot), target.birth, SynapseLearning::new(burst.step_up));
                let added = store.add(candidate.slot, link);
                debug_assert!(added.is_ok(), "the pool was made long enough");
                if added.is_err() {
                    break;
                }
                if let Some(word) = has_links.get_mut(candidate.slot as usize / 64) {
                    *word |= 1 << (candidate.slot % 64);
                }
                *links_in_use += 1;
                set_bit(&mut notes.count_changed, candidate.slot);
                if burst.needs_reward {
                    set_bit(&mut notes.long_term_source, candidate.slot);
                    if burst.destination_is_memory {
                        set_bit(&mut notes.long_term_destination, target.slot);
                    }
                }
                made += 1;
            }
            made_in_all += made;
        }
        debug_assert_eq!(made_in_all, granted, "a piece makes the links it was given");
    }
}

//endregion

//region For checks

impl<FIQ: FeagiIndexQuantization> RayonConnectome<FIQ> {
    /// For checks: the links of the learned mapping between two areas, by source slot and then piece by piece, each in the order they were
    /// made. None if there is no such mapping
    pub fn learned_links(
        &mut self,
        source: Area<FIQ>,
        destination: Area<FIQ>,
    ) -> Option<Vec<LearnedLinkReport<<SMV2VPlasticFloat32Definition as SMV2VPlasticDefinition>::Weight>>> {
        let mapping = self
            .learned_mappings
            .mappings
            .iter_mut()
            .find(|mapping| mapping.source == source && mapping.destination == destination)?;
        let mut report = Vec::new();
        for slot in 0..mapping.source_slots as u32 {
            for piece in &mut mapping.pieces {
                let LearnedPiece {
                    links, first_free, sources, ..
                } = piece;
                let mut store = LearnedLinkStore::new(links, first_free, sources);
                let birth = store.source(slot).map_or(0, |source| source.birth());
                store.visit(slot, |link| {
                    report.push(LearnedLinkReport {
                        source_slot: slot,
                        source_birth: birth,
                        destination: link.destination.quant_to_u32_unchecked(),
                        destination_birth: link.destination_birth,
                        weight: link.learning.weight,
                        trace: link.learning.trace,
                    });
                    LearnedLinkVisit::Keep
                });
            }
        }
        Some(report)
    }
}

//endregion

impl<FIQ: FeagiIndexQuantization> RayonDataNeuronInputSlotsCollection<FIQ> {
    /// Sets slots of a membrane potential quantization to 0
    pub(super) fn zero_slots(&mut self, level: crate::basis::quantization::quantizable::DecimalQuantizationLevel, slots: core::ops::Range<usize>) {
        use crate::basis::quantization::quantizable::DecimalQuantizationLevel;
        fn zero<Q: RayonInputSlotQuant, FIQ: FeagiIndexQuantization>(
            vector: &mut QuantIndexedVector<crate::burst_cpu::shared_structs::NeuronInputSlotIndex<FIQ::SynapseIndexCountQuant>, CorticalAreaNeuronPotential<Q>>,
            slots: core::ops::Range<usize>,
        ) {
            for slot in slots {
                if let Some(value) = vector.get_mut(crate::burst_cpu::shared_structs::NeuronInputSlotIndex::quant_from_usize_unchecked(slot)) {
                    *value = CorticalAreaNeuronPotential::QUANT_ZERO;
                }
            }
        }
        match level {
            DecimalQuantizationLevel::F16 => zero::<_, FIQ>(&mut self.float_16, slots),
            DecimalQuantizationLevel::BF16 => zero::<_, FIQ>(&mut self.bfloat_16, slots),
            DecimalQuantizationLevel::F32 => zero::<_, FIQ>(&mut self.float_32, slots),
            DecimalQuantizationLevel::F64 => zero::<_, FIQ>(&mut self.float_64, slots),
            DecimalQuantizationLevel::StorageF8 => {}
        }
    }
}
