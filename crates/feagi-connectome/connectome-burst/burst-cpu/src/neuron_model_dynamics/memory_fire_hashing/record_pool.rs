//! A pool of fixed size records with a free list, over a borrowed slice
//!
//! The records link to each other by index, so the pool needs no heap. The caller owns the slice and may give a longer one later, where
//! the target has room to grow. A chip gives a slice that never changes. Used for what an engine keeps in blocks while a brain runs,
//! such as stored windows for replay and links made by learning.

use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

/// What a record holds when there is no next record, and what a list holds when it is empty: the highest number of its link type
pub(crate) const fn no_record<R: PoolRecord>() -> R::Link {
    <R::Link as QuantizedUnsignedIntegerTrait>::QUANT_MAX
}

/// A record that can live in a [`RecordPool`]. While it is free, its link is the next free record
pub trait PoolRecord: Copy {
    /// What a record is named by. It counts the records of a pool
    type Link: QuantizedUnsignedIntegerTrait;

    /// A record that holds nothing and links nowhere
    const EMPTY: Self;

    /// The link to the next record of the same list, or `no_record`
    fn next(&self) -> Self::Link;

    fn set_next(&mut self, next: Self::Link);
}

/// The records and the head of the free list. `first_free` must start as `no_record`, and `link_new_records(0)` puts the records into
/// the free list
pub struct RecordPool<'a, R: PoolRecord> {
    records: &'a mut [R],
    first_free: &'a mut R::Link,
}

impl<'a, R: PoolRecord> RecordPool<'a, R> {
    /// The highest number marks no record
    const MOST_RECORDS: usize = <R::Link as QuantizedUnsignedIntegerTrait>::QUANT_MAX_USIZE;

    fn link(place: usize) -> R::Link {
        <R::Link as QuantizedUnsignedIntegerTrait>::quant_from_usize_unchecked(place)
    }

    /// Borrows the parts of a pool
    pub fn new(records: &'a mut [R], first_free: &'a mut R::Link) -> Self {
        Self { records, first_free }
    }

    /// Puts the records from `from` to the end into the free list: for the first use (0), and after the caller gave the pool a longer
    /// slice (the old length). Records before `from` are not touched. The first of the new records is the first to be taken
    pub fn link_new_records(&mut self, from: usize) {
        // A link is an index, so a pool can't have more records than that
        let end = self.records.len().min(Self::MOST_RECORDS);
        for place in from..end {
            self.records[place] = R::EMPTY;
            let next = if place + 1 < end { Self::link(place + 1) } else { *self.first_free };
            self.records[place].set_next(next);
        }
        if from < end {
            *self.first_free = Self::link(from);
        }
    }

    /// How many records are free. Walks the free list, so it is for checks, not for every burst
    pub fn free_records(&self) -> usize {
        let mut count = 0;
        let mut at = *self.first_free;
        while at != no_record::<R>() && count <= self.records.len() {
            count += 1;
            at = self.records[at.quant_to_usize()].next();
        }
        count
    }

    /// Takes the first free record out of the free list. Its link is `no_record` and the rest of it is what it was, so the caller
    /// writes what it needs
    pub fn take(&mut self) -> Option<R::Link> {
        let taken = *self.first_free;
        if taken == no_record::<R>() {
            return None;
        }
        *self.first_free = self.records[taken.quant_to_usize()].next();
        self.records[taken.quant_to_usize()].set_next(no_record::<R>());
        Some(taken)
    }

    /// Gives a record back, to be the first one taken. Its link is overwritten
    pub fn give(&mut self, record: R::Link) {
        self.records[record.quant_to_usize()].set_next(*self.first_free);
        *self.first_free = record;
    }

    pub fn records(&self) -> &[R] {
        self.records
    }

    pub fn records_mut(&mut self) -> &mut [R] {
        self.records
    }
}
