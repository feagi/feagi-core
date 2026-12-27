use crate::basis::collections::bit_packed_bool::BitBatchParDataError;
use crate::basis::collections::generic_collections::feagi_index_organizer_error::GenericCollectionError;
use crate::basis::collections::quant_indexed::QuantIndexedError;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum CollectionsError {
    #[error(transparent)]
    ParDataError(#[from] QuantIndexedError),
    #[error(transparent)]
    BitBatchParDataError(#[from] BitBatchParDataError),
    #[error(transparent)]
    GenericCollectionError(#[from] GenericCollectionError),
}
