//! The life of a memory neuron in this engine: created for a new pattern, grown when seen again, long-term, expired or removed to
//! make room. What is kept of a neuron and of its area is in `connectome_basis`
//!
//! Plain functions over borrowed slices, without heap or locks.
//! The rules are those of the previous engine, except that each area has its own room, and that ties are always settled the same way.

use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::lifecycle::{
    MemoryCounters, MemoryNeuron, MemoryNeuronState, MemorySettings,
};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::pattern::PatternId;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::pattern_index::PatternIndex;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::{NMMemoryFireHashingDataNeuronInternal, NMMemoryFireHashingTrait};
use feagi_basis::neurons::CorticalAreaNeuronPotential;

/// How many bursts after the burst of a pattern (`t`) its memory neuron fires: `t + 2`. The previous engine does this when it has time
/// to finish, as its recordings show (58 of 58 twin fires, 3 bursts after the source). The memory step of burst `t` runs at the start of burst
/// `t + 1`, so a caller that calls it there passes `MEMORY_FIRE_DELAY_BURSTS - 1` to [`MemoryNeuronDynamics::schedule_fire`], and calls
/// [`MemoryNeuronDynamics::take_due_fire`] after the step in every burst
pub const MEMORY_FIRE_DELAY_BURSTS: u8 = 2;

/// What a memory neuron does with its pending fires
pub trait MemoryNeuronDynamics {
    /// Makes the neuron fire in `bursts_ahead` bursts (0: in the burst whose `take_due_fire` comes next). Several can be pending. A
    /// value of 8 or more does nothing, because 8 bits is all that is kept
    fn schedule_fire(&mut self, bursts_ahead: u8);

    /// True if the neuron fires in this burst. Moves every pending fire one burst closer. Call it once per burst
    fn take_due_fire(&mut self) -> bool;
}

impl MemoryNeuronDynamics for MemoryNeuron {
    /// Makes the neuron fire in `bursts_ahead` bursts (0: in the burst whose `take_due_fire` comes next). Several can be pending. A
    /// value of 8 or more does nothing, because 8 bits is all that is kept
    #[inline]
    fn schedule_fire(&mut self, bursts_ahead: u8) {
        if let Some(bit) = 1u8.checked_shl(u32::from(bursts_ahead)) {
            self.due_fires |= bit;
        }
    }

    /// True if the neuron fires in this burst. Moves every pending fire one burst closer. Call it once per burst
    #[inline]
    fn take_due_fire(&mut self) -> bool {
        let is_due = self.due_fires & 1 != 0;
        self.due_fires >>= 1;
        is_due
    }
}

/// What a memory neuron does with its recall
pub trait MemoryRecallDynamics {
    /// Forgets all recall: charge, rest and fire count. The memory stays. Used when a slot gets a new neuron or loses its own, so that a
    /// new neuron can't inherit what the last one collected
    fn reset_recall(&mut self);
}

impl<NM: NMMemoryFireHashingTrait> MemoryRecallDynamics for NMMemoryFireHashingDataNeuronInternal<NM> {
    #[inline]
    fn reset_recall(&mut self) {
        self.charge = CorticalAreaNeuronPotential::QUANT_ZERO;
        self.refractory_countdown = 0;
        self.consecutive_fires = 0;
    }
}

/// Why a neuron went
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryRemovalReason {
    /// Its lifespan reached 0
    Expired,
    /// The area was full and a new pattern needed the room
    MadeRoom,
    /// Somebody asked for it
    Requested,
}

/// What `step` tells about a neuron that went
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryNeuronRemoved {
    pub slot: u32,
    pub birth_number: u32,
    pub was_long_term: bool,
    pub reason: MemoryRemovalReason,
}

/// What the modulators and the learning switch say in this burst
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemoryGate {
    /// Nothing is created, grown, aged or made long-term. Known patterns still match
    pub is_frozen: bool,
    /// Nothing is created. Known patterns still match, and everything ages
    pub is_formation_blocked: bool,
}

/// What a step did with the pattern it was given
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryStepOutcome {
    /// There was no pattern
    NoPattern,
    /// The slot of the neuron that matched
    Matched(u32),
    /// The slot of the neuron that was created
    Created(u32),
    /// A new pattern, but the area is frozen or formation is blocked
    Blocked,
    /// A new pattern, but there was no room and none could be made
    NoRoom,
}

/// Where the neurons of an area are kept. The CPU engine keeps a neuron inside its own data, a chip may keep a plain array
pub trait MemoryNeuronSlots {
    /// The number of slots
    fn len(&self) -> usize;
    /// A slot. Slots are below `len`
    fn neuron(&self, slot: u32) -> &MemoryNeuron;
    /// A slot, to change
    fn neuron_mut(&mut self, slot: u32) -> &mut MemoryNeuron;
    /// True if there are no slots
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl MemoryNeuronSlots for [MemoryNeuron] {
    fn len(&self) -> usize {
        <[MemoryNeuron]>::len(self)
    }

    fn neuron(&self, slot: u32) -> &MemoryNeuron {
        &self[slot as usize]
    }

    fn neuron_mut(&mut self, slot: u32) -> &mut MemoryNeuron {
        &mut self[slot as usize]
    }
}

/// The memory of one area, borrowed from wherever an engine keeps it
pub struct MemoryArea<'a, S: MemoryNeuronSlots + ?Sized> {
    neurons: &'a mut S,
    index: PatternIndex<'a>,
    /// Slots of the short-term neurons. The first `short_term_listed` entries count. Order doesn't matter
    short_term: &'a mut [u32],
    counters: &'a mut MemoryCounters,
}

impl<'a, S: MemoryNeuronSlots + ?Sized> MemoryArea<'a, S> {
    /// Borrows the parts of an area. None if they don't fit: the index must have at least `PatternIndex::table_length(slots)` entries
    /// and the list at least as many entries as there are slots, so that nothing can run out while the brain runs
    pub fn new(neurons: &'a mut S, index: PatternIndex<'a>, short_term: &'a mut [u32], counters: &'a mut MemoryCounters) -> Option<Self> {
        let slots = neurons.len();
        if slots >= u32::MAX as usize || short_term.len() < slots || index.table_len() < PatternIndex::table_length(slots as u32) {
            return None;
        }
        Some(Self {
            neurons,
            index,
            short_term,
            counters,
        })
    }

    /// One burst: promote, match or create, age. `on_removed` is called for every neuron that goes, in the order of their birth numbers
    /// within the part of the step that removed them. Nothing allocates
    pub fn step(
        &mut self,
        pattern: Option<PatternId>,
        settings: &MemorySettings,
        gate: MemoryGate,
        mut on_removed: impl FnMut(MemoryNeuronRemoved),
    ) -> MemoryStepOutcome {
        self.counters.clock = self.counters.clock.wrapping_add(1);
        let now = self.counters.clock;
        if !gate.is_frozen {
            self.convert_to_long_term(settings.longterm_threshold.get());
        }
        let outcome = match pattern {
            None => MemoryStepOutcome::NoPattern,
            Some(pattern) => self.see_pattern(pattern, settings, gate, now, &mut on_removed),
        };
        if !gate.is_frozen {
            self.age(now, &mut on_removed);
        }
        outcome
    }

    /// For reward-gated learning: long-term now, whatever the lifespan. False if the slot holds no short-term neuron. Call it before
    /// `step` in the burst, so the neuron doesn't age in it (the old core promotes before it ages, too)
    pub fn promote(&mut self, slot: u32) -> bool {
        if slot as usize >= self.neurons.len() || self.neurons.neuron(slot).state != MemoryNeuronState::ShortTerm {
            return false;
        }
        self.unlist(slot);
        self.neurons.neuron_mut(slot).state = MemoryNeuronState::LongTerm;
        self.counters.long_term += 1;
        true
    }

    /// Removes a neuron on request. False if the slot holds none
    pub fn remove(&mut self, slot: u32, mut on_removed: impl FnMut(MemoryNeuronRemoved)) -> bool {
        if slot as usize >= self.neurons.len() {
            return false;
        }
        self.remove_neuron(slot, MemoryRemovalReason::Requested, &mut on_removed)
    }

    /// After a load: the index, the list and the counts from the slots alone. The list gets slot order. The clock, the birth numbers and
    /// the totals stay as they are, because the slots don't hold them
    pub fn rebuild(&mut self) {
        self.index.clear();
        let slots = self.neurons.len() as u32;
        let mut listed = 0u32;
        let mut in_use = 0u32;
        let mut long_term = 0u32;
        let mut high_water = 0u32;
        let mut lowest_free = None;
        for slot in 0..slots {
            let neuron = *self.neurons.neuron(slot);
            match neuron.state {
                MemoryNeuronState::Free => {
                    lowest_free.get_or_insert(slot);
                    continue;
                }
                MemoryNeuronState::ShortTerm => {
                    self.short_term[listed as usize] = slot;
                    listed += 1;
                }
                MemoryNeuronState::LongTerm => long_term += 1,
            }
            in_use += 1;
            high_water = slot + 1;
            self.index.insert(slot, neuron.pattern);
        }
        self.counters.short_term_listed = listed;
        self.counters.in_use = in_use;
        self.counters.long_term = long_term;
        self.counters.slots_high_water = high_water;
        self.counters.lowest_free_slot = lowest_free.unwrap_or(slots);
    }

    /// Makes every listed short-term neuron with enough lifespan long-term, and takes it off the list
    #[allow(clippy::needless_range_loop)] // the list is read and compacted in place, which an iterator can't do
    fn convert_to_long_term(&mut self, threshold: u32) {
        let listed = self.counters.short_term_listed as usize;
        let mut kept = 0;
        for place in 0..listed {
            let slot = self.short_term[place];
            let neuron = self.neurons.neuron_mut(slot);
            if neuron.lifespan >= threshold {
                neuron.state = MemoryNeuronState::LongTerm;
                self.counters.long_term += 1;
            } else {
                self.short_term[kept] = slot;
                kept += 1;
            }
        }
        self.counters.short_term_listed = kept as u32;
    }

    fn see_pattern(
        &mut self,
        pattern: PatternId,
        settings: &MemorySettings,
        gate: MemoryGate,
        now: u32,
        on_removed: &mut impl FnMut(MemoryNeuronRemoved),
    ) -> MemoryStepOutcome {
        let neurons = &*self.neurons;
        let known = self.index.find(pattern, |slot| neurons.neuron(slot).pattern);
        match known {
            Some(slot) => {
                self.counters.matched += 1;
                if !gate.is_frozen {
                    let neuron = self.neurons.neuron_mut(slot);
                    neuron.last_match = now;
                    neuron.matches = neuron.matches.saturating_add(1);
                    if neuron.state == MemoryNeuronState::ShortTerm {
                        neuron.lifespan = neuron.lifespan.saturating_add(neuron.lifespan_growth);
                    }
                }
                MemoryStepOutcome::Matched(slot)
            }
            None if gate.is_frozen || gate.is_formation_blocked => {
                self.counters.blocked += 1;
                MemoryStepOutcome::Blocked
            }
            None => self.create(pattern, settings, now, on_removed),
        }
    }

    fn create(
        &mut self,
        pattern: PatternId,
        settings: &MemorySettings,
        now: u32,
        on_removed: &mut impl FnMut(MemoryNeuronRemoved),
    ) -> MemoryStepOutcome {
        let slots = self.neurons.len();
        let limit = match settings.most_neurons {
            Some(most) => usize::try_from(most.get()).unwrap_or(usize::MAX).min(slots),
            None => slots,
        };
        if self.counters.in_use as usize >= limit {
            if !settings.makes_room {
                self.counters.no_room += 1;
                return MemoryStepOutcome::NoRoom;
            }
            // One neuron goes and one comes, also in an area that holds more than its limit (the limit was lowered): the number of neurons
            // stays the same until short-term neurons expire, as in the old core
            match self.pick_victim(now) {
                Some(victim) => {
                    self.remove_neuron(victim, MemoryRemovalReason::MadeRoom, on_removed);
                    self.counters.evicted += 1;
                }
                None => {
                    self.counters.no_room += 1;
                    return MemoryStepOutcome::NoRoom;
                }
            }
        }
        let Some(slot) = self.take_lowest_free_slot() else {
            self.counters.no_room += 1;
            return MemoryStepOutcome::NoRoom;
        };
        *self.neurons.neuron_mut(slot) = MemoryNeuron {
            pattern,
            birth_number: self.counters.next_birth_number,
            lifespan: settings.initial_lifespan.get(),
            last_match: now,
            matches: 1,
            created: now,
            lifespan_growth: settings.lifespan_growth,
            initial_lifespan: settings.initial_lifespan.get(),
            state: MemoryNeuronState::ShortTerm,
            due_fires: 0,
        };
        // The birth number wraps after four billion neurons of one area; an area that old has other problems
        self.counters.next_birth_number = self.counters.next_birth_number.wrapping_add(1);
        self.index.insert(slot, pattern);
        let listed = self.counters.short_term_listed as usize;
        self.short_term[listed] = slot;
        self.counters.short_term_listed += 1;
        self.counters.in_use += 1;
        self.counters.slots_high_water = self.counters.slots_high_water.max(slot + 1);
        MemoryStepOutcome::Created(slot)
    }

    /// The neuron that goes to make room: the short-term one with the lowest (lifespan, birth number), else the long-term one matched
    /// longest ago (lowest birth number among equals). Never one that matched in this step
    fn pick_victim(&self, now: u32) -> Option<u32> {
        let listed = self.counters.short_term_listed as usize;
        let mut best_short: Option<(u32, u32, u32)> = None;
        for &slot in &self.short_term[..listed] {
            let neuron = self.neurons.neuron(slot);
            if neuron.last_match == now {
                continue;
            }
            let key = (neuron.lifespan, neuron.birth_number, slot);
            if best_short.is_none_or(|best| (key.0, key.1) < (best.0, best.1)) {
                best_short = Some(key);
            }
        }
        if let Some((_, _, slot)) = best_short {
            return Some(slot);
        }
        let end = (self.counters.slots_high_water as usize).min(self.neurons.len());
        let mut best_long: Option<(u32, u32, u32)> = None;
        for slot in 0..end as u32 {
            let neuron = self.neurons.neuron(slot);
            if neuron.state != MemoryNeuronState::LongTerm || neuron.last_match == now {
                continue;
            }
            let age = now.wrapping_sub(neuron.last_match);
            let is_better = best_long.is_none_or(|best| age > best.0 || (age == best.0 && neuron.birth_number < best.1));
            if is_better {
                best_long = Some((age, neuron.birth_number, slot));
            }
        }
        best_long.map(|(_, _, slot)| slot)
    }

    /// The lowest free slot, if any, and the hint moves past it
    fn take_lowest_free_slot(&mut self) -> Option<u32> {
        let slots = self.neurons.len() as u32;
        let mut slot = self.counters.lowest_free_slot;
        while slot < slots {
            if !self.neurons.neuron(slot).is_in_use() {
                self.counters.lowest_free_slot = slot + 1;
                return Some(slot);
            }
            slot += 1;
        }
        self.counters.lowest_free_slot = slots;
        None
    }

    /// Takes a slot off the list of short-term slots
    fn unlist(&mut self, slot: u32) {
        let listed = self.counters.short_term_listed as usize;
        if let Some(place) = self.short_term[..listed].iter().position(|&entry| entry == slot) {
            self.short_term[place] = self.short_term[listed - 1];
            self.counters.short_term_listed -= 1;
        }
    }

    /// Frees a slot: index, list, counters and the neuron itself, with any fire that was due
    fn remove_neuron(&mut self, slot: u32, reason: MemoryRemovalReason, on_removed: &mut impl FnMut(MemoryNeuronRemoved)) -> bool {
        let neuron = *self.neurons.neuron(slot);
        if !neuron.is_in_use() {
            return false;
        }
        let neurons = &*self.neurons;
        self.index.remove(slot, neuron.pattern, |other| neurons.neuron(other).pattern);
        if neuron.is_long_term() {
            self.counters.long_term -= 1;
        } else {
            self.unlist(slot);
        }
        self.counters.in_use -= 1;
        self.counters.lowest_free_slot = self.counters.lowest_free_slot.min(slot);
        *self.neurons.neuron_mut(slot) = MemoryNeuron::default();
        on_removed(MemoryNeuronRemoved {
            slot,
            birth_number: neuron.birth_number,
            was_long_term: neuron.is_long_term(),
            reason,
        });
        true
    }

    #[allow(clippy::needless_range_loop)] // the neurons are changed through `self`, which an iterator over the list would hold
    /// Last in the step: every listed short-term neuron that didn't match in this step loses 1, and goes at 0
    fn age(&mut self, now: u32, on_removed: &mut impl FnMut(MemoryNeuronRemoved)) {
        let listed = self.counters.short_term_listed as usize;
        let mut any_expired = false;
        for place in 0..listed {
            let neuron = self.neurons.neuron_mut(self.short_term[place]);
            if neuron.last_match != now {
                neuron.lifespan = neuron.lifespan.saturating_sub(1);
                any_expired |= neuron.lifespan == 0;
            }
        }
        if !any_expired {
            return;
        }
        // A short-term neuron never has a lifespan of 0 outside this pass, so those are the expired ones. They go in the order of their
        // birth numbers, whatever the order of the list is. The search repeats per neuron, which is cheap because few expire at once
        loop {
            let listed = self.counters.short_term_listed as usize;
            let mut first: Option<(u32, u32)> = None;
            for &slot in &self.short_term[..listed] {
                let neuron = self.neurons.neuron(slot);
                if neuron.lifespan == 0 && first.is_none_or(|(birth, _)| neuron.birth_number < birth) {
                    first = Some((neuron.birth_number, slot));
                }
            }
            match first {
                Some((_, slot)) => {
                    self.remove_neuron(slot, MemoryRemovalReason::Expired, on_removed);
                }
                None => break,
            }
        }
    }
}
