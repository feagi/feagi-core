//! Gives a memory area another temporal depth, and has it forget what it learned at the old one, all between bursts

use crate::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::parallel_burst_engines::rayon_engine::connectome::RayonConnectome;
use crate::parallel_burst_engines::rayon_engine::memory::RayonMemoryModel;
use crate::parallel_burst_engines::rayon_engine::memory_limit::{bytes_per_spike_train, Estimate};
use burst_basis::connectome_editing::{ConnectomeEditCorticalAreaProperties, ConnectomeEditHandler};
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeResultantMemoryTemporalDepthSet, ConnectomeReshapeStep, ConnectomeReshapeStepHandler,
    ConnectomeReshapeStepMemoryTemporalDepthSet, ForgottenMemories, ResizeMemories, MOST_AREAS_PER_RESIZE,
};
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantEnum;
use connectome_basis::neuron_models::neuron_models::NMEnum;
use connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantKind;
use feagi_basis::prelude::QuantizedElementBase;
use connectome_basis::quantization_levels::FeagiIndexQuantization;

type Area<FIQ> = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;

impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepMemoryTemporalDepthSet<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_reshape(
        &mut self,
        step: ConnectomeReshapeStepMemoryTemporalDepthSet<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeReshapeStepMemoryTemporalDepthSet<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {
        let ConnectomeReshapeStepMemoryTemporalDepthSet {
            memory_area,
            new_properties,
            memories,
        } = step;

        //region Checks, which change nothing
        let NMEnum::FeagiLegacyMemory(properties) = &new_properties else {
            return Err(ConnectomeReshapeError::TemporalDepthAreaNotMemory(memory_area));
        };
        let temporal_depth = match properties {
            NMFeagiLegacyMemoryQuantEnum::Standard32Bit(properties) => properties.cortical_properties.temporal_depth,
        };
        if self.area_details(&memory_area)?.neuron_model != new_properties.kind() {
            return Err(ConnectomeReshapeError::TemporalDepthAreaNotMemory(memory_area));
        }
        let depth = usize::from(temporal_depth.get());
        let growth = growth_of_spike_trains(memory_area, depth, data)?;
        if growth.needed() > 0 {
            data.estimate_held().plus(growth).check(self.most_bytes())?;
        }

        // A memory area behind this one only knows memories that are held now, or that went before and are no concern of this step
        let mut to_forget: heapless::Vec<Area<FIQ>, MOST_AREAS_PER_RESIZE> = heapless::Vec::new();
        if holds_memories(memory_area, data)? {
            if memories == ResizeMemories::Refuse {
                return Err(ConnectomeReshapeError::TemporalDepthForgetsMemories(memory_area));
            }
            let behind = data.memory_areas.watching(&[memory_area]);
            // It is behind itself if memory areas watch each other in a ring
            for area in core::iter::once(memory_area).chain(behind.into_iter().filter(|area| *area != memory_area)) {
                to_forget
                    .push(area)
                    .map_err(|_| ConnectomeReshapeError::TemporalDepthTooManyAreas(memory_area))?;
            }
        }
        //endregion

        // Nothing below can fail unless the connectome is already corrupted
        let edit = ConnectomeEditCorticalAreaProperties {
            engine_cortical_index: memory_area,
            new_properties,
        };
        self.handle_edit(edit, data).await.map_err(|_| ConnectomeReshapeError::UnknownFailure)?;
        let mut forgotten = heapless::Vec::new();
        for area in to_forget {
            let memories = self.forget_memories(area, data)?;
            let _ = forgotten.push(ForgottenMemories { memory_area: area, memories });
        }
        Ok(ConnectomeReshapeResultantMemoryTemporalDepthSet { forgotten })
    }
}

fn holds_memories<FIQ: FeagiIndexQuantization>(area: Area<FIQ>, data: &RayonConnectome<FIQ>) -> Result<bool, ConnectomeReshapeError<FIQ>> {
    match data.memory_areas.kind_of(area).ok_or(ConnectomeReshapeError::UnknownFailure)? {
        NMFeagiLegacyMemoryQuantKind::Standard32Bit(_) => holds_memories_of::<FIQ, NMFeagiLegacyMemoryQuantStandard32Bit>(area, data),
    }
}

/// The area must be of the quantization `NM`, as `kind_of` says
fn holds_memories_of<FIQ: FeagiIndexQuantization, NM: RayonMemoryModel>(
    area: Area<FIQ>,
    data: &RayonConnectome<FIQ>,
) -> Result<bool, ConnectomeReshapeError<FIQ>> {
    data.memory_saved::<NM>(area)
        .map(|(_, counters, _)| counters.in_use > NM::NeuronCount::QUANT_ZERO)
        .ok_or(ConnectomeReshapeError::UnknownFailure)
}

/// What `keep_spike_trains` of the memory area will add to the spike trains, so that they are as long as its new depth needs
fn growth_of_spike_trains<FIQ: FeagiIndexQuantization>(
    area: Area<FIQ>,
    depth: usize,
    data: &RayonConnectome<FIQ>,
) -> Result<Estimate, ConnectomeReshapeError<FIQ>> {
    let areas = &data.memory_areas;
    let memory = areas.find(area)
        .ok_or(ConnectomeReshapeError::UnknownFailure)?;
    let nothing = Estimate::of(0);
    let Some(replay) = memory.replay.as_ref().filter(|_| depth > 1) else {
        return Ok(nothing);
    };
    let grown = |area: &Area<FIQ>| bytes_per_spike_train(depth).saturating_sub(bytes_per_spike_train(data.firing.spike_train_bursts(area)));
    // Each input has one twin at the most, so no source counts twice
    Ok(replay.twins.iter().fold(nothing.items(memory.slots, grown(&area)), |sum, twin| {
        let source = &areas.sources[memory.inputs[twin.input].source];
        sum.items(source.engine_neurons.len(), grown(&source.cortical_index))
    }))
}
