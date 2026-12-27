use alloc::{vec, vec::Vec};
use crate::basis::quantization::quantizable::QuantizedUnsignedIntegerTrait;

pub struct IndexManager<Q: QuantizedUnsignedIntegerTrait> {
    minimum_index: Q,
    maximum_index: Q,
    next_index: Q,
    skipped_indexes: Vec<Q>,
}

impl<Q: QuantizedUnsignedIntegerTrait> IndexManager<Q> {
    pub fn new(minimum_index: Q, maximum_index: Q, initial_number_indexes: Q) -> Result<IndexManager<Q>, IndexManagerError> {
        if minimum_index > maximum_index {
            return Err(IndexManagerError::InvalidInitRange);
        }

        if maximum_index - minimum_index < initial_number_indexes {
            return Err(IndexManagerError::InvalidInitRange);
        }

        Ok(Self {
            minimum_index,
            maximum_index,
            next_index: minimum_index + initial_number_indexes,
            skipped_indexes: vec![],
        })
    }

    pub fn get_next_index(&mut self) -> Result<Q, IndexManagerError> {
        if let Some(i) = self.skipped_indexes.pop() {
            return Ok(i);
        }

        if self.next_index == self.maximum_index {
            return Err(IndexManagerError::IndexManagerLimit);
        }

        let i: Q = self.next_index;
        self.next_index += Q::QUANT_ONE;
        Ok(i)
    }

    pub fn return_index(&mut self, index: Q) -> Result<(), IndexManagerError> {
        if index == self.minimum_index - Q::QUANT_ONE {
            self.minimum_index -= Q::QUANT_ONE;
            return Ok(());
        }

        if let Some(index) = self.skipped_indexes.iter().rposition(|&item| item == index) {
            self.skipped_indexes.swap_remove(index);
        }

        Err(IndexManagerError::IndexManagerIndex {
            index: index.quant_to_usize(),
        })
    }
}

#[derive(thiserror::Error, Debug)]
pub enum IndexManagerError {
    #[error("The index manager was given an invalid init range")]
    InvalidInitRange,
    #[error("Reached maximum index")]
    IndexManagerLimit,
    #[error("Index not found")]
    IndexManagerIndex { index: usize },
}