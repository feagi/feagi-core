use crate::basis::collections::quant_indexed::quant_indexed::{QuantContiguousStore, QuantContiguousStoreMut, QuantContiguousStoreResizable};
use crate::basis::collections::spatial::spatial_indexer::SpatialIndexerCommon;
use crate::basis::collections::spatial::unsigned_wrapped::{WrappedSpatialIndexer, WrappedUnsignedCoordinate, WrappedUnsignedDimension};
use crate::basis::collections::spatial::SpatialIndexerError;
use crate::basis::quantization::prelude::QuantizedUnsignedIntegerTrait;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use core::marker::PhantomData;

pub trait SpatialQuantIndexedTrait<Marker, Linear, Count, Indexer, S, const NUM_DIMS: usize>: Sized
where
    Linear: QuantizedUnsignedIntegerTrait,
    Count: QuantizedUnsignedIntegerTrait<QuantType = Linear::QuantType>,
    Marker: Clone + Copy + PartialEq + core::fmt::Debug + core::cmp::PartialEq + core::cmp::Eq + core::hash::Hash,
    Indexer: SpatialIndexerCommon<Linear::QuantType, NUM_DIMS>,
    S: QuantContiguousStore,
{
    fn data_as_slice(&self) -> &[S::Elem];

    fn get_spatial_indexer(&self) -> &WrappedSpatialIndexer<Marker, Linear, Count, Indexer, NUM_DIMS>;

    //region Impls
    fn get_dimensions(&self) -> WrappedUnsignedDimension<Marker, Linear, Count, NUM_DIMS> {
        self.get_spatial_indexer().get_dimensions()
    }

    fn get_linear(&self, linear_index: Linear) -> Option<&S::Elem> {
        self.data_as_slice().get(linear_index.quant_to_usize())
    }

    fn get(&self, coordinate: WrappedUnsignedCoordinate<Marker, Linear, NUM_DIMS>) -> Option<&S::Elem> {
        let linear = self.get_spatial_indexer().coordinate_to_linear_index(coordinate).ok()?;
        self.get_linear(linear)
    }

    //endregion

    //region fixed size Mutable

    fn data_as_slice_mut(&mut self) -> &mut [S::Elem]
    where
        S: QuantContiguousStoreMut;

    //region Impls

    fn get_linear_mut(&mut self, linear_index: Linear) -> Option<&mut S::Elem>
    where
        S: QuantContiguousStoreMut,
    {
        self.data_as_slice_mut().get_mut(linear_index.quant_to_usize())
    }

    fn get_mut(&mut self, coordinate: WrappedUnsignedCoordinate<Marker, Linear, NUM_DIMS>) -> Option<&mut S::Elem>
    where
        S: QuantContiguousStoreMut,
    {
        let linear = self.get_spatial_indexer().coordinate_to_linear_index(coordinate).ok()?;
        self.get_linear_mut(linear)
    }

    //endregion

    //endregion
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    bound(serialize = "S: Serialize, Indexer: Serialize", deserialize = "Indexer: DeserializeOwned"),
    try_from = "SpatialQuantIndexedOwningSerial<Marker, Linear, Count, Indexer, S, NUM_DIMS>"
)]
pub struct SpatialQuantIndexedOwning<Marker, Linear, Count, Indexer, S, D, const NUM_DIMS: usize>
where
    Linear: QuantizedUnsignedIntegerTrait,
    Count: QuantizedUnsignedIntegerTrait<QuantType = Linear::QuantType>,
    Marker: Clone + Copy + PartialEq + core::fmt::Debug + core::cmp::PartialEq + core::cmp::Eq + core::hash::Hash,
    Indexer: SpatialIndexerCommon<Linear::QuantType, NUM_DIMS>,
    S: QuantContiguousStore<Elem = D> + DeserializeOwned + 'static,
{
    indexer: WrappedSpatialIndexer<Marker, Linear, Count, Indexer, NUM_DIMS>,
    data: S,
    #[serde(skip)]
    _p: core::marker::PhantomData<D>,
}

/// Deserialized first, then validated through `SpatialQuantIndexedOwning::new`
#[derive(Deserialize)]
#[serde(bound(deserialize = "Indexer: DeserializeOwned"))]
struct SpatialQuantIndexedOwningSerial<Marker, Linear, Count, Indexer, S, const NUM_DIMS: usize>
where
    Linear: QuantizedUnsignedIntegerTrait,
    Count: QuantizedUnsignedIntegerTrait<QuantType = Linear::QuantType>,
    Marker: Clone + Copy + PartialEq + core::fmt::Debug + core::cmp::PartialEq + core::cmp::Eq + core::hash::Hash,
    Indexer: SpatialIndexerCommon<Linear::QuantType, NUM_DIMS>,
    S: DeserializeOwned,
{
    indexer: WrappedSpatialIndexer<Marker, Linear, Count, Indexer, NUM_DIMS>,
    data: S,
}

impl<Marker, Linear, Count, Indexer, S, D, const NUM_DIMS: usize> TryFrom<SpatialQuantIndexedOwningSerial<Marker, Linear, Count, Indexer, S, NUM_DIMS>>
    for SpatialQuantIndexedOwning<Marker, Linear, Count, Indexer, S, D, NUM_DIMS>
where
    Linear: QuantizedUnsignedIntegerTrait,
    Count: QuantizedUnsignedIntegerTrait<QuantType = Linear::QuantType>,
    Marker: Clone + Copy + PartialEq + core::fmt::Debug + core::cmp::PartialEq + core::cmp::Eq + core::hash::Hash,
    Indexer: SpatialIndexerCommon<Linear::QuantType, NUM_DIMS>,
    S: QuantContiguousStore<Elem = D> + DeserializeOwned + 'static,
{
    type Error = SpatialIndexerError;

    fn try_from(value: SpatialQuantIndexedOwningSerial<Marker, Linear, Count, Indexer, S, NUM_DIMS>) -> Result<Self, Self::Error> {
        Self::new(value.indexer, value.data)
    }
}

impl<Marker, Linear, Count, Indexer, S, D, const NUM_DIMS: usize> SpatialQuantIndexedOwning<Marker, Linear, Count, Indexer, S, D, NUM_DIMS>
where
    Linear: QuantizedUnsignedIntegerTrait,
    Count: QuantizedUnsignedIntegerTrait<QuantType = Linear::QuantType>,
    Marker: Clone + Copy + PartialEq + core::fmt::Debug + core::cmp::PartialEq + core::cmp::Eq + core::hash::Hash,
    Indexer: SpatialIndexerCommon<Linear::QuantType, NUM_DIMS>,
    S: QuantContiguousStore<Elem = D> + DeserializeOwned + 'static,
{
    pub fn new(indexer: WrappedSpatialIndexer<Marker, Linear, Count, Indexer, NUM_DIMS>, data: S) -> Result<Self, SpatialIndexerError> {
        let expected = indexer.get_allocated_count().quant_to_usize();
        if expected != data.len() {
            return Err(SpatialIndexerError::DataLengthMismatch { expected, got: data.len() });
        }
        Ok(Self {
            indexer,
            data,
            _p: PhantomData,
        })
    }

    pub fn new_with_element_default(indexer: WrappedSpatialIndexer<Marker, Linear, Count, Indexer, NUM_DIMS>) -> Self
    where
        S: QuantContiguousStoreResizable,
        S::Elem: Default,
    {
        let data = S::new_from_element_default(indexer.get_allocated_count().quant_to_usize());
        Self {
            indexer,
            data,
            _p: PhantomData,
        }
    }

    pub fn new_with_element_clone(indexer: WrappedSpatialIndexer<Marker, Linear, Count, Indexer, NUM_DIMS>, source_element: S::Elem) -> Self
    where
        S: QuantContiguousStoreResizable,
        S::Elem: Clone,
    {
        let data = S::new_from_element_clonable(indexer.get_allocated_count().quant_to_usize(), source_element);
        Self {
            indexer,
            data,
            _p: PhantomData,
        }
    }
}

impl<Marker, Linear, Count, Indexer, S, D, const NUM_DIMS: usize> SpatialQuantIndexedTrait<Marker, Linear, Count, Indexer, S, NUM_DIMS>
    for SpatialQuantIndexedOwning<Marker, Linear, Count, Indexer, S, D, NUM_DIMS>
where
    Linear: QuantizedUnsignedIntegerTrait,
    Count: QuantizedUnsignedIntegerTrait<QuantType = Linear::QuantType>,
    Marker: Clone + Copy + PartialEq + core::fmt::Debug + core::cmp::PartialEq + core::cmp::Eq + core::hash::Hash,
    Indexer: SpatialIndexerCommon<Linear::QuantType, NUM_DIMS>,
    S: QuantContiguousStore<Elem = D> + DeserializeOwned + 'static,
{
    fn data_as_slice(&self) -> &[S::Elem] {
        self.data.store_as_slice()
    }

    fn get_spatial_indexer(&self) -> &WrappedSpatialIndexer<Marker, Linear, Count, Indexer, NUM_DIMS> {
        &self.indexer
    }

    fn data_as_slice_mut(&mut self) -> &mut [S::Elem]
    where
        S: QuantContiguousStoreMut,
    {
        self.data.store_as_mut_slice()
    }
}
