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

// Every number here is part of the result. They are those of the earlier FEAGI versions, and MUST stay as
// they are for genomes to keep their wiring!

/// Keeps the draws of one source neuron for the X, Y and Z axis apart
const AXIS_SALTS: [u32; 3] = [0, 1, 2];
/// Added between the numbers that are hashed into one draw
const HASH_STEP: u32 = 0x9E37_79B9;
// The 3 numbers of the PCG hash (RXS-M-XS, 32 bit)
const PCG_MULTIPLIER: u32 = 747_796_405;
const PCG_INCREMENT: u32 = 2_891_336_453;
const PCG_OUTPUT_MULTIPLIER: u32 = 277_803_737;

/// The destination voxel for one neuron of a source voxel
fn drawn_voxel(seed: u64, source_voxel: [usize; 3], source_place: usize, destination_size: [usize; 3]) -> [usize; 3] {
    let [x, y, z] = source_voxel;
    let neuron = [x, y, z, source_place].into_iter().fold(pcg_hash(pcg_hash(low_half(seed)) ^ high_half(seed)), hash_position);
    [0, 1, 2].map(|axis| scaled_draw(hash_next(neuron, AXIS_SALTS[axis]), destination_size[axis]))
}

/// Adds a position to a hash. Those that do not fit 32 bits add their other half too
fn hash_position(hash: u32, position: usize) -> u32 {
    let position = position as u64;
    let hash = hash_next(hash, low_half(position));
    if high_half(position) == 0 { hash } else { hash_next(hash, high_half(position)) }
}

fn hash_next(hash: u32, value: u32) -> u32 {
    pcg_hash(hash.wrapping_add(HASH_STEP) ^ value)
}

/// From 0 to just below the given length, evenly for a draw from all 32 bit numbers. This is
/// `draw * length / 2^32`, in halves so that it cannot overflow
fn scaled_draw(draw: u32, length: usize) -> usize {
    let (draw, length) = (u64::from(draw), length as u64);
    (draw * u64::from(high_half(length)) + ((draw * u64::from(low_half(length))) >> 32)) as usize
}

fn pcg_hash(input: u32) -> u32 {
    let state = input.wrapping_mul(PCG_MULTIPLIER).wrapping_add(PCG_INCREMENT);
    let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(PCG_OUTPUT_MULTIPLIER);
    (word >> 22) ^ word
}

fn low_half(value: u64) -> u32 {
    value as u32
}

fn high_half(value: u64) -> u32 {
    (value >> 32) as u32
}

//endregion

/// Positions and lengths above 32 bits, which no area in a test can have. The rest is tested through the rule
#[cfg(all(test, target_pointer_width = "64"))]
mod tests {
    use super::*;

    #[test]
    fn draws_are_scaled_exactly_onto_any_length() {
        for length in [1, 10, u32::MAX as usize, 1 << 32, (1 << 32) + 1, (1 << 40) + 12_345, usize::MAX] {
            for draw in [0, 1, 1 << 31, 0xDEAD_BEEF, u32::MAX] {
                let exact = (u128::from(draw) * length as u128) >> 32;
                assert_eq!(scaled_draw(draw, length) as u128, exact, "{draw} onto {length}");
                assert!(scaled_draw(draw, length) < length);
            }
        }
    }

    #[test]
    fn both_halves_of_a_position_are_hashed() {
        // Those that fit 32 bits only have one
        assert_eq!(hash_position(1, 7), hash_next(1, 7));
        assert_eq!(hash_position(1, (3 << 32) + 7), hash_next(hash_next(1, 7), 3));
    }
}
