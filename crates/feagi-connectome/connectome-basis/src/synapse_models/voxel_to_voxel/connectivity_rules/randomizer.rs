use crate::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::connectivity_rules::{
    checked_pair_count, numbered_synapses, voxel_size_and_density, ConnectivityRuleMapper, ConnectivityRuleMapperEnum, ConnectivityRuleMapperInitError,
    ConnectivityRuleMapperInitParameters, VoxelToVoxelGeneratedSynapseMapping,
};
use crate::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, SynapseCount};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::voxels::CorticalAreaVoxelCoordinates;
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
        let drawn_voxels = if destination_size.contains(&0) { 0 } else { 1 };

        Ok(Self {
            number_pairs: checked_pair_count::<FIQ>(&[drawn_voxels, source_x, source_y, source_z, source_density, destination_density])?,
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
        numbered_synapses((0..self.number_pairs.quant_to_usize()).map(move |pair| {
            let (source_neuron, destination_place) = (pair / destination_density, pair % destination_density);
            let (voxel, source_place) = (source_neuron / source_density, source_neuron % source_density);
            let source_voxel = [voxel % source_x, voxel / source_x % source_y, voxel / source_x / source_y];
            let destination_voxel = drawn_voxel(self.seed, source_voxel, source_place, destination_size);
            (
                self.source_layout.voxel_neuron_to_index(&CorticalAreaVoxelCoordinates::new_from_usizes_unchecked(source_voxel), source_place),
                self.destination_layout
                    .voxel_neuron_to_index(&CorticalAreaVoxelCoordinates::new_from_usizes_unchecked(destination_voxel), destination_place),
            )
        }))
    }
}

//region Internal

/// Keeps the draws of one source neuron for the X, Y and Z axis apart. Part of the result, so it MUST stay as
/// it is for genomes to keep their wiring!
const AXIS_SALTS: [u32; 3] = [0, 1, 2];

/// The destination voxel for one neuron of a source voxel
fn drawn_voxel(seed: u64, source_voxel: [usize; 3], source_place: usize, destination_size: [usize; 3]) -> [usize; 3] {
    let [x, y, z] = source_voxel;
    let neuron = SeededRandom::from_seed(seed).with_position(x).with_position(y).with_position(z).with_position(source_place);
    [0, 1, 2].map(|axis| neuron.with(AXIS_SALTS[axis]).below(destination_size[axis]))
}

/// A random looking number that is worked out, not drawn, from the seed of a rule and the place of a
/// neuron. The same ones always give the same number, on every platform. The order they are added in matters
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SeededRandom(u32);

// The numbers of the PCG hash (RXS-M-XS, 32 bit), as earlier FEAGI versions used them. All numbers here are
// part of every result: changing one wires the genomes that use the randomizer anew!
const PCG_MULTIPLIER: u32 = 747_796_405;
const PCG_INCREMENT: u32 = 2_891_336_453;
const PCG_OUTPUT_MULTIPLIER: u32 = 277_803_737;
/// Added before each number, so that a 0 changes the result as well
const STEP: u32 = 0x9E37_79B9;

impl SeededRandom {
    const fn from_seed(seed: u64) -> Self {
        Self(pcg_hash(pcg_hash(low_half(seed)) ^ high_half(seed)))
    }

    /// Another number for every value
    const fn with(self, value: u32) -> Self {
        Self(pcg_hash(self.0.wrapping_add(STEP) ^ value))
    }

    /// Another number for every position, such as that of a neuron. The same as [`Self::with`] if it
    /// fits 32 bits
    const fn with_position(self, position: usize) -> Self {
        let position = position as u64;
        let random = self.with(low_half(position));
        if high_half(position) == 0 {
            random
        } else {
            random.with(high_half(position))
        }
    }

    /// From 0 to just below the given length, each as likely. Always 0 for a length of 0
    const fn below(self, length: usize) -> usize {
        // This is number * length / 2^32, in halves so that it cannot overflow
        let (number, length) = (self.0 as u64, length as u64);
        (number * high_half(length) as u64 + ((number * low_half(length) as u64) >> 32)) as usize
    }
}

const fn pcg_hash(input: u32) -> u32 {
    let state = input.wrapping_mul(PCG_MULTIPLIER).wrapping_add(PCG_INCREMENT);
    let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(PCG_OUTPUT_MULTIPLIER);
    (word >> 22) ^ word
}

const fn low_half(value: u64) -> u32 {
    value as u32
}

const fn high_half(value: u64) -> u32 {
    (value >> 32) as u32
}

//endregion

#[cfg(test)]
mod tests {
    use super::*;

    /// Saved genomes are wired by these numbers, so they must never change
    #[test]
    fn numbers_never_change() {
        assert_eq!(SeededRandom::from_seed(0), SeededRandom(817_759_070));
        assert_eq!(SeededRandom::from_seed(u64::MAX - 1).with(7), SeededRandom(2_970_023_819));
        assert_eq!(
            SeededRandom::from_seed(1).with(0x0506_0708).with(0x0102_0304).with_position(9),
            SeededRandom(2_056_679_925)
        );
    }

    /// Positions and lengths above 32 bits, which no area in a test can have
    #[cfg(target_pointer_width = "64")]
    #[test]
    fn both_halves_of_positions_and_lengths_count() {
        let random = SeededRandom::from_seed(1);
        assert_eq!(random.with_position(7), random.with(7));
        assert_eq!(random.with_position((3 << 32) + 7), random.with(7).with(3));

        for length in [0, 1, 10, u32::MAX as usize, 1 << 32, (1 << 32) + 1, (1 << 40) + 12_345, usize::MAX] {
            for number in [0, 1, 1 << 31, 0xDEAD_BEEF, u32::MAX] {
                let exact = (number as u128 * length as u128) >> 32;
                assert_eq!(SeededRandom(number).below(length) as u128, exact, "{number} onto {length}");
            }
        }
    }
}
