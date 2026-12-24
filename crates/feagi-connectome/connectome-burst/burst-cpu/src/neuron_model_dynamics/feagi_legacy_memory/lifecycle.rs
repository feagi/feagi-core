//! The life of a memory neuron in this engine, as functions over borrowed slices without heap or locks. As in the previous
//! engine, except that each area has its own room and ties are always settled the same way

use feagi_basis::prelude::QuantizedElementBase;
use crate::neuron_model_dynamics::feagi_legacy_memory::pattern_index::PatternIndex;
use connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::lifecycle::{
    MemoryCounters, MemoryNeuron, MemoryNeuronState, MemorySettings,
};
use connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::pattern::PatternId;
use connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::{wrapped, NMFeagiLegacyMemoryDataNeuronInternal, NMFeagiLegacyMemoryTrait};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use core::marker::PhantomData;
use feagi_basis::neurons::CorticalAreaNeuronPotential;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait;

/// A memory neuron fires this many bursts after the burst of its pattern, as in the previous engine. The memory step runs one
/// burst later, so it passes one less to [`MemoryNeuronDynamics::schedule_fire`] and calls [`MemoryNeuronDynamics::take_due_fire`] every burst
pub const MEMORY_FIRE_DELAY_BURSTS: u8 = 2;

/// What a memory neuron does with its pending fires
pub trait MemoryNeuronDynamics {
    /// Makes the neuron fire in `bursts_ahead` bursts (0: in the burst whose `take_due_fire` comes next). Several can be pending. A
    /// value of 8 or more does nothing, because 8 bits is all that is kept
    fn schedule_fire(&mut self, bursts_ahead: u8);

    /// True if the neuron fires in this burst. Moves every pending fire one burst closer. Call it once per burst
    fn take_due_fire(&mut self) -> bool;

    /// False if created at clock value `burst` or in the 65,535 bursts after it: such a fire may be of the slot's previous neuron
    fn was_created_before(&self, burst: u32) -> bool;
}

impl<NM: NMFeagiLegacyMemoryTrait> MemoryNeuronDynamics for MemoryNeuron<NM> {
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

    #[inline]
    fn was_created_before(&self, burst: u32) -> bool {
        self.created.wrapping_sub(burst) > u16::MAX as u32
    }
}

/// What a memory neuron does with its recall
pub trait MemoryRecallDynamics {
    /// Forgets all recall: charge, rest and fire count. The memory stays. Used when a slot gets a new neuron or loses its own, so that a
    /// new neuron can't inherit what the last one collected
    fn reset_recall(&mut self);
}

impl<NM: NMFeagiLegacyMemoryTrait> MemoryRecallDynamics for NMFeagiLegacyMemoryDataNeuronInternal<NM> {
    #[inline]
    fn reset_recall(&mut self) {
        self.charge = CorticalAreaNeuronPotential::QUANT_ZERO;
        self.refractory_countdown = wrapped::Period::QUANT_ZERO;
        self.consecutive_fires = NM::FireCount::QUANT_ZERO;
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
pub struct MemoryNeuronRemoved<FIQ: FeagiIndexQuantization> {
    pub slot: FIQ::NeuronIndexCountQuant,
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
pub enum MemoryStepOutcome<FIQ: FeagiIndexQuantization> {
    /// There was no pattern
    NoPattern,
    /// The slot of the neuron that matched
    Matched(FIQ::NeuronIndexCountQuant),
    /// The slot of the neuron that was created
    Created(FIQ::NeuronIndexCountQuant),
    /// A new pattern, but the area is frozen or formation is blocked
    Blocked,
    /// A new pattern, but there was no room and none could be made
    NoRoom,
}

/// Where the neurons of an area are kept. The CPU engine keeps a neuron inside its own data, a chip may keep a plain array
pub trait MemoryNeuronSlots<FIQ: FeagiIndexQuantization, NM: NMFeagiLegacyMemoryTrait> {
    /// The number of slots
    fn len(&self) -> usize;
    /// A slot. Slots are below `len`
    fn neuron(&self, slot: FIQ::NeuronIndexCountQuant) -> &MemoryNeuron<NM>;
    /// A slot, to change
    fn neuron_mut(&mut self, slot: FIQ::NeuronIndexCountQuant) -> &mut MemoryNeuron<NM>;
    /// True if there are no slots
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl<FIQ: FeagiIndexQuantization, NM: NMFeagiLegacyMemoryTrait> MemoryNeuronSlots<FIQ, NM> for [MemoryNeuron<NM>] {
    fn len(&self) -> usize {
        <[MemoryNeuron<NM>]>::len(self)
    }

    fn neuron(&self, slot: FIQ::NeuronIndexCountQuant) -> &MemoryNeuron<NM> {
        &self[slot.quant_to_usize()]
    }

    fn neuron_mut(&mut self, slot: FIQ::NeuronIndexCountQuant) -> &mut MemoryNeuron<NM> {
        &mut self[slot.quant_to_usize()]
    }
}

/// The memory of one area, borrowed from wherever an engine keeps it
pub struct MemoryArea<'a, FIQ: FeagiIndexQuantization, NM: NMFeagiLegacyMemoryTrait, S: MemoryNeuronSlots<FIQ, NM> + ?Sized> {
    neurons: &'a mut S,
    index: PatternIndex<'a, FIQ>,
    /// Slots of the short-term neurons. The first `short_term_listed` entries count. Order doesn't matter
    short_term: &'a mut [FIQ::NeuronIndexCountQuant],
    counters: &'a mut MemoryCounters<NM::NeuronCount>,
    model: PhantomData<NM>,
}

impl<'a, FIQ: FeagiIndexQuantization, NM: NMFeagiLegacyMemoryTrait, S: MemoryNeuronSlots<FIQ, NM> + ?Sized> MemoryArea<'a, FIQ, NM, S> {
    /// The most slots an area can have: every slot needs an index below the one that marks a free table entry, the model's count type must
    /// hold the number of neurons, and the counters keep slot numbers as `u32`
    pub const MOST_SLOTS: usize = {
        let index = <FIQ::NeuronIndexCountQuant as QuantizedUnsignedIntegerTrait>::QUANT_MAX_USIZE;
        let count = <NM::NeuronCount as QuantizedUnsignedIntegerTrait>::QUANT_MAX_USIZE;
        let held = if index < count { index } else { count };
        if held < u32::MAX as usize {
            held
        } else {
            u32::MAX as usize - 1
        }
    };

    /// Borrows the parts of an area. None if they don't fit: the index must have at least `PatternIndex::table_length(slots)` entries
    /// and the list at least as many entries as there are slots, so that nothing can run out while the brain runs
    pub fn new(
        neurons: &'a mut S,
        index: PatternIndex<'a, FIQ>,
        short_term: &'a mut [FIQ::NeuronIndexCountQuant],
        counters: &'a mut MemoryCounters<NM::NeuronCount>,
    ) -> Option<Self> {
        let slots = neurons.len();
        if slots > Self::MOST_SLOTS || short_term.len() < slots || index.table_len() < PatternIndex::<FIQ>::table_length(slots) {
            return None;
        }
        Some(Self {
            neurons,
            index,
            short_term,
            counters,
            model: PhantomData,
        })
    }

    /// One burst: promote, match or create, age. `on_removed` is called for every neuron that goes, in the order of their birth numbers
    /// within the part of the step that removed them. Nothing allocates
    pub fn step(
        &mut self,
        pattern: Option<PatternId>,
        settings: &MemorySettings<NM>,
        gate: MemoryGate,
        mut on_removed: impl FnMut(MemoryNeuronRemoved<FIQ>),
    ) -> MemoryStepOutcome<FIQ> {
        self.counters.clock = self.counters.clock.wrapping_add(1);
        let now = self.counters.clock;
        if !gate.is_frozen {
            self.convert_to_long_term(settings.longterm_threshold);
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
    pub fn promote(&mut self, slot: FIQ::NeuronIndexCountQuant) -> bool {
        if slot.quant_to_usize() >= self.neurons.len() || self.neurons.neuron(slot).state != MemoryNeuronState::ShortTerm {
            return false;
        }
        self.unlist(slot);
        self.neurons.neuron_mut(slot).state = MemoryNeuronState::LongTerm;
        self.counters.long_term += NM::NeuronCount::QUANT_ONE;
        true
    }

    /// Removes a neuron on request. False if the slot holds none
    pub fn remove(&mut self, slot: FIQ::NeuronIndexCountQuant, mut on_removed: impl FnMut(MemoryNeuronRemoved<FIQ>)) -> bool {
        if slot.quant_to_usize() >= self.neurons.len() {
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
        let mut in_use = NM::NeuronCount::QUANT_ZERO;
        let mut long_term = NM::NeuronCount::QUANT_ZERO;
        let mut high_water = 0u32;
        let mut lowest_free = None;
        for place in 0..slots {
            let slot = Self::slot(place as usize);
            let neuron = *self.neurons.neuron(slot);
            match neuron.state {
                MemoryNeuronState::Free => {
                    lowest_free.get_or_insert(place);
                    continue;
                }
                MemoryNeuronState::ShortTerm => {
                    self.short_term[listed as usize] = slot;
                    listed += 1;
                }
                MemoryNeuronState::LongTerm => long_term += NM::NeuronCount::QUANT_ONE,
            }
            in_use += NM::NeuronCount::QUANT_ONE;
            high_water = place + 1;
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
    fn convert_to_long_term(&mut self, threshold: wrapped::Period<NM::Period>) {
        let listed = self.counters.short_term_listed as usize;
        let mut kept = 0;
        for place in 0..listed {
            let slot = self.short_term[place];
            let neuron = self.neurons.neuron_mut(slot);
            if neuron.lifespan >= threshold {
                neuron.state = MemoryNeuronState::LongTerm;
                self.counters.long_term += NM::NeuronCount::QUANT_ONE;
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
        settings: &MemorySettings<NM>,
        gate: MemoryGate,
        now: u32,
        on_removed: &mut impl FnMut(MemoryNeuronRemoved<FIQ>),
    ) -> MemoryStepOutcome<FIQ> {
        let neurons = &*self.neurons;
        let known = self.index.find(pattern, |slot| neurons.neuron(slot).pattern);
        match known {
            Some(slot) => {
                self.counters.matched = self.counters.matched.saturating_add(1);
                if !gate.is_frozen {
                    let neuron = self.neurons.neuron_mut(slot);
                    neuron.last_match = now;
                    neuron.matches = neuron.matches.saturating_add(1);
                    if neuron.state == MemoryNeuronState::ShortTerm {
                        // Stops where taking 1 off would no longer change the number
                        let most = wrapped::Period::const_new(<NM::Period as QuantizedDecimalUnwrappedTrait>::MAX_CONSECUTIVE_INTEGER);
                        let room = most - neuron.lifespan;
                        neuron.lifespan = if neuron.lifespan_growth < room {
                            neuron.lifespan + neuron.lifespan_growth
                        } else {
                            most
                        };
                    }
                }
                MemoryStepOutcome::Matched(slot)
            }
            None if gate.is_frozen || gate.is_formation_blocked => {
                self.counters.blocked = self.counters.blocked.saturating_add(1);
                MemoryStepOutcome::Blocked
            }
            None => self.create(pattern, settings, now, on_removed),
        }
    }

    fn create(
        &mut self,
        pattern: PatternId,
        settings: &MemorySettings<NM>,
        now: u32,
        on_removed: &mut impl FnMut(MemoryNeuronRemoved<FIQ>),
    ) -> MemoryStepOutcome<FIQ> {
        let slots = self.neurons.len();
        let limit = match settings.most_neurons {
            Some(most) => usize::try_from(most.quant_to_u64_unchecked()).unwrap_or(usize::MAX).min(slots),
            None => slots,
        };
        if self.counters.in_use.quant_to_usize() >= limit {
            if !settings.makes_room {
                self.counters.no_room = self.counters.no_room.saturating_add(1);
                return MemoryStepOutcome::NoRoom;
            }
            // One neuron goes and one comes, also in an area that holds more than its limit (the limit was lowered): the number of neurons
            // stays the same until short-term neurons expire, as in the old core
            match self.pick_victim(now) {
                Some(victim) => {
                    self.remove_neuron(victim, MemoryRemovalReason::MadeRoom, on_removed);
                    self.counters.evicted = self.counters.evicted.saturating_add(1);
                }
                None => {
                    self.counters.no_room = self.counters.no_room.saturating_add(1);
                    return MemoryStepOutcome::NoRoom;
                }
            }
        }
        let Some(slot) = self.take_lowest_free_slot() else {
            self.counters.no_room = self.counters.no_room.saturating_add(1);
            return MemoryStepOutcome::NoRoom;
        };
        *self.neurons.neuron_mut(slot) = MemoryNeuron {
            pattern,
            birth_number: self.counters.next_birth_number,
            lifespan: settings.initial_lifespan,
            last_match: now,
            matches: 1,
            created: now,
            lifespan_growth: settings.lifespan_growth,
            initial_lifespan: settings.initial_lifespan,
            state: MemoryNeuronState::ShortTerm,
            due_fires: 0,
        };
        // The birth number wraps after four billion neurons of one area; an area that old has other problems
        self.counters.next_birth_number = self.counters.next_birth_number.wrapping_add(1);
        self.index.insert(slot, pattern);
        let listed = self.counters.short_term_listed as usize;
        self.short_term[listed] = slot;
        self.counters.short_term_listed += 1;
        self.counters.in_use += NM::NeuronCount::QUANT_ONE;
        self.counters.slots_high_water = self.counters.slots_high_water.max(slot.quant_to_usize() as u32 + 1);
        MemoryStepOutcome::Created(slot)
    }

    /// The neuron that goes to make room: the short-term one with the lowest (lifespan, birth number), else the long-term one matched
    /// longest ago (lowest birth number among equals). Never one that matched in this step
    fn pick_victim(&self, now: u32) -> Option<FIQ::NeuronIndexCountQuant> {
        let listed = self.counters.short_term_listed as usize;
        let mut best_short: Option<(wrapped::Period<NM::Period>, u32, FIQ::NeuronIndexCountQuant)> = None;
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
        let mut best_long: Option<(u32, u32, FIQ::NeuronIndexCountQuant)> = None;
        for slot in (0..end).map(Self::slot) {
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
    fn take_lowest_free_slot(&mut self) -> Option<FIQ::NeuronIndexCountQuant> {
        let slots = self.neurons.len() as u32;
        let mut slot = self.counters.lowest_free_slot;
        while slot < slots {
            if !self.neurons.neuron(Self::slot(slot as usize)).is_in_use() {
                self.counters.lowest_free_slot = slot + 1;
                return Some(Self::slot(slot as usize));
            }
            slot += 1;
        }
        self.counters.lowest_free_slot = slots;
        None
    }

    /// The index of a slot below the number of slots, which `new` has checked to fit
    fn slot(place: usize) -> FIQ::NeuronIndexCountQuant {
        <FIQ::NeuronIndexCountQuant as QuantizedUnsignedIntegerTrait>::quant_from_usize_unchecked(place)
    }

    /// Takes a slot off the list of short-term slots
    fn unlist(&mut self, slot: FIQ::NeuronIndexCountQuant) {
        let listed = self.counters.short_term_listed as usize;
        if let Some(place) = self.short_term[..listed].iter().position(|&entry| entry == slot) {
            self.short_term[place] = self.short_term[listed - 1];
            self.counters.short_term_listed -= 1;
        }
    }

    /// Frees a slot: index, list, counters and the neuron itself, with any fire that was due
    fn remove_neuron(
        &mut self,
        slot: FIQ::NeuronIndexCountQuant,
        reason: MemoryRemovalReason,
        on_removed: &mut impl FnMut(MemoryNeuronRemoved<FIQ>),
    ) -> bool {
        let neuron = *self.neurons.neuron(slot);
        if !neuron.is_in_use() {
            return false;
        }
        let neurons = &*self.neurons;
        self.index.remove(slot, neuron.pattern, |other| neurons.neuron(other).pattern);
        if neuron.is_long_term() {
            self.counters.long_term -= NM::NeuronCount::QUANT_ONE;
        } else {
            self.unlist(slot);
        }
        self.counters.in_use -= NM::NeuronCount::QUANT_ONE;
        self.counters.lowest_free_slot = self.counters.lowest_free_slot.min(slot.quant_to_usize() as u32);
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
    fn age(&mut self, now: u32, on_removed: &mut impl FnMut(MemoryNeuronRemoved<FIQ>)) {
        let listed = self.counters.short_term_listed as usize;
        let mut any_expired = false;
        for place in 0..listed {
            let neuron = self.neurons.neuron_mut(self.short_term[place]);
            if neuron.last_match != now {
                if neuron.lifespan > wrapped::Period::QUANT_ZERO {
                    neuron.lifespan -= wrapped::Period::QUANT_ONE;
                }
                any_expired |= neuron.lifespan <= wrapped::Period::QUANT_ZERO;
            }
        }
        if !any_expired {
            return;
        }
        // A short-term neuron never has a lifespan of 0 outside this pass, so those are the expired ones. They go in the order of their
        // birth numbers, whatever the order of the list is. The search repeats per neuron, which is cheap because few expire at once
        loop {
            let listed = self.counters.short_term_listed as usize;
            let mut first: Option<(u32, FIQ::NeuronIndexCountQuant)> = None;
            for &slot in &self.short_term[..listed] {
                let neuron = self.neurons.neuron(slot);
                if neuron.lifespan <= wrapped::Period::QUANT_ZERO && first.is_none_or(|(birth, _)| neuron.birth_number < birth) {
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
