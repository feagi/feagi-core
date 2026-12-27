
use serde::{Deserialize, Serialize};
use crate::basis::collections::spatial::spatial_indexer::SpatialIndexer;
use crate::basis::collections::spatial::verify_non_zero_axis;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::collections::spatial::spatial_indexer::{SpatialIndexerCommon, SpecificSpatialIndexer, SpecificSpatialIndexerEnum};
use crate::basis::collections::spatial::{array_serde, SpatialIndexerError};
use crate::basis::collections::spatial::writer::{SpatialIndexWriterEnum, SpatialIndexerWriter};

//region Coordinate

#[derive(PartialEq, Eq, Clone, Copy, Debug, Hash)]
pub struct WrappedUnsignedCoordinate<Marker, Linear, const NUM_DIMS: usize>([Linear; NUM_DIMS], core::marker::PhantomData<Marker>)
where
    Linear: QuantizedUnsignedIntegerTrait,
    Marker: Clone + Copy + PartialEq + core::fmt::Debug + core::cmp::PartialEq + core::cmp::Eq + core::hash::Hash;


impl<Marker, Linear, const NUM_DIMS: usize> WrappedUnsignedCoordinate<Marker, Linear, NUM_DIMS>
where
    Linear: QuantizedUnsignedIntegerTrait,
    Marker: Clone + Copy + PartialEq + core::fmt::Debug + core::cmp::PartialEq + core::cmp::Eq + core::hash::Hash,
{
    pub fn new(value: [Linear; NUM_DIMS]) -> Self {
        Self(value, Default::default())
    }

    /// Without validating anything, create from usizes. This can result in corruption if used
    /// not carefully
    pub fn new_from_usizes_unchecked(value: [usize; NUM_DIMS]) -> Self {
        Self(value.map(Linear::quant_from_usize_unchecked), Default::default())
    }

    pub fn as_slice(&self) -> &[Linear; NUM_DIMS] {
        &self.0
    }

    pub fn unwrap_to_array(self) -> [Linear; NUM_DIMS] {
        self.0
    }
}

impl<Marker, Linear, const NUM_DIMS: usize> Serialize for WrappedUnsignedCoordinate<Marker, Linear, NUM_DIMS>
where
    Linear: QuantizedUnsignedIntegerTrait,
    Marker: Clone + Copy + PartialEq + core::fmt::Debug + core::cmp::PartialEq + core::cmp::Eq + core::hash::Hash,
{
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        array_serde::serialize(&self.0, serializer)
    }
}

impl<'de, Marker, Linear, const NUM_DIMS: usize> Deserialize<'de> for WrappedUnsignedCoordinate<Marker, Linear, NUM_DIMS>
where
    Linear: QuantizedUnsignedIntegerTrait,
    Marker: Clone + Copy + PartialEq + core::fmt::Debug + core::cmp::PartialEq + core::cmp::Eq + core::hash::Hash,
{
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        array_serde::deserialize(deserializer).map(Self::new)
    }
}

//endregion

//region Dimensions

#[derive(PartialEq, Eq, Clone, Copy, Debug, Hash)]
pub struct WrappedUnsignedDimension<Marker, Linear, Count, const NUM_DIMS: usize>([Linear; NUM_DIMS], core::marker::PhantomData<(Marker, Count)>)
where
    Linear: QuantizedUnsignedIntegerTrait,
    Count: QuantizedUnsignedIntegerTrait<QuantType=Linear::QuantType>,
    Marker: Clone + Copy + PartialEq + core::fmt::Debug + core::cmp::PartialEq + core::cmp::Eq + core::hash::Hash;

impl<Marker, Linear, Count, const NUM_DIMS: usize> WrappedUnsignedDimension<Marker, Linear, Count, NUM_DIMS>
where
    Linear: QuantizedUnsignedIntegerTrait,
    Count: QuantizedUnsignedIntegerTrait<QuantType=Linear::QuantType>,
    Marker: Clone + Copy + PartialEq + core::fmt::Debug + core::cmp::PartialEq + core::cmp::Eq + core::hash::Hash,
{
    pub fn new(value: [Linear; NUM_DIMS]) -> Result<Self, SpatialIndexerError> {
        verify_non_zero_axis(&value)?;
        // TODO verify quant isnt too small for all elements
        Ok(Self(value, Default::default()))
    }

    // NOTE: Many of these functions that are mapping things get compiler optimized to nothing

    pub fn number_contained_elements(&self) -> Count {
        self.as_slice().iter().map(|axis| Count::from_quantization_unchecked(*axis)).product()
    }

    pub fn contains_coordinate(&self, coordinate: WrappedUnsignedCoordinate<Marker, Linear, NUM_DIMS>) -> bool {
        coordinate.as_slice().iter().zip(self.as_slice().iter()).all(|(position, size)| position < size)
    }

    /// Without validating anything, create from usizes. This can result in corruption if used
    /// not carefully
    pub fn new_from_usizes_unchecked(value: [usize; NUM_DIMS]) -> Self {
        Self(value.map(Linear::quant_from_usize_unchecked), Default::default())
    }

    pub fn as_slice(&self) -> &[Linear; NUM_DIMS] {
        &self.0
    }

    pub fn unwrap_to_array(self) -> [Linear; NUM_DIMS] {
        self.0
    }
}

impl<Marker, Linear, Count, const NUM_DIMS: usize> Serialize for WrappedUnsignedDimension<Marker, Linear, Count, NUM_DIMS>
where
    Linear: QuantizedUnsignedIntegerTrait,
    Count: QuantizedUnsignedIntegerTrait<QuantType=Linear::QuantType>,
    Marker: Clone + Copy + PartialEq + core::fmt::Debug + core::cmp::PartialEq + core::cmp::Eq + core::hash::Hash,
{
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        array_serde::serialize(&self.0, serializer)
    }
}

impl<'de, Marker, Linear, Count, const NUM_DIMS: usize> Deserialize<'de> for WrappedUnsignedDimension<Marker, Linear, Count, NUM_DIMS>
where
    Linear: QuantizedUnsignedIntegerTrait,
    Count: QuantizedUnsignedIntegerTrait<QuantType=Linear::QuantType>,
    Marker: Clone + Copy + PartialEq + core::fmt::Debug + core::cmp::PartialEq + core::cmp::Eq + core::hash::Hash,
{
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = array_serde::deserialize(deserializer)?;
        Self::new(value).map_err(serde::de::Error::custom)
    }
}

//endregion

//region Spatial Indexer

#[derive(Debug, Clone)]
pub struct WrappedSpatialIndexer<
    Marker, Linear, Count, Indexer, const NUM_DIMS: usize>
(Indexer, core::marker::PhantomData<(Marker, Linear, Count)>)
where
    Linear: QuantizedUnsignedIntegerTrait,
    Count: QuantizedUnsignedIntegerTrait<QuantType=Linear::QuantType>,
    Marker: Clone + Copy + PartialEq + core::fmt::Debug + core::cmp::PartialEq + core::cmp::Eq + core::hash::Hash,
    Indexer: SpatialIndexerCommon<Linear::QuantType, NUM_DIMS>;

impl<Marker, Linear, Count, Indexer, const NUM_DIMS: usize> Serialize
for WrappedSpatialIndexer<Marker, Linear, Count, Indexer, NUM_DIMS>
where
    Linear: QuantizedUnsignedIntegerTrait,
    Count: QuantizedUnsignedIntegerTrait<QuantType=Linear::QuantType>,
    Marker: Clone + Copy + PartialEq + core::fmt::Debug + core::cmp::PartialEq + core::cmp::Eq + core::hash::Hash,
    Indexer: SpatialIndexerCommon<Linear::QuantType, NUM_DIMS> + Serialize,
{
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de, Marker, Linear, Count, Indexer, const NUM_DIMS: usize> Deserialize<'de>
for WrappedSpatialIndexer<Marker, Linear, Count, Indexer, NUM_DIMS>
where
    Linear: QuantizedUnsignedIntegerTrait,
    Count: QuantizedUnsignedIntegerTrait<QuantType=Linear::QuantType>,
    Marker: Clone + Copy + PartialEq + core::fmt::Debug + core::cmp::PartialEq + core::cmp::Eq + core::hash::Hash,
    Indexer: SpatialIndexerCommon<Linear::QuantType, NUM_DIMS> + Deserialize<'de>,
{
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self(Indexer::deserialize(deserializer)?, Default::default()))
    }
}

impl<Marker, Linear, Count, Indexer, const NUM_DIMS: usize>
WrappedSpatialIndexer<Marker, Linear, Count, Indexer, NUM_DIMS>
where
    Linear: QuantizedUnsignedIntegerTrait,
    Count: QuantizedUnsignedIntegerTrait<QuantType=Linear::QuantType>,
    Marker: Clone + Copy + PartialEq + core::fmt::Debug + core::cmp::PartialEq + core::cmp::Eq + core::hash::Hash,
    Indexer: SpatialIndexerCommon<Linear::QuantType, NUM_DIMS>
{

    pub fn get_dimensions(&self) -> WrappedUnsignedDimension<Marker, Linear, Count, NUM_DIMS> {
        let dims = self.get_indexer().get_dimensions().map(Linear::from_quantization_unchecked);
        WrappedUnsignedDimension(dims, Default::default())
    }

    /// Number of coordinates within the dimensions
    pub fn get_element_count(&self) -> Count {
        let c = self.get_indexer().get_element_count();
        Count::from_quantization_unchecked(c)
    }

    /// Length of the linear index space to allocate for. May exceed the element count if gapped
    pub fn get_allocated_count(&self) -> Count {
        let c = self.get_indexer().get_allocated_count();
        Count::from_quantization_unchecked(c)
    }

    pub fn linear_index_to_coordinate_unchecked(&self, linear: Linear) -> WrappedUnsignedCoordinate<Marker, Linear, NUM_DIMS> {
        let coord = self.get_indexer().linear_index_to_coordinate_unchecked(linear.to_quantization_unchecked());
        WrappedUnsignedCoordinate::new(coord.map(Linear::from_quantization_unchecked))
    }

    pub fn coordinate_to_linear_index_unchecked(&self, coord: WrappedUnsignedCoordinate<Marker, Linear, NUM_DIMS>) -> Linear {
        let unwrapped_coord = coord.unwrap_to_array().map(|axis| axis.to_quantization_unchecked());
        let linear = self.get_indexer().coordinate_to_linear_index_unchecked(unwrapped_coord);
        Linear::from_quantization_unchecked(linear)
    }

    pub fn linear_index_to_coordinate(&self, linear: Linear) -> Result<WrappedUnsignedCoordinate<Marker, Linear, NUM_DIMS>, SpatialIndexerError> {
        let coord = self.get_indexer().linear_index_to_coordinate(linear.to_quantization_unchecked())?;
        Ok(WrappedUnsignedCoordinate::new(coord.map(Linear::from_quantization_unchecked)))
    }

    pub fn coordinate_to_linear_index(&self, coord: WrappedUnsignedCoordinate<Marker, Linear, NUM_DIMS>) -> Result<Linear, SpatialIndexerError> {
        let unwrapped_coord = coord.unwrap_to_array().map(|axis| axis.to_quantization_unchecked());
        let linear = self.get_indexer().coordinate_to_linear_index(unwrapped_coord)?;
        Ok(Linear::from_quantization_unchecked(linear))
    }

    fn get_indexer(&self) -> &Indexer {
        &self.0
    }
}

impl<Marker, Linear, Count, const NUM_DIMS: usize>
WrappedSpatialIndexer<Marker, Linear, Count, SpatialIndexer<Linear::QuantType, NUM_DIMS>, NUM_DIMS>
where
    Linear: QuantizedUnsignedIntegerTrait,
    Count: QuantizedUnsignedIntegerTrait<QuantType=Linear::QuantType>,
    Marker: Clone + Copy + PartialEq + core::fmt::Debug + core::cmp::PartialEq + core::cmp::Eq + core::hash::Hash,
{
    pub fn new_generic_spatial_indexer<W: SpatialIndexerWriter<Linear::QuantType, NUM_DIMS>>(dimensions: WrappedUnsignedDimension<Marker, Linear, Count, NUM_DIMS>) -> Self {
        let dimensions = dimensions.unwrap_to_array().map(|axis| axis.to_quantization_unchecked());
        Self(SpatialIndexer::new_generic_spatial_indexer::<W>(dimensions), Default::default())
    }

    /// Update the dimensions (and the ordering) of this spatial indexer. Does NOT enforce current order
    pub fn update_with_writer<W: SpatialIndexerWriter<Linear::QuantType, NUM_DIMS>>(&mut self, new_dimensions: WrappedUnsignedDimension<Marker, Linear, Count, NUM_DIMS>) {
        let new_dimensions = new_dimensions.unwrap_to_array().map(|axis| axis.to_quantization_unchecked());
        self.0.update_with_writer::<W>(new_dimensions)
    }

    /// Update the dimensions (and the ordering) of this spatial indexer. Does NOT enforce current order
    pub fn update_with_writer_enum(&mut self, new_dimensions: WrappedUnsignedDimension<Marker, Linear, Count, NUM_DIMS>, writer: &SpatialIndexWriterEnum) {
        let new_dimensions = new_dimensions.unwrap_to_array().map(|axis| axis.to_quantization_unchecked());
        self.0.update_with_writer_enum(new_dimensions, writer)
    }

    pub fn get_stride(&self) -> &[Linear::QuantType; NUM_DIMS] {
        self.0.get_stride()
    }

    pub fn get_axis_order(&self) -> &[Linear::QuantType; NUM_DIMS] {
        self.0.get_axis_order()
    }
}

impl<Marker, Linear, Count, W, const NUM_DIMS: usize>
WrappedSpatialIndexer<Marker, Linear, Count, SpecificSpatialIndexer<Linear::QuantType, W, NUM_DIMS>, NUM_DIMS>
where
    Linear: QuantizedUnsignedIntegerTrait,
    Count: QuantizedUnsignedIntegerTrait<QuantType=Linear::QuantType>,
    Marker: Clone + Copy + PartialEq + core::fmt::Debug + core::cmp::PartialEq + core::cmp::Eq + core::hash::Hash,
    W: SpatialIndexerWriter<Linear::QuantType, NUM_DIMS>,
{
    pub fn new_specific_spatial_indexer(dimensions: WrappedUnsignedDimension<Marker, Linear, Count, NUM_DIMS>) -> Self {
        let dimensions = dimensions.unwrap_to_array().map(|axis| axis.to_quantization_unchecked());
        Self(SpecificSpatialIndexer::new_specific_spatial_indexer(dimensions), Default::default())
    }

    /// Unwrap self to get an unenforced indexer
    pub fn unspecify(self) -> WrappedSpatialIndexer<Marker, Linear, Count, SpatialIndexer<Linear::QuantType, NUM_DIMS>, NUM_DIMS> {
        WrappedSpatialIndexer(self.0.unspecify(), Default::default())
    }

    pub fn get_writer_enum(&self) -> SpatialIndexWriterEnum {
        self.0.get_writer_enum()
    }

    /// Update the dimensions of this spatial indexer
    pub fn update_with_writer(&mut self, new_dimensions: WrappedUnsignedDimension<Marker, Linear, Count, NUM_DIMS>) {
        let new_dimensions = new_dimensions.unwrap_to_array().map(|axis| axis.to_quantization_unchecked());
        self.0.update_with_writer(new_dimensions)
    }

    /// Tries to create self from a generic spatial indexer, validating first that the ordering is correct
    pub fn try_from_generic_spatial_indexer(spatial_indexer: WrappedSpatialIndexer<Marker, Linear, Count, SpatialIndexer<Linear::QuantType, NUM_DIMS>, NUM_DIMS>) -> Result<Self, SpatialIndexerError> {
        Ok(Self(SpecificSpatialIndexer::try_from_generic_spatial_indexer(spatial_indexer.0)?, Default::default()))
    }

    /// Directly casts a generic spatial indexer to this specific one without validation!
    pub fn from_generic_spatial_indexer_unchecked(spatial_indexer: WrappedSpatialIndexer<Marker, Linear, Count, SpatialIndexer<Linear::QuantType, NUM_DIMS>, NUM_DIMS>) -> Self {
        Self(SpecificSpatialIndexer::from_generic_spatial_indexer_unchecked(spatial_indexer.0), Default::default())
    }

    pub fn to_specific_indexer_enum(self) -> WrappedSpatialIndexer<Marker, Linear, Count, SpecificSpatialIndexerEnum<Linear::QuantType, NUM_DIMS>, NUM_DIMS> {
        WrappedSpatialIndexer(self.0.to_specific_indexer_enum(), Default::default())
    }

    pub fn get_stride(&self) -> &[Linear::QuantType; NUM_DIMS] {
        self.0.get_stride()
    }

    pub fn get_axis_order(&self) -> &[Linear::QuantType; NUM_DIMS] {
        self.0.get_axis_order()
    }
}

impl<Marker, Linear, Count, const NUM_DIMS: usize>
WrappedSpatialIndexer<Marker, Linear, Count, SpecificSpatialIndexerEnum<Linear::QuantType, NUM_DIMS>, NUM_DIMS>
where
    Linear: QuantizedUnsignedIntegerTrait,
    Count: QuantizedUnsignedIntegerTrait<QuantType=Linear::QuantType>,
    Marker: Clone + Copy + PartialEq + core::fmt::Debug + core::cmp::PartialEq + core::cmp::Eq + core::hash::Hash,
{
    pub fn new_with_writer<W: SpatialIndexerWriter<Linear::QuantType, NUM_DIMS>>(dimensions: WrappedUnsignedDimension<Marker, Linear, Count, NUM_DIMS>) -> Self {
        let dimensions = dimensions.unwrap_to_array().map(|axis| axis.to_quantization_unchecked());
        Self(SpecificSpatialIndexerEnum::new_with_writer::<W>(dimensions), Default::default())
    }
    
    pub fn get_writer_enum(&self) -> SpatialIndexWriterEnum {
        self.0.get_writer_enum()
    }

    pub fn into_generic_spatial_indexer(self) -> WrappedSpatialIndexer<Marker, Linear, Count, SpatialIndexer<Linear::QuantType, NUM_DIMS>, NUM_DIMS> {
        WrappedSpatialIndexer(self.0.into_generic_spatial_indexer(), Default::default())
    }

    pub fn try_into_specific_spatial_indexer<W: SpatialIndexerWriter<Linear::QuantType, NUM_DIMS>>(self) -> Result<WrappedSpatialIndexer<Marker, Linear, Count, SpecificSpatialIndexer<Linear::QuantType, W, NUM_DIMS>, NUM_DIMS>, SpatialIndexerError> {
        Ok(WrappedSpatialIndexer(self.0.try_into_specific_spatial_indexer::<W>()?, Default::default()))
    }

    pub fn try_into_specific_spatial_indexer_unchecked<W: SpatialIndexerWriter<Linear::QuantType, NUM_DIMS>>(self) -> WrappedSpatialIndexer<Marker, Linear, Count, SpecificSpatialIndexer<Linear::QuantType, W, NUM_DIMS>, NUM_DIMS> {
        WrappedSpatialIndexer(self.0.try_into_specific_spatial_indexer_unchecked::<W>(), Default::default())
    }

    pub fn get_stride(&self) -> &[Linear::QuantType; NUM_DIMS] {
        self.0.get_stride()
    }

    pub fn get_axis_order(&self) -> &[Linear::QuantType; NUM_DIMS] {
        self.0.get_axis_order()
    }
}




//endregion

macro_rules! create_wrapped_unsigned_integer_spatial_dimensions {
    (
        num_dimensions: $num_dims:expr;
        marker: $(#[$marker_meta:meta])* $marker_vis:vis $marker:ident;
        linear: $(#[$linear_meta:meta])* $linear_vis:vis $linear:ident;
        count: $(#[$count_meta:meta])* $count_vis:vis $count:ident;
        coordinate: $(#[$coordinate_meta:meta])* $coordinate_vis:vis $coordinate:ident;
        dimension: $(#[$dimension_meta:meta])* $dimension_vis:vis $dimension:ident;
        indexer: $(#[$indexer_meta:meta])* $indexer_vis:vis $indexer:ident;
    ) => {
        $(#[$marker_meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, ::serde::Serialize, ::serde::Deserialize)]
        $marker_vis struct $marker;

        $crate::basis::create_wrapped_quantized_unsigned_integer!(
            $(#[$linear_meta])*
            $linear_vis $linear
        );

        $crate::basis::create_wrapped_quantized_unsigned_integer!(
            $(#[$count_meta])*
            $count_vis $count
        );

        $(#[$coordinate_meta])*
        $coordinate_vis type $coordinate<Q> = $crate::basis::collections::spatial::unsigned_wrapped::WrappedUnsignedCoordinate<
            $marker, $linear<Q>, { $num_dims }>;

        $(#[$dimension_meta])*
        $dimension_vis type $dimension<Q> = $crate::basis::collections::spatial::unsigned_wrapped::WrappedUnsignedDimension<
            $marker, $linear<Q>, $count<Q>, { $num_dims }>;

        $(#[$indexer_meta])*
        $indexer_vis type $indexer<Q, Of> = $crate::basis::collections::spatial::unsigned_wrapped::WrappedSpatialIndexer<
            $marker, $linear<Q>, $count<Q>,
            <Of as $crate::basis::collections::spatial::spatial_indexer::SpatialIndexerOf<{ $num_dims }>>::Indexer<Q>,
            { $num_dims }>;
    };
}

pub(crate) use create_wrapped_unsigned_integer_spatial_dimensions;
