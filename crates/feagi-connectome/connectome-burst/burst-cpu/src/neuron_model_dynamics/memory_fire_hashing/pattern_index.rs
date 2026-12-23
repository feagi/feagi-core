//! Finds the memory neuron of a pattern. A fixed open-addressing table over a borrowed slice, not a hash map, so it works without heap
//!
//! An entry is the slot of a neuron, in the neuron index type. The pattern of a slot comes from a closure that the caller gives, because the
//! neuron already holds it.
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::pattern::PatternId;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

/// A fixed hash table of slots. Linear probing from the low bits of the pattern; removal shifts entries back, so there are no tombstones
pub struct PatternIndex<'a, FIQ: FeagiIndexQuantization> {
    table: &'a mut [FIQ::NeuronIndexCountQuant],
}

impl<'a, FIQ: FeagiIndexQuantization> PatternIndex<'a, FIQ> {
    /// What every entry of a new table must hold, and a free one. No area has this many slots
    pub const EMPTY: FIQ::NeuronIndexCountQuant = <FIQ::NeuronIndexCountQuant as QuantizedUnsignedIntegerTrait>::QUANT_MAX;

    /// The length the table needs for `slots` slots: a power of two, at least twice the slots, so there is always a free entry
    pub const fn table_length(slots: usize) -> usize {
        slots.saturating_mul(2).next_power_of_two()
    }

    /// Borrows a table as it is (it is not cleared, so a table that was rebuilt or saved can be borrowed). None if its length isn't a
    /// power of two, because the probe uses a mask
    pub fn new(table: &'a mut [FIQ::NeuronIndexCountQuant]) -> Option<Self> {
        if table.is_empty() || !table.len().is_power_of_two() {
            return None;
        }
        Some(Self { table })
    }

    /// The number of entries
    pub fn table_len(&self) -> usize {
        self.table.len()
    }

    /// Where a pattern starts looking
    fn home(&self, pattern: PatternId) -> usize {
        // The mask keeps the low bits; the value is cut to the table's size on purpose
        (pattern.value() as usize) & (self.table.len() - 1)
    }

    /// Frees every entry
    pub fn clear(&mut self) {
        self.table.fill(Self::EMPTY);
    }

    /// The slot of `pattern`, if there is one. `pattern_of` gives the pattern that a slot holds
    pub fn find(&self, pattern: PatternId, pattern_of: impl Fn(FIQ::NeuronIndexCountQuant) -> PatternId) -> Option<FIQ::NeuronIndexCountQuant> {
        let mask = self.table.len() - 1;
        let mut place = self.home(pattern);
        // A full table has no free entry to stop at, so the walk is bounded by the table's length
        for _ in 0..self.table.len() {
            let slot = self.table[place];
            if slot == Self::EMPTY {
                return None;
            }
            if pattern_of(slot) == pattern {
                return Some(slot);
            }
            place = (place + 1) & mask;
        }
        None
    }

    /// Puts a slot in. It doesn't look for a second slot of the same pattern, because the caller has just looked. False if the table
    /// is full
    pub fn insert(&mut self, slot: FIQ::NeuronIndexCountQuant, pattern: PatternId) -> bool {
        let mask = self.table.len() - 1;
        let mut place = self.home(pattern);
        for _ in 0..self.table.len() {
            if self.table[place] == Self::EMPTY {
                self.table[place] = slot;
                return true;
            }
            place = (place + 1) & mask;
        }
        false
    }

    /// Takes a slot out, and moves later entries of the same run back over the hole, so lookups never need a tombstone. `pattern` is the
    /// pattern the slot held. `pattern_of` is asked about the other slots only. False if the slot wasn't in
    pub fn remove(
        &mut self,
        slot: FIQ::NeuronIndexCountQuant,
        pattern: PatternId,
        pattern_of: impl Fn(FIQ::NeuronIndexCountQuant) -> PatternId,
    ) -> bool {
        let mask = self.table.len() - 1;
        let mut hole = self.home(pattern);
        let mut found = false;
        for _ in 0..self.table.len() {
            let entry = self.table[hole];
            if entry == Self::EMPTY {
                return false;
            }
            if entry == slot {
                found = true;
                break;
            }
            hole = (hole + 1) & mask;
        }
        if !found {
            return false;
        }
        let mut scan = hole;
        // Bounded by the table's length, so that a table with no free entry (which the sizing rules out) can't loop for ever
        for _ in 0..self.table.len() {
            scan = (scan + 1) & mask;
            let entry = self.table[scan];
            if entry == Self::EMPTY {
                break;
            }
            let home = self.home(pattern_of(entry));
            // The entry may move into the hole only if its home isn't between the hole (exclusive) and its place (inclusive), going
            // forward around the table; if it is, a lookup from its home would stop at the hole
            let stays = if hole <= scan {
                hole < home && home <= scan
            } else {
                hole < home || home <= scan
            };
            if !stays {
                self.table[hole] = entry;
                hole = scan;
            }
        }
        self.table[hole] = Self::EMPTY;
        true
    }
}
