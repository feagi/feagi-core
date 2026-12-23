use crate::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::connectivity_rules::{
    checked_pair_count, voxel_coordinates, voxel_size_and_density, numbered_synapses, ConnectivityRuleMapper, ConnectivityRuleMapperEnum, ConnectivityRuleMapperInitError,
    ConnectivityRuleMapperInitParameters, VoxelToVoxelGeneratedSynapseMapping,
};
use crate::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, SynapseCount};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::SeededRandom;
use serde::{Deserialize, Serialize};

/// Connectivity Generator (Voxel to Voxel) that connects every source neuron to one destination voxel,
/// drawn at random. The same seed on areas of the same sizes always gives the same synapses, on every
/// platform, as nothing but the seed and the place of the source neuron decides a draw
#[derive(Debug, Clone)]
pub struct ConnectivityRuleMapperRandomizer<FIQ: FeagiIndexQuantization> {
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    seed: u64,
    number_pairs: AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectivityRuleRandomizerParameters {
    /// Decides every draw. Two rules with the same one are the same rule
    pub seed: u64,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperInitParameters<FIQ> for ConnectivityRuleRandomizerParameters {}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperRandomizer<FIQ> {
    /// Validates that the number of neuron pairs fits the synapse index quantization
    fn new(source_layout: NeuronLayoutVoxel<FIQ>, destination_layout: NeuronLayoutVoxel<FIQ>, seed: u64) -> Result<Self, ConnectivityRuleMapperInitError> {
        let ([source_x, source_y, source_z], source_density) = voxel_size_and_density(&source_layout);
        let (destination_size, destination_density) = voxel_size_and_density(&destination_layout);
        // Without a destination voxel there is nothing to draw from
        let drawn_voxels = u64::from(!destination_size.iter().any(|length| length.is_zero()));

        Ok(Self {
            number_pairs: checked_pair_count::<FIQ, _>(&[
                drawn_voxels,
                source_x.quant_to_u64_unchecked(),
                source_y.quant_to_u64_unchecked(),
                source_z.quant_to_u64_unchecked(),
                source_density.quant_to_u64_unchecked(),
                destination_density.quant_to_u64_unchecked(),
            ])?,
            source_layout,
            destination_layout,
            seed,
        })
    }
}

impl<FIQ: FeagiIndexQuantization> From<ConnectivityRuleMapperRandomizer<FIQ>> for ConnectivityRuleMapperEnum<FIQ> {
    fn from(value: ConnectivityRuleMapperRandomizer<FIQ>) -> Self {
        ConnectivityRuleMapperEnum::Randomizer(value)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapper<FIQ> for ConnectivityRuleMapperRandomizer<FIQ> {
    type InitParameters = ConnectivityRuleRandomizerParameters;

    fn init_generator(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        parameters: Self::InitParameters,
    ) -> Result<Self, ConnectivityRuleMapperInitError> {
        Self::new(source_layout, destination_layout, parameters.seed)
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
        // None are ever skipped, as only voxels of the destination are drawn
        SynapseCount::QUANT_ZERO
    }

    fn into_enum(self) -> ConnectivityRuleMapperEnum<FIQ> {
        ConnectivityRuleMapperEnum::Randomizer(self)
    }

    fn iter(&self) -> impl ExactSizeIterator<Item = VoxelToVoxelGeneratedSynapseMapping<FIQ>> {
        let ([source_x, source_y, _], source_density) = voxel_size_and_density(&self.source_layout);
        let (destination_size, destination_density) = voxel_size_and_density(&self.destination_layout);

        // Goes over the source voxels, then the neurons of each, then the neurons of the voxel drawn for that
        // one. Each pair is worked out from its number alone
        let [width, height, places, places_per_destination] =
            [source_x, source_y, source_density, destination_density].map(FIQ::NeuronIndexCountQuant::quant_to_u64_unchecked);
        numbered_synapses((0..self.number_pairs.quant_to_usize()).map(move |pair| {
            let pair = pair as u64;
            let source_neuron = pair / places_per_destination;
            let destination_place = FIQ::NeuronIndexCountQuant::from_quantization_unchecked(pair % places_per_destination);
            let (voxel, source_place) = (source_neuron / places, FIQ::NeuronIndexCountQuant::from_quantization_unchecked(source_neuron % places));
            let source_voxel = [voxel % width, voxel / width % height, voxel / width / height].map(FIQ::NeuronIndexCountQuant::from_quantization_unchecked);
            let destination_voxel = drawn_voxel(self.seed, source_voxel, source_place, destination_size);
            (
                self.source_layout.voxel_neuron_to_index(&voxel_coordinates(source_voxel), source_place),
                self.destination_layout.voxel_neuron_to_index(&voxel_coordinates(destination_voxel), destination_place),
            )
        }))
    }
}

//region Internal

/// Keeps the draws of one source neuron for the X, Y and Z axis apart. Part of the result, so it MUST stay as
/// it is for genomes to keep their wiring!
const AXIS_SALTS: [u32; 3] = [0, 1, 2];

/// The destination voxel for one neuron of a source voxel. The seed is a fixed 64 bits, as it is hashed and a
/// genome means the same wiring at every index level
fn drawn_voxel<N: QuantizedUnsignedIntegerTrait>(seed: u64, source_voxel: [N; 3], source_place: N, destination_size: [N; 3]) -> [N; 3] {
    let [x, y, z] = source_voxel;
    let neuron = SeededRandom::from_seed(seed)
        .with_position(x.quant_to_usize())
        .with_position(y.quant_to_usize())
        .with_position(z.quant_to_usize())
        .with_position(source_place.quant_to_usize());
    [0, 1, 2].map(|axis| N::quant_from_usize_unchecked(neuron.with(AXIS_SALTS[axis]).below(destination_size[axis].quant_to_usize())))
}

//endregion
