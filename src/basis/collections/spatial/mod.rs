use crate::basis::collections::spatial::writer::SpatialIndexWriterEnum;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::quantization::quantizable::DataValueQuantizationError;

pub mod writer;
pub mod spatial_indexer;
pub mod unsigned_wrapped;
pub mod integer_signed;
pub mod array_serde;
// NOTE: Dimensions and Coordinates will always be written with incrementing order! Conversion
// happens internally


/// Error for an issue creating, editing, or using a spatial indexing system
#[derive(Debug, thiserror::Error)]
pub enum SpatialIndexerError {
    #[error("No Dimension Axis can be zero!")]
    DimensionAxisCannotBeZero,
    #[error("Cannot update spatial indexing with specified ordering {got} when expected order is {expected}!")]
    NonmatchingOrder{
        expected: SpatialIndexWriterEnum,
        got: SpatialIndexWriterEnum,
    },
    #[error("Given Ordering cannot be calculated, is something corrupt or wrong?")]
    UnknownOrdering,
    #[error("The dimensions hold more elements than the index quantization can count!")]
    ElementCountOutOfRange,
    #[error("Coordinate lies outside the dimensions!")]
    CoordinateOutOfBounds,
    #[error("Linear index lies outside the indexed space!")]
    LinearIndexOutOfBounds,
    #[error("Data length {got} does not match the indexer's allocated count {expected}!")]
    DataLengthMismatch {
        expected: usize,
        got: usize,
    },
    #[error(transparent)]
    InvalidQuantization(#[from] DataValueQuantizationError),
}


//region Internal

/// Checks that the product of all axes fits the index quantization. Run when dimensions come from
/// outside (a file or the network), since the indexers multiply the axes unchecked
fn verify_axes_product_fits<QI: QuantizedUnsignedIntegerTrait, const NUM_DIMS: usize>(dims: &[QI; NUM_DIMS]) -> Result<(), SpatialIndexerError> {
    let mut product = 1usize;
    for axis in dims.iter() {
        product = product
            .checked_mul(axis.quant_to_usize())
            .ok_or(SpatialIndexerError::ElementCountOutOfRange)?;
    }
    QI::quant_try_from_usize(product).map_err(|_| SpatialIndexerError::ElementCountOutOfRange)?;
    Ok(())
}

fn verify_non_zero_axis<QI: QuantizedUnsignedIntegerTrait, const NUM_DIMS: usize>(dims: &[QI; NUM_DIMS]) -> Result<(), SpatialIndexerError> {
    for e in dims.iter() {
        if e.is_zero() {
            return Err(SpatialIndexerError::DimensionAxisCannotBeZero)
        }
    }
    Ok(())
}
//endregion

pub(crate) use integer_signed::create_wrapped_signed_integer_spatial;
pub(crate) use unsigned_wrapped::create_wrapped_unsigned_integer_spatial_dimensions;
