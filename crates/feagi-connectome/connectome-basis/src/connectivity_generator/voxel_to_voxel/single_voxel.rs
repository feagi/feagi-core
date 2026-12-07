use crate::connectivity_generator::voxel_to_voxel::{neuron_index, voxel_index_helper, ConnectivityGeneratorVoxelToVoxel};
use crate::connectivity_generator::{ConnectivityGenerator, ConnectivityGeneratorEnum, LocalNeuronIndexPair};
use crate::neuron_model::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_model::wrapped_indexing::AxonBundleSynapseLocalCount;
use feagi_basis::neurons::DimensionalCorticalAreaDimensions;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::voxels::CorticalAreaVoxelCoordinates;

/// Connectivity Generator (Voxel to Voxel) that connects every neuron of a single source voxel to
/// every neuron of a single destination voxel. Both voxels are validated to fit on creation.
#[derive(Clone, Debug)]
pub struct ConnectivityGeneratorSingleVoxel<FIQ: FeagiIndexQuantization> {
    source_dims: DimensionalCorticalAreaDimensions<FIQ::NeuronIndexQuant>,
    destination_dims: DimensionalCorticalAreaDimensions<FIQ::NeuronIndexQuant>,
    source: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>,
    destination: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>,
    number_pairs: AxonBundleSynapseLocalCount<FIQ::SynapseIndexCountQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityGeneratorSingleVoxel<FIQ> {

    /// Construct a new single voxel connectivity generator once we know everything is valid
    pub fn new_validated(
        source_dims: DimensionalCorticalAreaDimensions<FIQ::NeuronIndexQuant>,
        destination_dims: DimensionalCorticalAreaDimensions<FIQ::NeuronIndexQuant>,
        source: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>,
        destination: CorticalAreaVoxelCoordinates<FIQ::NeuronIndexQuant>,
        number_pairs: AxonBundleSynapseLocalCount<FIQ::SynapseIndexCountQuant>,
    ) -> Self {
        Self {
            source_dims,
            destination_dims,
            source,
            destination,
            number_pairs,
        }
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
    fn source_dims(&self) -> &DimensionalCorticalAreaDimensions<FIQ::NeuronIndexQuant> {
        &self.source_dims
    }

    fn destination_dims(&self) -> &DimensionalCorticalAreaDimensions<FIQ::NeuronIndexQuant> {
        &self.destination_dims
    }

    fn number_of_neuron_pairs(&self) -> &AxonBundleSynapseLocalCount<FIQ::SynapseIndexCountQuant> {
        &self.number_pairs
    }

    fn number_of_skipped_elements(&self) -> usize {
        // Both voxels are checked when spawning, so nothing is ever skipped
        0
    }

    fn iter(&self) -> impl ExactSizeIterator<Item = LocalNeuronIndexPair<FIQ>> {
        let source_layout = voxel_index_helper::<FIQ>(self.source_dims);
        let destination_layout = voxel_index_helper::<FIQ>(self.destination_dims);
        let destination_density = self.destination_dims.as_slice()[3].quant_to_usize();
        let (source_voxel, destination_voxel) = (self.source, self.destination);

        (0..self.number_pairs.quant_to_usize()).map(move |pair_index| {
            let source_d = pair_index / destination_density;
            let destination_d = pair_index % destination_density;
            (
                neuron_index::<FIQ>(&source_layout, &source_voxel, source_d),
                neuron_index::<FIQ>(&destination_layout, &destination_voxel, destination_d),
            )
        })
    }
}
