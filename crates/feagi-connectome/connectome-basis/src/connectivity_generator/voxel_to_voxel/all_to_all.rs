use crate::connectivity_generator::{ConnectivityGenerator, ConnectivityGeneratorEnum, LocalNeuronIndexPair};
use crate::connectivity_generator::voxel_to_voxel::ConnectivityGeneratorVoxelToVoxel;
use crate::neuron_model::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_model::wrapped_indexing::AxonBundleSynapseLocalCount;
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

/// Connectivity Generator (Voxel to Voxel) that connects every neuron of the source area to every
/// neuron in the destination area. Yes this is expensive. No User Parameters
#[derive(Debug, Clone)]
pub struct ConnectivityGeneratorVoxelAllToAll<FIQ: FeagiIndexQuantization> {
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    number_pairs: AxonBundleSynapseLocalCount<FIQ::SynapseIndexCountQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityGeneratorVoxelAllToAll<FIQ> {
    pub fn new(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        number_pairs: AxonBundleSynapseLocalCount<FIQ::SynapseIndexCountQuant>,
    ) -> Self {
        Self {
            source_layout,
            destination_layout,
            number_pairs,
        }
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityGeneratorVoxelToVoxel<FIQ> for ConnectivityGeneratorVoxelAllToAll<FIQ> {
    fn source_layout(&self) -> &NeuronLayoutVoxel<FIQ> {
        &self.source_layout
    }

    fn destination_layout(&self) -> &NeuronLayoutVoxel<FIQ> {
        &self.destination_layout
    }

    fn number_of_neuron_pairs(&self) -> &AxonBundleSynapseLocalCount<FIQ::SynapseIndexCountQuant> {
        &self.number_pairs
    }
    
    fn number_of_skipped_elements(&self) -> usize {
        // None are ever skipped, its an all to all
        0
    }

    fn iter(&self) -> impl ExactSizeIterator<Item=LocalNeuronIndexPair<FIQ>> {
        let destination_neurons = self.destination_dims().spatial_element_count();

        (0..self.number_pairs.quant_to_usize()).map(move |pair_index| {
            (
                CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(pair_index / destination_neurons),
                CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(pair_index % destination_neurons),
            )
        })
    }
}

impl<FIQ: FeagiIndexQuantization> Into<ConnectivityGeneratorEnum<FIQ>> for ConnectivityGeneratorVoxelAllToAll<FIQ> {
    fn into(self) -> ConnectivityGeneratorEnum<FIQ> {
        ConnectivityGeneratorEnum::AllToAll(self)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityGenerator<FIQ> for ConnectivityGeneratorVoxelAllToAll<FIQ> {
    type MappingInputLayout = NeuronLayoutVoxel<FIQ>;
    type MappingOutputLayout = NeuronLayoutVoxel<FIQ>;
}
