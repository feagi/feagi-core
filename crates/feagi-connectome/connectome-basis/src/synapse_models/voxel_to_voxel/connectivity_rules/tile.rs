use feagi_basis::prelude::{QuantizedElementBase, QuantizedUnsignedIntegerTrait};
use crate::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::connectivity_rules::basis::{every_voxel, only, positions, voxel_count};
use crate::synapse_models::voxel_to_voxel::connectivity_rules::{
    block_synapses, checked_pair_count, voxel_size_and_density, ConnectedBlock, ConnectivityRuleMapper, ConnectivityRuleMapperEnum,
    ConnectivityRuleMapperInitError, VoxelToVoxelGeneratedSynapseMapping,
};
use crate::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, SynapseCount};

/// Connectivity Generator (Voxel to Voxel) that fills the destination with the source. If the source has more
/// voxels than the destination, it is folded into it: every destination size along an axis, it starts over.
/// Otherwise it is repeated side by side until the destination is full. No User Parameters
#[derive(Debug, Clone)]
pub struct ConnectivityRuleMapperTile<FIQ: FeagiIndexQuantization> {
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    number_pairs: AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperTile<FIQ> {
    /// Validates that the number of neuron pairs fits the synapse index quantization
    fn new(source_layout: NeuronLayoutVoxel<FIQ>, destination_layout: NeuronLayoutVoxel<FIQ>) -> Result<Self, ConnectivityRuleMapperInitError> {
        let (source_size, source_density) = voxel_size_and_density(&source_layout);
        let (destination_size, destination_density) = voxel_size_and_density(&destination_layout);
        let voxel_pairs = if source_size.iter().chain(&destination_size).any(|length| length.is_zero()) {
            0
        } else {
            // Folding connects every source voxel once, repeating reaches every destination voxel once
            let voxels = |size| voxel_count::<_, u64>(size).ok_or(ConnectivityRuleMapperInitError::TooManySynapses);
            voxels(source_size)?.max(voxels(destination_size)?)
        };
        // Every neuron of a source voxel connects to every neuron of its destination voxels
        let number_pairs = checked_pair_count::<FIQ, _>(&[voxel_pairs, source_density.quant_to_u64_unchecked(), destination_density.quant_to_u64_unchecked()])?;

        Ok(Self { source_layout, destination_layout, number_pairs })
    }
}

impl<FIQ: FeagiIndexQuantization> From<ConnectivityRuleMapperTile<FIQ>> for ConnectivityRuleMapperEnum<FIQ> {
    fn from(value: ConnectivityRuleMapperTile<FIQ>) -> Self {
        ConnectivityRuleMapperEnum::Tile(value)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapper<FIQ> for ConnectivityRuleMapperTile<FIQ> {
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
        ConnectivityRuleMapperEnum::Tile(self)
    }

    fn iter(&self) -> impl ExactSizeIterator<Item = VoxelToVoxelGeneratedSynapseMapping<FIQ>> {
        let (source_size, _) = voxel_size_and_density(&self.source_layout);
        let (destination_size, _) = voxel_size_and_density(&self.destination_layout);
        // No row holds a position twice, so nothing can be connected twice. Rows have gaps, so each destination voxel
        // is a block of its own. Without any voxel there are no pairs, and no block is ever asked for
        let is_folded = voxel_count::<_, u64>(source_size) > voxel_count::<_, u64>(destination_size);
        let blocks = every_voxel(source_size).flat_map(move |source| {
            let [row_x, row_y, row_z] = [0, 1, 2].map(|axis| {
                if is_folded {
                    let position = source[axis] % destination_size[axis];
                    positions(position..position + FIQ::NeuronIndexCountQuant::QUANT_ONE).step_by(1)
                } else {
                    // Empty for a source position that is past the end of a shorter destination axis
                    positions(source[axis]..destination_size[axis]).step_by(source_size[axis].quant_to_usize())
                }
            });
            row_z.flat_map(move |z| {
                let row_x = row_x.clone();
                row_y.clone().flat_map(move |y| row_x.clone().map(move |x| ConnectedBlock { source, destination: only([x, y, z]) }))
            })
        });
        block_synapses(&self.source_layout, &self.destination_layout, self.number_pairs, blocks)
    }
}
