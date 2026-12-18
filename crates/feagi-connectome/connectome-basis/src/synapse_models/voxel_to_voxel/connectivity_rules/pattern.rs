use serde::{Deserialize, Serialize};
use crate::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::neuron_layout::NeuronLayoutParameters;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::connectivity_rules::{checked_pair_count, ConnectivityRuleMapperInitError, ConnectivityRuleMapper, ConnectivityRuleMapperEnum, numbered_synapses, VoxelToVoxelGeneratedSynapseMapping, ConnectivityRuleMapperInitParameters};
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, AxonBundleLocalSynapseIndex, SynapseCount};

/// The values per dimension axis for an entry in a pattern connectivity rule
pub enum PatternElementValue {
    Number(i32), // I am making the assumption that no user will want to connect a voxel more than 2b in any direction
    Wildcard, // *
    Any, // ?
}

// TODO placeholder: a real pattern is not implemented yet, this only connects a single neuron pair

/// Connectivity Generator (Voxel to Voxel) that will connect neurons by a pattern. For now a
/// placeholder holding a single neuron pair. If either neuron does not fit its area, the pair is
/// skipped and nothing is generated
#[derive(Debug, Clone)]
pub struct ConnectivityRuleMapperPattern<FIQ: FeagiIndexQuantization> {
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    pair: (CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>),
    number_pairs: AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectivityRulePatternParameters<FIQ: FeagiIndexQuantization>(
    pub (CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>)
);

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperInitParameters<FIQ> for ConnectivityRulePatternParameters<FIQ> {}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperPattern<FIQ> {
    /// Validates that the number of neuron pairs fits the synapse index quantization
    fn new(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        pair: (CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>),
    ) -> Result<Self, ConnectivityRuleMapperInitError> {
        // A neuron outside its area leaves no valid pair
        let is_valid = pair_fits_layouts(&source_layout, &destination_layout, &pair);
        let number_pairs = checked_pair_count::<FIQ>(&[usize::from(is_valid)])?;

        Ok(Self {
            source_layout,
            destination_layout,
            pair,
            number_pairs,
        })
    }
}

impl<FIQ: FeagiIndexQuantization> From<ConnectivityRuleMapperPattern<FIQ>> for ConnectivityRuleMapperEnum<FIQ> {
    fn from(value: ConnectivityRuleMapperPattern<FIQ>) -> Self {
        ConnectivityRuleMapperEnum::Pattern(value)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapper<FIQ> for ConnectivityRuleMapperPattern<FIQ> {
    type InitParameters = ConnectivityRulePatternParameters<FIQ>;

    fn init_generator(source_layout: NeuronLayoutVoxel<FIQ>, destination_layout: NeuronLayoutVoxel<FIQ>, parameters: Self::InitParameters) -> Result<Self, ConnectivityRuleMapperInitError> {
        Self::new(
            source_layout,
            destination_layout,
            parameters.0
        )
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
        // There is only the one pair, generated or skipped
        if pair_fits_layouts(&self.source_layout, &self.destination_layout, &self.pair) {
            SynapseCount::QUANT_ZERO
        } else {
            SynapseCount::quant_from_usize_unchecked(1)
        }
    }

    fn into_enum(self) -> ConnectivityRuleMapperEnum<FIQ> {
        ConnectivityRuleMapperEnum::Pattern(self)
    }

    fn iter(&self) -> impl ExactSizeIterator<Item=VoxelToVoxelGeneratedSynapseMapping<FIQ>> {
        let pair = self.pair;
        numbered_synapses((0..self.number_pairs.quant_to_usize()).map(move |_| pair))
    }
}


//region Internal

/// If both neurons of the pair fit their layouts
fn pair_fits_layouts<FIQ: FeagiIndexQuantization>(
    source_layout: &NeuronLayoutVoxel<FIQ>,
    destination_layout: &NeuronLayoutVoxel<FIQ>,
    (source, destination): &(CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>, CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>),
) -> bool {
    source.quant_to_usize() < source_layout.get_number_neurons_to_allocate_for().quant_to_usize()
        && destination.quant_to_usize() < destination_layout.get_number_neurons_to_allocate_for().quant_to_usize()
}

//endregion


