//! Pieces of a learned mapping (`17-memory-design.md` 27): no work item of phases 5b to 5d runs a large loop.
//!
//! A mapping is cut by destination neuron. A piece owns its links and their free list, its lists by source slot, a bit for each source that has
//! links in it, its count of links, its notes and what it needs to count new links. A destination neuron `d` belongs to piece
//! `(d / block) % pieces`, so its input slot has one writer, and a piece holds links to its own neurons only. Nothing is shared between pieces.
//! How many pieces a mapping has depends on its areas and its limit alone, never on threads or on what is learned.

use crate::parallel_burst_engines::rayon_engine::learned_links::LearnedNotes;
use connectome_basis::modulation::ModulatedStrength;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::neuron_model_dynamics::memory_fire_hashing::learned_links::{LearnedLinkSource, LearnedLinkStore};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::learned_link::LearnedLink;
use connectome_basis::synapse_models::plasticity::PlasticityWindow;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticDataAxonBundleInternal;

/// The links a piece is meant to hold, at the most, before another piece is made
const LINKS_PER_PIECE: u64 = 65_536;
/// The most pieces a mapping has
pub(super) const MOST_PIECES: usize = 64;
/// The largest run of neighbouring neurons that belong to one piece. It keeps two pieces off the same cache line
const LARGEST_BLOCK: usize = 16;
/// Links a pool gets when its first link is made, at the least
const FIRST_POOL_LINKS: usize = 64;

/// The number of pieces of a mapping, and the block size, from the slots of its source, the neurons of its destination and its limit of links.
/// The links are as many as the pairs allow or the limit, and never fewer than one per destination neuron. A neuron belongs to one piece, so there
/// are no more pieces than neurons
pub(super) fn pieces_for(source_slots: usize, destination_neurons: usize, most_links: u32) -> PieceMap {
    let pairs = (source_slots as u64).saturating_mul(destination_neurons as u64);
    let links = pairs.min(u64::from(most_links)).max(destination_neurons as u64);
    let wanted = links.div_ceil(LINKS_PER_PIECE).clamp(1, MOST_PIECES as u64) as usize;
    let pieces = wanted.min(destination_neurons).max(1);
    PieceMap {
        pieces,
        block: (destination_neurons / pieces).clamp(1, LARGEST_BLOCK),
    }
}

/// Which piece a destination neuron belongs to
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PieceMap {
    pub(super) pieces: usize,
    pub(super) block: usize,
}

impl PieceMap {
    pub(super) fn piece_of(&self, neuron: usize) -> usize {
        neuron / self.block % self.pieces
    }

    /// The runs of neurons of a piece among the first `neurons`, lowest first. Two plain loops, as the burst runs this for every piece
    pub(super) fn for_each_own_block(&self, piece: usize, neurons: usize, mut on_block: impl FnMut(core::ops::Range<usize>)) {
        let mut first = piece * self.block;
        while first < neurons {
            on_block(first..(first + self.block).min(neurons));
            first += self.pieces * self.block;
        }
    }

    /// The neurons of a piece among the first `neurons`, lowest first. For checks
    #[cfg(test)]
    pub(super) fn own_neurons(&self, piece: usize, neurons: usize) -> impl Iterator<Item = usize> {
        let block = self.block;
        (piece * block..neurons)
            .step_by(self.pieces * block)
            .flat_map(move |first| first..(first + block).min(neurons))
    }
}

/// A memory that may get a new link: its place and birth number, and the key it is sorted and found by
#[derive(Debug, Clone, Copy)]
pub(super) struct Candidate {
    pub(super) key: u32,
    pub(super) slot: u32,
    pub(super) birth: u32,
}

/// What the step of a burst decided for a mapping. Phase 5b works it out and phases 5c and 5d read it
#[derive(Clone, Copy)]
pub(super) struct LearnedBurst {
    pub(super) internal: SMV2VPlasticDataAxonBundleInternal,
    pub(super) window: PlasticityWindow,
    pub(super) step_up: f32,
    pub(super) needs_reward: bool,
    pub(super) transmission: ModulatedStrength,
    /// Rule 22a: any neuron of an ordinary destination fired in the window. Always false for a memory destination
    pub(super) area_fired_in_window: bool,
    pub(super) destination_is_memory: bool,
    /// The mapping learns, a new link would not start at 0, and a mapping that waits for reward has some
    pub(super) makes_links: bool,
    /// The destination candidates come from who fired in the window (an ordinary destination, or a memory area whose recalled fires count),
    /// and else from the ring of pattern fires
    pub(super) destination_from_words: bool,
    pub(super) source_high: usize,
    pub(super) destination_high: usize,
}

/// What a piece keeps to count and make new links, emptied before each use and only ever grown
#[derive(Debug, Default, Clone)]
pub(super) struct PieceScratch {
    /// Its own neurons that may get a new link, sorted by key
    pub(super) destination: Vec<Candidate>,
    pub(super) reached: Vec<bool>,
    /// Per source candidate: the links this piece lacks up to and including it
    pub(super) missing: Vec<u64>,
}

/// One piece of a learned mapping
#[derive(Debug, Clone)]
pub(super) struct LearnedPiece<N: QuantizedUnsignedIntegerTrait, S: QuantizedUnsignedIntegerTrait> {
    pub(super) links: Vec<LearnedLink<N, S, f32>>,
    pub(super) first_free: S,
    /// One per source slot up to the highest that has had a link here. Grown when a link is made
    pub(super) sources: Vec<LearnedLinkSource<S>>,
    /// A bit per source slot: it has links in this piece
    pub(super) has_links: Vec<u64>,
    pub(super) links_in_use: u32,
    pub(super) notes: LearnedNotes,
    pub(super) scratch: PieceScratch,
    /// What phase 5d gave the piece: all links of the source candidates before `give_below`, and `give_at` of those of the one at it
    pub(super) give_below: usize,
    pub(super) give_at: u64,
}

impl<N: QuantizedUnsignedIntegerTrait, S: QuantizedUnsignedIntegerTrait> LearnedPiece<N, S> {
    pub(super) fn new(source_slots: usize, destination_slots: usize) -> Self {
        Self {
            links: Vec::new(),
            first_free: LearnedLink::<N, S, f32>::NO_NEXT,
            sources: Vec::new(),
            has_links: vec![0; source_slots.div_ceil(64)],
            links_in_use: 0,
            notes: LearnedNotes::new(source_slots, destination_slots),
            scratch: PieceScratch::default(),
            give_below: 0,
            give_at: 0,
        }
    }

    /// Takes every link and what was noted. Keeps the room it has
    pub(super) fn empty(&mut self, source_slots: usize, destination_slots: usize) {
        self.sources.clear();
        self.has_links.clear();
        self.has_links.resize(source_slots.div_ceil(64), 0);
        self.first_free = LearnedLink::<N, S, f32>::NO_NEXT;
        LearnedLinkStore::new(&mut self.links, &mut self.first_free, &mut self.sources).link_new_links(0);
        self.links_in_use = 0;
        self.notes = LearnedNotes::new(source_slots, destination_slots);
        self.give_below = 0;
        self.give_at = 0;
    }

    /// What the piece holds in bytes
    pub(super) fn bytes_held(&self) -> usize {
        core::mem::size_of::<Self>()
            + self.links.len() * core::mem::size_of::<LearnedLink<N, S, f32>>()
            + self.sources.len() * core::mem::size_of::<LearnedLinkSource<S>>()
            + self.has_links.len() * core::mem::size_of::<u64>()
            + self.notes.bytes_held()
    }

    /// What a piece always takes: its record, its bits and its notes. Lists by source and links grow with what is learned
    pub(super) fn bytes_always(source_slots: usize, destination_slots: usize) -> usize {
        core::mem::size_of::<Self>()
            + source_slots.div_ceil(64) * core::mem::size_of::<u64>()
            + LearnedNotes::new(source_slots, destination_slots).bytes_held()
    }

    /// Makes sure the pool can take `needed` links in all. It doubles up to the even `share` of the limit, then grows by a quarter of the share
    /// or of its own length, whichever is more, and never goes past the limit
    pub(super) fn grow_for(&mut self, needed: usize, share: usize, most_links: usize) {
        while self.links.len() < needed {
            let old_length = self.links.len();
            let grown = if old_length < share {
                old_length.saturating_mul(2).max(FIRST_POOL_LINKS).min(share)
            } else {
                old_length + (share / 4).max(old_length / 4)
            };
            let new_length = grown.max(old_length + 1).min(most_links.max(needed));
            self.links.resize(new_length, LearnedLink::EMPTY);
            LearnedLinkStore::new(&mut self.links, &mut self.first_free, &mut self.sources).link_new_links(old_length);
        }
    }

    /// Marks in `reached` which destination candidates the source at `slot` has a link to in this piece already, and counts the others
    pub(super) fn count_missing(&mut self, slot: u32, by_birth: bool) -> u64 {
        let Self {
            links,
            first_free,
            sources,
            scratch,
            ..
        } = self;
        let PieceScratch { destination, reached, .. } = scratch;
        reached.clear();
        reached.resize(destination.len(), false);
        LearnedLinkStore::new(links, first_free, sources).visit(slot, |link| {
            let key = if by_birth { link.destination_birth } else { link.destination.quant_to_u64_unchecked() as u32 };
            if let Ok(place) = destination.binary_search_by_key(&key, |other| other.key) {
                reached[place] = true;
            }
            crate::neuron_model_dynamics::memory_fire_hashing::learned_links::LearnedLinkVisit::Keep
        });
        reached.iter().filter(|was_reached| !**was_reached).count() as u64
    }
}
