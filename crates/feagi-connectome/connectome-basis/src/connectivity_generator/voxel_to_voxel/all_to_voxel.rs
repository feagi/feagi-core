use crate::connectivity_generator::voxel_to_voxel::ConnectivityGeneratorVoxelToVoxel;
use crate::connectivity_generator::{checked_pair_count, ConnectivityGenerator, ConnectivityGeneratorEnum, ConnectivityGeneratorInitError, LocalNeuronIndexPair};
use crate::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::neuron_layout::NeuronLayoutParameters;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::synapse_basis::wrapped_indexing::{AxonBundleLocalSynapseCount, SynapseCount};
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::voxels::CorticalAreaVoxelCoordinates;

/// Connectivity Generator (Voxel to Voxel) that connects every neuron of the source area to every
/// neuron of a single voxel in the destination area. If the voxel does not fit the destination
/// area, every neuron pair is skipped and nothing is generated
#[derive(Debug, Clone)]
pub struct ConnectivityGeneratorAllToVoxel<FIQ: FeagiIndexQuantization> {
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    destination: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>,
    number_pairs: AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityGeneratorAllToVoxel<FIQ> {
    /// Validates that the number of neuron pairs fits the synapse index quantization
    pub fn new(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        destination: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>,
    ) -> Result<Self, ConnectivityGeneratorInitError> {
        // A destination voxel outside the destination area leaves no valid voxel pairs
        let number_pairs = checked_pair_count::<FIQ>(&[
            usize::from(destination_layout.contains_voxel(&destination)),
            source_layout.get_cortical_layout_context().number_contained_elements().quant_to_usize(),
            destination_layout.get_cortical_layout_context().as_slice()[3].quant_to_usize(),
        ])?;

        Ok(Self {
            source_layout,
            destination_layout,
            destination,
            number_pairs,
        })
    }
}

impl<FIQ: FeagiIndexQuantization> Into<ConnectivityGeneratorEnum<FIQ>> for ConnectivityGeneratorAllToVoxel<FIQ> {
    fn into(self) -> ConnectivityGeneratorEnum<FIQ> {
        ConnectivityGeneratorEnum::AllToVoxel(self)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityGenerator<FIQ> for ConnectivityGeneratorAllToVoxel<FIQ> {
    type MappingInputLayout = NeuronLayoutVoxel<FIQ>;
    type MappingOutputLayout = NeuronLayoutVoxel<FIQ>;
}

impl<FIQ: FeagiIndexQuantization> ConnectivityGeneratorVoxelToVoxel<FIQ> for ConnectivityGeneratorAllToVoxel<FIQ> {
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
        // Either the destination voxel fits, or every pair of a source neuron with a neuron of
        // that voxel is skipped
        if self.destination_layout.contains_voxel(&self.destination) {
            SynapseCount::QUANT_ZERO
        } else {
            let source_neurons = self.source_dims().number_contained_elements().quant_to_usize();
            let destination_density = self.destination_dims().as_slice()[3].quant_to_usize();
            SynapseCount::quant_from_usize_unchecked(source_neurons.saturating_mul(destination_density))
        }
    }

    fn iter(&self) -> impl ExactSizeIterator<Item = LocalNeuronIndexPair<FIQ>> {
        let destination_layout = &self.destination_layout;
        let destination_density = self.destination_dims().as_slice()[3].quant_to_usize();
        let destination_voxel = self.destination;

        (0..self.number_pairs.quant_to_usize()).map(move |pair_index| {
            let source_index = pair_index / destination_density;
            let destination_d = pair_index % destination_density;
            (
                CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(source_index),
                destination_layout.voxel_neuron_to_index(&destination_voxel, destination_d),
            )
        })
    }
}
