//! A list of items without bytes is saved as its first item, so a file can't claim how often a reader loops

use alloc::vec::Vec;
use core::mem::size_of;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub(in crate::connectome_basis) fn serialize<S: Serializer, T: Serialize>(list: &[T], serializer: S) -> Result<S::Ok, S::Error> {
    if size_of::<T>() == 0 {
        list.first().serialize(serializer)
    } else {
        serializer.collect_seq(list)
    }
}

pub(in crate::connectome_basis) fn deserialize<'de, D: Deserializer<'de>, T: Deserialize<'de>>(deserializer: D) -> Result<Vec<T>, D::Error> {
    if size_of::<T>() == 0 {
        Ok(Option::<T>::deserialize(deserializer)?.into_iter().collect())
    } else {
        Vec::<T>::deserialize(deserializer)
    }
}
