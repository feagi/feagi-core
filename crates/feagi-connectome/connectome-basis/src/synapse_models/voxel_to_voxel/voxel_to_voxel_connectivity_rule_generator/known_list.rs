use crate::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::neuron_layout::NeuronLayoutParameters;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::voxel_to_voxel_connectivity_rule_generator::{checked_pair_count, ConnectivityGeneratorInitError, VoxelToVoxelConnectivityRuleGenerator, VoxelToVoxelConnectivityRuleGeneratorEnum, numbered_synapses, VoxelToVoxelGeneratedSynapseMapping};
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::synapse_models::wrapped_indexing::{AxonBundleLocalSynapseCount, SynapseCount};

/// Connectivity Generator (Voxel to Voxel) that connects an explicitly given list of neuron pairs,
/// in the given order. Pairs with a neuron outside its area are skipped and generate nothing
#[derive(Debug, Clone)]
pub struct ConnectivityGeneratorVoxelKnownList<FIQ: FeagiIndexQuantization> {
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    /// Only the pairs that fit both layouts, so iterating never needs to check
    known: Vec<(CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>)>,
    number_pairs: AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>,
    number_skipped: SynapseCount<FIQ::SynapseIndexCountQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityGeneratorVoxelKnownList<FIQ> {
    /// Drops the pairs with a neuron outside its layout (counting them as skipped), and validates
    /// that the number of remaining neuron pairs fits the synapse index quantization
    pub fn new(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        mut known: Vec<(CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>)>,
    ) -> Result<Self, ConnectivityGeneratorInitError> {
        let source_neurons = source_layout.get_number_neurons_to_allocate_for().quant_to_usize();
        let destination_neurons = destination_layout.get_number_neurons_to_allocate_for().quant_to_usize();

        let given_pairs = known.len();
        known.retain(|(source, destination)| {
            source.quant_to_usize() < source_neurons && destination.quant_to_usize() < destination_neurons
        });
        let number_skipped = SynapseCount::quant_from_usize_unchecked(given_pairs - known.len());
        let number_pairs = checked_pair_count::<FIQ>(&[known.len()])?;

        Ok(Self {
            source_layout,
            destination_layout,
            known,
            number_pairs,
            number_skipped,
        })
    }
}

impl<FIQ: FeagiIndexQuantization> VoxelToVoxelConnectivityRuleGenerator<FIQ> for ConnectivityGeneratorVoxelKnownList<FIQ> {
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
        self.number_skipped
    }

    fn into_enum(self) -> VoxelToVoxelConnectivityRuleGeneratorEnum<FIQ> {
        VoxelToVoxelConnectivityRuleGeneratorEnum::KnownList(self)
    }

    fn iter(&self) -> impl ExactSizeIterator<Item=VoxelToVoxelGeneratedSynapseMapping<FIQ>> {
        numbered_synapses(self.known.iter().copied())
    }
}
