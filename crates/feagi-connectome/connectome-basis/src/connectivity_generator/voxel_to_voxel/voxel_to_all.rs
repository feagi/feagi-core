use crate::connectivity_generator::voxel_to_voxel::ConnectivityGeneratorVoxelToVoxel;
use crate::connectivity_generator::{checked_pair_count, ConnectivityGenerator, ConnectivityGeneratorEnum, ConnectivityGeneratorInitError, LocalNeuronIndexPair};
use crate::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::neuron_layout::NeuronLayoutParameters;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::synapse_basis::wrapped_indexing::{AxonBundleLocalSynapseCount, SynapseCount};
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::voxels::CorticalAreaVoxelCoordinates;

/// Connectivity Generator (Voxel to Voxel) that connects every neuron of a single voxel in the
/// source area to every neuron of the destination area. If the voxel does not fit the source
/// area, every neuron pair is skipped and nothing is generated
#[derive(Clone, Debug)]
pub struct ConnectivityGeneratorVoxelToAll<FIQ: FeagiIndexQuantization> {
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    source: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>,
    number_pairs: AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityGeneratorVoxelToAll<FIQ> {
    /// Validates that the number of neuron pairs fits the synapse index quantization
    pub fn new(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        source: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>,
    ) -> Result<Self, ConnectivityGeneratorInitError> {
        // A source voxel outside the source area leaves no valid voxel pairs
        let number_pairs = checked_pair_count::<FIQ>(&[
            usize::from(source_layout.contains_voxel(&source)),
            source_layout.get_cortical_layout_context().as_slice()[3].quant_to_usize(),
            destination_layout.get_cortical_layout_context().number_contained_elements().quant_to_usize(),
        ])?;

        Ok(Self {
            source_layout,
            destination_layout,
            source,
            number_pairs,
        })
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

    fn number_of_neuron_pairs(&self) -> AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant> {
        self.number_pairs
    }

    fn number_skipped_neuron_pairs(&self) -> SynapseCount<FIQ::SynapseIndexCountQuant> {
        // Either the source voxel fits, or every pair of a neuron of that voxel with a
        // destination neuron is skipped
        if self.source_layout.contains_voxel(&self.source) {
            SynapseCount::QUANT_ZERO
        } else {
            let source_density = self.source_dims().as_slice()[3].quant_to_usize();
            let destination_neurons = self.destination_dims().number_contained_elements().quant_to_usize();
            SynapseCount::quant_from_usize_unchecked(source_density.saturating_mul(destination_neurons))
        }
    }

    fn iter(&self) -> impl ExactSizeIterator<Item = LocalNeuronIndexPair<FIQ>> {
        let source_layout = &self.source_layout;
        let destination_neurons = self.destination_dims().number_contained_elements().quant_to_usize();
        let source_voxel = self.source;

        (0..self.number_pairs.quant_to_usize()).map(move |pair_index| {
            let source_d = pair_index / destination_neurons;
            let destination_index = pair_index % destination_neurons;
            (
                source_layout.voxel_neuron_to_index(&source_voxel, source_d),
                CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(destination_index),
            )
        })
    }
}
