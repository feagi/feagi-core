use crate::connectivity_generator::voxel_to_voxel::{neuron_index, ConnectivityGeneratorVoxelToVoxel};
use crate::connectivity_generator::{ConnectivityGenerator, ConnectivityGeneratorEnum, LocalNeuronIndexPair};
use crate::neuron_model::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_model::wrapped_indexing::AxonBundleSynapseLocalCount;
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::voxels::CorticalAreaVoxelCoordinates;

/// Connectivity Generator (Voxel to Voxel) that connects every neuron of a single voxel in the
/// source area to every neuron of the destination area. The voxel is validated to fit on creation.
#[derive(Clone, Debug)]
pub struct ConnectivityGeneratorVoxelToAll<FIQ: FeagiIndexQuantization> {
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    source: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>,
    number_pairs: AxonBundleSynapseLocalCount<FIQ::SynapseIndexCountQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityGeneratorVoxelToAll<FIQ> {
    /// Construct a new single Voxel To All connectivity generator once we know everything is valid
    pub fn new_validated(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        source: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>,
        number_pairs: AxonBundleSynapseLocalCount<FIQ::SynapseIndexCountQuant>,
    ) -> Self {
        Self {
            source_layout,
            destination_layout,
            source,
            number_pairs,
        }
    }
}

impl<FIQ: FeagiIndexQuantization> Into<ConnectivityGeneratorEnum<FIQ>> for ConnectivityGeneratorVoxelToAll<FIQ> {
    fn into(self) -> ConnectivityGeneratorEnum<FIQ> {
        ConnectivityGeneratorEnum::VoxelToAll(self)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityGenerator<FIQ> for ConnectivityGeneratorVoxelToAll<FIQ> {
    type MappingInputLayout = NeuronLayoutVoxel<FIQ>;
    type MappingOutputLayout = NeuronLayoutVoxel<FIQ>;
}

impl<FIQ: FeagiIndexQuantization> ConnectivityGeneratorVoxelToVoxel<FIQ> for ConnectivityGeneratorVoxelToAll<FIQ> {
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
        // The single source voxel is checked when spawning, so nothing is ever skipped
        0
    }

    fn iter(&self) -> impl ExactSizeIterator<Item = LocalNeuronIndexPair<FIQ>> {
        let source_layout = self.source_layout;
        let destination_neurons = self.destination_dims().spatial_element_count();
        let source_voxel = self.source;

        (0..self.number_pairs.quant_to_usize()).map(move |pair_index| {
            let source_d = pair_index / destination_neurons;
            let destination_index = pair_index % destination_neurons;
            (
                neuron_index::<FIQ>(&source_layout, &source_voxel, source_d),
                CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(destination_index),
            )
        })
    }
}
