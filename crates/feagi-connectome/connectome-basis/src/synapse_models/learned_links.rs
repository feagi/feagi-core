//! The links a memory area makes while a brain runs, one list per source neuron
//!
//! A link names its destination by place and by birth number, so a link whose destination was replaced by another memory can be told
//! apart and freed. The links of all sources are records of one pool, and each source has the first and last of its own list, so a new link
//! goes to the end and a walk keeps the order the links were made in. Everything is a borrowed slice, so the same code runs on a chip, where
//! the slices never change, and on a desktop, where the engine may give a longer slice and link the new records in. How many links a
//! mapping may hold, and when the slice grows, is for the engine to decide.
use crate::record_pool::{PoolRecord, RecordPool, NO_RECORD};
use crate::synapse_models::plasticity::SynapseLearning;
use serde::{Deserialize, Serialize};

/// A link made while the brain runs. 20 bytes
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LearnedLink {
    /// The neuron of the destination area
    pub destination: u32,
    /// Its birth number, if the destination is a memory area
    pub destination_birth: u32,
    pub learning: SynapseLearning<f32>,
    /// The next link of the same source, or of the free list
    next: u32,
}

impl LearnedLink {
    /// A link that holds nothing and links nowhere
    pub const EMPTY: Self = Self {
        destination: 0,
        destination_birth: 0,
        learning: SynapseLearning { weight: 0.0, trace: 0.0 },
        next: NO_RECORD,
    };

    /// A new link, not in any list yet
    pub const fn new(destination: u32, destination_birth: u32, learning: SynapseLearning<f32>) -> Self {
        Self {
            destination,
            destination_birth,
            learning,
            next: NO_RECORD,
        }
    }
}

impl PoolRecord for LearnedLink {
    const EMPTY: Self = Self::EMPTY;

    fn next(&self) -> u32 {
        self.next
    }

    fn set_next(&mut self, next: u32) {
        self.next = next;
    }
}

/// The list of one slot of the source area. 16 bytes
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LearnedLinkSource {
    first: u32,
    last: u32,
    birth: u32,
    count: u32,
}

impl LearnedLinkSource {
    /// A slot without links, of the memory with birth number 0
    pub const EMPTY: Self = Self {
        first: NO_RECORD,
        last: NO_RECORD,
        birth: 0,
        count: 0,
    };

    /// The birth number of the memory the links belong to
    pub const fn birth(&self) -> u32 {
        self.birth
    }

    /// How many links the slot has
    pub const fn count(&self) -> u32 {
        self.count
    }
}

impl Default for LearnedLinkSource {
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

/// The links of one learned mapping. Every source must start as `LearnedLinkSource::EMPTY`, `first_free` as `NO_RECORD`, and
/// `link_new_links(0)` puts the records into the free list
pub struct LearnedLinkStore<'a> {
    pool: RecordPool<'a, LearnedLink>,
    sources: &'a mut [LearnedLinkSource],
}

impl<'a> LearnedLinkStore<'a> {
    /// Borrows the parts of a store
    pub fn new(links: &'a mut [LearnedLink], first_free: &'a mut u32, sources: &'a mut [LearnedLinkSource]) -> Self {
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
    pub fn free_links(&self) -> usize {
        self.pool.free_records()
    }

    /// The list of a source slot
    pub fn source(&self, source: u32) -> Option<&LearnedLinkSource> {
        self.sources.get(source as usize)
    }

    /// Names the memory a source slot belongs to. The caller frees the links of the memory before it
    pub fn set_birth(&mut self, source: u32, birth: u32) {
        if let Some(entry) = self.sources.get_mut(source as usize) {
            entry.birth = birth;
        }
    }

    /// Adds a link at the end of the list of a source. If it can't, nothing changed
    pub fn add(&mut self, source: u32, link: LearnedLink) -> Result<(), LearnedLinkRefusal> {
        let source = source as usize;
        if source >= self.sources.len() {
            return Err(LearnedLinkRefusal::NoSuchSource);
        }
        let Some(taken) = self.pool.take() else {
            return Err(LearnedLinkRefusal::Full);
        };
        // The record of a source that has none yet is the first and the last
        self.pool.records_mut()[taken as usize] = LearnedLink { next: NO_RECORD, ..link };
        let entry = &mut self.sources[source];
        let last = core::mem::replace(&mut entry.last, taken);
        if last == NO_RECORD {
            entry.first = taken;
        } else {
            self.pool.records_mut()[last as usize].next = taken;
        }
        entry.count += 1;
        Ok(())
    }

    /// Shows every link of a source, in the order they were made, and frees those `on_link` says so of. The link may be changed
    pub fn visit(&mut self, source: u32, mut on_link: impl FnMut(&mut LearnedLink) -> LearnedLinkVisit) {
        let source = source as usize;
        let Some(entry) = self.sources.get(source) else {
            return;
        };
        let mut at = entry.first;
        let mut previous = NO_RECORD;
        while at != NO_RECORD {
            let following = self.pool.records()[at as usize].next;
            match on_link(&mut self.pool.records_mut()[at as usize]) {
                LearnedLinkVisit::Keep => previous = at,
                LearnedLinkVisit::Free => {
                    let entry = &mut self.sources[source];
                    if previous == NO_RECORD {
                        entry.first = following;
                    } else {
                        self.pool.records_mut()[previous as usize].next = following;
                    }
                    if following == NO_RECORD {
                        entry.last = previous;
                    }
                    entry.count -= 1;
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
        let mut at = core::mem::replace(&mut entry.first, NO_RECORD);
        entry.last = NO_RECORD;
        entry.count = 0;
        while at != NO_RECORD {
            let following = self.pool.records()[at as usize].next;
            self.pool.give(at);
            at = following;
        }
    }
}
