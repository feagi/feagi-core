use crate::synapse_models::voxel_to_voxel::connectivity_rules::basis::positions_below;
use crate::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::connectivity_rules::{block_synapses, checked_pair_count, voxel_size_and_density, ConnectedBlock, ConnectivityRuleMapperInitError, ConnectivityRuleMapper, ConnectivityRuleMapperEnum, VoxelToVoxelGeneratedSynapseMapping, ConnectivityRuleMapperInitParameters};
use core::ops::Range;
use serde::{Deserialize, Serialize};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, SynapseCount};

/// What a pattern says about one axis (X, Y or Z) of the source or of the destination.
///
/// On the destination side it gives the positions to connect to, where "the source" is the position
/// of the source voxel on the same axis. On the source side it selects which voxels take part: only
/// `Number` and `NumberRange` narrow that down, all others select every position. Positions outside
/// an area are left out, they are not an error.
///
/// Saved by position in this list, so only ever append to it!
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PatternElementValue {
    /// `5`. This position only. Must not be negative
    Number(i32), // I am making the assumption that no user will want to connect a voxel more than 2b in any direction
    /// `*`. Every position
    Wildcard,
    /// `?`. The same position as the source
    SameAsSource,
    /// `1..98`. From the first to the last position, both included. Empty if reversed
    NumberRange(i32, i32),
    /// `!`. Every position but that of the source
    ExceptSource,
    /// `?+`. Every position above the source
    AboveSource,
    /// `?-`. Every position below the source
    BelowSource,
    /// `?+=`. The position of the source, and every one above
    AtOrAboveSource,
    /// `?-=`. The position of the source, and every one below
    AtOrBelowSource,
    /// `?+1` or `?-1`. The one position this far from the source
    SourceOffset(i32),
    /// `?-1:?+1`. From the first to the last offset from the source, both included. Empty if reversed
    SourceOffsetRange(i32, i32),
}

/// Connects every source voxel that matches `source` to all the voxels that `destination` gives for
/// it. Both are in XYZ order, and each axis is independent of the others
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ConnectivityRulePatternPair {
    pub source: [PatternElementValue; 3],
    pub destination: [PatternElementValue; 3],
}

/// The pairs of patterns of the rule. What several pairs connect is only connected once
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ConnectivityRulePatternParameters(
    pub Vec<ConnectivityRulePatternPair>
);

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperInitParameters<FIQ> for ConnectivityRulePatternParameters {}

/// Connectivity Generator (Voxel to Voxel) that connects the source voxels matching a pattern to the
/// destination voxels given by another, for any number of such pairs of patterns
#[derive(Debug, Clone)]
pub struct ConnectivityRuleMapperPattern<FIQ: FeagiIndexQuantization> {
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    /// Only the pairs of patterns that connect any voxels of these layouts
    pattern_pairs: Vec<ConnectivityRulePatternPair>,
    number_pairs: AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>,
    number_skipped: SynapseCount<FIQ::SynapseIndexCountQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperPattern<FIQ> {
    /// Drops the pairs of patterns that connect nothing, counts the voxel pairs the rest connects
    /// (and those skipped), and validates that the resulting number of neuron pairs fits the synapse
    /// index quantization
    fn new(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        mut pattern_pairs: Vec<ConnectivityRulePatternPair>,
    ) -> Result<Self, ConnectivityRuleMapperInitError> {
        if pattern_pairs.iter().any(ConnectivityRulePatternPair::has_negative_number) {
            return Err(ConnectivityRuleMapperInitError::NegativePosition);
        }
        let (source_size, source_density) = voxel_size_and_density(&source_layout);
        let (destination_size, destination_density) = voxel_size_and_density(&destination_layout);

        let mut skipped_voxel_pairs: u128 = 0;
        pattern_pairs.retain(|pattern_pair| {
            let (named, valid) = pattern_pair.count_voxel_pairs(source_size, destination_size);
            skipped_voxel_pairs = skipped_voxel_pairs.saturating_add(named - valid);
            valid > 0
        });

        let valid_voxel_pairs = if let [only_pair] = pattern_pairs.as_slice() {
            // Nothing to overlap with, so there is no need to walk the blocks
            let (_, valid) = only_pair.count_voxel_pairs(source_size, destination_size);
            u64::try_from(valid).map_err(|_| ConnectivityRuleMapperInitError::TooManySynapses)?
        } else {
            // Given up on as soon as there are too many, no matter how many more there would be
            let most = FIQ::SynapseIndexCountQuant::QUANT_CLAMPED_U64;
            connected_blocks(&pattern_pairs, source_size, destination_size)
                .try_fold(0u64, |total, block| total.checked_add(block.number_voxel_pairs()?).filter(|total| *total <= most))
                .ok_or(ConnectivityRuleMapperInitError::TooManySynapses)?
        };

        // Every neuron of a source voxel connects to every neuron of its destination voxels
        let number_pairs = checked_pair_count::<FIQ, _>(&[
            valid_voxel_pairs,
            source_density.quant_to_u64_unchecked(),
            destination_density.quant_to_u64_unchecked(),
        ])?;
        // A skipped voxel pair skips every neuron pair between the two voxels
        let skipped_neuron_pairs = skipped_voxel_pairs
            .saturating_mul(source_density.quant_to_u64_unchecked().into())
            .saturating_mul(destination_density.quant_to_u64_unchecked().into());

        Ok(Self {
            source_layout,
            destination_layout,
            pattern_pairs,
            number_pairs,
            number_skipped: SynapseCount::from_quantization_clamped(u64::try_from(skipped_neuron_pairs).unwrap_or(u64::MAX)),
        })
    }
}

impl<FIQ: FeagiIndexQuantization> From<ConnectivityRuleMapperPattern<FIQ>> for ConnectivityRuleMapperEnum<FIQ> {
    fn from(value: ConnectivityRuleMapperPattern<FIQ>) -> Self {
        ConnectivityRuleMapperEnum::Pattern(value)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapper<FIQ> for ConnectivityRuleMapperPattern<FIQ> {
    type InitParameters = ConnectivityRulePatternParameters;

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
        self.number_skipped
    }

    fn into_enum(self) -> ConnectivityRuleMapperEnum<FIQ> {
        ConnectivityRuleMapperEnum::Pattern(self)
    }

    fn iter(&self) -> impl ExactSizeIterator<Item=VoxelToVoxelGeneratedSynapseMapping<FIQ>> {
        let (source_size, _) = voxel_size_and_density(&self.source_layout);
        let (destination_size, _) = voxel_size_and_density(&self.destination_layout);
        let blocks = connected_blocks(&self.pattern_pairs, source_size, destination_size);
        block_synapses(&self.source_layout, &self.destination_layout, self.number_pairs, blocks)
    }
}


//region Internal

// Where each axis is in the arrays that are in XYZ order
const X: u8 = 0;
const Y: u8 = 1;
const Z: u8 = 2;

/// The positions from `first` to `last` (both included) that are on an axis of the given length
fn positions_on_axis<N: QuantizedUnsignedIntegerTrait>(first: i128, last: i128, length: N) -> Range<N> {
    // Being clamped to the length, both fit its type
    let length = i128::from(length.quant_to_u64_unchecked());
    let start = first.clamp(0, length) as u64;
    let end = (last + 1).clamp(0, length) as u64;
    N::from_quantization_unchecked(start)..N::from_quantization_unchecked(end.max(start))
}

impl PatternElementValue {
    /// If a source voxel at this position takes part
    fn selects_source<N: QuantizedUnsignedIntegerTrait>(&self, position: N) -> bool {
        let position = i128::from(position.quant_to_u64_unchecked());
        match *self {
            PatternElementValue::Number(number) => position == number.into(),
            PatternElementValue::NumberRange(first, last) => i128::from(first) <= position && position <= last.into(),
            _ => true,
        }
    }

    /// The positions on a destination axis of the given length that a source at this position
    /// connects to. Only `ExceptSource` needs the second range
    fn destination_positions<N: QuantizedUnsignedIntegerTrait>(&self, source_position: N, length: N) -> [Range<N>; 2] {
        // An i128 holds any position with any offset added to it
        let (source, end_of_axis) = (i128::from(source_position.quant_to_u64_unchecked()), i128::from(length.quant_to_u64_unchecked()) - 1);
        let (first, last) = match *self {
            PatternElementValue::Number(number) => (number.into(), number.into()),
            PatternElementValue::Wildcard => (0, end_of_axis),
            PatternElementValue::SameAsSource => (source, source),
            PatternElementValue::NumberRange(first, last) => (first.into(), last.into()),
            PatternElementValue::ExceptSource => {
                return [positions_on_axis(0, source - 1, length), positions_on_axis(source + 1, end_of_axis, length)];
            }
            PatternElementValue::AboveSource => (source + 1, end_of_axis),
            PatternElementValue::BelowSource => (0, source - 1),
            PatternElementValue::AtOrAboveSource => (source, end_of_axis),
            PatternElementValue::AtOrBelowSource => (0, source),
            PatternElementValue::SourceOffset(offset) => (source + i128::from(offset), source + i128::from(offset)),
            PatternElementValue::SourceOffsetRange(first, last) => (source + i128::from(first), source + i128::from(last)),
        };
        [positions_on_axis(first, last, length), N::QUANT_ZERO..N::QUANT_ZERO]
    }

    /// If this gives one exact destination position, which may be outside the area
    fn is_one_position(&self) -> bool {
        matches!(self, PatternElementValue::Number(_) | PatternElementValue::SameAsSource | PatternElementValue::SourceOffset(_))
    }
}

impl ConnectivityRulePatternPair {
    fn has_negative_number(&self) -> bool {
        self.source.iter().chain(&self.destination).any(|element| matches!(element, PatternElementValue::Number(number) if *number < 0))
    }

    /// How many voxel pairs this names, and how many of those fit both areas. Only exact positions
    /// can name a voxel outside its area, everything else ends at the edge
    fn count_voxel_pairs<N: QuantizedUnsignedIntegerTrait>(&self, source_size: [N; 3], destination_size: [N; 3]) -> (u128, u128) {
        // The axes are independent, so the counts per axis can be multiplied
        [X, Y, Z].into_iter().zip(source_size.into_iter().zip(destination_size)).fold((1, 1), |(named, valid): (u128, u128), (axis, (source, destination))| {
            let (named_on_axis, valid_on_axis) = self.count_position_pairs(axis, source, destination);
            (named.saturating_mul(named_on_axis), valid.saturating_mul(valid_on_axis))
        })
    }

    /// The same as `count_voxel_pairs`, for the positions along a single axis
    fn count_position_pairs<N: QuantizedUnsignedIntegerTrait>(&self, axis: u8, source_length: N, destination_length: N) -> (u128, u128) {
        let (source, destination) = (&self.source[usize::from(axis)], &self.destination[usize::from(axis)]);
        let length = source_length.quant_to_u64_unchecked();
        let source_positions = match *source {
            // May be past what the type holds: it is then outside the area, and only counts as named
            PatternElementValue::Number(number) => u64::from(number.unsigned_abs())..u64::from(number.unsigned_abs()) + 1,
            PatternElementValue::NumberRange(first, last) => {
                let range = positions_on_axis(first.into(), last.into(), source_length);
                range.start.quant_to_u64_unchecked()..range.end.quant_to_u64_unchecked()
            }
            _ => 0..length,
        };
        source_positions.fold((0, 0), |(named, valid): (u128, u128), source_position| {
            let reached: u128 = destination.destination_positions(N::from_quantization_clamped(source_position), destination_length).iter()
                .map(|range| u128::from((range.end - range.start).quant_to_u64_unchecked())).sum();
            (
                named.saturating_add(if destination.is_one_position() { 1 } else { reached }),
                valid.saturating_add(if source_position < length { reached } else { 0 }),
            )
        })
    }
}

/// Everything the given pairs of patterns connect, as blocks that never overlap.
///
/// As the axes are independent, this cuts the destination one axis at a time, wherever any of the
/// pairs starts or ends. Along each stretch between two cuts the same pairs apply, and only those
/// are looked at for the axes after it. So each connection ends up in a single block, no matter how
/// many pairs make it, and nothing must be remembered to avoid making it again
fn connected_blocks<N: QuantizedUnsignedIntegerTrait>(
    pattern_pairs: &[ConnectivityRulePatternPair],
    source_size: [N; 3],
    destination_size: [N; 3],
) -> impl Iterator<Item=ConnectedBlock<N>> + '_ {
    let all_pairs: Vec<&ConnectivityRulePatternPair> = pattern_pairs.iter().collect();
    let [source_x_length, source_y_length, source_z_length] = source_size;
    let [destination_x_length, destination_y_length, destination_z_length] = destination_size;
    positions_below(source_z_length)
        .flat_map(move |source_z| destination_stretches(&all_pairs, Z, source_z, destination_z_length)
            .map(move |(range_z, pairs)| (source_z, range_z, pairs)))
        .flat_map(move |(source_z, range_z, pairs)| positions_below(source_y_length)
            .flat_map(move |source_y| destination_stretches(&pairs, Y, source_y, destination_y_length)
                .map(move |(range_y, pairs)| (source_y, range_y, pairs)))
            .flat_map(move |(source_y, range_y, pairs)| {
                let range_z = range_z.clone();
                positions_below(source_x_length)
                    .flat_map(move |source_x| destination_runs(&pairs, source_x, destination_x_length)
                        .map(move |range_x| (source_x, range_x)))
                    .map(move |(source_x, range_x)| ConnectedBlock {
                        source: [source_x, source_y, source_z],
                        destination: [range_x, range_y.clone(), range_z.clone()],
                    })
            }))
}

/// The ranges of destination positions each pair connects this source position to, on one axis
fn destination_ranges<'a, N: QuantizedUnsignedIntegerTrait>(
    pattern_pairs: &[&'a ConnectivityRulePatternPair],
    axis: u8,
    source_position: N,
    destination_length: N,
) -> Vec<(Range<N>, &'a ConnectivityRulePatternPair)> {
    let mut ranges: Vec<(Range<N>, &ConnectivityRulePatternPair)> = pattern_pairs.iter()
        .filter(|pair| pair.source[usize::from(axis)].selects_source(source_position))
        .flat_map(|pair| pair.destination[usize::from(axis)].destination_positions(source_position, destination_length).map(|range| (range, *pair)))
        .filter(|(range, _)| !range.is_empty())
        .collect();
    ranges.sort_by_key(|(range, _)| range.start);
    ranges
}

/// Cuts the destination positions reached from this source position into stretches along which the
/// same pairs apply, and gives those pairs with each. In ascending order, without overlaps
fn destination_stretches<'a, N: QuantizedUnsignedIntegerTrait>(
    pattern_pairs: &[&'a ConnectivityRulePatternPair],
    axis: u8,
    source_position: N,
    destination_length: N,
) -> impl Iterator<Item=(Range<N>, Vec<&'a ConnectivityRulePatternPair>)> + 'a {
    let mut upcoming = destination_ranges(pattern_pairs, axis, source_position, destination_length).into_iter().peekable();
    let mut open: Vec<(Range<N>, &ConnectivityRulePatternPair)> = Vec::new();
    let mut position = N::QUANT_ZERO;
    core::iter::from_fn(move || {
        open.retain(|(range, _)| range.end > position);
        if open.is_empty() {
            position = upcoming.peek()?.0.start;
        }
        while let Some(starting) = upcoming.next_if(|(range, _)| range.start <= position) {
            open.push(starting);
        }
        // The stretch lasts until any of the open ranges ends, or another one starts
        let first_end = open.iter().map(|(range, _)| range.end).min()?;
        let end = upcoming.peek().map_or(first_end, |(range, _)| first_end.min(range.start));
        let stretch = position..end;
        position = end;
        Some((stretch, open.iter().map(|(_, pair)| *pair).collect()))
    })
}

/// The destination positions on the X axis that any of the pairs connect this source position to. In
/// ascending order, without overlaps. As no axis is left after this one, which pairs apply where does
/// not matter anymore
fn destination_runs<N: QuantizedUnsignedIntegerTrait>(
    pattern_pairs: &[&ConnectivityRulePatternPair],
    source_position: N,
    destination_length: N,
) -> impl Iterator<Item=Range<N>> {
    // Most of the time a single pair is left, which needs no allocation
    let (single, joined) = match pattern_pairs {
        [pair] if pair.source[usize::from(X)].selects_source(source_position) => {
            (pair.destination[usize::from(X)].destination_positions(source_position, destination_length), Vec::new())
        }
        [_] => ([N::QUANT_ZERO..N::QUANT_ZERO, N::QUANT_ZERO..N::QUANT_ZERO], Vec::new()),
        _ => {
            let mut joined: Vec<Range<N>> = Vec::new();
            for (range, _) in destination_ranges(pattern_pairs, X, source_position, destination_length) {
                match joined.last_mut() {
                    Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
                    _ => joined.push(range),
                }
            }
            ([N::QUANT_ZERO..N::QUANT_ZERO, N::QUANT_ZERO..N::QUANT_ZERO], joined)
        }
    };
    single.into_iter().chain(joined).filter(|range| !range.is_empty())
}

//endregion
