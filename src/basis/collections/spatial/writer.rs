use core::fmt::Debug;
use core::hash::Hash;
use crate::basis::collections::spatial::SpatialIndexerError;
use crate::basis::collections::spatial::spatial_indexer::{SpatialIndexer, SpecificSpatialIndexer, SpecificSpatialIndexerEnum};
use crate::basis::collections::spatial::verify_non_zero_axis;
use crate::basis::prelude::QuantizedUnsignedIntegerUnwrappedTrait;

/// Capable of spawning or editing a `SpecificSpatialIndexer` with a given axis ordering
pub trait SpatialIndexerWriter<QI: QuantizedUnsignedIntegerUnwrappedTrait, const NUM_DIMS: usize>:
Sized + Clone + Debug + Eq + PartialEq + Hash + Default
{
    /// Get self as an instance of `SpatialIndexWriterEnum`
    const WRITER_ENUM: SpatialIndexWriterEnum;

    fn create_stride(dimensions: &[QI; NUM_DIMS]) -> [QI; NUM_DIMS];

    fn create_axis_order_array() -> [QI; NUM_DIMS];

    fn wrap_to_specific_indexer_enum(indexer: SpecificSpatialIndexer<QI, Self, NUM_DIMS>) -> SpecificSpatialIndexerEnum<QI, NUM_DIMS>;

    fn verify_with_writer_enum(writer_enum: &SpatialIndexWriterEnum) -> Result<(), SpatialIndexerError> {
        if Self::WRITER_ENUM != *writer_enum {
            Err(SpatialIndexerError::NonmatchingOrder {
                expected: Self::WRITER_ENUM,
                got: writer_enum.clone(),
            })
        } else {
            Ok(())
        }
    }

    /// Spawn as a zero sized struct
    fn concrete() -> Self {
        Self::default()
    }

    /// Spawn a specific typed indexer
    fn spawn_specific_spatial_indexer(dimensions: [QI; NUM_DIMS]) -> Result<SpecificSpatialIndexer<QI, Self, NUM_DIMS>, SpatialIndexerError> {
        verify_non_zero_axis(&dimensions)?;
        Ok(SpecificSpatialIndexer::new_specific_spatial_indexer(dimensions))
    }

    /// compares given ordering to a bunch of calculated orderings to try to find the axis order.
    /// Returns the enum if successful, otherwise an
    fn try_matching_generic_spatial_indexer_to_order(indexer: &SpatialIndexer<QI, NUM_DIMS>) -> Result<SpatialIndexWriterEnum, SpatialIndexerError> {
        let order = *indexer.get_axis_order();
        if order == SpatialIndexerWriterIncrementing::create_axis_order_array() {
            return Ok(SpatialIndexWriterEnum::Incrementing)
        }
        if order == SpatialIndexerWriterDecrementing::create_axis_order_array() {
            return Ok(SpatialIndexWriterEnum::Decrementing)
        }
        Err(SpatialIndexerError::UnknownOrdering)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct SpatialIndexerWriterIncrementing;

impl<QI: QuantizedUnsignedIntegerUnwrappedTrait, const NUM_DIMS: usize> SpatialIndexerWriter<QI, NUM_DIMS>
for SpatialIndexerWriterIncrementing {

    const WRITER_ENUM: SpatialIndexWriterEnum = SpatialIndexWriterEnum::Incrementing;

    fn create_stride(dimensions: &[QI; NUM_DIMS]) -> [QI; NUM_DIMS] {
        let mut stride = [QI::QUANT_ZERO; NUM_DIMS];
        let mut next = QI::QUANT_ONE;
        for axis in 0..NUM_DIMS {
            stride[axis] = next;
            next = next * dimensions[axis];
        }
        stride
    }

    fn create_axis_order_array() -> [QI; NUM_DIMS] {
        let mut out = [QI::QUANT_ZERO; NUM_DIMS];
        for i in 0..NUM_DIMS {
            out[i] = QI::quant_from_usize_unchecked(i)
        }
        out
    }

    fn wrap_to_specific_indexer_enum(indexer: SpecificSpatialIndexer<QI, Self, NUM_DIMS>) -> SpecificSpatialIndexerEnum<QI, NUM_DIMS> {
        SpecificSpatialIndexerEnum::Incrementing(indexer)
    }
}


#[derive(Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct SpatialIndexerWriterDecrementing;

impl<QI: QuantizedUnsignedIntegerUnwrappedTrait, const NUM_DIMS: usize> SpatialIndexerWriter<QI, NUM_DIMS>
for SpatialIndexerWriterDecrementing {

    const WRITER_ENUM: SpatialIndexWriterEnum = SpatialIndexWriterEnum::Decrementing;

    fn create_stride(dimensions: &[QI; NUM_DIMS]) -> [QI; NUM_DIMS] {
        let mut stride = [QI::QUANT_ZERO; NUM_DIMS];
        let mut next = QI::QUANT_ONE;
        for axis in (0..NUM_DIMS).rev() {
            stride[axis] = next;
            next = next * dimensions[axis];
        }
        stride
    }

    fn create_axis_order_array() -> [QI; NUM_DIMS] {
        let mut out = [QI::QUANT_ZERO; NUM_DIMS];
        for i in 0..NUM_DIMS {
            out[i] = QI::quant_from_usize_unchecked(NUM_DIMS - 1 - i);
        }
        out
    }

    fn wrap_to_specific_indexer_enum(indexer: SpecificSpatialIndexer<QI, Self, NUM_DIMS>) -> SpecificSpatialIndexerEnum<QI, NUM_DIMS> {
        SpecificSpatialIndexerEnum::Decrementing(indexer)
    }
}


#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SpatialIndexWriterEnum {
    Incrementing = 0,
    Decrementing = 1,
}

impl serde::Serialize for SpatialIndexWriterEnum {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(*self as u8)
    }
}

impl<'de> serde::Deserialize<'de> for SpatialIndexWriterEnum {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match <u8 as serde::Deserialize>::deserialize(deserializer)? {
            0 => Ok(SpatialIndexWriterEnum::Incrementing),
            1 => Ok(SpatialIndexWriterEnum::Decrementing),
            other => Err(serde::de::Error::invalid_value(
                serde::de::Unexpected::Unsigned(other as u64),
                &"a known spatial index order",
            )),
        }
    }
}

impl core::fmt::Display for SpatialIndexWriterEnum {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            SpatialIndexWriterEnum::Incrementing => write!(f, "Incrementing"),
            SpatialIndexWriterEnum::Decrementing => write!(f, "Decrementing"),
        }
    }
}

impl SpatialIndexWriterEnum {

    pub fn spawn_generic_index_writer<
        QI: QuantizedUnsignedIntegerUnwrappedTrait,
        const NUM_DIMS: usize
    >(&self, new_dimensions: [QI; NUM_DIMS]) -> SpatialIndexer<QI, NUM_DIMS> {
        match &self {
            SpatialIndexWriterEnum::Incrementing => {
                SpatialIndexer::new_generic_spatial_indexer::<SpatialIndexerWriterIncrementing>(new_dimensions)
            },
            SpatialIndexWriterEnum::Decrementing => {
                SpatialIndexer::new_generic_spatial_indexer::<SpatialIndexerWriterDecrementing>(new_dimensions)
            }
        }
    }

    pub fn update_dimension_generic<
        QI: QuantizedUnsignedIntegerUnwrappedTrait,
        const NUM_DIMS: usize
    >(&self, new_dimensions: [QI; NUM_DIMS], indexer: &mut SpatialIndexer<QI, NUM_DIMS>) {
        *indexer = self.spawn_generic_index_writer(new_dimensions);
    }
}