//! The life of a memory neuron in this engine, as functions over borrowed slices without heap or locks. As in the previous
//! engine, except that each area has its own room and ties are always settled the same way

use crate::basis::prelude::QuantizedElementBase;
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::pattern_index::PatternIndex;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::lifecycle::{
    MemoryCounters, MemoryNeuron, MemoryNeuronState, MemorySettings,
};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::pattern::PatternId;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::{wrapped, NMFeagiLegacyMemoryDataNeuronInternal, NMFeagiLegacyMemoryTrait};
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use core::marker::PhantomData;
use core::ops::Range;
use crate::basis::neurons::CorticalAreaNeuronPotential;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait;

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

    //region The long passes of a step. An engine with several threads splits them, with the same results

    /// Makes the listed neurons long-term that have the lifespan for it, and brings those that stay short-term to the front. Gives how many
    fn keep_short_term(&mut self, listed: &mut [FIQ::NeuronIndexCountQuant], threshold: wrapped::Period<NM::Period>) -> usize {
        keep_in_front(listed, |slot| stays_short_term(self, slot, threshold))
    }

    /// Takes a burst of life from the listed neurons, and brings those that live on to the front. Gives how many. The others follow in the
    /// order of their birth numbers
    fn age(&mut self, listed: &mut [FIQ::NeuronIndexCountQuant], now: u32) -> usize {
        let kept = keep_in_front(listed, |slot| outlives_burst(self, slot, now));
        listed[kept..].sort_unstable_by_key(|&slot| self.neuron(slot).birth_number);
        kept
    }

    /// The neuron that goes to make room: a listed short-term one, else a long-term one in the slots below `end`
    fn pick_victim(&self, listed: &[FIQ::NeuronIndexCountQuant], end: usize, now: u32) -> Option<MemoryVictim<FIQ>> {
        MemoryVictim::of(shortest_lived(self, listed, 0, now), || longest_unmatched(self, 0..end, now))
    }

    //endregion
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
            let listed = self.counters.short_term_listed;
            let kept = self
                .neurons
                .keep_short_term(&mut self.short_term[..listed as usize], settings.longterm_threshold) as u32;
            self.counters.long_term += NM::NeuronCount::quant_from_usize_unchecked((listed - kept) as usize);
            self.counters.short_term_listed = kept;
        }
        let outcome = match pattern {
            None => MemoryStepOutcome::NoPattern,
            Some(pattern) => self.see(pattern, settings, gate, now, &mut on_removed),
        };
        if !gate.is_frozen {
            let listed = self.counters.short_term_listed as usize;
            let kept = self.neurons.age(&mut self.short_term[..listed], now);
            self.counters.short_term_listed = kept as u32;
            // One after another: each changes the index and the counters the next one needs
            for place in kept..listed {
                self.free(self.short_term[place], MemoryRemovalReason::Expired, &mut on_removed);
            }
        }
        outcome
    }

    /// For reward-gated learning: long-term now, whatever the lifespan. False if the slot holds no short-term neuron. Only right before a
    /// `step` that isn't frozen, which takes it off the list and counts it, so the neuron doesn't age in it (the old core promotes before
    /// it ages, too)
    pub fn promote(&mut self, slot: FIQ::NeuronIndexCountQuant) -> bool {
        if slot.quant_to_usize() >= self.neurons.len() || self.neurons.neuron(slot).state != MemoryNeuronState::ShortTerm {
            return false;
        }
        self.neurons.neuron_mut(slot).state = MemoryNeuronState::LongTerm;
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

    /// Matches the pattern of this burst, or creates a neuron for it
    fn see(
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
                    let slot = match victim {
                        MemoryVictim::ShortTerm(place) => self.unlist_place(place),
                        MemoryVictim::LongTerm(slot) => slot,
                    };
                    self.free(slot, MemoryRemovalReason::MadeRoom, on_removed);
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
        debug_assert!(settings.initial_lifespan > wrapped::Period::QUANT_ZERO, "a new memory has a lifespan");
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

    fn pick_victim(&self, now: u32) -> Option<MemoryVictim<FIQ>> {
        // How many slots, from the first on, can hold a neuron
        let end = (self.counters.slots_high_water as usize).min(self.neurons.len());
        self.neurons
            .pick_victim(&self.short_term[..self.counters.short_term_listed as usize], end, now)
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
            self.unlist_place(place);
        }
    }

    /// Takes the slot at a place of the list off it. The last one takes its place
    fn unlist_place(&mut self, place: usize) -> FIQ::NeuronIndexCountQuant {
        let slot = self.short_term[place];
        self.counters.short_term_listed -= 1;
        self.short_term[place] = self.short_term[self.counters.short_term_listed as usize];
        slot
    }

    /// Frees a slot: index, list, counters and the neuron itself, with any fire that was due
    fn remove_neuron(
        &mut self,
        slot: FIQ::NeuronIndexCountQuant,
        reason: MemoryRemovalReason,
        on_removed: &mut impl FnMut(MemoryNeuronRemoved<FIQ>),
    ) -> bool {
        match self.neurons.neuron(slot).state {
            MemoryNeuronState::Free => return false,
            MemoryNeuronState::ShortTerm => self.unlist(slot),
            MemoryNeuronState::LongTerm => {}
        }
        self.free(slot, reason, on_removed);
        true
    }

    /// Frees the slot of a neuron that is off the list
    fn free(&mut self, slot: FIQ::NeuronIndexCountQuant, reason: MemoryRemovalReason, on_removed: &mut impl FnMut(MemoryNeuronRemoved<FIQ>)) {
        let neuron = *self.neurons.neuron(slot);
        let neurons = &*self.neurons;
        self.index.remove(slot, neuron.pattern, |other| neurons.neuron(other).pattern);
        if neuron.is_long_term() {
            self.counters.long_term -= NM::NeuronCount::QUANT_ONE;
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
    }
}

//region Rules for one short-term neuron or a part of an area

/// False if a listed neuron is long-term by its lifespan now, or was made so by [`MemoryArea::promote`]
pub(in crate::burst_cpu) fn stays_short_term<FIQ: FeagiIndexQuantization, NM: NMFeagiLegacyMemoryTrait>(
    neurons: &mut (impl MemoryNeuronSlots<FIQ, NM> + ?Sized),
    slot: FIQ::NeuronIndexCountQuant,
    threshold: wrapped::Period<NM::Period>,
) -> bool {
    let neuron = neurons.neuron_mut(slot);
    if neuron.lifespan >= threshold {
        neuron.state = MemoryNeuronState::LongTerm;
    }
    neuron.state == MemoryNeuronState::ShortTerm
}

/// Takes 1 off the lifespan of a short-term neuron that didn't match in this step. False if it is at 0 now
pub(in crate::burst_cpu) fn outlives_burst<FIQ: FeagiIndexQuantization, NM: NMFeagiLegacyMemoryTrait>(
    neurons: &mut (impl MemoryNeuronSlots<FIQ, NM> + ?Sized),
    slot: FIQ::NeuronIndexCountQuant,
    now: u32,
) -> bool {
    let neuron = neurons.neuron_mut(slot);
    if neuron.last_match == now {
        return true;
    }
    if neuron.lifespan > wrapped::Period::QUANT_ZERO {
        neuron.lifespan -= wrapped::Period::QUANT_ONE;
    }
    neuron.lifespan > wrapped::Period::QUANT_ZERO
}

/// Brings the entries that stay to the front, asking once for each, and gives how many there are. Neither they nor the others keep their order
pub(in crate::burst_cpu) fn keep_in_front<T: Copy>(part: &mut [T], mut stays: impl FnMut(T) -> bool) -> usize {
    let (mut place, mut end) = (0, part.len());
    // In most bursts all stay, so it runs to the next that goes. The last one not asked yet takes the place of that
    while let Some(next) = part[place..end].iter().position(|entry| !stays(*entry)) {
        place += next;
        end -= 1;
        part.swap(place, end);
    }
    end
}

/// A neuron that goes to make room for a new one
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryVictim<FIQ: FeagiIndexQuantization> {
    /// The place in the list of short-term neurons
    ShortTerm(usize),
    /// The slot
    LongTerm(FIQ::NeuronIndexCountQuant),
}

impl<FIQ: FeagiIndexQuantization> MemoryVictim<FIQ> {
    /// The one that [`shortest_lived`] found, or only without one the one that [`longest_unmatched`] finds
    pub(in crate::burst_cpu) fn of<S, L>(short_term: Option<(S, usize)>, long_term: impl FnOnce() -> Option<(L, usize)>) -> Option<Self> {
        match short_term {
            Some((_, place)) => Some(Self::ShortTerm(place)),
            None => long_term().map(|(_, slot)| Self::LongTerm(FIQ::NeuronIndexCountQuant::quant_from_usize_unchecked(slot))),
        }
    }
}

/// What of a candidate decides, lowest first, and its place
pub(in crate::burst_cpu) type Candidate<K> = Option<(K, usize)>;

/// The first of two candidates to go, `one` among equals
pub(in crate::burst_cpu) fn first_to_go<K: PartialOrd>(one: Candidate<K>, other: Candidate<K>) -> Candidate<K> {
    match (one, other) {
        (Some(one), Some(other)) => Some(if other.0 < one.0 { other } else { one }),
        (one, other) => one.or(other),
    }
}

/// The short-term neuron with the lowest (lifespan, birth number) in a part of the list, with its place in the list. Never one that matched
/// in this step. `first` is the place where the part starts
pub(in crate::burst_cpu) fn shortest_lived<FIQ: FeagiIndexQuantization, NM: NMFeagiLegacyMemoryTrait>(
    neurons: &(impl MemoryNeuronSlots<FIQ, NM> + ?Sized),
    part: &[FIQ::NeuronIndexCountQuant],
    first: usize,
    now: u32,
) -> Candidate<(wrapped::Period<NM::Period>, u32)> {
    let candidates = part.iter().enumerate().map(|(place, &slot)| {
        let neuron = neurons.neuron(slot);
        (neuron.last_match != now).then_some(((neuron.lifespan, neuron.birth_number), first + place))
    });
    candidates.fold(None, first_to_go)
}

/// The long-term neuron matched longest ago in some slots, the one with the lowest birth number among equals, with its slot. Never one
/// that matched in this step
pub(in crate::burst_cpu) fn longest_unmatched<FIQ: FeagiIndexQuantization, NM: NMFeagiLegacyMemoryTrait>(
    neurons: &(impl MemoryNeuronSlots<FIQ, NM> + ?Sized),
    slots: Range<usize>,
    now: u32,
) -> Candidate<(u32, u32)> {
    let candidates = slots.map(|slot| {
        let neuron = neurons.neuron(FIQ::NeuronIndexCountQuant::quant_from_usize_unchecked(slot));
        let can_go = neuron.state == MemoryNeuronState::LongTerm && neuron.last_match != now;
        // The longest ago is the lowest number
        can_go.then(|| ((u32::MAX - now.wrapping_sub(neuron.last_match), neuron.birth_number), slot))
    });
    candidates.fold(None, first_to_go)
}

//endregion

#[cfg(test)]
mod tests {
    use super::*;
    use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::pattern::{BurstFingerprint, FiringFingerprint, PatternWindow, PatternWindowPosition};
    use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::pattern::SourceKey;
    use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit as Model;
    use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy as Fiq;

    const SLOTS: usize = 40;

    /// Neurons, pattern index, short-term list and counters
    type Parts = (Vec<MemoryNeuron<Model>>, Vec<u32>, Vec<u32>, MemoryCounters<u32>);

    fn area(parts: &mut Parts) -> MemoryArea<'_, Fiq, Model, [MemoryNeuron<Model>]> {
        MemoryArea::new(&mut parts.0[..], PatternIndex::new(&mut parts.1).unwrap(), &mut parts.2, &mut parts.3).unwrap()
    }

    fn pattern(token: u64) -> Option<PatternId> {
        let mut fired = FiringFingerprint::default();
        fired.add(token);
        let mut burst = BurstFingerprint::default();
        burst.add_source(SourceKey::new(1), fired);
        PatternWindow::new(&mut [0; 1], &mut PatternWindowPosition::default()).push(burst)
    }

    /// Goes over the neurons in small parts, and over the list from its end
    struct InParts {
        neurons: Vec<MemoryNeuron<Model>>,
        size: usize,
    }

    impl MemoryNeuronSlots<Fiq, Model> for InParts {
        fn len(&self) -> usize {
            self.neurons.len()
        }

        fn neuron(&self, slot: u32) -> &MemoryNeuron<Model> {
            &self.neurons[slot as usize]
        }

        fn neuron_mut(&mut self, slot: u32) -> &mut MemoryNeuron<Model> {
            &mut self.neurons[slot as usize]
        }

        fn keep_short_term(&mut self, listed: &mut [u32], threshold: wrapped::Period<f32>) -> usize {
            listed.reverse();
            MemoryNeuronSlots::<Fiq, Model>::keep_short_term(&mut self.neurons[..], listed, threshold)
        }

        fn age(&mut self, listed: &mut [u32], now: u32) -> usize {
            listed.reverse();
            MemoryNeuronSlots::<Fiq, Model>::age(&mut self.neurons[..], listed, now)
        }

        fn pick_victim(&self, listed: &[u32], end: usize, now: u32) -> Option<MemoryVictim<Fiq>> {
            let parts = listed.chunks(self.size).enumerate();
            let short_term = parts.map(|(part, listed)| shortest_lived(self, listed, part * self.size, now));
            MemoryVictim::of(short_term.fold(None, first_to_go), || {
                let parts = (0..end).step_by(self.size).map(|first| first..end.min(first + self.size));
                parts.map(|slots| longest_unmatched(self, slots, now)).fold(None, first_to_go)
            })
        }
    }

    /// Going over an area in parts, and over its list in any order, does what one pass does
    #[test]
    fn a_step_in_parts_is_the_same_step() {
        let period = |bursts: f32| wrapped::Period::<f32>::new(bursts);
        let mut settings = MemorySettings::<Model> {
            initial_lifespan: period(25.0),
            lifespan_growth: period(9.0),
            longterm_threshold: period(60.0),
            most_neurons: None,
            makes_room: true,
        };
        let empty = vec![PatternIndex::<Fiq>::EMPTY; PatternIndex::<Fiq>::table_length(SLOTS)];
        let mut whole: Parts = (vec![MemoryNeuron::default(); SLOTS], empty, vec![0; SLOTS], MemoryCounters::default());
        let mut parted = whole.clone();
        let mut in_parts = InParts {
            neurons: whole.0.clone(),
            size: 1,
        };
        let (mut expired_at_once, mut long_term, mut made_room) = (0, 0, [0, 0]);
        for burst in 0..3_000u64 {
            // First the area has room, then short-term neurons make it, and in the end only long-term ones are there to go
            settings.most_neurons = (burst >= 1_000).then_some(8);
            settings.longterm_threshold = period(if burst < 2_000 { 60.0 } else { 1.0 });
            let mix = burst.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40;
            // Pauses in which nothing ages end with many that expire close together
            let gate = MemoryGate {
                is_frozen: burst % 200 > 180,
                is_formation_blocked: false,
            };
            // Three patterns come back often enough to become long-term, the others mostly expire
            let seen = match mix % 4 {
                0 => None,
                1 => pattern((mix >> 8) % 3),
                _ => pattern(3 + (mix >> 8) % 90),
            };
            // Neurons go now and then, else the long-term ones fill the area
            let forgotten = (burst % 20 == 0).then_some(((mix >> 4) % SLOTS as u64) as u32);
            let (mut gone, mut gone_in_parts) = (Vec::new(), Vec::new());

            let mut one = area(&mut whole);
            if let Some(slot) = forgotten {
                one.remove(slot, |_| ());
            }
            let outcome = one.step(seen, &settings, gate, |neuron| gone.push(neuron));

            let index = PatternIndex::new(&mut parted.1).unwrap();
            in_parts.size = 1 + burst as usize % 7;
            let mut memory = MemoryArea::new(&mut in_parts, index, &mut parted.2, &mut parted.3).unwrap();
            if let Some(slot) = forgotten {
                memory.remove(slot, |_| ());
            }
            let outcome_in_parts = memory.step(seen, &settings, gate, |neuron| gone_in_parts.push(neuron));

            assert_eq!(outcome, outcome_in_parts, "burst {burst}");
            assert_eq!(gone, gone_in_parts, "burst {burst}");
            assert_eq!((&whole.0, whole.3), (&in_parts.neurons, parted.3), "burst {burst}");
            let short_term = |parts: &Parts| {
                let mut listed = parts.2[..parts.3.short_term_listed as usize].to_vec();
                listed.sort_unstable();
                listed
            };
            assert_eq!(short_term(&whole), short_term(&parted), "burst {burst}");
            expired_at_once = expired_at_once.max(gone.iter().filter(|neuron| neuron.reason == MemoryRemovalReason::Expired).count());
            long_term = long_term.max(whole.3.long_term);
            for neuron in gone.iter().filter(|neuron| neuron.reason == MemoryRemovalReason::MadeRoom) {
                made_room[usize::from(neuron.was_long_term)] += 1;
            }
        }
        assert!(expired_at_once > 1 && long_term > 0, "{expired_at_once} expired, {long_term} long-term");
        assert!(
            made_room.iter().all(|made| *made > 100),
            "{made_room:?} short-term and long-term made room"
        );
    }
}
