//! Inputs on their way to neurons of areas entered by a delay longer than the shortest. Each neuron has a ring with a place per coming burst,
//! written only by that neuron. Each area keeps which place is the current burst; nothing depends on a burst count.

use super::connectome::{RayonDataNeuronInputSlotsCollection, RayonInputSlotQuant};
use crate::burst_cpu::shared_structs::{NeuronInputSlotIndex, NeuronInputSlots};
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::basis::collections::quant_indexed::quant_indexed::QuantIndexedVector;
use crate::basis::create_wrapped_quantized_unsigned_integer;
use crate::basis::neurons::CorticalAreaNeuronPotential;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::quantization::quantizable::DecimalQuantizationLevel;

create_wrapped_quantized_unsigned_integer!(
    /// Index of an area within those with delayed inputs
    pub DelayedInputsIndex
);

/// All areas with delayed inputs
#[cfg_attr(test, derive(Clone, Debug))]
pub struct RayonDelayedInputs<FIQ: FeagiIndexQuantization> {
    areas: QuantIndexedVector<DelayedInputsIndex<FIQ::CorticalAreaIndexCountQuant>, AreaWithDelayedInputs<FIQ>>,
}

#[cfg_attr(test, derive(Clone, Debug))]
struct AreaWithDelayedInputs<FIQ: FeagiIndexQuantization> {
    /// The first input slot of the area
    slots_start: usize,
    /// Of the synapse writing to each input slot of the area
    delays: Vec<SynapticDelay>,
    /// Places of the ring of each neuron. The longest delay into the area, in bursts
    ring_length: usize,
    /// The place of every ring that belongs to the burst being run, and between bursts to the next one
    now: usize,
    /// What is on its way, ring after ring. Only those of the quantization of the
    /// area's membrane potential are in use
    pending: RayonDataNeuronInputSlotsCollection<FIQ>,
    /// If there is any input at a place. Not told by `pending`, as inputs can cancel each other out
    has_pending: QuantIndexedVector<NeuronInputSlotIndex<FIQ::SynapseIndexCountQuant>, bool>,
}

impl<FIQ: FeagiIndexQuantization> AreaWithDelayedInputs<FIQ> {
    fn bytes_held(&self) -> usize {
        let pending = self.pending.float_16.len() * core::mem::size_of::<CorticalAreaNeuronPotential<half::f16>>()
            + self.pending.bfloat_16.len() * core::mem::size_of::<CorticalAreaNeuronPotential<half::bf16>>()
            + self.pending.float_32.len() * core::mem::size_of::<CorticalAreaNeuronPotential<f32>>()
            + self.pending.float_64.len() * core::mem::size_of::<CorticalAreaNeuronPotential<f64>>();
        pending + self.has_pending.len() * core::mem::size_of::<bool>() + self.delays.len() * core::mem::size_of::<SynapticDelay>()
    }
}

impl<FIQ: FeagiIndexQuantization> Default for RayonDelayedInputs<FIQ> {
    fn default() -> Self {
        Self {
            areas: QuantIndexedVector::default(),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> RayonDelayedInputs<FIQ> {
    /// Moves the rings of each area on to the next burst. Must run once in every burst, after `take_arriving`
    pub fn move_rings_on(&mut self) {
        for area in self.areas.store_mut().iter_mut() {
            area.now = (area.now + 1) % area.ring_length;
        }
    }

    /// Stores this burst's input at its arrival place, then returns what arrives now (sum, and whether any). `neuron` is the index in its area.
    /// Must run once per burst for every neuron of the area, and not for the same one in parallel!
    // Not inlined, so that the loop over the neurons of all other areas stays as small as it was
    #[inline(never)]
    pub fn take_arriving<Q: RayonInputSlotQuant>(
        &self,
        area: DelayedInputsIndex<FIQ::CorticalAreaIndexCountQuant>,
        neuron: usize,
        inputs: &NeuronInputSlots<FIQ>,
        slots: &RayonDataNeuronInputSlotsCollection<FIQ>,
    ) -> (CorticalAreaNeuronPotential<Q>, bool) {
        let area = self.areas.get(area).unwrap();
        let slots = Q::input_slots(slots);
        // Read once: in the loop they would be read again for every place
        let (now, ring_length) = (area.now, area.ring_length);
        let ring_start = neuron * ring_length;
        // `bursts` from now, where 1 arrives now. Never more than the ring is long, so none is in two bursts at once
        let place = |bursts: usize| {
            NeuronInputSlotIndex::<FIQ::SynapseIndexCountQuant>::quant_from_usize_unchecked(ring_start + (now + bursts) % ring_length)
        };
        // SAFETY: every neuron has places of its own
        let at = |place| unsafe { (Q::input_slots(&area.pending).get_mut_par(place), area.has_pending.get_mut_par(place)) };

        let start = inputs.start.quant_to_usize();
        for slot in start..start + inputs.count.quant_to_usize() {
            let input = *slots.get(NeuronInputSlotIndex::quant_from_usize_unchecked(slot)).unwrap();
            if input != CorticalAreaNeuronPotential::QUANT_ZERO {
                let (pending, has_pending) = at(place(usize::from(area.delays[slot - area.slots_start].bursts())));
                *pending += input;
                *has_pending = true;
            }
        }

        let (pending, has_pending) = at(place(1));
        (
            core::mem::replace(pending, CorticalAreaNeuronPotential::QUANT_ZERO),
            core::mem::take(has_pending),
        )
    }

    /// Empties one neuron's ring so input on its way doesn't reach a successor in the slot; no-op without places.
    /// # Safety
    /// Call in a phase where no neuron of the area takes input (not phase 6), with no other task touching this neuron.
    pub unsafe fn forget_neuron<Q: RayonInputSlotQuant>(&self, area: DelayedInputsIndex<FIQ::CorticalAreaIndexCountQuant>, neuron: usize) {
        let Some(area) = self.areas.get(area) else {
            return;
        };
        let ring_start = neuron * area.ring_length;
        if ring_start + area.ring_length > area.has_pending.len() {
            return;
        }
        for place in ring_start..ring_start + area.ring_length {
            let place = NeuronInputSlotIndex::<FIQ::SynapseIndexCountQuant>::quant_from_usize_unchecked(place);
            // SAFETY: every neuron has places of its own, and the caller makes sure nothing else uses them now
            unsafe {
                *Q::input_slots(&area.pending).get_mut_par(place) = CorticalAreaNeuronPotential::QUANT_ZERO;
                *area.has_pending.get_mut_par(place) = false;
            }
        }
    }

    /// Adds an area, or changes the input slots of one. What is on its way to it stays so, which is why its
    /// rings only ever get longer. Does not check if all places of its neurons can be indexed!
    pub fn lay_out_area(
        &mut self,
        area: Option<DelayedInputsIndex<FIQ::CorticalAreaIndexCountQuant>>,
        level: DecimalQuantizationLevel,
        neurons: usize,
        slots_start: usize,
        delays: Vec<SynapticDelay>,
        longest_delay: SynapticDelay,
    ) -> Option<DelayedInputsIndex<FIQ::CorticalAreaIndexCountQuant>> {
        let old_ring_length = area.and_then(|index| self.areas.get(index)).map_or(0, |old| old.ring_length);
        let ring_length = usize::from(longest_delay.bursts()).max(old_ring_length);
        let mut new = AreaWithDelayedInputs {
            slots_start,
            delays,
            ring_length,
            now: 0,
            pending: Default::default(),
            has_pending: QuantIndexedVector::new_uniform(NeuronInputSlotIndex::quant_from_usize_unchecked(neurons * ring_length), false),
        };
        new.pending.grow(level, neurons * ring_length);
        let Some(index) = area else {
            return self.areas.push(new).ok();
        };

        let old = self.areas.get_mut(index)?;
        // Any place will do for the next burst, as long as what arrives moves along with it
        new.now = old.now;
        let (old_ring_length, old_now, now) = (old.ring_length, old.now, new.now);
        let moves = (0..neurons).flat_map(|neuron| {
            (1..=old_ring_length).map(move |bursts| {
                let from = neuron * old_ring_length + (old_now + bursts) % old_ring_length;
                (from, neuron * ring_length + (now + bursts) % ring_length)
            })
        });
        new.pending.copy_from(level, &old.pending, moves.clone());
        moves.for_each(|(from, to)| new.has_pending.store_mut()[to] = old.has_pending.store()[from]);
        *old = new;
        Some(index)
    }

    /// Cuts an area out. Those behind it move up by one
    #[cfg(feature = "allow-reshape-edits")]
    pub fn remove_area(&mut self, area: DelayedInputsIndex<FIQ::CorticalAreaIndexCountQuant>) {
        self.areas.store_mut().remove(area.quant_to_usize());
    }

    /// Starts the rings of an area over for `neurons` neurons: nothing is on its way, whatever the number of neurons was. The slots and
    /// the length of the rings stay, so the lay-out that follows finds the area as it was
    #[cfg(feature = "allow-reshape-edits")]
    pub fn restart_area(&mut self, area: DelayedInputsIndex<FIQ::CorticalAreaIndexCountQuant>, level: DecimalQuantizationLevel, neurons: usize) {
        if let Some(area) = self.areas.get_mut(area) {
            let places = neurons * area.ring_length;
            area.pending = Default::default();
            area.pending.grow(level, places);
            area.has_pending = QuantIndexedVector::new_uniform(NeuronInputSlotIndex::quant_from_usize_unchecked(places), false);
        }
    }

    /// How long the rings of an area are now, in bursts. 0 for an area without
    #[cfg(feature = "allow-reshape-edits")]
    pub fn ring_length_of(&self, area: Option<DelayedInputsIndex<FIQ::CorticalAreaIndexCountQuant>>) -> usize {
        area.and_then(|index| self.areas.get(index)).map_or(0, |area| area.ring_length)
    }

    /// How many areas have rings
    #[cfg(test)]
    pub fn number_of_areas(&self) -> usize {
        self.areas.len()
    }

    /// Of an area with rings: the length of its rings, the places of all its neurons, the places pending can hold, the number of its delays, and
    /// where its input slots start
    #[cfg(test)]
    pub fn shape_of(&self, area: DelayedInputsIndex<FIQ::CorticalAreaIndexCountQuant>, level: DecimalQuantizationLevel) -> Option<(usize, usize, usize, usize, usize)> {
        let area = self.areas.get(area)?;
        Some((area.ring_length, area.has_pending.len(), area.pending.len_of(level)?, area.delays.len(), area.slots_start))
    }

    /// What the rings and delays of all areas take, from the lengths of what they hold
    pub fn bytes_held(&self) -> usize {
        self.areas.store().iter().map(AreaWithDelayedInputs::bytes_held).sum()
    }

    /// The part of [`Self::bytes_held`] that is one area's. 0 for an area without rings
    #[cfg(feature = "allow-reshape-edits")]
    pub fn bytes_of_area(&self, area: Option<DelayedInputsIndex<FIQ::CorticalAreaIndexCountQuant>>) -> usize {
        area.and_then(|index| self.areas.get(index)).map_or(0, AreaWithDelayedInputs::bytes_held)
    }
}

/// What the rings and delays of an area take, for the bytes a step is about to add: `neurons` neurons with rings of `ring_length` places,
/// and a delay for each of `slots` input slots
#[cfg(feature = "allow-reshape-edits")]
pub fn bytes_of_rings(level: DecimalQuantizationLevel, neurons: usize, ring_length: usize, slots: usize) -> usize {
    let potential = match level {
        DecimalQuantizationLevel::F16 => core::mem::size_of::<CorticalAreaNeuronPotential<half::f16>>(),
        DecimalQuantizationLevel::BF16 => core::mem::size_of::<CorticalAreaNeuronPotential<half::bf16>>(),
        DecimalQuantizationLevel::F32 => core::mem::size_of::<CorticalAreaNeuronPotential<f32>>(),
        DecimalQuantizationLevel::F64 => core::mem::size_of::<CorticalAreaNeuronPotential<f64>>(),
        DecimalQuantizationLevel::StorageF8 => 0,
    };
    neurons.saturating_mul(ring_length).saturating_mul(potential + core::mem::size_of::<bool>())
        + slots.saturating_mul(core::mem::size_of::<SynapticDelay>())
}
