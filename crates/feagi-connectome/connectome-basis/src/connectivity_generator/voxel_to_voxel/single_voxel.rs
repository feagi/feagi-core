use crate::connectivity_generator::voxel_to_voxel::ConnectivityGeneratorVoxelToVoxel;
use crate::connectivity_generator::{checked_pair_count, ConnectivityGenerator, ConnectivityGeneratorEnum, ConnectivityGeneratorInitError, LocalNeuronIndexPair};
use crate::neuron_models::model_basis::neuron_layout::NeuronLayout;
use crate::neuron_models::model_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_model::wrapped_indexing::{AxonBundleLocalSynapseCount, SynapseCount};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::voxels::CorticalAreaVoxelCoordinates;

/// Connectivity Generator (Voxel to Voxel) that connects every neuron of a single source voxel to
/// every neuron of a single destination voxel. If either voxel does not fit its area, every
/// neuron pair is skipped and nothing is generated
#[derive(Clone, Debug)]
pub struct ConnectivityGeneratorSingleVoxel<FIQ: FeagiIndexQuantization> {
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    source: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>,
    destination: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>,
    number_pairs: AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityGeneratorSingleVoxel<FIQ> {

    /// Validates that the number of neuron pairs fits the synapse index quantization
    pub fn new(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        source: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>,
        destination: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant>,
    ) -> Result<Self, ConnectivityGeneratorInitError> {
        // A voxel outside its area leaves no valid voxel pair
        let is_valid = source_layout.contains_voxel(&source) && destination_layout.contains_voxel(&destination);
        let number_pairs = checked_pair_count::<FIQ>(&[
            usize::from(is_valid),
            source_layout.get_cortical_layout_context().as_slice()[3].quant_to_usize(),
            destination_layout.get_cortical_layout_context().as_slice()[3].quant_to_usize(),
        ])?;

        Ok(Self {
            source_layout,
            destination_layout,
            source,
            destination,
            number_pairs,
        })
    }
}

impl<FIQ: FeagiIndexQuantization> Into<ConnectivityGeneratorEnum<FIQ>> for ConnectivityGeneratorSingleVoxel<FIQ> {
    fn into(self) -> ConnectivityGeneratorEnum<FIQ> {
        ConnectivityGeneratorEnum::SingleVoxel(self)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityGenerator<FIQ> for ConnectivityGeneratorSingleVoxel<FIQ> {
    type MappingInputLayout = NeuronLayoutVoxel<FIQ>;
    type MappingOutputLayout = NeuronLayoutVoxel<FIQ>;
}

impl<FIQ: FeagiIndexQuantization> ConnectivityGeneratorVoxelToVoxel<FIQ> for ConnectivityGeneratorSingleVoxel<FIQ> {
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
        // There is only the one voxel pair. If either voxel does not fit its area, every pair of
        // a neuron in the source voxel with a neuron in the destination voxel is skipped
        if self.source_layout.contains_voxel(&self.source)
            && self.destination_layout.contains_voxel(&self.destination) {
            SynapseCount::QUANT_ZERO
        } else {
            let source_density = self.source_dims().as_slice()[3].quant_to_usize();
            let destination_density = self.destination_dims().as_slice()[3].quant_to_usize();
            SynapseCount::quant_from_usize_unchecked(source_density.saturating_mul(destination_density))
        }
    }

    fn iter(&self) -> impl ExactSizeIterator<Item = LocalNeuronIndexPair<FIQ>> {
        let (source_layout, destination_layout) = (self.source_layout, self.destination_layout);
        let destination_density = self.destination_dims().as_slice()[3].quant_to_usize();
        let (source_voxel, destination_voxel) = (self.source, self.destination);

        (0..self.number_pairs.quant_to_usize()).map(move |pair_index| {
            let source_d = pair_index / destination_density;
            let destination_d = pair_index % destination_density;
            (
                source_layout.voxel_neuron_to_index(&source_voxel, source_d),
                destination_layout.voxel_neuron_to_index(&destination_voxel, destination_d),
            )
        })
    }
}
