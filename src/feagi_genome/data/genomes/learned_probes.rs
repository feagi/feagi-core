//! What a saved brain holds of what it learned, for tests outside of this folder

use super::file::GenomeFileKind;
use super::storage::{sealed::GenesisDensityStorageOrGenerator, GenomeStorage};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::stored_links::{StoredLearnedSource, StoredLearnedSources};
use core::num::NonZeroU32;
use crate::basis::neurons::CorticalAreaNeuronLocalIndex;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutParameters;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::{NeurogenesisMethod, NeurogenesisStorageOrGenerator};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::{quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit, NMFeagiLegacyMemoryQuantEnum};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::NMFeagiLegacyMemoryDataNeuronInternal;
use crate::feagi_connectome::connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationLegacy};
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

    /// Every link that memory areas learned, if there is one
    pub(crate) fn learned_links(&self) -> Option<String> {
        let links: Vec<_> = self.learned.as_ref()?.links.iter().map(|(mapping, sources)| format!("{mapping:?} {sources:?}")).collect();
        (!links.is_empty()).then(|| format!("{links:?}"))
    }
}

impl GenomeStorage<FeagiIndexQuantizationLegacy, GenesisDensityStorageOrGenerator> {
    /// Every learned link as (source slot, source birth, destination slot, destination birth, what it learned)
    pub(crate) fn link_list(&self) -> Vec<(u32, u32, u32, Option<u32>, String)> {
        let mappings = self.learned.iter().flat_map(|learned| &learned.links);
        mappings
            .flat_map(|(_, StoredLearnedSources::Float32(sources))| sources)
            .flat_map(|source| source.links.iter().map(|link| (source.source, source.birth, link.destination, link.destination_birth, format!("{:?}", link.learning))))
            .collect()
    }

    /// A file of this kind of the same brain without any of its learned links
    pub(crate) fn file_without_links(mut self, is_connectome: bool) -> Vec<u8> {
        let kind = if is_connectome { GenomeFileKind::Connectome } else { GenomeFileKind::GenomePlus };
        self.learned.as_mut().expect("says what it holds").links.clear();
        self.to_learned_file_bytes(kind).expect("can be written")
    }

    /// Genome+ files of this brain with links that are refused as damaged. Each is made from this as read from a file, which is
    /// changed
    pub(crate) fn hostile_link_files(read_again: impl Fn() -> Self) -> Vec<Vec<u8>> {
        type Change = fn(&mut Vec<StoredLearnedSource<u32, f32>>, &mut Option<NonZeroU32>);
        let changes: [Change; 8] = [
            |sources, _| sources[0].links[0].destination = u32::MAX - 1,
            |sources, most| {
                let mut other = sources[0].links[0];
                other.destination ^= 1;
                sources[0].links.push(other);
                *most = NonZeroU32::new(1);
            },
            |sources, _| {
                let again = sources[0].links[0];
                sources[0].links.push(again);
            },
            |sources, _| sources[0].birth += 1,
            |sources, _| sources[0].links[0].destination_birth = Some(sources[0].links[0].destination_birth.map_or(0, |birth| birth + 1)),
            |sources, _| sources[0].links[0].learning.weight = f32::NAN,
            |sources, _| sources[0].links[0].learning.weight = -1.0,
            |sources, _| sources[0].links[0].learning.trace = f32::INFINITY,
        ];
        changes
            .into_iter()
            .map(|change| {
                let mut brain = read_again();
                let (mapping, StoredLearnedSources::Float32(sources)) = &mut brain.learned.as_mut().expect("says what it holds").links[0];
                let most_links = &mut brain.learned_mappings.get_mut(mapping).expect("its mapping").most_links;
                change(sources, most_links);
                brain.to_learned_file_bytes(GenomeFileKind::GenomePlus).expect("can be written")
            })
            .collect()
    }
}
