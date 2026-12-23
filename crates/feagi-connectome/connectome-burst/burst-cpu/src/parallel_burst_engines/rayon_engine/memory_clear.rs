//! Has memory areas forget everything. For a resize of an area they watch: a memory names the neurons of its sources by place, and the new
//! neurons have other places. And for a new temporal depth, as no pattern is recognised at another one. Everything between bursts

use crate::neuron_model_dynamics::memory_fire_hashing::pattern::FiringFingerprint;
use crate::neuron_model_dynamics::memory_fire_hashing::replay::NO_REPLAY_BLOCK;
use crate::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::parallel_burst_engines::rayon_engine::connectome::RayonConnectome;
use crate::parallel_burst_engines::rayon_engine::mapping_allocator::number_neurons;
use crate::parallel_burst_engines::rayon_engine::memory::{PatternFire, RayonMemoryAreas, RayonMemoryModel, RayonMemoryReplay};
use crate::shared_structs::InverseOutgoingConnectionCount;
use burst_basis::connectome_reshaping::ConnectomeReshapeError;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::quant_standard_32_bit::NMMemoryFireHashingQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::NMMemoryFireHashingQuantKind;
use core::ops::Range;
use feagi_basis::neurons::CorticalAreaNeuronPotential;
use feagi_basis::prelude::QuantizedElementBase;

type Area<FIQ> = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;

impl<FIQ: FeagiIndexQuantization> RayonMemoryAreas<FIQ> {
    /// The memory areas whose memories name neurons of these areas: those that watch one of them, and those that watch such a memory area
    /// in turn, as a memory that is gone never fires again. Each once, also if they watch each other
    pub(super) fn watching(&self, areas: &[Area<FIQ>]) -> Vec<Area<FIQ>> {
        let mut found: Vec<Area<FIQ>> = Vec::new();
        loop {
            let before = found.len();
            for memory in self.all() {
                let is_reached = memory.inputs.iter().any(|input| {
                    let source = self.sources[input.source].cortical_index;
                    areas.contains(&source) || found.contains(&source)
                });
                if is_reached && !found.contains(&memory.cortical_index) {
                    found.push(memory.cortical_index);
                }
            }
            if found.len() == before {
                return found;
            }
        }
    }

    /// Every twin of the area, in whichever memory area
    pub(super) fn twins_of(&self, source: Area<FIQ>) -> impl Iterator<Item = Area<FIQ>> + '_ {
        self.twins().filter(move |(of, _)| *of == source).map(|(_, twin)| twin)
    }

    /// The area this one is the twin of, if it is one
    pub(super) fn source_of_twin(&self, twin: Area<FIQ>) -> Option<Area<FIQ>> {
        self.twins().find(|(_, known)| *known == twin).map(|(source, _)| source)
    }

    /// Every twin, behind its source
    fn twins(&self) -> impl Iterator<Item = (Area<FIQ>, Area<FIQ>)> + '_ {
        self.all().flat_map(move |memory| {
            let twins = memory.replay.iter().flat_map(|replay| &replay.twins);
            twins.map(move |twin| (self.sources[memory.inputs[twin.input].source].cortical_index, twin.twin))
        })
    }

    /// The neurons of a watched area are others now. The new ones have not fired yet
    pub(super) fn replace_source_neurons(&mut self, area: Area<FIQ>, neurons: Range<usize>) {
        let Self { sources, fingerprints, .. } = self;
        for (source, fingerprint) in sources.iter_mut().zip(fingerprints) {
            if source.cortical_index == area {
                source.engine_neurons = neurons.clone();
                *fingerprint = FiringFingerprint::default();
            }
        }
        // A larger source packs more words
        let Self { standard_32_bit, sources, .. } = self;
        for memory in &mut standard_32_bit.areas {
            memory.keep_fired_words(sources);
        }
    }
}

impl<FIQ: FeagiIndexQuantization> RayonConnectomeAllocator<FIQ> {
    /// Has a memory area forget every memory, and empties the learned mappings at either end of it. Its settings, inputs, twins, clock and
    /// birth numbers stay, so a new memory is never taken for one that is gone. Gives how many memories it held.
    ///
    /// The words of who fired in the newest burst are not emptied. Only the replay reads them, for slots below the high water mark, which
    /// is 0 from here on, and a memory made later is younger than those fires
    pub(super) fn forget_memories(&self, area: Area<FIQ>, data: &mut RayonConnectome<FIQ>) -> Result<u32, ConnectomeReshapeError<FIQ>> {
        match data.memory_areas.kind_of(area).ok_or(ConnectomeReshapeError::UnknownFailure)? {
            NMMemoryFireHashingQuantKind::Standard32Bit(_) => self.forget_memories_of::<NMMemoryFireHashingQuantStandard32Bit>(area, data),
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
        let memories = counters.in_use;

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
        for mapping in data
            .learned_mappings
            .mappings
            .iter_mut()
            .filter(|mapping| mapping.source == area || mapping.destination == area)
        {
            let destination_neurons = number_neurons(self.area_details(&mapping.destination)?);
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
