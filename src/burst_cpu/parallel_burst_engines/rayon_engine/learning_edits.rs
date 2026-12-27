//! Stopping and starting learning, and giving learned weights back their start, between bursts. No array changes its length. A burst reads the
//! switches and weights as it always did

use crate::burst_cpu::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::connectome::RayonConnectome;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::memory::memory_switch_mut;
use crate::burst_basis::connectome_editing::{
    ConnectomeEditError, ConnectomeEditHandler, ConnectomeEditLearningSwitch, ConnectomeEditResetWeights, ConnectomeEditResultantLearningSwitch,
    ConnectomeEditResultantResetWeights, ConnectomeEditStep, LearningTarget, WeightsTarget,
};
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::plasticity::SynapseLearning;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticQuantDefinition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VDefinition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::{EngineAxonBundleIndex, SynapseModelAxonBundleQuantIndex, SynapseModelSynapseQuantIndex};
use core::ops::Range;
use crate::basis::prelude::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};

/// Where a plastic axon bundle has its settings and its synapses among those of the plastic model
struct PlasticBundlePlace<FIQ: FeagiIndexQuantization> {
    settings: SynapseModelAxonBundleQuantIndex<FIQ::AxonBundleIndexCountQuant>,
    synapses: Range<usize>,
}

impl<FIQ: FeagiIndexQuantization> RayonConnectomeAllocator<FIQ> {
    fn plastic_bundle_place(
        &self,
        bundle: EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>,
        data: &RayonConnectome<FIQ>,
    ) -> Result<PlasticBundlePlace<FIQ>, ConnectomeEditError<FIQ>> {
        // The table keeps what a removed bundle had, so it does not tell if there is one
        if self.axon_bundles.get(bundle.quant_to_usize()).and_then(Option::as_ref).is_none() {
            return Err(ConnectomeEditError::LearningTargetMissing);
        }
        let table = data
            .table_axon_bundle
            .axon_bundle_lookups
            .get(bundle)
            .ok_or(ConnectomeEditError::LearningTargetMissing)?;
        match table.synapse_model_quant_identifier {
            SMV2VDefinition::Plastic(SMV2VPlasticQuantDefinition::Float32(_)) => {
                let start = table.model_synapse_quant_start.quant_to_usize();
                Ok(PlasticBundlePlace {
                    settings: table.model_axon_bundle_quant_start,
                    synapses: start..start + table.number_synapses.quant_to_usize(),
                })
            }
            SMV2VDefinition::Multiplier(_) => Err(ConnectomeEditError::LearningTargetDoesNotLearn),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditLearningSwitch<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditLearningSwitch<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeEditLearningSwitch<FIQ> as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        let missing = ConnectomeEditError::LearningTargetMissing;
        let switch = match edit.target {
            LearningTarget::MemoryArea(index) => {
                let Some(area) = data.memory_areas.find(index) else {
                    return Err(match self.cortical_areas.get(index.quant_to_usize()).and_then(Option::as_ref) {
                        Some(_) => ConnectomeEditError::LearningTargetDoesNotLearn,
                        None => missing,
                    });
                };
                let kind = data.memory_areas.kind_of(index).ok_or(ConnectomeEditError::LearningTargetMissing)?;
                memory_switch_mut(&mut data.cortical_model_data, kind, area.cortical_quant_index).ok_or(missing)?
            }
            LearningTarget::AxonBundle(bundle) => {
                let place = self.plastic_bundle_place(bundle, data)?;
                let element = data.axon_bundle_model_data.voxel_plastic_float_32.get_mut(place.settings);
                &mut element.ok_or(missing)?.internal.is_frozen
            }
            LearningTarget::LearnedMapping { source, destination } => {
                &mut data.learned_mappings.find_mut(source, destination).ok_or(missing)?.internal.is_frozen
            }
        };
        *switch = edit.is_frozen;
        Ok(ConnectomeEditResultantLearningSwitch)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeEditHandler<FIQ, ConnectomeEditResetWeights<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_edit(
        &mut self,
        edit: ConnectomeEditResetWeights<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeEditResetWeights<FIQ> as ConnectomeEditStep<FIQ>>::Resultant, ConnectomeEditError<FIQ>> {
        let missing = ConnectomeEditError::LearningTargetMissing;
        let (synapses, weight) = match edit.target {
            WeightsTarget::AxonBundle(bundle) => {
                let place = self.plastic_bundle_place(bundle, data)?;
                let settings = data.axon_bundle_model_data.voxel_plastic_float_32.get(place.settings).ok_or(missing)?;
                let weight = settings.properties.start_weight;
                let number_synapses = place.synapses.len() as u64;
                for synapse in place.synapses {
                    let index = SynapseModelSynapseQuantIndex::quant_from_usize_unchecked(synapse);
                    if let Some(element) = data.synapse_model_data.voxel_plastic_float_32.get_mut(index) {
                        element.internal = SynapseLearning::new(weight);
                    }
                }
                (number_synapses, weight)
            }
            WeightsTarget::LearnedMapping { source, destination } => {
                let (links, weight) = data.learned_mappings.find_mut(source, destination).ok_or(missing)?.reset_weights();
                (links, weight.quant_to_f32())
            }
        };
        Ok(ConnectomeEditResultantResetWeights { synapses, weight })
    }
}
