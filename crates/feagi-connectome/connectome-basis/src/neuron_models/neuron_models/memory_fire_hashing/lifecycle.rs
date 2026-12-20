//! The life of a memory neuron: created for a new pattern, grown when seen again, long-term, expired or removed to make room
//!
//! Plain functions over borrowed slices, without heap or locks, so the CPU engine and a chip run the same code.
//! The rules are those of the previous engine, except that each area has its own room, and that ties are always settled the same way.
use crate::neuron_models::neuron_models::memory_fire_hashing::pattern::PatternId;
use crate::neuron_models::neuron_models::memory_fire_hashing::pattern_index::PatternIndex;
use core::num::NonZeroU32;
use serde::{Deserialize, Serialize};

/// How many bursts after the burst of a pattern (`t`) its memory neuron fires: `t + 2`. The previous engine does this when it has time
/// to finish, as its recordings show (58 of 58 twin fires, 3 bursts after the source). The memory step of burst `t` runs at the start of burst
/// `t + 1`, so a caller that calls it there passes `MEMORY_FIRE_DELAY_BURSTS - 1` to [`MemoryNeuron::schedule_fire`], and calls
/// [`MemoryNeuron::take_due_fire`] after the step in every burst
pub const MEMORY_FIRE_DELAY_BURSTS: u8 = 2;

/// The state of a slot
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
enum MemoryNeuronState {
    /// The slot holds no neuron
    #[default]
    Free,
    /// Loses 1 of its lifespan in every burst it isn't matched
    ShortTerm,
    /// Stays until it is removed to make room, or by request
    LongTerm,
}

/// A memory neuron: what is saved with the brain. 40 bytes. Charge and refractory time for recall come with the neuron model, not here
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryNeuron {
    pattern: PatternId,
    /// Counts up per area and is never reused, so it tells a neuron from an earlier one in the same slot
    birth_number: u32,
    /// Bursts left before it expires. Frozen once long-term
    lifespan: u32,
    /// The area's clock when the pattern was last seen
    last_match: u32,
    matches: u32,
    /// The area's clock at creation
    created: u32,
    /// Added to the lifespan at each match, as set when the neuron was created, like the old core
    lifespan_growth: u32,
    /// The lifespan it started with. Needed by memory.forget
    initial_lifespan: u32,
    state: MemoryNeuronState,
    /// Bit 0: fires in this burst. Bit `n`: in `n` bursts. Moves down once per burst
    due_fires: u8,
}

impl MemoryNeuron {
    /// The pattern the neuron stands for
    pub const fn pattern(&self) -> PatternId {
        self.pattern
    }

    /// Its number within the area, counted up from the first neuron of the area
    pub const fn birth_number(&self) -> u32 {
        self.birth_number
    }

    /// Bursts it has left, if short-term
    pub const fn lifespan(&self) -> u32 {
        self.lifespan
    }

    /// How often its pattern was seen, counting the first time
    pub const fn matches(&self) -> u32 {
        self.matches
    }

    /// The clock of the area when the neuron was created
    pub const fn created(&self) -> u32 {
        self.created
    }

    /// The clock of the area when its pattern was seen last
    pub const fn last_match(&self) -> u32 {
        self.last_match
    }

    /// What the lifespan grows by at each match
    pub const fn lifespan_growth(&self) -> u32 {
        self.lifespan_growth
    }

    /// The lifespan at creation
    pub const fn initial_lifespan(&self) -> u32 {
        self.initial_lifespan
    }

    /// True if the slot holds a neuron
    pub const fn is_in_use(&self) -> bool {
        !matches!(self.state, MemoryNeuronState::Free)
    }

    /// True if the neuron is long-term
    pub const fn is_long_term(&self) -> bool {
        matches!(self.state, MemoryNeuronState::LongTerm)
    }

    /// False if the neuron was created in `burst` (a clock value of the area) or in one of the 65,535 bursts after it, which is as far as
    /// a window can reach back. A neuron may only replay fires from after its creation: the slot may have held another neuron when the
    /// fire happened. Asks for "recently created" rather than "older", as a long-term neuron can live for more
    /// bursts than half the clock holds
    pub const fn was_created_before(&self, burst: u32) -> bool {
        self.created.wrapping_sub(burst) > u16::MAX as u32
    }

    /// Makes the neuron fire in `bursts_ahead` bursts (0: in the burst whose `take_due_fire` comes next). Several can be pending. A
    /// value of 8 or more does nothing, because 8 bits is all that is kept
    pub fn schedule_fire(&mut self, bursts_ahead: u8) {
        if let Some(bit) = 1u8.checked_shl(u32::from(bursts_ahead)) {
            self.due_fires |= bit;
        }
    }

    /// True if the neuron fires in this burst. Moves every pending fire one burst closer. Call it once per burst
    pub fn take_due_fire(&mut self) -> bool {
        let is_due = self.due_fires & 1 != 0;
        self.due_fires >>= 1;
        is_due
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

/// What the area decides on, and what only the step changes. Not a defaults struct: the old core's defaults (20, 3 and 100) belong to
/// the converter
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemorySettings {
    /// The lifespan of a new neuron
    pub initial_lifespan: NonZeroU32,
    /// What a match adds to the lifespan of a short-term neuron, taken over by the neuron when it is created
    pub lifespan_growth: u32,
    /// A short-term neuron with at least this lifespan becomes long-term
    pub longterm_threshold: NonZeroU32,
    /// The most neurons the area may hold. None: as many as there are slots
    pub most_neurons: Option<NonZeroU32>,
    /// If false, a full area drops the new pattern. If true it removes one neuron
    pub makes_room: bool,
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

/// Counters of an area, next to the slots. Everything but the totals could be found from the slots (see `rebuild`), but a rebuild doesn't
/// know the clock or the birth numbers
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryCounters {
    next_birth_number: u32,
    clock: u32,
    in_use: u32,
    long_term: u32,
    short_term_listed: u32,
    lowest_free_slot: u32,
    slots_high_water: u32,
    evicted: u64,
    no_room: u64,
    blocked: u64,
    matched: u64,
}

impl MemoryCounters {
    /// The birth number the next new neuron gets
    pub const fn next_birth_number(&self) -> u32 {
        self.next_birth_number
    }

    /// Steps taken, which is the area's own time. Wraps
    pub const fn clock(&self) -> u32 {
        self.clock
    }

    /// Neurons in the area
    pub const fn in_use(&self) -> u32 {
        self.in_use
    }

    /// Long-term neurons
    pub const fn long_term(&self) -> u32 {
        self.long_term
    }

    /// Entries in the list of short-term slots
    pub const fn short_term_listed(&self) -> u32 {
        self.short_term_listed
    }

    /// No slot below this is free
    pub const fn lowest_free_slot(&self) -> u32 {
        self.lowest_free_slot
    }

    /// Every slot from here on is free: the highest slot ever in use, plus 1
    pub const fn slots_high_water(&self) -> u32 {
        self.slots_high_water
    }

    /// Neurons removed to make room, in total
    pub const fn evicted(&self) -> u64 {
        self.evicted
    }

    /// New patterns dropped because there was no room, in total
    pub const fn no_room(&self) -> u64 {
        self.no_room
    }

    /// New patterns dropped because the area was frozen or formation was blocked, in total
    pub const fn blocked(&self) -> u64 {
        self.blocked
    }

    /// Known patterns seen, in total
    pub const fn matched(&self) -> u64 {
        self.matched
    }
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
        if slots >= u32::MAX as usize || short_term.len() < slots || index.table_len() < PatternIndex::table_length(slots) {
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
