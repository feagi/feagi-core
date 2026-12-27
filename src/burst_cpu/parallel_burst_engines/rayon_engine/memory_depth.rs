//! Gives a memory area another temporal depth, and has it forget what it learned at the old one, all between bursts

use crate::burst_cpu::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::connectome::RayonConnectome;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::memory::RayonMemoryModel;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::memory_limit::{bytes_per_spike_train, Estimate};
use crate::burst_basis::connectome_editing::{ConnectomeEditCorticalAreaProperties, ConnectomeEditHandler};
use crate::burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeResultantMemoryTemporalDepthSet, ConnectomeReshapeStep, ConnectomeReshapeStepHandler,
    ConnectomeReshapeStepMemoryTemporalDepthSet,
};
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantKind;
use crate::basis::prelude::QuantizedElementBase;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;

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
            may_forget,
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

        if holds_memories(memory_area, data)? && !may_forget {
            return Err(ConnectomeReshapeError::TemporalDepthForgetsMemories(memory_area));
        }
        //endregion

        // Nothing below can fail unless the connectome is already corrupted
        let edit = ConnectomeEditCorticalAreaProperties {
            engine_cortical_index: memory_area,
            new_properties,
        };
        self.handle_edit(edit, data).await.map_err(|_| ConnectomeReshapeError::UnknownFailure)?;
        // Also with no memory held: what it has seen lately can name neurons of memories that just went
        let memories = if may_forget { self.forget_memories(memory_area, data)? } else { 0 };
        Ok(ConnectomeReshapeResultantMemoryTemporalDepthSet { memories })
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
