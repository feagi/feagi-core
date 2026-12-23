//! Adding memory areas and their inputs to the connectome

use crate::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::parallel_burst_engines::rayon_engine::connectome::RayonConnectome;
use crate::parallel_burst_engines::rayon_engine::memory::{
    MemoryModel, RayonMemoryArea, RayonMemoryInput, RayonMemoryReplay, RayonMemorySource, RayonMemoryTwin,
};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::replay::MOST_REPLAY_TWINS;
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeResultantMemoryInputAdd, ConnectomeReshapeResultantMemoryInputRemove, ConnectomeReshapeResultantMemoryReplayAdd, ConnectomeReshapeStep, ConnectomeReshapeStepHandler,
    ConnectomeReshapeStepMemoryInputAdd, ConnectomeReshapeStepMemoryInputRemove, ConnectomeReshapeStepMemoryReplayAdd,
};
use connectome_basis::neuron_layout::{NeuronLayoutEnum, NeuronLayoutParameters};
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, NeuronModelCorticalQuantIndex};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::pattern::SourceKey;
use crate::neuron_model_dynamics::memory_fire_hashing::lifecycle::MemoryArea;
use crate::neuron_model_dynamics::memory_fire_hashing::pattern::{FiringFingerprint, PatternWindowPosition};
use crate::neuron_model_dynamics::memory_fire_hashing::pattern_index::PatternIndex;
use connectome_basis::neuron_models::neuron_models::NMKind;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::lifecycle::MemoryNeuron;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_basis::prelude::{QuantizedElementBase, QuantizedUnsignedIntegerTrait};

impl<FIQ: FeagiIndexQuantization> RayonConnectomeAllocator<FIQ> {
    /// Makes the memory side of an area the general code just placed: the window, the pattern index and the list of short-term slots,
    /// then rebuilds them from the neurons, so an area added with neurons already in it (a loaded one) works too. The slots are the neurons
    /// of its layout. Without inputs the area sees no pattern until a `ConnectomeReshapeStepMemoryInputAdd` gives it some
    pub(super) fn add_memory_area(
        &mut self,
        cortical_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        cortical_quant_index: NeuronModelCorticalQuantIndex<FIQ::CorticalAreaIndexCountQuant>,
        engine_neuron_start: usize,
        model_neuron_start: usize,
        slots: usize,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<(), ConnectomeReshapeError<FIQ>> {
        if slots > MemoryArea::<FIQ, MemoryModel, [MemoryNeuron<MemoryModel>]>::MOST_SLOTS {
            return Err(ConnectomeReshapeError::ExceedsIndexQuantization);
        }
        let RayonConnectome {
            cortical_model_data,
            neuron_model_data,
            memory_areas,
            ..
        } = data;
        let element = cortical_model_data
            .memory_fire_hashing_32_bit
            .get_mut(cortical_quant_index)
            .ok_or(ConnectomeReshapeError::UnknownFailure)?;
        let temporal_depth = element.properties.temporal_depth.get() as usize;

        let mut area = RayonMemoryArea {
            cortical_index,
            cortical_quant_index,
            engine_neuron_start,
            model_neuron_start,
            slots,
            inputs: Vec::new(),
            window: vec![0; temporal_depth],
            window_position: PatternWindowPosition::default(),
            index: vec![PatternIndex::<FIQ>::EMPTY; PatternIndex::<FIQ>::table_length(slots)],
            short_term: vec![FIQ::NeuronIndexCountQuant::QUANT_ZERO; slots],
            removed: Vec::new(),
            replay: None,
            pattern_fires: Vec::new(),
            count_again: false,
        };
        area.rebuild(&neuron_model_data.memory_fire_hashing_32_bit, &mut element.internal.counters);
        memory_areas.areas.push(area);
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
        if !matches!(memory.neuron_model, NMKind::MemoryFireHashing(_)) {
            return Err(ConnectomeReshapeError::MemoryInputDestinationNotMemory(step.memory_index));
        }
        if step.source_index == step.memory_index {
            return Err(ConnectomeReshapeError::MemoryInputIsOwnSource(step.memory_index));
        }
        let memory_areas = &mut data.memory_areas;
        let Some(area_place) = memory_areas.areas.iter().position(|area| area.cortical_index == step.memory_index) else {
            // An area of the memory model without its memory side was never added right
            return Err(ConnectomeReshapeError::UnknownFailure);
        };
        let source_place = memory_areas.sources.iter().position(|watched| watched.cortical_index == step.source_index);
        if let Some(place) = source_place {
            if memory_areas.areas[area_place].inputs.iter().any(|input| input.source == place) {
                return Err(ConnectomeReshapeError::MemoryInputExists);
            }
        }

        // Nothing below can fail
        let source_place = match source_place {
            Some(place) => place,
            None => {
                let (engine_start, engine_end) = source.occupied_phase_2_engine_neuron_slots;
                let memory_neuron_start = match source.neuron_model {
                    NMKind::MemoryFireHashing(_) => Some(source.occupied_model_neuron_slots.0.quant_to_usize()),
                    _ => None,
                };
                memory_areas.sources.push(RayonMemorySource {
                    cortical_index: step.source_index,
                    engine_neurons: engine_start.quant_to_usize()..engine_end.quant_to_usize(),
                    memory_neuron_start,
                });
                memory_areas.fingerprints.push(FiringFingerprint::default());
                memory_areas.sources.len() - 1
            }
        };
        let area = &mut memory_areas.areas[area_place];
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
        if !matches!(memory.neuron_model, NMKind::MemoryFireHashing(_)) {
            return Err(ConnectomeReshapeError::MemoryReplayAreaNotMemory(step.memory_index));
        }
        let memory_areas = &data.memory_areas;
        let Some(area_place) = memory_areas.areas.iter().position(|area| area.cortical_index == step.memory_index) else {
            // An area of the memory model without its memory side was never added right
            return Err(ConnectomeReshapeError::UnknownFailure);
        };
        let area = &memory_areas.areas[area_place];
        let Some(input_place) = area.inputs.iter().position(|input| memory_areas.sources[input.source].cortical_index == step.source_index) else {
            return Err(ConnectomeReshapeError::MemoryReplaySourceNotInput(step.source_index));
        };
        let source = details_of(&step.source_index)?;
        if matches!(source.neuron_model, NMKind::MemoryFireHashing(_)) {
            return Err(ConnectomeReshapeError::MemoryReplaySourceIsMemory(step.source_index));
        }
        let twin = details_of(&step.twin_index)?;
        if matches!(twin.neuron_model, NMKind::MemoryFireHashing(_)) {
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
            .areas
            .iter()
            .any(|other| other.replay.as_ref().is_some_and(|replay| replay.twins.iter().any(|taken| taken.twin == step.twin_index)));
        if is_taken {
            return Err(ConnectomeReshapeError::MemoryReplayTwinTaken(step.twin_index));
        }
        if area.replay.as_ref().is_some_and(|replay| replay.twins.len() >= MOST_REPLAY_TWINS) {
            return Err(ConnectomeReshapeError::MemoryReplayTooManyTwins);
        }

        // Nothing below can fail
        let RayonConnectome {
            memory_areas,
            firing,
            ..
        } = data;
        let area = &mut memory_areas.areas[area_place];
        let slots = area.slots;
        let replay = area.replay.get_or_insert_with(|| RayonMemoryReplay::new(slots));
        replay.twins.push(RayonMemoryTwin {
            input: input_place,
            twin: step.twin_index,
        });
        // What a new neuron stores for its replay comes from the spike trains
        if let Some(depth) = core::num::NonZeroU16::new(area.window.len() as u16) {
            area.keep_spike_trains(&memory_areas.sources, firing, depth);
        }
        Ok(ConnectomeReshapeResultantMemoryReplayAdd)
    }
}
