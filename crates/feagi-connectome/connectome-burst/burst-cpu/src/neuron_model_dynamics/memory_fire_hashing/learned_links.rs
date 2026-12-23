//! The links a memory area makes while a brain runs, one list per source neuron
//!
//! A link names its destination by place and by birth number, so a link whose destination was replaced by another memory can be told
//! apart and freed. The links of all sources are records of one pool, and each source has the first and last of its own list, so a new link
//! goes to the end and a walk keeps the order the links were made in. Everything is a borrowed slice, so the same code runs on a chip, where
//! the slices never change, and on a desktop, where the engine may give a longer slice and link the new records in. How many links a
//! mapping may hold, and when the slice grows, is for the engine to decide.
use crate::neuron_model_dynamics::memory_fire_hashing::record_pool::{no_record, PoolRecord, RecordPool};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::learned_link::LearnedLink;
use serde::{Deserialize, Serialize};
use feagi_basis::prelude::{QuantizedDecimalUnwrappedTrait, QuantizedElementBase, QuantizedUnsignedIntegerTrait};

// A link is made without a next one, which is how the pool ends its lists: `LearnedLink::NO_NEXT` is `no_record`
impl<N: QuantizedUnsignedIntegerTrait, S: QuantizedUnsignedIntegerTrait, W: QuantizedDecimalUnwrappedTrait> PoolRecord for LearnedLink<N, S, W> {
    type Link = S;

    const EMPTY: Self = Self::EMPTY;

    fn next(&self) -> S {
        self.next()
    }

    fn set_next(&mut self, next: S) {
        self.set_next(next);
    }
}

/// The list of one slot of the source area, `S` counting synapses. 16 bytes with 32 bit indexes
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(bound = "")] // only the number types are written
pub struct LearnedLinkSource<S: QuantizedUnsignedIntegerTrait> {
    first: S,
    last: S,
    birth: u32,
    count: S,
}

impl<S: QuantizedUnsignedIntegerTrait> LearnedLinkSource<S> {
    /// A slot without links, of the memory with birth number 0
    pub const EMPTY: Self = Self {
        first: S::QUANT_MAX,
        last: S::QUANT_MAX,
        birth: 0,
        count: S::QUANT_ZERO,
    };

    /// The birth number of the memory the links belong to
    pub const fn birth(&self) -> u32 {
        self.birth
    }

    /// How many links the slot has
    pub const fn count(&self) -> S {
        self.count
    }
}

impl<S: QuantizedUnsignedIntegerTrait> Default for LearnedLinkSource<S> {
    fn default() -> Self {
        Self::EMPTY
    }
}

/// Why a link was not added. Nothing changed
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LearnedLinkRefusal {
    /// The pool has no free record
    Full,
    /// The source slot is not one of the slice
    NoSuchSource,
}

/// What a visit does with the link it just showed
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LearnedLinkVisit {
    Keep,
    /// Takes the link out of the list and gives its record back
    Free,
}

/// The links of one learned mapping. Every source must start as `LearnedLinkSource::EMPTY`, `first_free` as `LearnedLink::NO_NEXT`, and
/// `link_new_links(0)` puts the records into the free list
pub struct LearnedLinkStore<'a, N: QuantizedUnsignedIntegerTrait, S: QuantizedUnsignedIntegerTrait, W: QuantizedDecimalUnwrappedTrait> {
    pool: RecordPool<'a, LearnedLink<N, S, W>>,
    sources: &'a mut [LearnedLinkSource<S>],
}

impl<'a, N: QuantizedUnsignedIntegerTrait, S: QuantizedUnsignedIntegerTrait, W: QuantizedDecimalUnwrappedTrait> LearnedLinkStore<'a, N, S, W> {
    /// Borrows the parts of a store
    pub fn new(links: &'a mut [LearnedLink<N, S, W>], first_free: &'a mut S, sources: &'a mut [LearnedLinkSource<S>]) -> Self {
        Self {
            pool: RecordPool::new(links, first_free),
            sources,
        }
    }

    /// Puts the records from `from` to the end into the free list: for the first use (0), and after the caller gave the store a longer
    /// slice (the old length)
    pub fn link_new_links(&mut self, from: usize) {
        self.pool.link_new_records(from);
    }

    /// How many records are free. Walks the free list, so it is for checks, not for every burst
    #[cfg(test)]
    pub fn free_links(&self) -> usize {
        self.pool.free_records()
    }

    /// The list of a source slot
    pub fn source(&self, source: u32) -> Option<&LearnedLinkSource<S>> {
        self.sources.get(source as usize)
    }

    /// Names the memory a source slot belongs to. The caller frees the links of the memory before it
    pub fn set_birth(&mut self, source: u32, birth: u32) {
        if let Some(entry) = self.sources.get_mut(source as usize) {
            entry.birth = birth;
        }
    }

    /// Adds a link at the end of the list of a source. If it can't, nothing changed
    pub fn add(&mut self, source: u32, link: LearnedLink<N, S, W>) -> Result<(), LearnedLinkRefusal> {
        let source = source as usize;
        if source >= self.sources.len() {
            return Err(LearnedLinkRefusal::NoSuchSource);
        }
        let Some(taken) = self.pool.take() else {
            return Err(LearnedLinkRefusal::Full);
        };
        // The record of a source that has none yet is the first and the last
        let mut link = link;
        link.set_next(no_record::<LearnedLink<N, S, W>>());
        self.pool.records_mut()[taken.quant_to_usize()] = link;
        let entry = &mut self.sources[source];
        let last = core::mem::replace(&mut entry.last, taken);
        if last == no_record::<LearnedLink<N, S, W>>() {
            entry.first = taken;
        } else {
            self.pool.records_mut()[last.quant_to_usize()].set_next(taken);
        }
        entry.count += S::QUANT_ONE;
        Ok(())
    }

    /// Shows every link of a source, in the order they were made, and frees those `on_link` says so of. The link may be changed
    pub fn visit(&mut self, source: u32, mut on_link: impl FnMut(&mut LearnedLink<N, S, W>) -> LearnedLinkVisit) {
        let source = source as usize;
        let Some(entry) = self.sources.get(source) else {
            return;
        };
        let mut at = entry.first;
        let mut previous = no_record::<LearnedLink<N, S, W>>();
        while at != no_record::<LearnedLink<N, S, W>>() {
            let following = self.pool.records()[at.quant_to_usize()].next();
            match on_link(&mut self.pool.records_mut()[at.quant_to_usize()]) {
                LearnedLinkVisit::Keep => previous = at,
                LearnedLinkVisit::Free => {
                    let entry = &mut self.sources[source];
                    if previous == no_record::<LearnedLink<N, S, W>>() {
                        entry.first = following;
                    } else {
                        self.pool.records_mut()[previous.quant_to_usize()].set_next(following);
                    }
                    if following == no_record::<LearnedLink<N, S, W>>() {
                        entry.last = previous;
                    }
                    entry.count -= S::QUANT_ONE;
                    self.pool.give(at);
                }
            }
            at = following;
        }
    }

    /// Frees every link of a source
    pub fn free_all(&mut self, source: u32) {
        let Some(entry) = self.sources.get_mut(source as usize) else {
            return;
        };
        let mut at = core::mem::replace(&mut entry.first, no_record::<LearnedLink<N, S, W>>());
        entry.last = no_record::<LearnedLink<N, S, W>>();
        entry.count = S::QUANT_ZERO;
        while at != no_record::<LearnedLink<N, S, W>>() {
            let following = self.pool.records()[at.quant_to_usize()].next();
            self.pool.give(at);
            at = following;
        }
    }
}

//region Tests

#[cfg(test)]
mod tests {
    use super::*;
    use connectome_basis::synapse_models::plasticity::SynapseLearning;

    type LearnedLink = super::LearnedLink<u32, u32, f32>;
    type LearnedLinkSource = super::LearnedLinkSource<u32>;
    type LearnedLinkStore<'a> = super::LearnedLinkStore<'a, u32, u32, f32>;
    const NO_RECORD: u32 = u32::MAX;

    /// A store of `links` records and `sources` slots, as the parts the engine would own
    struct Parts {
        links: Vec<LearnedLink>,
        first_free: u32,
        sources: Vec<LearnedLinkSource>,
    }

    impl Parts {
        fn new(links: usize, sources: usize) -> Self {
            let mut parts = Self {
                links: vec![LearnedLink::EMPTY; links],
                first_free: NO_RECORD,
                sources: vec![LearnedLinkSource::EMPTY; sources],
            };
            parts.store().link_new_links(0);
            parts
        }

        fn store(&mut self) -> LearnedLinkStore<'_> {
            LearnedLinkStore::new(&mut self.links, &mut self.first_free, &mut self.sources)
        }

        /// The caller grows the slice, then links the new records in
        fn grow(&mut self, by: usize) {
            let old = self.links.len();
            self.links.resize(old + by, LearnedLink::EMPTY);
            self.store().link_new_links(old);
        }
    }

    fn link(destination: u32) -> LearnedLink {
        LearnedLink::new(
            destination,
            destination + 1000,
            SynapseLearning {
                weight: destination as f32,
                trace: 0.0,
            },
        )
    }

    fn destinations(parts: &mut Parts, source: u32) -> Vec<u32> {
        let mut found = Vec::new();
        parts.store().visit(source, |link| {
            found.push(link.destination);
            LearnedLinkVisit::Keep
        });
        found
    }

    fn free_where(parts: &mut Parts, source: u32, mut is_freed: impl FnMut(u32) -> bool) {
        parts.store().visit(source, |link| {
            if is_freed(link.destination) {
                LearnedLinkVisit::Free
            } else {
                LearnedLinkVisit::Keep
            }
        });
    }

    #[test]
    fn the_records_have_the_sizes_of_the_design() {
        assert_eq!(core::mem::size_of::<LearnedLink>(), 20);
        assert_eq!(core::mem::size_of::<LearnedLinkSource>(), 16);
    }

    #[test]
    fn links_stay_in_the_order_they_were_made_over_many_adds_and_frees() {
        let mut parts = Parts::new(256, 2);
        let mut expected = Vec::new();
        for round in 0..200u32 {
            parts.store().add(1, link(round)).unwrap();
            expected.push(round);
            if round % 3 == 2 {
                // Frees the oldest but one, so the list loses places in the middle and at the front
                let gone = expected.remove(1);
                free_where(&mut parts, 1, |destination| destination == gone);
            }
            assert_eq!(destinations(&mut parts, 1), expected);
        }
        assert_eq!(parts.sources[1].count() as usize, expected.len());
        assert!(destinations(&mut parts, 0).is_empty());
    }

    #[test]
    fn freeing_the_first_middle_last_and_only_link() {
        let mut parts = Parts::new(8, 1);
        for destination in 0..4 {
            parts.store().add(0, link(destination)).unwrap();
        }
        free_where(&mut parts, 0, |destination| destination == 0);
        assert_eq!(destinations(&mut parts, 0), [1, 2, 3]);
        free_where(&mut parts, 0, |destination| destination == 2);
        assert_eq!(destinations(&mut parts, 0), [1, 3]);
        free_where(&mut parts, 0, |destination| destination == 3);
        assert_eq!(destinations(&mut parts, 0), [1]);
        // The last one is gone, so a new link must follow the one that is left
        parts.store().add(0, link(9)).unwrap();
        assert_eq!(destinations(&mut parts, 0), [1, 9]);
        free_where(&mut parts, 0, |_| true);
        assert!(destinations(&mut parts, 0).is_empty());
        assert_eq!(parts.sources[0].count(), 0);
        assert_eq!(parts.store().free_links(), 8);
        // A list that was emptied starts again
        parts.store().add(0, link(5)).unwrap();
        assert_eq!(destinations(&mut parts, 0), [5]);
    }

    #[test]
    fn freeing_the_only_link_leaves_a_list_that_takes_new_links() {
        let mut parts = Parts::new(4, 1);
        parts.store().add(0, link(1)).unwrap();
        free_where(&mut parts, 0, |_| true);
        parts.store().add(0, link(2)).unwrap();
        parts.store().add(0, link(3)).unwrap();
        assert_eq!(destinations(&mut parts, 0), [2, 3]);
    }

    #[test]
    fn a_freed_record_is_the_first_one_reused() {
        let mut parts = Parts::new(4, 1);
        for destination in 0..3 {
            parts.store().add(0, link(destination)).unwrap();
        }
        // The records were taken in order 0, 1, 2. Freeing the middle one's record puts it in front of the one never used
        free_where(&mut parts, 0, |destination| destination == 1);
        parts.store().add(0, link(7)).unwrap();
        assert_eq!(parts.sources[0].count(), 3);
        assert_eq!(parts.store().free_links(), 1);
        assert_eq!(destinations(&mut parts, 0), [0, 2, 7]);
        assert_eq!(parts.links[1].destination, 7);
    }

    #[test]
    fn a_full_store_refuses_and_changes_nothing() {
        let mut parts = Parts::new(2, 2);
        parts.store().add(0, link(1)).unwrap();
        parts.store().add(1, link(2)).unwrap();
        let before = (parts.links.clone(), parts.first_free, parts.sources.clone());
        assert_eq!(parts.store().add(0, link(3)), Err(LearnedLinkRefusal::Full));
        assert_eq!(parts.store().add(7, link(3)), Err(LearnedLinkRefusal::NoSuchSource));
        assert_eq!((parts.links.clone(), parts.first_free, parts.sources.clone()), before);
        // The caller grows it, and the new records are taken
        parts.grow(1);
        parts.store().add(0, link(3)).unwrap();
        assert_eq!(destinations(&mut parts, 0), [1, 3]);
        assert_eq!(destinations(&mut parts, 1), [2]);
    }

    #[test]
    fn freeing_all_links_of_a_source_gives_the_records_back() {
        let mut parts = Parts::new(6, 2);
        for destination in 0..3 {
            parts.store().add(0, link(destination)).unwrap();
            parts.store().add(1, link(10 + destination)).unwrap();
        }
        parts.store().free_all(0);
        assert!(destinations(&mut parts, 0).is_empty());
        assert_eq!(destinations(&mut parts, 1), [10, 11, 12]);
        assert_eq!(parts.store().free_links(), 3);
        parts.store().set_birth(0, 5);
        assert_eq!(parts.sources[0].birth(), 5);
        parts.store().add(0, link(4)).unwrap();
        assert_eq!(destinations(&mut parts, 0), [4]);
    }

    #[test]
    fn the_visit_may_change_a_link() {
        let mut parts = Parts::new(4, 1);
        parts.store().add(0, link(1)).unwrap();
        parts.store().add(0, link(2)).unwrap();
        parts.store().visit(0, |link| {
            link.learning.weight += 1.0;
            LearnedLinkVisit::Keep
        });
        let weights: Vec<f32> = parts.links[..2].iter().map(|link| link.learning.weight).collect();
        assert_eq!(weights, [2.0, 3.0]);
        assert_eq!(destinations(&mut parts, 0), [1, 2]);
    }

    /// A small generator, so the run is the same every time
    struct Rng(u64);

    impl Rng {
        fn next(&mut self, below: u32) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            ((self.0 >> 32) % u64::from(below)) as u32
        }
    }

    #[test]
    fn a_random_run_matches_plain_vectors() {
        const SOURCES: u32 = 12;
        let mut parts = Parts::new(40, SOURCES as usize);
        let mut model: Vec<Vec<u32>> = vec![Vec::new(); SOURCES as usize];
        let mut capacity = 40usize;
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let (mut next_destination, mut refused) = (0u32, 0u32);
        for step in 0..6000 {
            let source = rng.next(SOURCES);
            match rng.next(10) {
                0..=6 => {
                    let live: usize = model.iter().map(Vec::len).sum();
                    let result = parts.store().add(source, link(next_destination));
                    if live < capacity {
                        assert_eq!(result, Ok(()));
                        model[source as usize].push(next_destination);
                    } else {
                        assert_eq!(result, Err(LearnedLinkRefusal::Full));
                        refused += 1;
                    }
                    next_destination += 1;
                }
                7..=8 => {
                    let modulus = 2 + rng.next(3);
                    free_where(&mut parts, source, |destination| destination % modulus == 0);
                    model[source as usize].retain(|destination| destination % modulus != 0);
                }
                _ => {
                    parts.store().free_all(source);
                    model[source as usize].clear();
                }
            }
            if step % 1000 == 999 {
                parts.grow(10);
                capacity += 10;
            }
            if step % 25 == 0 {
                for source in 0..SOURCES {
                    assert_eq!(destinations(&mut parts, source), model[source as usize], "source {source} at step {step}");
                    assert_eq!(parts.sources[source as usize].count() as usize, model[source as usize].len());
                }
                let live: usize = model.iter().map(Vec::len).sum();
                assert_eq!(parts.store().free_links(), capacity - live);
            }
        }
        assert!(refused > 0, "the run must fill the store at least once");
    }
}

//endregion
