//! Adding memory areas and their inputs to the connectome

use crate::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::parallel_burst_engines::rayon_engine::connectome::RayonConnectome;
use crate::parallel_burst_engines::rayon_engine::memory::{
    RayonMemoryArea, RayonMemoryInput, RayonMemoryModel, RayonMemoryReplay, RayonMemorySource, RayonMemoryTwin,
};
use connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::replay::MOST_REPLAY_TWINS;
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeResultantMemoryInputAdd, ConnectomeReshapeResultantMemoryInputRemove, ConnectomeReshapeResultantMemoryReplayAdd, ConnectomeReshapeStep, ConnectomeReshapeStepHandler,
    ConnectomeReshapeStepMemoryInputAdd, ConnectomeReshapeStepMemoryInputRemove, ConnectomeReshapeStepMemoryReplayAdd,
};
use connectome_basis::neuron_layout::{NeuronLayoutEnum, NeuronLayoutParameters};
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, NeuronModelCorticalQuantIndex};
use connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::pattern::SourceKey;
use crate::neuron_model_dynamics::feagi_legacy_memory::lifecycle::MemoryArea;
use crate::neuron_model_dynamics::feagi_legacy_memory::pattern::FiringFingerprint;
use connectome_basis::neuron_models::neuron_models::NMKind;
use connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::lifecycle::MemoryNeuron;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

impl<FIQ: FeagiIndexQuantization> RayonConnectomeAllocator<FIQ> {
    /// Makes the memory side of an area the general code just placed: the window, the pattern index and the list of short-term slots,
    /// then rebuilds them from the neurons, so an area added with neurons already in it (a loaded one) works too. The slots are the neurons
    /// of its layout. Without inputs the area sees no pattern until a `ConnectomeReshapeStepMemoryInputAdd` gives it some
    pub(super) fn add_memory_area<NM: RayonMemoryModel>(
        &mut self,
        cortical_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        cortical_quant_index: NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>,
        engine_neuron_start: usize,
        model_neuron_start: usize,
        slots: usize,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<(), ConnectomeReshapeError<FIQ>> {
        if slots > MemoryArea::<FIQ, NM, [MemoryNeuron<NM>]>::MOST_SLOTS {
            return Err(ConnectomeReshapeError::ExceedsIndexQuantization);
        }
        let RayonConnectome {
            cortical_model_data,
            neuron_model_data,
            memory_areas,
            ..
        } = data;
        let element = NM::cortical_mut(cortical_model_data)
            .get_mut(cortical_quant_index)
            .ok_or(ConnectomeReshapeError::UnknownFailure)?;
        let temporal_depth = element.properties.temporal_depth.get() as usize;

        let mut area = RayonMemoryArea::new(
            cortical_index,
            cortical_quant_index,
            engine_neuron_start,
            model_neuron_start,
            slots,
            temporal_depth,
        );
        area.rebuild(NM::neurons(neuron_model_data), &mut element.internal.counters);
        NM::areas_mut(memory_areas).areas.push(area);
        Ok(())
    }
}

/// Adds an input to a memory area: the neurons of `source_index` that fire become patterns of `memory_index`. It makes no synapses. Every
/// check comes before the first change, so an error changes nothing
impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepMemoryInputAdd<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_reshape(
        &mut self,
        step: ConnectomeReshapeStepMemoryInputAdd<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeReshapeStepMemoryInputAdd<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {
        let details_of = |index: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>| {
            self.cortical_areas
                .get(index.quant_to_usize())
                .and_then(Option::as_ref)
                .ok_or(ConnectomeReshapeError::InvalidCorticalAreaIndex(*index))
        };
        let source = details_of(&step.source_index)?;
        let memory = details_of(&step.memory_index)?;
        if !matches!(memory.neuron_model, NMKind::FeagiLegacyMemory(_)) {
            return Err(ConnectomeReshapeError::MemoryInputDestinationNotMemory(step.memory_index));
        }
        if step.source_index == step.memory_index {
            return Err(ConnectomeReshapeError::MemoryInputIsOwnSource(step.memory_index));
        }
        let memory_areas = &mut data.memory_areas;
        let Some(area) = memory_areas.find(step.memory_index) else {
            // An area of the memory model without its memory side was never added right
            return Err(ConnectomeReshapeError::UnknownFailure);
        };
        let source_place = memory_areas.sources.iter().position(|watched| watched.cortical_index == step.source_index);
        if let Some(place) = source_place {
            if area.inputs.iter().any(|input| input.source == place) {
                return Err(ConnectomeReshapeError::MemoryInputExists);
            }
        }

        // Nothing below can fail
        let source_place = match source_place {
            Some(place) => place,
            None => {
                let (engine_start, engine_end) = source.occupied_phase_2_engine_neuron_slots;
                let memory = match source.neuron_model {
                    NMKind::FeagiLegacyMemory(kind) => Some((kind, source.occupied_model_neuron_slots.0.quant_to_usize())),
                    _ => None,
                };
                memory_areas.sources.push(RayonMemorySource {
                    cortical_index: step.source_index,
                    engine_neurons: engine_start.quant_to_usize()..engine_end.quant_to_usize(),
                    memory,
                });
                memory_areas.fingerprints.push(FiringFingerprint::default());
                memory_areas.sources.len() - 1
            }
        };
        let area = memory_areas.find_mut(step.memory_index).ok_or(ConnectomeReshapeError::UnknownFailure)?;
        area.inputs.push(RayonMemoryInput {
            source: source_place,
            key: SourceKey::new(step.source_key),
        });
        area.empty_window(area.window.len());
        Ok(ConnectomeReshapeResultantMemoryInputAdd)
    }
}

/// Takes an input from a memory area. Every check comes before the first change, so an error changes nothing
impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepMemoryInputRemove<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_reshape(
        &mut self,
        step: ConnectomeReshapeStepMemoryInputRemove<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeReshapeStepMemoryInputRemove<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {
        for index in [step.source_index, step.memory_index] {
            if self.cortical_areas.get(index.quant_to_usize()).and_then(Option::as_ref).is_none() {
                return Err(ConnectomeReshapeError::InvalidCorticalAreaIndex(index));
            }
        }
        if !data.memory_areas.remove_input(step.memory_index, step.source_index) {
            return Err(ConnectomeReshapeError::MemoryInputMissing(step.source_index));
        }
        Ok(ConnectomeReshapeResultantMemoryInputRemove)
    }
}

/// True if two layouts are the same kind with the same size or dimensions
fn is_same_layout<FIQ: FeagiIndexQuantization>(first: &NeuronLayoutEnum<FIQ>, second: &NeuronLayoutEnum<FIQ>) -> bool {
    match (first, second) {
        (NeuronLayoutEnum::Linear(first), NeuronLayoutEnum::Linear(second)) => first.get_cortical_layout_context() == second.get_cortical_layout_context(),
        (NeuronLayoutEnum::Voxel(first), NeuronLayoutEnum::Voxel(second)) => first.get_cortical_layout_context() == second.get_cortical_layout_context(),
        _ => false,
    }
}

/// Makes `twin_index` the twin of `source_index` for `memory_index`: when a neuron of the memory area fires, the neurons it saw in the
/// source fire in the twin, one burst later for the newest burst of its window and so on. Every check comes before the first change, so an
/// error changes nothing
impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepMemoryReplayAdd<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_reshape(
        &mut self,
        step: ConnectomeReshapeStepMemoryReplayAdd<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeReshapeStepMemoryReplayAdd<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {
        let details_of = |index: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>| {
            self.cortical_areas
                .get(index.quant_to_usize())
                .and_then(Option::as_ref)
                .ok_or(ConnectomeReshapeError::InvalidCorticalAreaIndex(*index))
        };
        let memory = details_of(&step.memory_index)?;
        if !matches!(memory.neuron_model, NMKind::FeagiLegacyMemory(_)) {
            return Err(ConnectomeReshapeError::MemoryReplayAreaNotMemory(step.memory_index));
        }
        let memory_areas = &data.memory_areas;
        let Some(area) = memory_areas.find(step.memory_index) else {
            // An area of the memory model without its memory side was never added right
            return Err(ConnectomeReshapeError::UnknownFailure);
        };
        let Some(input_place) = area.inputs.iter().position(|input| memory_areas.sources[input.source].cortical_index == step.source_index) else {
            return Err(ConnectomeReshapeError::MemoryReplaySourceNotInput(step.source_index));
        };
        let source = details_of(&step.source_index)?;
        if matches!(source.neuron_model, NMKind::FeagiLegacyMemory(_)) {
            return Err(ConnectomeReshapeError::MemoryReplaySourceIsMemory(step.source_index));
        }
        let twin = details_of(&step.twin_index)?;
        if matches!(twin.neuron_model, NMKind::FeagiLegacyMemory(_)) {
            return Err(ConnectomeReshapeError::MemoryReplayTwinIsMemory(step.twin_index));
        }
        if step.twin_index == step.source_index {
            return Err(ConnectomeReshapeError::MemoryReplayTwinIsSource(step.twin_index));
        }
        let layouts = (
            data.table_cortical.cortical_lookups.get(step.source_index),
            data.table_cortical.cortical_lookups.get(step.twin_index),
        );
        let (Some(source_table), Some(twin_table)) = layouts else {
            return Err(ConnectomeReshapeError::UnknownFailure);
        };
        if !is_same_layout(&source_table.neuron_layout_enum, &twin_table.neuron_layout_enum) {
            return Err(ConnectomeReshapeError::MemoryReplayTwinLayoutDiffers);
        }
        let is_taken = memory_areas
            .all()
            .any(|other| other.replay.as_ref().is_some_and(|replay| replay.twins.iter().any(|taken| taken.twin == step.twin_index)));
        if is_taken {
            return Err(ConnectomeReshapeError::MemoryReplayTwinTaken(step.twin_index));
        }
        if area.replay.as_ref().is_some_and(|replay| replay.twins.len() >= usize::from(MOST_REPLAY_TWINS)) {
            return Err(ConnectomeReshapeError::MemoryReplayTooManyTwins);
        }

        // Nothing below can fail
        let RayonConnectome {
            memory_areas,
            firing,
            ..
        } = data;
        let area = memory_areas.find_mut(step.memory_index).ok_or(ConnectomeReshapeError::UnknownFailure)?;
        let slots = area.slots;
        let replay = area.replay.get_or_insert_with(|| RayonMemoryReplay::new(slots));
        replay.twins.push(RayonMemoryTwin {
            input: input_place,
            twin: step.twin_index,
        });
        // What a new neuron stores for its replay comes from the spike trains
        if let Some(depth) = core::num::NonZeroU16::new(area.window.len() as u16) {
            if let Some((area, sources)) = memory_areas.find_with_sources_mut(step.memory_index) {
                area.keep_spike_trains(sources, firing, depth);
            }
        }
        Ok(ConnectomeReshapeResultantMemoryReplayAdd)
    }
}
