//! Adding memory areas and their inputs to the connectome

use crate::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::parallel_burst_engines::rayon_engine::connectome::RayonConnectome;
use crate::parallel_burst_engines::rayon_engine::memory::{RayonMemoryArea, RayonMemoryInput, RayonMemorySource};
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeResultantMemoryInputAdd, ConnectomeReshapeStep, ConnectomeReshapeStepHandler, ConnectomeReshapeStepMemoryInputAdd,
};
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, NeuronModelCorticalQuantIndex};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::pattern::{FiringFingerprint, PatternWindowPosition, SourceKey};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::pattern_index::PatternIndex;
use connectome_basis::neuron_models::neuron_models::NMKind;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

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
        // Slot numbers are `u32`, and the lifecycle needs one number above them
        if slots >= u32::MAX as usize {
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
            index: vec![PatternIndex::EMPTY; PatternIndex::table_length(slots)],
            short_term: vec![0; slots],
            removed: Vec::new(),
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
        memory_areas.areas[area_place].inputs.push(RayonMemoryInput {
            source: source_place,
            key: SourceKey::new(step.source_key),
        });
        Ok(ConnectomeReshapeResultantMemoryInputAdd)
    }
}
