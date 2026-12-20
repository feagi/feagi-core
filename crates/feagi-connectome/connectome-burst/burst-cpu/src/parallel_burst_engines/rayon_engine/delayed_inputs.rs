//! Inputs on their way to neurons, for the areas a mapping with a longer delay than the shortest enters.
//! Nothing is stored or done for the others.
//!
//! Synapses don't know of delays: each writes to its input slot in the burst its source fires. Every
//! neuron of such an area has a ring with a place for each of the next bursts. It moves what is in its
//! slots to the place of the burst it arrives in, and takes what arrives now. So only the neuron itself
//! writes to its ring, and what a synapse sends is fixed when its source fires.
//!
//! Which place belongs to which burst follows from the number of bursts run, so nothing has to move on
//! after a burst

use super::connectome::{RayonDataNeuronInputSlotsCollection, RayonInputSlotQuant};
use crate::shared_structs::{NeuronInputSlotIndex, NeuronInputSlots};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use feagi_basis::collections::quant_indexed::quant_indexed::QuantIndexedVector;
use feagi_basis::create_wrapped_quantized_unsigned_integer;
use feagi_basis::neurons::CorticalAreaNeuronPotential;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::quantization::quantizable::DecimalQuantizationLevel;

create_wrapped_quantized_unsigned_integer!(
    /// Index of an area within those with delayed inputs
    pub DelayedInputsIndex
);

/// All areas with delayed inputs
pub struct RayonDelayedInputs<FIQ: FeagiIndexQuantization> {
    areas: QuantIndexedVector<DelayedInputsIndex<FIQ::CorticalAreaIndexCountQuant>, AreaWithDelayedInputs<FIQ>>,
}

struct AreaWithDelayedInputs<FIQ: FeagiIndexQuantization> {
    /// The first input slot of the area
    slots_start: usize,
    /// Of the synapse writing to each input slot of the area
    delays: Vec<SynapticDelay>,
    /// Places of the ring of each neuron. The longest delay into the area, in bursts
    ring_length: usize,
    /// What is on its way, ring after ring. Only those of the quantization of the
    /// area's membrane potential are in use
    pending: RayonDataNeuronInputSlotsCollection<FIQ>,
    /// If there is any input at a place. Not told by `pending`, as inputs can cancel each other out
    has_pending: QuantIndexedVector<NeuronInputSlotIndex<FIQ::SynapseIndexCountQuant>, bool>,
}

impl<FIQ: FeagiIndexQuantization> Default for RayonDelayedInputs<FIQ> {
    fn default() -> Self {
        Self {
            areas: QuantIndexedVector::default(),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> RayonDelayedInputs<FIQ> {
    /// Moves what the synapses of a neuron sent in this burst to where it arrives, then takes what arrives
    /// now: the sum, and if there was any input. `neuron` is its index within the area, `bursts_run` doesn't
    /// count the current burst. Must run once per burst for every neuron of the area, and not for the same one
    /// in parallel!
    // Not inlined, so that the loop over the neurons of all other areas stays as small as it was
    #[inline(never)]
    pub fn take_arriving<Q: RayonInputSlotQuant>(
        &self,
        area: DelayedInputsIndex<FIQ::CorticalAreaIndexCountQuant>,
        neuron: usize,
        bursts_run: u64,
        inputs: &NeuronInputSlots<FIQ>,
        slots: &RayonDataNeuronInputSlotsCollection<FIQ>,
    ) -> (CorticalAreaNeuronPotential<Q>, bool) {
        let area = self.areas.get(area).unwrap();
        let slots = Q::input_slots(slots);
        let ring_start = neuron * area.ring_length;
        let now = area.place_in_ring(bursts_run);
        // `bursts` from now, where 1 arrives now. Never more than the ring is long, so none is in two bursts at once
        let place = |bursts: usize| {
            NeuronInputSlotIndex::<FIQ::SynapseIndexCountQuant>::quant_from_usize_unchecked(ring_start + (now + bursts) % area.ring_length)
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
        bursts_run: u64,
    ) -> Option<DelayedInputsIndex<FIQ::CorticalAreaIndexCountQuant>> {
        let old_ring_length = area.and_then(|index| self.areas.get(index)).map_or(0, |old| old.ring_length);
        let ring_length = usize::from(longest_delay.bursts()).max(old_ring_length);
        let mut new = AreaWithDelayedInputs {
            slots_start,
            delays,
            ring_length,
            pending: Default::default(),
            has_pending: QuantIndexedVector::new_uniform(NeuronInputSlotIndex::quant_from_usize_unchecked(neurons * ring_length), false),
        };
        new.pending.grow(level, neurons * ring_length);
        let Some(index) = area else {
            return self.areas.push(new).ok();
        };

        let old = self.areas.get_mut(index)?;
        let (old_ring_length, old_now, now) = (old.ring_length, old.place_in_ring(bursts_run), new.place_in_ring(bursts_run));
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

    /// Drops everything on its way to an area
    // TODO call this from the reset of an area, once there is one
    #[allow(dead_code)]
    pub fn forget_area(&mut self, area: DelayedInputsIndex<FIQ::CorticalAreaIndexCountQuant>) {
        if let Some(area) = self.areas.get_mut(area) {
            area.pending.clear();
            area.has_pending.store_mut().fill(false);
        }
    }
}

impl<FIQ: FeagiIndexQuantization> AreaWithDelayedInputs<FIQ> {
    /// The place of every ring that belongs to the burst running after this many others
    #[inline]
    fn place_in_ring(&self, bursts_run: u64) -> usize {
        (bursts_run % self.ring_length as u64) as usize
    }
}
