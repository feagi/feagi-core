//! Edits of a brain while it runs. Properties of areas can change as long as the area has a place for what the new ones need.
//! What learns, remembers or gets a new shape isn't in this engine yet, and is answered as such

use super::connectome::{S3Connectome, S3NeuronModel, S3NeuronModelCollection};
use super::neuron_block::{NeuronMask, NEURONS_PER_BLOCK};
use super::neuron_model_dynamics::NeuronS3Dynamics;
use crate::burst_basis::fire_record::{
    ConnectomeEditHoldFireRecords, ConnectomeEditQueryFireRecord, ConnectomeEditResultantHoldFireRecords, ConnectomeEditResultantQueryFireRecord,
    ConnectomeEditResultantSetFireRecording, ConnectomeEditSetFireRecording,
};
use crate::burst_basis::neuron_inspection::{ConnectomeEditQueryNeuronState, ConnectomeEditResultantQueryNeuronState};
#[cfg(all(target_os = "none", not(feature = "allow-reshape-edits")))]
use crate::burst_basis::connectome_editing::ConnectomeAllocator;
use crate::burst_basis::connectome_editing::*;
use crate::burst_basis::memory_inspection::*;
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelEditableCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::spike_train::BURSTS_PER_WORD;
use crate::basis::neurons::CorticalAreaNeuronLocalIndex;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

/// Holds nothing: all places are set aside when the brain is loaded
pub struct S3ConnectomeAllocator;

impl<FIQ: FeagiIndexQuantization> EngineConnectomeData<FIQ> for S3Connectome<FIQ> {}

// With that feature the trait asks for adding and removing areas, which this engine can't. On a computer another crate can switch it on
// without this one being told, so there it never has the trait, and tests use what the trait passes on to
#[cfg(all(target_os = "none", not(feature = "allow-reshape-edits")))]
impl<FIQ: FeagiIndexQuantization> ConnectomeAllocator<FIQ, S3Connectome<FIQ>> for S3ConnectomeAllocator {}

impl<FIQ: FeagiIndexQuantization> S3Connectome<FIQ> {
    /// Replaces what can be edited of an area of neuron model `NM`, with everything that follows from it. An error changed nothing
    fn set_cortical_properties<NM: S3NeuronModel<FIQ>>(
        &mut self,
        index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        new: NeuronModelEditableCorticalProperties<NM>,
    ) -> Result<(), ConnectomeEditError<FIQ>> {
        let table = &mut self.neurons.table_cortical;
        let area = table.get_mut(index).ok_or(ConnectomeEditError::InvalidCorticalAreaIndex(index))?;
        let S3NeuronModelCollection { areas, variance, .. } = NM::collection_mut(&mut self.models);
        // An area of another model has no element here that is its own
        let element = areas
            .get_mut(area.model_cortical_index)
            .filter(|element| element.cortical_index == index)
            .ok_or(ConnectomeEditError::MismatchedNeuronModel(index))?;

        let no_place_for = |what| Err(ConnectomeEditError::GeneralEngineFailure(what, false));
        let properties = &new.cortical_properties;
        if !NM::is_supported(properties) {
            return no_place_for("This engine can't run a constant leak or one that tunes itself");
        }
        if element.first_internal.is_none() && NM::changes_internal(properties) {
            return no_place_for("The area was loaded without a place for the rests of its neurons. Load the brain again with this setting");
        }
        if area.first_share.is_none() && !new.universal_properties.is_psp_uniform {
            return no_place_for("The area was loaded without a place for shared potentials. Load the brain again with this setting");
        }
        let words_needed = NM::spike_train_bursts(properties).div_ceil(BURSTS_PER_WORD as usize);
        if words_needed > area.spike_train_words_per_neuron.quant_to_usize() {
            return no_place_for("The area was loaded with a shorter memory of its fires. Load the brain again with this setting");
        }
        // Touches every neuron, so only done if needed
        if element.properties.cortical_variance != new.cortical_variance {
            let neurons = area.neurons();
            let layout = &element.layout;
            let mut variances = (0..neurons).map(|neuron| {
                let neuron = CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron);
                NM::generate_neuron_variance::<FIQ>(&neuron, layout, &new.cortical_variance)
            });
            match element.first_variance.map(|first| first.quant_to_usize()) {
                Some(first) => variance[first..first + neurons]
                    .iter_mut()
                    .zip(variances)
                    .for_each(|(old, new)| *old = new),
                None if variances.any(|variance| NM::is_variance_needed(&variance)) => {
                    return no_place_for("The area was loaded without a place for a threshold per neuron. Load the brain again with this setting");
                }
                None => {}
            }
        }

        element.area_values = NM::Dynamics::process_model_cortical_area_properties(properties);
        element.properties = new;
        // Its neurons may now lose charge that they kept before
        for (block, neurons) in self.neurons.busy[area.blocks()].iter_mut().enumerate() {
            *neurons = NeuronMask::first(area.neurons() - block * NEURONS_PER_BLOCK);
        }
        Ok(())
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditCorticalAreaProperties<FIQ>, S3Connectome<FIQ>> for S3ConnectomeAllocator {
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditCorticalAreaProperties<FIQ>,
        data: &mut S3Connectome<FIQ>,
    ) -> Result<ConnectomeEditResultantCorticalAreaProperties<FIQ>, ConnectomeEditError<FIQ>> {
        let engine_cortical_index = edit.engine_cortical_index;
        match edit.new_properties {
            NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(new)) => data.set_cortical_properties(engine_cortical_index, new),
            NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(new)) => data.set_cortical_properties(engine_cortical_index, new),
            _ if data.neurons.table_cortical.get(engine_cortical_index).is_none() => {
                Err(ConnectomeEditError::InvalidCorticalAreaIndex(engine_cortical_index))
            }
            _ => Err(ConnectomeEditError::MismatchedNeuronModel(engine_cortical_index)),
        }?;
        Ok(ConnectomeEditResultantCorticalAreaProperties { engine_cortical_index })
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditNothing, S3Connectome<FIQ>> for S3ConnectomeAllocator {
    async fn handle_edit(
        &mut self,
        _edit: ConnectomeEditNothing,
        _data: &mut S3Connectome<FIQ>,
    ) -> Result<ConnectomeEditResultantNothing, ConnectomeEditError<FIQ>> {
        Ok(ConnectomeEditResultantNothing)
    }
}

//region What tools read, which this engine doesn't keep or give yet

const NO_FIRE_RECORD: &str = "This engine can't keep a history of fires yet";
const NO_NEURON_STATE: &str = "This engine can't give the state of its neurons yet";

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditSetFireRecording<FIQ>, S3Connectome<FIQ>> for S3ConnectomeAllocator {
    async fn handle_edit(
        &mut self,
        _edit: ConnectomeEditSetFireRecording<FIQ>,
        _data: &mut S3Connectome<FIQ>,
    ) -> Result<ConnectomeEditResultantSetFireRecording, ConnectomeEditError<FIQ>> {
        Err(ConnectomeEditError::GeneralEngineFailure(NO_FIRE_RECORD, false))
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditHoldFireRecords, S3Connectome<FIQ>> for S3ConnectomeAllocator {
    async fn handle_edit(
        &mut self,
        _edit: ConnectomeEditHoldFireRecords,
        _data: &mut S3Connectome<FIQ>,
    ) -> Result<ConnectomeEditResultantHoldFireRecords, ConnectomeEditError<FIQ>> {
        Err(ConnectomeEditError::GeneralEngineFailure(NO_FIRE_RECORD, false))
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditQueryFireRecord<FIQ>, S3Connectome<FIQ>> for S3ConnectomeAllocator {
    async fn handle_edit(
        &mut self,
        _edit: ConnectomeEditQueryFireRecord<FIQ>,
        _data: &mut S3Connectome<FIQ>,
    ) -> Result<ConnectomeEditResultantQueryFireRecord<FIQ>, ConnectomeEditError<FIQ>> {
        Err(ConnectomeEditError::GeneralEngineFailure(NO_FIRE_RECORD, false))
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditQueryNeuronState<FIQ>, S3Connectome<FIQ>> for S3ConnectomeAllocator {
    async fn handle_edit(
        &mut self,
        _edit: ConnectomeEditQueryNeuronState<FIQ>,
        _data: &mut S3Connectome<FIQ>,
    ) -> Result<ConnectomeEditResultantQueryNeuronState, ConnectomeEditError<FIQ>> {
        Err(ConnectomeEditError::GeneralEngineFailure(NO_NEURON_STATE, false))
    }
}

//endregion

//region Time, which the engine can't measure yet

const NO_CLOCK: &str = "This engine has no clock yet, so it can't say how long bursts take";

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditQueryMetrics, S3Connectome<FIQ>> for S3ConnectomeAllocator {
    async fn handle_edit(
        &mut self,
        _edit: ConnectomeEditQueryMetrics,
        _data: &mut S3Connectome<FIQ>,
    ) -> Result<ConnectomeEditResultantQueryMetrics, ConnectomeEditError<FIQ>> {
        Err(ConnectomeEditError::GeneralEngineFailure(NO_CLOCK, false))
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditTimeBudget, S3Connectome<FIQ>> for S3ConnectomeAllocator {
    async fn handle_edit(
        &mut self,
        _edit: ConnectomeEditTimeBudget,
        _data: &mut S3Connectome<FIQ>,
    ) -> Result<ConnectomeEditResultantTimeBudget, ConnectomeEditError<FIQ>> {
        Err(ConnectomeEditError::GeneralEngineFailure(NO_CLOCK, false))
    }
}

//endregion

//region Removals. The engine keeps every axon bundle it was loaded with, so it never answers that it would remove one

#[cfg(all(target_os = "none", not(feature = "allow-reshape-edits")))]
fn cant_remove<FIQ: FeagiIndexQuantization>() -> ConnectomeEditError<FIQ> {
    ConnectomeEditError::ConnectomeEditingNotAllowed
}

// The error above exists only on a chip built without `allow-reshape-edits`
#[cfg(not(all(target_os = "none", not(feature = "allow-reshape-edits"))))]
fn cant_remove<FIQ: FeagiIndexQuantization>() -> ConnectomeEditError<FIQ> {
    ConnectomeEditError::GeneralEngineFailure("This engine can't remove axon bundles", false)
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditCheckAxonBundleRemoval<FIQ>, S3Connectome<FIQ>> for S3ConnectomeAllocator {
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditCheckAxonBundleRemoval<FIQ>,
        data: &mut S3Connectome<FIQ>,
    ) -> Result<ConnectomeEditResultantCheckAxonBundleRemoval, ConnectomeEditError<FIQ>> {
        match data.axon_bundles.table_axon_bundle.get(edit.bundle) {
            Some(_) => Err(cant_remove()),
            None => Ok(ConnectomeEditResultantCheckAxonBundleRemoval(Some(AxonBundleRemovalRefusal::Missing))),
        }
    }
}

//endregion

//region Learning and memories, of which there are none

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditQueryLearnedMapping<FIQ>, S3Connectome<FIQ>> for S3ConnectomeAllocator {
    async fn handle_edit(
        &mut self,
        _edit: ConnectomeEditQueryLearnedMapping<FIQ>,
        _data: &mut S3Connectome<FIQ>,
    ) -> Result<ConnectomeEditResultantQueryLearnedMapping, ConnectomeEditError<FIQ>> {
        Ok(ConnectomeEditResultantQueryLearnedMapping(None))
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditQueryLearnedSynapseCounts, S3Connectome<FIQ>> for S3ConnectomeAllocator {
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditQueryLearnedSynapseCounts,
        _data: &mut S3Connectome<FIQ>,
    ) -> Result<ConnectomeEditResultantQueryLearnedSynapseCounts<FIQ>, ConnectomeEditError<FIQ>> {
        let asked = edit.mappings.end.saturating_sub(edit.mappings.start);
        if asked as usize > LEARNED_SYNAPSES_REPLY_CAPACITY {
            return Err(ConnectomeEditError::LearnedMappingRangeTooLong(asked));
        }
        Ok(ConnectomeEditResultantQueryLearnedSynapseCounts(Default::default()))
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditQueryMemoryArea<FIQ>, S3Connectome<FIQ>> for S3ConnectomeAllocator {
    async fn handle_edit(
        &mut self,
        _edit: ConnectomeEditQueryMemoryArea<FIQ>,
        _data: &mut S3Connectome<FIQ>,
    ) -> Result<ConnectomeEditResultantQueryMemoryArea, ConnectomeEditError<FIQ>> {
        Ok(ConnectomeEditResultantQueryMemoryArea(None))
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditQueryMemories<FIQ>, S3Connectome<FIQ>> for S3ConnectomeAllocator {
    async fn handle_edit(
        &mut self,
        _edit: ConnectomeEditQueryMemories<FIQ>,
        _data: &mut S3Connectome<FIQ>,
    ) -> Result<ConnectomeEditResultantQueryMemories, ConnectomeEditError<FIQ>> {
        Ok(ConnectomeEditResultantQueryMemories(None))
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditQueryMemory<FIQ>, S3Connectome<FIQ>> for S3ConnectomeAllocator {
    async fn handle_edit(
        &mut self,
        _edit: ConnectomeEditQueryMemory<FIQ>,
        _data: &mut S3Connectome<FIQ>,
    ) -> Result<ConnectomeEditResultantQueryMemory, ConnectomeEditError<FIQ>> {
        Ok(ConnectomeEditResultantQueryMemory(MemoryAnswer::NotMemoryArea))
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditQueryMemoryNeurons<FIQ>, S3Connectome<FIQ>> for S3ConnectomeAllocator {
    async fn handle_edit(
        &mut self,
        _edit: ConnectomeEditQueryMemoryNeurons<FIQ>,
        _data: &mut S3Connectome<FIQ>,
    ) -> Result<ConnectomeEditResultantQueryMemoryNeurons<FIQ>, ConnectomeEditError<FIQ>> {
        Ok(ConnectomeEditResultantQueryMemoryNeurons(MemoryAnswer::NotMemoryArea))
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditQueryMemoryLinks<FIQ>, S3Connectome<FIQ>> for S3ConnectomeAllocator {
    async fn handle_edit(
        &mut self,
        _edit: ConnectomeEditQueryMemoryLinks<FIQ>,
        _data: &mut S3Connectome<FIQ>,
    ) -> Result<ConnectomeEditResultantQueryMemoryLinks<FIQ>, ConnectomeEditError<FIQ>> {
        Ok(ConnectomeEditResultantQueryMemoryLinks(MemoryAnswer::NotMemoryArea))
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditLearningSwitch<FIQ>, S3Connectome<FIQ>> for S3ConnectomeAllocator {
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditLearningSwitch<FIQ>,
        data: &mut S3Connectome<FIQ>,
    ) -> Result<ConnectomeEditResultantLearningSwitch, ConnectomeEditError<FIQ>> {
        let is_there = match edit.target {
            LearningTarget::MemoryArea(area) => data.neurons.table_cortical.get(area).is_some(),
            LearningTarget::AxonBundle(bundle) => data.axon_bundles.table_axon_bundle.get(bundle).is_some(),
            LearningTarget::LearnedMapping { .. } => false,
        };
        Err(does_not_learn(is_there))
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditResetWeights<FIQ>, S3Connectome<FIQ>> for S3ConnectomeAllocator {
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditResetWeights<FIQ>,
        data: &mut S3Connectome<FIQ>,
    ) -> Result<ConnectomeEditResultantResetWeights, ConnectomeEditError<FIQ>> {
        let is_there = match edit.target {
            WeightsTarget::AxonBundle(bundle) => data.axon_bundles.table_axon_bundle.get(bundle).is_some(),
            WeightsTarget::LearnedMapping { .. } => false,
        };
        Err(does_not_learn(is_there))
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditAreaReset<FIQ>, S3Connectome<FIQ>> for S3ConnectomeAllocator {
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditAreaReset<FIQ>,
        data: &mut S3Connectome<FIQ>,
    ) -> Result<ConnectomeEditResultantAreaReset<FIQ>, ConnectomeEditError<FIQ>> {
        Err(match data.neurons.table_cortical.get(edit.area) {
            Some(_) => ConnectomeEditError::GeneralEngineFailure("This engine can't put the neurons of an area to rest yet", false),
            None => ConnectomeEditError::InvalidCorticalAreaIndex(edit.area),
        })
    }
}

fn does_not_learn<FIQ: FeagiIndexQuantization>(is_there: bool) -> ConnectomeEditError<FIQ> {
    if is_there {
        ConnectomeEditError::LearningTargetDoesNotLearn
    } else {
        ConnectomeEditError::LearningTargetMissing
    }
}

//endregion
