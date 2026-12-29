//! What a saved brain holds of what it learned, for tests outside of this folder

use super::storage::{sealed::GenesisDensityStorageOrGenerator, GenomeStorage};
use crate::basis::neurons::CorticalAreaNeuronLocalIndex;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutParameters;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::{NeurogenesisMethod, NeurogenesisStorageOrGenerator};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::{quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit, NMFeagiLegacyMemoryQuantEnum};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::NMFeagiLegacyMemoryDataNeuronInternal;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_basis::synapse_models::plasticity::SynapseLearning;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::{voxel_plastic::SMV2VPlasticQuantEnum, SMV2VData};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesisStorageOrGenerator as SynapticStorageOrGenerator;
use crate::feagi_genome::basis::cortical_area::processing::memory::CSTProcessingMemoryNMEnum;
use crate::feagi_genome::basis::cortical_area::processing::CTProcessingEnum;
use crate::feagi_genome::basis::cortical_area::CorticalTypedEnum;

impl<FIQ: FeagiIndexQuantization> GenomeStorage<FIQ, GenesisDensityStorageOrGenerator> {
    /// The weights and traces of every connection that learns, if one of the weights changed
    pub(crate) fn learned_weights(&self) -> Option<String> {
        let mut mappings: Vec<_> = self.mappings_voxel_to_voxel.iter().collect();
        mappings.sort_by_key(|(id, _)| format!("{id:?}"));
        let synapses: Vec<_> = mappings
            .into_iter()
            .flat_map(|(_, mapping)| mapping.get_mappings().values())
            .filter_map(|entry| match entry.synapse_model_parameters() {
                SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(SynapticStorageOrGenerator::Storage(storage))) => Some(storage.copy_internal_data().synapses.0),
                _ => None,
            })
            .collect();
        synapses.iter().flatten().any(|synapse| *synapse != SynapseLearning::new(1.0)).then(|| format!("{synapses:?}"))
    }

    /// Which memory neuron stands for which pattern, if one is stored. Their counters move with every burst
    pub(crate) fn stored_memories(&self) -> Option<String> {
        let memories: Vec<_> = self
            .cortical_areas
            .values()
            .flat_map(|area| {
                let CorticalTypedEnum::Processing(CTProcessingEnum::Memory(CSTProcessingMemoryNMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(
                    NeurogenesisStorageOrGenerator::Storage(storage),
                )))) = &area.neurogenesis
                else {
                    return Vec::new();
                };
                let layout = storage.get_neuron_layout();
                (0..layout.get_number_neurons_to_allocate_for().quant_to_usize())
                    .map(|neuron| storage.spawn_neuron_data_at(layout, &CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron)).0)
                    .filter(|neuron: &NMFeagiLegacyMemoryDataNeuronInternal<NMFeagiLegacyMemoryQuantStandard32Bit>| neuron.memory.is_in_use())
                    .map(|neuron| format!("{:?} {}", neuron.memory.pattern, neuron.memory.birth_number))
                    .collect()
            })
            .collect();
        (!memories.is_empty()).then(|| format!("{memories:?}"))
    }
}
