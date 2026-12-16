use feagi_basis::collections::spatial::writer::SpatialIndexWriterEnum;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::quantization::quantizable::DataValueQuantizationError;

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

fn verify_non_zero_axis<QI: QuantizedUnsignedIntegerTrait, const NUM_DIMS: usize>(dims: &[QI; NUM_DIMS]) -> Result<(), SpatialIndexerError> {
    for e in dims.iter() {
        if e.is_zero() {
            return Err(SpatialIndexerError::DimensionAxisCannotBeZero)
        }
    }
    Ok(())
}
//endregion