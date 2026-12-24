//! Input slots for learned mappings. A learned mapping is no axon bundle and has no synapses between bursts, so all it takes from an area
//! is one input slot per neuron. Its entry in `learned_incoming` of the destination area holds the delay of the mapping, and slot `k` of
//! neuron `n` is `neuron_inputs[n].start + k`, ahead of the slots of the ordinary synapses. Adding and removing an entry lays the area out
//! again, the way adding or removing an axon bundle does

use crate::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::parallel_burst_engines::rayon_engine::connectome::RayonConnectome;
use crate::parallel_burst_engines::rayon_engine::mapping_allocator::{bytes_of_new_rings, InputSlotsPlan};
use crate::parallel_burst_engines::rayon_engine::memory_limit::{bytes_per_input_slot, Estimate};
use burst_basis::connectome_reshaping::ConnectomeReshapeError;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;

impl<FIQ: FeagiIndexQuantization> RayonConnectomeAllocator<FIQ> {
    /// Adds a learned mapping into an area, with its delay, and lays the area out again. Returns the place of its entry, which is the
    /// number of entries before. Everything that can fail is checked first, so an error changed nothing
    pub(super) fn add_learned_incoming(
        &mut self,
        destination: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        delay: SynapticDelay,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<usize, ConnectomeReshapeError<FIQ>> {
        let mut learned = self.area_details(destination)?.learned_incoming.clone();
        learned.push(delay);
        self.lay_out_with_learned(destination, learned, data)?;
        Ok(self.area_details(destination)?.learned_incoming.len() - 1)
    }

    /// Takes entry `place` out, so the entries behind it move up by one, and lays the area out again. A place that isn't there changes
    /// nothing
    pub(super) fn remove_learned_incoming(
        &mut self,
        destination: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        place: usize,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<(), ConnectomeReshapeError<FIQ>> {
        let mut learned = self.area_details(destination)?.learned_incoming.clone();
        if place >= learned.len() {
            return Err(ConnectomeReshapeError::UnknownFailure);
        }
        learned.remove(place);
        // No check of the memory limit: a removal leaves fewer slots, and learned links may have grown past the limit since
        let plan = self.plan_input_slots_with(destination, None, &learned, data)?;
        self.lay_out_input_slots(destination, plan, data)
    }

    /// Lays the area out for this list of learned mappings: the index size and the memory limit are checked before the first change
    pub(super) fn lay_out_with_learned(
        &mut self,
        destination: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        learned: Vec<SynapticDelay>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<(), ConnectomeReshapeError<FIQ>> {
        let plan = self.plan_input_slots_with(destination, None, &learned, data)?;
        Self::add_layout_bytes(data.estimate_held(), destination, &plan, data).check::<FIQ>(self.most_bytes())?;
        self.lay_out_input_slots(destination, plan, data)
    }

    /// Adds what laying the area out by this plan needs
    pub(super) fn add_layout_bytes(
        needed: Estimate,
        destination: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        plan: &InputSlotsPlan,
        data: &RayonConnectome<FIQ>,
    ) -> Estimate {
        let old_ring = data.delayed_inputs.ring_length_of(
            data.table_cortical
                .cortical_lookups
                .get(*destination)
                .and_then(|area| area.delayed_inputs),
        );
        needed
            .items(plan.additional_slots, bytes_per_input_slot(plan.level))
            .bytes(bytes_of_new_rings(
                plan.level,
                plan.inputs_per_neuron.len(),
                plan.slots.len(),
                plan.longest_delay,
                old_ring,
            ))
    }
}
