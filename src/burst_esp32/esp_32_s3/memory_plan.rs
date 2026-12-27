//! Which piece of a program's memory each array of a brain goes into. Only calculated, so a computer gets the same answer for a chip as the
//! chip itself. Nothing here touches that memory

use super::connectome::{
    Potential, PotentialQuant, S3NeuronModel, S3SynapsesShape, S3TableAxonBundleElement, S3TableCorticalElement, POTENTIALS_ALIGNMENT,
};
use super::memory_sizes::S3MemorySizes;
use super::neuron_block::NeuronMask;
use super::neuron_model_dynamics::InverseOutgoingConnectionCount;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationLow};
use core::cmp::Reverse;

/// Goes up when the bytes or the alignment of an item change, or how [`S3MemoryPlan::new`] decides. A program says which one it follows, so
/// that a computer that knows another one doesn't tell anybody that a brain fits
pub const MEMORY_RULE: u32 = 1;

/// Each piece begins at a multiple of this, and has a multiple of it. What is left over isn't used
pub const PIECE_ALIGNMENT: u32 = POTENTIALS_ALIGNMENT as u32;

const MOST_NEEDS: usize = 16;

/// Which neurons fired, got input, and can change
pub(super) const MASKS_PER_BLOCK: usize = 3;

//region What a brain needs

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum S3MemoryItem {
    Potentials,
    Sums,
    CorticalAreas,
    PowerAreas,
    LegacyAreas,
    LegacyRests,
    LegacyThresholds,
    Shares,
    SpikeTrainWords,
    /// All masks of a block together
    Blocks,
    AxonBundles,
    AxonBundleParts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct S3ItemLayout {
    pub bytes: u32,
    pub alignment: u32,
}

impl S3ItemLayout {
    pub(super) const fn new(bytes: u32, alignment: u32) -> Self {
        Self { bytes, alignment }
    }

    const fn of<T>() -> Self {
        Self::new(size_of::<T>() as u32, align_of::<T>() as u32)
    }

    /// Stops a build for the chip if this isn't what a `T` takes there
    pub(super) const fn check_on_chip<T>(self) {
        let there = Self::of::<T>();
        let is_same = self.bytes == there.bytes && self.alignment == there.alignment;
        assert!(
            is_same || !cfg!(target_arch = "xtensa"),
            "correct the size of this item, and give the memory rule a new number"
        );
    }
}

/// Whose sizes of the items count
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum S3Layouts {
    /// Those of the chip with small indexes, which a computer can't ask its own compiler for
    Chip,
    /// Those of whatever runs this
    Here,
}

impl S3Layouts {
    pub(super) const fn of<T>(self, on_chip: S3ItemLayout) -> S3ItemLayout {
        match self {
            Self::Chip => on_chip,
            Self::Here => S3ItemLayout::of::<T>(),
        }
    }
}

/// One array
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct S3MemoryNeed {
    pub item: S3MemoryItem,
    pub count: u32,
    pub layout: S3ItemLayout,
    /// If it has to begin at a multiple of [`PIECE_ALIGNMENT`], as the vector unit needs. Such arrays are the first in their piece
    pub is_for_vectors: bool,
}

impl S3MemoryNeed {
    pub(super) const fn new(item: S3MemoryItem, count: u32, layout: S3ItemLayout) -> Self {
        Self {
            item,
            count,
            layout,
            is_for_vectors: false,
        }
    }

    fn bytes(&self) -> Option<u32> {
        self.count.checked_mul(self.layout.bytes)
    }
}

/// In the order in which loading a brain takes them from the memory
pub type S3MemoryNeeds = heapless::Vec<S3MemoryNeed, MOST_NEEDS>;

/// A potential, a sum, a share, or a word of a spike train
const NUMBER: S3ItemLayout = S3ItemLayout::new(4, 4);
const AREA: S3ItemLayout = S3ItemLayout::new(24, 4);
const BLOCK: S3ItemLayout = S3ItemLayout::new(12, 4);
const AXON_BUNDLE: S3ItemLayout = S3ItemLayout::new(16, 4);
const AXON_BUNDLE_PART: S3ItemLayout = S3ItemLayout::new(8, 4);

type Block = [NeuronMask; MASKS_PER_BLOCK];
type Share = InverseOutgoingConnectionCount<PotentialQuant>;

const _: () = {
    NUMBER.check_on_chip::<Potential>();
    NUMBER.check_on_chip::<Share>();
    NUMBER.check_on_chip::<u32>();
    AREA.check_on_chip::<S3TableCorticalElement<FeagiIndexQuantizationLow>>();
    BLOCK.check_on_chip::<Block>();
    AXON_BUNDLE.check_on_chip::<S3TableAxonBundleElement<FeagiIndexQuantizationLow>>();
    AXON_BUNDLE_PART.check_on_chip::<S3SynapsesShape<FeagiIndexQuantizationLow>>();
};

impl S3MemorySizes {
    /// What a brain with these sizes needs on the chip, asked on any computer
    pub fn needs_on_chip(&self) -> S3MemoryNeeds {
        self.needs::<FeagiIndexQuantizationLow>(S3Layouts::Chip)
    }

    pub fn needs<FIQ: FeagiIndexQuantization>(&self, layouts: S3Layouts) -> S3MemoryNeeds {
        let numbers = layouts.of::<Potential>(NUMBER);
        let for_vectors = [S3MemoryItem::Potentials, S3MemoryItem::Sums].map(|item| S3MemoryNeed {
            is_for_vectors: true,
            ..S3MemoryNeed::new(item, self.neurons, numbers)
        });
        let areas = S3MemoryNeed::new(
            S3MemoryItem::CorticalAreas,
            self.cortical_areas,
            layouts.of::<S3TableCorticalElement<FIQ>>(AREA),
        );
        let others = [
            S3MemoryNeed::new(S3MemoryItem::Shares, self.neurons_with_shares, layouts.of::<Share>(NUMBER)),
            S3MemoryNeed::new(S3MemoryItem::SpikeTrainWords, self.spike_train_words, layouts.of::<u32>(NUMBER)),
            S3MemoryNeed::new(S3MemoryItem::Blocks, self.blocks, layouts.of::<Block>(BLOCK)),
            S3MemoryNeed::new(
                S3MemoryItem::AxonBundles,
                self.axon_bundles,
                layouts.of::<S3TableAxonBundleElement<FIQ>>(AXON_BUNDLE),
            ),
            S3MemoryNeed::new(
                S3MemoryItem::AxonBundleParts,
                self.axon_bundle_parts,
                layouts.of::<S3SynapsesShape<FIQ>>(AXON_BUNDLE_PART),
            ),
        ];
        // How many there are doesn't depend on the brain, so if the list were too short, no brain at all could be loaded
        (for_vectors.into_iter())
            .chain([areas])
            .chain(<NMExclusivePowerQuantFloat32 as S3NeuronModel<FIQ>>::needs(self, layouts))
            .chain(<NMFeagiLegacyQuantStandard32Bit as S3NeuronModel<FIQ>>::needs(self, layouts))
            .chain(others)
            .collect()
    }
}

//endregion

//region Where it goes

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct S3MemoryPlace {
    pub item: S3MemoryItem,
    /// Which piece, counted from 0
    pub piece: usize,
    /// Counted from the start of the piece
    pub first_byte: u32,
    pub count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum S3PlanError {
    #[error("The brain needs {needed} bytes of memory, the program has {available}, and no array can be split over two pieces. Most of it is for {largest:?}")]
    TooLarge { needed: u32, available: u32, largest: S3MemoryItem },
    #[error("The brain needs more memory than can be counted")]
    TooLargeToCount,
    #[error("{0:?} can't begin at a multiple of {PIECE_ALIGNMENT} bytes, as their number isn't one of whole groups")]
    NotAligned(S3MemoryItem),
}

/// Where each array of a brain begins
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct S3MemoryPlan {
    places: heapless::Vec<S3MemoryPlace, MOST_NEEDS>,
}

impl S3MemoryPlan {
    /// `piece_bytes` has the size of each piece. Arrays for vectors come first, then the others from the largest to the smallest, equal ones
    /// in their order. Each goes whole into the first piece with room
    pub fn new(needs: &S3MemoryNeeds, piece_bytes: &[u32]) -> Result<Self, S3PlanError> {
        let mut bytes = heapless::Vec::<u32, MOST_NEEDS>::new();
        let mut needed = 0_u32;
        for need in needs {
            let of_need = need.bytes().ok_or(S3PlanError::TooLargeToCount)?;
            needed = needed.checked_add(of_need).ok_or(S3PlanError::TooLargeToCount)?;
            let _ = bytes.push(of_need); // It has as many places as `needs`
        }
        let too_large = || {
            let largest = needs.iter().zip(&bytes).max_by_key(|(need, bytes)| (**bytes, Reverse(need.item as u8)));
            S3PlanError::TooLarge {
                needed,
                available: piece_bytes.iter().fold(0, |sum: u32, bytes| sum.saturating_add(usable(*bytes))),
                largest: largest.map_or(S3MemoryItem::Potentials, |(need, _)| need.item),
            }
        };

        let mut order: heapless::Vec<usize, MOST_NEEDS> = (0..needs.len()).collect();
        order.sort_unstable_by_key(|need| (!needs[*need].is_for_vectors, Reverse(bytes[*need]), *need));
        let mut piece_of = [None; MOST_NEEDS];
        for need in order {
            let used = |piece| -> u32 {
                (0..needs.len())
                    .filter(|other| piece_of[*other] == Some(piece))
                    .map(|other| bytes[other])
                    .sum()
            };
            let has_room = |piece: &usize| usable(piece_bytes[*piece]) - used(*piece) >= bytes[need];
            piece_of[need] = Some((0..piece_bytes.len()).find(has_room).ok_or_else(too_large)?);
        }

        // Each piece is then cut from its end downwards, where the alignment of an array may cost some bytes more
        let mut places = heapless::Vec::<S3MemoryPlace, MOST_NEEDS>::new();
        for ((need, bytes), piece) in needs.iter().zip(&bytes).zip(piece_of.into_iter().flatten()) {
            let last = places.iter().rfind(|place| place.piece == piece);
            let end = last.map_or(usable(piece_bytes[piece]), |last| last.first_byte);
            let first_byte = end.checked_sub(*bytes).ok_or_else(too_large)?;
            let first_byte = first_byte - first_byte % need.layout.alignment;
            if need.is_for_vectors && !first_byte.is_multiple_of(PIECE_ALIGNMENT) {
                return Err(S3PlanError::NotAligned(need.item));
            }
            let _ = places.push(S3MemoryPlace {
                item: need.item,
                piece,
                first_byte,
                count: need.count,
            });
        }
        Ok(Self { places })
    }

    /// In the order in which they are taken from the memory
    pub fn places(&self) -> &[S3MemoryPlace] {
        &self.places
    }
}

fn usable(bytes: u32) -> u32 {
    bytes - bytes % PIECE_ALIGNMENT
}

//endregion
