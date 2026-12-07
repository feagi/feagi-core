use crate::neuron_model::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_model::wrapped_indexing::AxonBundleSynapseLocalCount;
use feagi_basis::voxels::CorticalAreaVoxelLinearIndex;
use crate::connectivity_generator::{ConnectivityGenerator, ConnectivityGeneratorEnum, LocalNeuronIndexPair};
use crate::connectivity_generator::voxel_to_voxel::ConnectivityGeneratorVoxelToVoxel;

/// Connectivity Generator that connects source voxels to a destination voxels by a delta
#[derive(Debug, Clone)]
pub struct ConnectivityGeneratorVoxelVector<FIQ: FeagiIndexQuantization> {
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    number_pairs: AxonBundleSynapseLocalCount<FIQ::SynapseIndexCountQuant>,
    number_skipped: usize,
    offsets: Vec<ConnectivityGeneratorVoxelVectorElement<FIQ>>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityGeneratorVoxelVector<FIQ> {
    pub fn new_validated(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        number_pairs: AxonBundleSynapseLocalCount<FIQ::SynapseIndexCountQuant>,
        number_skipped: usize,
        offsets: Vec<ConnectivityGeneratorVoxelVectorElement<FIQ>>, // TODO disallow empty vecs
    ) -> Self {
        Self {
            source_layout,
            destination_layout,
            number_pairs,
            number_skipped,
            offsets,
        }
    }
}


impl<FIQ: FeagiIndexQuantization> Into<ConnectivityGeneratorEnum<FIQ>> for ConnectivityGeneratorVoxelVector<FIQ> {
    fn into(self) -> ConnectivityGeneratorEnum<FIQ> {
        ConnectivityGeneratorEnum::Vector(self)
    }
}


impl<FIQ: FeagiIndexQuantization> ConnectivityGenerator<FIQ> for ConnectivityGeneratorVoxelVector<FIQ> {
    type MappingInputLayout = NeuronLayoutVoxel<FIQ>;
    type MappingOutputLayout = NeuronLayoutVoxel<FIQ>;
}


impl<FIQ: FeagiIndexQuantization> ConnectivityGeneratorVoxelToVoxel<FIQ> for ConnectivityGeneratorVoxelVector<FIQ> {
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
        self.number_skipped
    }

    fn iter(&self) -> impl ExactSizeIterator<Item=LocalNeuronIndexPair<FIQ>> {
        // for each offset element, we go over each source voxel, then we get the coordinate of the
        // xyz delta (depending on the bool, we go positive or negative in that direction). If the
        // resultant voxel coordinate is out of bounds for the destination, it is skipped. If not,
        // we connect every neuron from the source voxel to the given destination voxel. Do this
        // for every source voxel, then do the next element.
    }
}


/// Defines the offset in directions required. bool defines positive (true if positive, false if negative)
#[derive(Debug, Clone)]
pub struct ConnectivityGeneratorVoxelVectorElement<FIQ: FeagiIndexQuantization> {
    pub x: (bool, CorticalAreaVoxelLinearIndex<FIQ::NeuronIndexQuant>), // yes this is dumb, but I dont care to deal with signed quantization conversion rn
    pub y: (bool, CorticalAreaVoxelLinearIndex<FIQ::NeuronIndexQuant>),
    pub z: (bool, CorticalAreaVoxelLinearIndex<FIQ::NeuronIndexQuant>),
}
