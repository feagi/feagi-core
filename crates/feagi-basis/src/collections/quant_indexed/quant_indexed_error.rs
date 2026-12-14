use thiserror::Error;

#[derive(Error, Debug)]
pub enum QuantIndexedError {
    #[error("A generic parallel-data index was out of bounds")]
    QuantIndexedInvalidIndex { index: usize },
    #[error("A generic parallel-data sub-range was out of bounds or otherwise invalid")]
    QuantIndexedInvalidRange { start: usize, end: usize },
    #[error("A length of {length} exceeds the maximum of {max} that the index type can address")]
    QuantIndexedExceedsIndexQuantization { length: usize, max: usize },
}
