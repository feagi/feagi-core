//! A pool of fixed size records with a free list, over a borrowed slice
//!
//! The records link to each other by index, so the pool needs no heap. The caller owns the slice and may give a longer one later, where
//! the target has room to grow. A chip gives a slice that never changes. Used for what an engine keeps in blocks while a brain runs,
//! such as stored windows for replay and links made by learning.

/// What a record holds when there is no next record, and what a list holds when it is empty
pub(crate) const NO_RECORD: u32 = u32::MAX;

/// A record that can live in a [`RecordPool`]. While it is free, its link is the next free record
pub trait PoolRecord: Copy {
    /// A record that holds nothing and links nowhere
    const EMPTY: Self;

    /// The link to the next record of the same list, or `NO_RECORD`
    fn next(&self) -> u32;

    fn set_next(&mut self, next: u32);
}

/// The records and the head of the free list. `first_free` must start as `NO_RECORD`, and `link_new_records(0)` puts the records into
/// the free list
pub struct RecordPool<'a, R: PoolRecord> {
    records: &'a mut [R],
    first_free: &'a mut u32,
}

impl<'a, R: PoolRecord> RecordPool<'a, R> {
    /// Borrows the parts of a pool
    pub fn new(records: &'a mut [R], first_free: &'a mut u32) -> Self {
        Self { records, first_free }
    }

    /// Puts the records from `from` to the end into the free list: for the first use (0), and after the caller gave the pool a longer
    /// slice (the old length). Records before `from` are not touched. The first of the new records is the first to be taken
    pub fn link_new_records(&mut self, from: u32) {
        // A link is an index, so a pool can't have more records than that
        let end = u32::try_from(self.records.len()).unwrap_or(u32::MAX).min(NO_RECORD);
        for place in from..end {
            self.records[place as usize] = R::EMPTY;
            let next = if place + 1 < end { place + 1 } else { *self.first_free };
            self.records[place as usize].set_next(next);
        }
        if from < end {
            *self.first_free = from;
        }
    }

    /// How many records are free. Walks the free list, so it is for checks, not for every burst
    pub fn free_records(&self) -> u32 {
        let mut count = 0;
        let mut at = *self.first_free;
        while at != NO_RECORD && u64::from(count) <= self.records.len() as u64 {
            count += 1;
            at = self.records[at as usize].next();
        }
        count
    }

    /// Takes the first free record out of the free list. Its link is `NO_RECORD` and the rest of it is what it was, so the caller
    /// writes what it needs
    pub fn take(&mut self) -> Option<u32> {
        let taken = *self.first_free;
        if taken == NO_RECORD {
            return None;
        }
        *self.first_free = self.records[taken as usize].next();
        self.records[taken as usize].set_next(NO_RECORD);
        Some(taken)
    }

    /// Gives a record back, to be the first one taken. Its link is overwritten
    pub fn give(&mut self, record: u32) {
        self.records[record as usize].set_next(*self.first_free);
        *self.first_free = record;
    }

    pub fn records(&self) -> &[R] {
        self.records
    }

    pub fn records_mut(&mut self) -> &mut [R] {
        self.records
    }
}
