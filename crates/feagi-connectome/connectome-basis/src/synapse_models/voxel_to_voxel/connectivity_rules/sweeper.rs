use crate::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::connectivity_rules::basis::{every_voxel, only, voxel_count};
use crate::synapse_models::voxel_to_voxel::connectivity_rules::{
    block_synapses, checked_pair_count, known_size_and_density, voxel_size_and_density, ConnectedBlock, ConnectivityRuleMapper, ConnectivityRuleMapperEnum,
    ConnectivityRuleMapperInitError, VoxelToVoxelGeneratedSynapseMapping,
};
use crate::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, SynapseCount};

/// Connectivity Generator (Voxel to Voxel) that connects each voxel to the one after its own position in the
/// destination: along X, then at the start of the next Y, then at the start of the next Z. There is none after
/// the last voxel of the destination. A position past the end of an axis counts as being at its end. No User
/// Parameters
#[derive(Debug, Clone)]
pub struct ConnectivityRuleMapperSweeper<FIQ: FeagiIndexQuantization> {
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    number_pairs: AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperSweeper<FIQ> {
    /// Validates that the number of neuron pairs fits the synapse index quantization
    fn new(source_layout: NeuronLayoutVoxel<FIQ>, destination_layout: NeuronLayoutVoxel<FIQ>) -> Result<Self, ConnectivityRuleMapperInitError> {
        let (source_size, source_density) = voxel_size_and_density(&source_layout)?;
        let (destination_size, destination_density) = voxel_size_and_density(&destination_layout)?;
        let voxel_pairs = number_voxel_pairs(source_size, destination_size).ok_or(ConnectivityRuleMapperInitError::TooManySynapses)?;
        // Every neuron of a source voxel connects to every neuron of its destination voxels
        let number_pairs = checked_pair_count::<FIQ>(&[voxel_pairs, u64::from(source_density), u64::from(destination_density)])?;

        Ok(Self { source_layout, destination_layout, number_pairs })
    }
}

impl<FIQ: FeagiIndexQuantization> From<ConnectivityRuleMapperSweeper<FIQ>> for ConnectivityRuleMapperEnum<FIQ> {
    fn from(value: ConnectivityRuleMapperSweeper<FIQ>) -> Self {
        ConnectivityRuleMapperEnum::Sweeper(value)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapper<FIQ> for ConnectivityRuleMapperSweeper<FIQ> {
    type InitParameters = ();

    fn init_generator(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        _parameters: Self::InitParameters,
    ) -> Result<Self, ConnectivityRuleMapperInitError> {
        Self::new(source_layout, destination_layout)
    }

    fn source_layout(&self) -> &NeuronLayoutVoxel<FIQ> {
        &self.source_layout
    }

    fn destination_layout(&self) -> &NeuronLayoutVoxel<FIQ> {
        &self.destination_layout
    }

    fn number_of_neuron_pairs(&self) -> AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant> {
        self.number_pairs
    }

    fn number_skipped_synapses(&self) -> SynapseCount<FIQ::SynapseIndexCountQuant> {
        // None are ever skipped, as it names no voxels that could be outside an area
        SynapseCount::QUANT_ZERO
    }

    fn into_enum(self) -> ConnectivityRuleMapperEnum<FIQ> {
        ConnectivityRuleMapperEnum::Sweeper(self)
    }

    fn iter(&self) -> impl ExactSizeIterator<Item = VoxelToVoxelGeneratedSynapseMapping<FIQ>> {
        let (source_size, _) = known_size_and_density(&self.source_layout);
        let (destination_size, _) = known_size_and_density(&self.destination_layout);
        // One block at most per source voxel, so nothing can be connected twice. Without any destination voxel there
        // are no pairs, and no block is ever asked for
        let blocks = every_voxel(source_size)
            .filter_map(move |source| next_voxel(source, destination_size).map(|next| ConnectedBlock { source, destination: only(next) }));
        block_synapses(&self.source_layout, &self.destination_layout, self.number_pairs, blocks)
    }
}

//region Internal

/// None if there are more than fit 64 bits
fn number_voxel_pairs(source_size: [u32; 3], destination_size: [u32; 3]) -> Option<u64> {
    if source_size.contains(&0) || destination_size.contains(&0) {
        return Some(0);
    }
    // All but those at the last voxel of the destination, or past it, along every axis
    let without_next = [0, 1, 2].map(|axis| source_size[axis].saturating_sub(destination_size[axis] - 1));
    Some(voxel_count(source_size)? - voxel_count(without_next)?)
}

/// The voxel after the given one in an area of the given size, going along X first, then Y, then Z. A
/// position past the end of an axis counts as being at its end. None after the last voxel
fn next_voxel(voxel: [u32; 3], size: [u32; 3]) -> Option<[u32; 3]> {
    let [x, y, z] = [0, 1, 2].map(|axis| voxel[axis].min(size[axis] - 1));
    if x + 1 < size[0] {
        Some([x + 1, y, z])
    } else if y + 1 < size[1] {
        Some([0, y + 1, z])
    } else if z + 1 < size[2] {
        Some([0, 0, z + 1])
    } else {
        None
    }
}

//endregion
