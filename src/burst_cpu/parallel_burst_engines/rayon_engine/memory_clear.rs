//! Has a memory area forget everything. The genome asks for it for a new temporal depth, as no pattern is recognised at another one, for the
//! memory areas behind one that forgot, after a resize of a watched area, as a memory names the neurons of its sources by place, and when
//! the area is reset. Everything between bursts

use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::pattern::FiringFingerprint;
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy_memory::replay::NO_REPLAY_BLOCK;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::connectome::RayonConnectome;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::mapping_allocator::number_neurons;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::memory::{count_as_reported, PatternFire, RayonMemoryAreas, RayonMemoryModel, RayonMemoryReplay};
use crate::burst_cpu::shared_structs::InverseOutgoingConnectionCount;
use crate::burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeResultantMemoriesForget, ConnectomeReshapeStepHandler, ConnectomeReshapeStepMemoriesForget,
};
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantKind;
use crate::basis::neurons::CorticalAreaNeuronPotential;
use crate::basis::prelude::QuantizedElementBase;

type Area<FIQ> = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;

impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepMemoriesForget<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_reshape(
        &mut self,
        step: ConnectomeReshapeStepMemoriesForget<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<ConnectomeReshapeResultantMemoriesForget, ConnectomeReshapeError<FIQ>> {
        let area = step.memory_area;
        self.area_details(&area)?;
        if data.memory_areas.kind_of(area).is_none() {
            return Err(ConnectomeReshapeError::MemoriesForgetAreaNotMemory(area));
        }
        let memories = self.forget_memories(area, data)?;
        Ok(ConnectomeReshapeResultantMemoriesForget { memories })
    }
}

impl<FIQ: FeagiIndexQuantization> RayonConnectomeAllocator<FIQ> {
    /// Forgets every memory of the area and empties learned mappings at either end; settings, inputs, twins, clock and birth numbers stay.
    /// Returns how many memories it held.
    pub(super) fn forget_memories(&self, area: Area<FIQ>, data: &mut RayonConnectome<FIQ>) -> Result<u32, ConnectomeReshapeError<FIQ>> {
        match data.memory_areas.kind_of(area).ok_or(ConnectomeReshapeError::UnknownFailure)? {
            NMFeagiLegacyMemoryQuantKind::Standard32Bit(_) => self.forget_memories_of::<NMFeagiLegacyMemoryQuantStandard32Bit>(area, data),
        }
    }

    fn forget_memories_of<NM: RayonMemoryModel>(&self, area: Area<FIQ>, data: &mut RayonConnectome<FIQ>) -> Result<u32, ConnectomeReshapeError<FIQ>> {
        let memory = NM::areas_mut(&mut data.memory_areas)
            .areas
            .iter_mut()
            .find(|memory| memory.cortical_index == area)
            .ok_or(ConnectomeReshapeError::UnknownFailure)?;
        let counters = &mut NM::cortical_mut(&mut data.cortical_model_data)
            .get_mut(memory.cortical_quant_index)
            .ok_or(ConnectomeReshapeError::UnknownFailure)?
            .internal
            .counters;
        let memories = count_as_reported(counters.in_use);

        // Looked up before the first change, so that an error changes nothing
        let mut destinations = Vec::new();
        for mapping in data.learned_mappings.mappings.iter().filter(|mapping| mapping.source == area || mapping.destination == area) {
            destinations.push(number_neurons(self.area_details(&mapping.destination)?));
        }

        //region The neurons, and what is known of them
        let own = memory.model_neuron_start..memory.model_neuron_start + memory.slots;
        let neurons = NM::neurons_mut(&mut data.neuron_model_data);
        for neuron in neurons.store_mut().get_mut(own.clone()).ok_or(ConnectomeReshapeError::UnknownFailure)? {
            neuron.internal = Default::default();
            // It has no links any more
            neuron.inversed_outgoing_connection_count =
                InverseOutgoingConnectionCount::new_from_count::<FIQ>(FIQ::SynapseIndexCountQuant::QUANT_ZERO);
        }
        let potentials = NM::potentials_mut(&mut data.neuron_potentials);
        potentials
            .store_mut()
            .get_mut(own)
            .ok_or(ConnectomeReshapeError::UnknownFailure)?
            .fill(CorticalAreaNeuronPotential::QUANT_ZERO);
        memory.rebuild(neurons, counters);
        memory.empty_window(memory.window.len());
        memory.removed.clear();
        memory.pattern_fires.fill(PatternFire::NONE);
        if let Some(replay) = memory.replay.as_mut() {
            let RayonMemoryReplay {
                twins: _,
                blocks,
                first_free,
                first_of_slot,
                fired_words: _,
                fired_slots: _,
            } = replay;
            blocks.clear();
            *first_free = NO_REPLAY_BLOCK;
            first_of_slot.fill(NO_REPLAY_BLOCK);
        }
        let slots = memory.slots;
        // Phase 2 passes over the slots from the high water mark on, which is 0 now, so it would never take back that one of them fired
        let engine = memory.engine_neuron_start..memory.engine_neuron_start + slots;
        let flags = data.phase_2_neuron_dynamics.neuron_flags.store_mut();
        for flags in flags.get_mut(engine).ok_or(ConnectomeReshapeError::UnknownFailure)? {
            flags.set_scratch_is_firing(false);
            flags.set_scratch_is_forced_to_fire(false);
            flags.set_scratch_is_getting_incoming_fire(false);
        }
        //endregion

        //region What looks back at them, and what is on its way to them
        data.firing.silence_spike_trains(&area);
        // The slots go to other memories from here on
        data.fire_record.forget_fires(area);
        if let Some(rings) = data.table_cortical.cortical_lookups.get(area).and_then(|table| table.delayed_inputs) {
            data.delayed_inputs.restart_area(
                rings,
                <NM as MembranePotentialQuantization>::MEMBRANE_POTENTIAL_QUANT_LEVEL,
                slots,
            );
        }
        for (source, fingerprint) in data.memory_areas.sources.iter().zip(&mut data.memory_areas.fingerprints) {
            if source.cortical_index == area {
                *fingerprint = FiringFingerprint::default();
            }
        }
        //endregion

        let slots_of = |memory_areas: &RayonMemoryAreas<FIQ>, area: Area<FIQ>| {
            memory_areas.find(area)
                .map_or(0, |memory| memory.slots)
        };
        let mut sources = Vec::new();
        for (mapping, destination_neurons) in data
            .learned_mappings
            .mappings
            .iter_mut()
            .filter(|mapping| mapping.source == area || mapping.destination == area)
            .zip(destinations)
        {
            mapping.empty(
                mapping.source_slots,
                slots_of(&data.memory_areas, mapping.destination),
                destination_neurons,
            );
            sources.push(mapping.source);
        }
        for source in sources {
            Self::count_again(data, source);
        }
        Ok(memories)
    }
}
