use core::fmt::Debug;
use core::hash::Hash;
use crate::basis::collections::spatial::{verify_axes_product_fits, verify_non_zero_axis, SpatialIndexerError};
use crate::basis::collections::spatial::writer::{SpatialIndexWriterEnum, SpatialIndexerWriter, SpatialIndexerWriterDecrementing, SpatialIndexerWriterIncrementing};
use crate::basis::prelude::QuantizedUnsignedIntegerUnwrappedTrait;

pub trait SpatialIndexerOf<const NUM_DIMS: usize> {
    type Indexer<QI: QuantizedUnsignedIntegerUnwrappedTrait>: SpatialIndexerCommon<QI, NUM_DIMS> + Send + Sync + serde::Serialize + serde::de::DeserializeOwned;
}

/// Selects [SpatialIndexer]
pub struct SpatialIndexerOfGeneric;

/// Selects [SpecificSpatialIndexerEnum]
pub struct SpatialIndexerOfEnum;

impl<const NUM_DIMS: usize> SpatialIndexerOf<NUM_DIMS> for SpatialIndexerOfGeneric {
    type Indexer<QI: QuantizedUnsignedIntegerUnwrappedTrait> = SpatialIndexer<QI, NUM_DIMS>;
}

impl<const NUM_DIMS: usize> SpatialIndexerOf<NUM_DIMS> for SpatialIndexerOfEnum {
    type Indexer<QI: QuantizedUnsignedIntegerUnwrappedTrait> = SpecificSpatialIndexerEnum<QI, NUM_DIMS>;
}

impl<const NUM_DIMS: usize> SpatialIndexerOf<NUM_DIMS> for SpatialIndexerWriterIncrementing {
    type Indexer<QI: QuantizedUnsignedIntegerUnwrappedTrait> = SpecificSpatialIndexer<QI, Self, NUM_DIMS>;
}

impl<const NUM_DIMS: usize> SpatialIndexerOf<NUM_DIMS> for SpatialIndexerWriterDecrementing {
    type Indexer<QI: QuantizedUnsignedIntegerUnwrappedTrait> = SpecificSpatialIndexer<QI, Self, NUM_DIMS>;
}

pub trait SpatialIndexerCommon<QI, const NUM_DIMS: usize>:
Sized + Clone + Debug + Eq + PartialEq + Hash + Into<SpatialIndexer<QI, NUM_DIMS>>
where
    QI: QuantizedUnsignedIntegerUnwrappedTrait,
{
    fn get_dimensions(&self) -> &[QI; NUM_DIMS];

    /// Number of coordinates within the dimensions
    fn get_element_count(&self) -> QI {
        self.get_dimensions().iter().copied().product()
    }

    /// Length of the linear index space to allocate for. May exceed the element count if gapped
    fn get_allocated_count(&self) -> QI {
        self.get_element_count()
    }

    fn linear_index_to_coordinate_unchecked(&self, linear: QI) -> [QI; NUM_DIMS];

    fn coordinate_to_linear_index_unchecked(&self, coord: [QI; NUM_DIMS]) -> QI;

    fn linear_index_to_coordinate(&self, linear: QI) -> Result<[QI; NUM_DIMS], SpatialIndexerError> {
        if linear >= self.get_allocated_count() {
            return Err(SpatialIndexerError::LinearIndexOutOfBounds);
        }
        // TODO GAP check
        Ok(self.linear_index_to_coordinate_unchecked(linear))
    }

    fn coordinate_to_linear_index(&self, coord: [QI; NUM_DIMS]) -> Result<QI, SpatialIndexerError> {
        if coord.iter().zip(self.get_dimensions().iter()).any(|(position, size)| position >= size) {
            return Err(SpatialIndexerError::CoordinateOutOfBounds);
        }
        Ok(self.coordinate_to_linear_index_unchecked(coord))
    }
}

//region Generic Spatial Indexer
#[derive(Debug, PartialEq, Eq, Hash, Clone)]
pub struct SpatialIndexer<QI: QuantizedUnsignedIntegerUnwrappedTrait, const NUM_DIMS: usize> {
    /// Dimensions that is always stored in incrementing order (xyz...)
    dimensions: [QI; NUM_DIMS],
    /// cached numbers that aid in rapid conversion to and from QI indexing
    stride: [QI; NUM_DIMS],
    /// axis order, using QI here for performance optimization reasons
    axis_order: [QI; NUM_DIMS],
}

impl<QI: QuantizedUnsignedIntegerUnwrappedTrait, const NUM_DIMS: usize> SpatialIndexer<QI, NUM_DIMS> {

    pub fn new_generic_spatial_indexer<W: SpatialIndexerWriter<QI, NUM_DIMS>>(dimensions: [QI; NUM_DIMS]) -> Self {
        let typed = SpecificSpatialIndexer::<QI, W, NUM_DIMS>::new_specific_spatial_indexer(dimensions);
        typed.unspecify()
    }

    /// Update the dimensions (and the ordering) of this spatial indexer. Does NOT enforce current order
    pub fn update_with_writer<W: SpatialIndexerWriter<QI, NUM_DIMS>>(&mut self, new_dimensions: [QI; NUM_DIMS]) {
        *self = Self::new_generic_spatial_indexer::<W>(new_dimensions);
    }

    /// Update the dimensions (and the ordering) of this spatial indexer. Does NOT enforce current order
    pub fn update_with_writer_enum(&mut self, new_dimensions: [QI; NUM_DIMS], writer: &SpatialIndexWriterEnum) {
        writer.update_dimension_generic(new_dimensions, self)
    }

    pub fn get_stride(&self) -> &[QI; NUM_DIMS] {
        &self.stride
    }

    pub fn get_axis_order(&self) -> &[QI; NUM_DIMS] {
        &self.axis_order
    }
}

impl<QI, const NUM_DIMS: usize>
SpatialIndexerCommon<QI, NUM_DIMS>
for SpatialIndexer<QI, NUM_DIMS>
where
    QI: QuantizedUnsignedIntegerUnwrappedTrait,
{
    fn get_dimensions(&self) -> &[QI; NUM_DIMS] {
        &self.dimensions
    }

    fn linear_index_to_coordinate_unchecked(&self, linear: QI) -> [QI; NUM_DIMS] {
        let mut coord = [QI::QUANT_ZERO; NUM_DIMS];
        for axis in 0..NUM_DIMS {
            coord[axis] = (linear / self.stride[axis]) % self.dimensions[axis];
        }
        coord
    }

    fn coordinate_to_linear_index_unchecked(&self, coord: [QI; NUM_DIMS]) -> QI {
        let mut linear = QI::QUANT_ZERO;
        for axis in 0..NUM_DIMS {
            linear = linear + coord[axis] * self.stride[axis];
        }
        linear
    }
}



//endregion

//region Specific Spatial Indexer

#[derive(Debug, PartialEq, Eq, Hash, Clone)]
pub struct SpecificSpatialIndexer<QI: QuantizedUnsignedIntegerUnwrappedTrait, W: SpatialIndexerWriter<QI, NUM_DIMS>, const NUM_DIMS: usize> {
    writer: W,
    indexer: SpatialIndexer<QI, NUM_DIMS>, // zero sized but must exist as a field
}

impl<QI: QuantizedUnsignedIntegerUnwrappedTrait, W: SpatialIndexerWriter<QI, NUM_DIMS>, const NUM_DIMS: usize>
SpecificSpatialIndexer<QI, W, NUM_DIMS> {

    pub fn new_specific_spatial_indexer(dimensions: [QI; NUM_DIMS]) -> Self {
        Self {
            indexer: SpatialIndexer  {
                axis_order: W::create_axis_order_array(),
                stride: W::create_stride(&dimensions),
                dimensions
            },
            writer: W::default()
        }
    }

    /// Unwrap self to get an unenforced indexer
    pub fn unspecify(self) -> SpatialIndexer<QI, NUM_DIMS> {self.indexer}

    pub fn get_writer_enum(&self) -> SpatialIndexWriterEnum {W::WRITER_ENUM}

    /// Update the dimensions of this spatial indexer
    pub fn update_with_writer(&mut self, new_dimensions: [QI; NUM_DIMS]) {
        *self = Self::new_specific_spatial_indexer(new_dimensions);
    }

    /// Tries to create self from a generic spatial indexer, validating first that the ordering is correct
    pub fn try_from_generic_spatial_indexer(spatial_indexer: SpatialIndexer<QI, NUM_DIMS>) -> Result<Self, SpatialIndexerError> {
        let ordering = W::try_matching_generic_spatial_indexer_to_order(&spatial_indexer)?;
        W::verify_with_writer_enum(&ordering)?;
        Ok(Self {indexer: spatial_indexer, writer: W::concrete()})
    }

    /// Directly casts a generic spatial indexer to this specific one without validation!
    pub fn from_generic_spatial_indexer_unchecked(spatial_indexer: SpatialIndexer<QI, NUM_DIMS>) -> Self {
        Self {indexer: spatial_indexer, writer: W::concrete()}
    }

    pub fn to_specific_indexer_enum(self) -> SpecificSpatialIndexerEnum<QI, NUM_DIMS>  {
        W::wrap_to_specific_indexer_enum(self)
    }

    pub fn get_stride(&self) -> &[QI; NUM_DIMS] {
        &self.indexer.stride
    }

    pub fn get_axis_order(&self) -> &[QI; NUM_DIMS] {
        &self.indexer.axis_order
    }
}

impl<QI, W, const NUM_DIMS: usize>
SpatialIndexerCommon<QI, NUM_DIMS>
for SpecificSpatialIndexer<QI, W, NUM_DIMS>
where
    QI: QuantizedUnsignedIntegerUnwrappedTrait,
    W: SpatialIndexerWriter<QI, NUM_DIMS>,
{
    fn get_dimensions(&self) -> &[QI; NUM_DIMS] {
        &self.indexer.dimensions
    }

    fn linear_index_to_coordinate_unchecked(&self, linear: QI) -> [QI; NUM_DIMS] {
        self.indexer.linear_index_to_coordinate_unchecked(linear)
    }

    fn coordinate_to_linear_index_unchecked(&self, coord: [QI; NUM_DIMS]) -> QI {
        self.indexer.coordinate_to_linear_index_unchecked(coord)
    }
}

impl<QI, W, const NUM_DIMS: usize> From<SpecificSpatialIndexer<QI, W, NUM_DIMS>> for SpatialIndexer<QI, NUM_DIMS>
where
    QI: QuantizedUnsignedIntegerUnwrappedTrait,
    W: SpatialIndexerWriter<QI, NUM_DIMS>,
{
    fn from(value: SpecificSpatialIndexer<QI, W, NUM_DIMS>) -> Self {
        value.unspecify()
    }
}

//endregion

//region Specific Spatial Indexer Enum

#[derive(Debug, PartialEq, Eq, Hash, Clone)]
pub enum SpecificSpatialIndexerEnum<QI: QuantizedUnsignedIntegerUnwrappedTrait, const NUM_DIMS: usize> {
    Incrementing(SpecificSpatialIndexer<QI, SpatialIndexerWriterIncrementing, NUM_DIMS>),
    Decrementing(SpecificSpatialIndexer<QI, SpatialIndexerWriterDecrementing, NUM_DIMS>),
}

impl<QI: QuantizedUnsignedIntegerUnwrappedTrait, const NUM_DIMS: usize> SpecificSpatialIndexerEnum<QI, NUM_DIMS> {
    pub fn new_with_writer<W: SpatialIndexerWriter<QI, NUM_DIMS>>(dimensions: [QI; NUM_DIMS]) -> Self {
        match W::WRITER_ENUM {
            SpatialIndexWriterEnum::Incrementing =>
                SpecificSpatialIndexerEnum::Incrementing(SpecificSpatialIndexer::<QI, SpatialIndexerWriterIncrementing, NUM_DIMS>::new_specific_spatial_indexer(dimensions)),
            SpatialIndexWriterEnum::Decrementing =>
                SpecificSpatialIndexerEnum::Decrementing(SpecificSpatialIndexer::<QI, SpatialIndexerWriterDecrementing, NUM_DIMS>::new_specific_spatial_indexer(dimensions)),
        }
    }
    
    pub fn get_writer_enum(&self) -> SpatialIndexWriterEnum {
        match &self {
            SpecificSpatialIndexerEnum::Incrementing(s) => {s.get_writer_enum()}
            SpecificSpatialIndexerEnum::Decrementing(s) => {s.get_writer_enum()}
        }
    }

    pub fn into_generic_spatial_indexer(self) -> SpatialIndexer<QI, NUM_DIMS> {
        match self {
            SpecificSpatialIndexerEnum::Incrementing(s) => { s.unspecify()},
            SpecificSpatialIndexerEnum::Decrementing(s) => { s.unspecify()},
        }
    }

    pub fn try_into_specific_spatial_indexer<W: SpatialIndexerWriter<QI, NUM_DIMS>>(self) -> Result<SpecificSpatialIndexer<QI, W, NUM_DIMS>, SpatialIndexerError> {
        W::verify_with_writer_enum(&self.get_writer_enum())?;
        let generic = self.into_generic_spatial_indexer();
        Ok(SpecificSpatialIndexer::from_generic_spatial_indexer_unchecked(generic)) // we check above
    }

    pub fn try_into_specific_spatial_indexer_unchecked<W: SpatialIndexerWriter<QI, NUM_DIMS>>(self) -> SpecificSpatialIndexer<QI, W, NUM_DIMS> {
        let generic = self.into_generic_spatial_indexer();
        SpecificSpatialIndexer::from_generic_spatial_indexer_unchecked(generic) // we check above
    }

    pub fn get_stride(&self) -> &[QI; NUM_DIMS] {
        match &self {
            Self::Incrementing(s) => s.get_stride(),
            Self::Decrementing(s) => s.get_stride(),
        }
    }

    pub fn get_axis_order(&self) -> &[QI; NUM_DIMS] {
        match &self {
            Self::Incrementing(s) => s.get_axis_order(),
            Self::Decrementing(s) => s.get_axis_order(),
        }
    }
}

impl<QI: QuantizedUnsignedIntegerUnwrappedTrait, const NUM_DIMS: usize>
SpatialIndexerCommon<QI, NUM_DIMS> for SpecificSpatialIndexerEnum<QI, NUM_DIMS> {
    fn get_dimensions(&self) -> &[QI; NUM_DIMS] {
        match &self {
            Self::Incrementing(s) => s.get_dimensions(),
            Self::Decrementing(s) => s.get_dimensions(),
        }
    }

    fn linear_index_to_coordinate_unchecked(&self, linear: QI) -> [QI; NUM_DIMS] {
        match &self {
            Self::Incrementing(s) => s.linear_index_to_coordinate_unchecked(linear),
            Self::Decrementing(s) => s.linear_index_to_coordinate_unchecked(linear),
        }
    }

    fn coordinate_to_linear_index_unchecked(&self, coord: [QI; NUM_DIMS]) -> QI {
        match &self {
            Self::Incrementing(s) => s.coordinate_to_linear_index_unchecked(coord),
            Self::Decrementing(s) => s.coordinate_to_linear_index_unchecked(coord),
        }
    }
}

impl<QI: QuantizedUnsignedIntegerUnwrappedTrait, const NUM_DIMS: usize> From<SpecificSpatialIndexerEnum<QI, NUM_DIMS>> for SpatialIndexer<QI, NUM_DIMS> {
    fn from(value: SpecificSpatialIndexerEnum<QI, NUM_DIMS>) -> Self {
        value.into_generic_spatial_indexer()
    }
}

//endregion


//region Serialization

/// Serialized form of every spatial indexer. Stride and axis order are rebuilt on deserialize
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(bound = "")]
struct SpatialIndexerSerial<QI: QuantizedUnsignedIntegerUnwrappedTrait, const NUM_DIMS: usize> {
    order: SpatialIndexWriterEnum,
    #[serde(with = "crate::basis::collections::spatial::array_serde")]
    dimensions: [QI; NUM_DIMS],
}

impl<QI: QuantizedUnsignedIntegerUnwrappedTrait, const NUM_DIMS: usize> SpatialIndexerSerial<QI, NUM_DIMS> {
    fn deserialize_verified<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let serial = <Self as serde::Deserialize>::deserialize(deserializer)?;
        verify_non_zero_axis(&serial.dimensions).map_err(serde::de::Error::custom)?;
        verify_axes_product_fits(&serial.dimensions).map_err(serde::de::Error::custom)?;
        Ok(serial)
    }
}

impl<QI: QuantizedUnsignedIntegerUnwrappedTrait, const NUM_DIMS: usize> serde::Serialize for SpatialIndexer<QI, NUM_DIMS> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let order = <SpatialIndexerWriterIncrementing as SpatialIndexerWriter<QI, NUM_DIMS>>::try_matching_generic_spatial_indexer_to_order(self)
            .map_err(serde::ser::Error::custom)?;
        serde::Serialize::serialize(&SpatialIndexerSerial { order, dimensions: self.dimensions }, serializer)
    }
}

impl<'de, QI: QuantizedUnsignedIntegerUnwrappedTrait, const NUM_DIMS: usize> serde::Deserialize<'de> for SpatialIndexer<QI, NUM_DIMS> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let serial = SpatialIndexerSerial::<QI, NUM_DIMS>::deserialize_verified(deserializer)?;
        Ok(serial.order.spawn_generic_index_writer(serial.dimensions))
    }
}

impl<QI: QuantizedUnsignedIntegerUnwrappedTrait, W: SpatialIndexerWriter<QI, NUM_DIMS>, const NUM_DIMS: usize> serde::Serialize for SpecificSpatialIndexer<QI, W, NUM_DIMS> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serde::Serialize::serialize(&SpatialIndexerSerial { order: W::WRITER_ENUM, dimensions: self.indexer.dimensions }, serializer)
    }
}

impl<'de, QI: QuantizedUnsignedIntegerUnwrappedTrait, W: SpatialIndexerWriter<QI, NUM_DIMS>, const NUM_DIMS: usize> serde::Deserialize<'de> for SpecificSpatialIndexer<QI, W, NUM_DIMS> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let serial = SpatialIndexerSerial::<QI, NUM_DIMS>::deserialize_verified(deserializer)?;
        W::verify_with_writer_enum(&serial.order).map_err(serde::de::Error::custom)?;
        Ok(Self::new_specific_spatial_indexer(serial.dimensions))
    }
}

impl<QI: QuantizedUnsignedIntegerUnwrappedTrait, const NUM_DIMS: usize> serde::Serialize for SpecificSpatialIndexerEnum<QI, NUM_DIMS> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serde::Serialize::serialize(&SpatialIndexerSerial { order: self.get_writer_enum(), dimensions: *self.get_dimensions() }, serializer)
    }
}

impl<'de, QI: QuantizedUnsignedIntegerUnwrappedTrait, const NUM_DIMS: usize> serde::Deserialize<'de> for SpecificSpatialIndexerEnum<QI, NUM_DIMS> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let serial = SpatialIndexerSerial::<QI, NUM_DIMS>::deserialize_verified(deserializer)?;
        Ok(match serial.order {
            SpatialIndexWriterEnum::Incrementing => Self::Incrementing(SpecificSpatialIndexer::new_specific_spatial_indexer(serial.dimensions)),
            SpatialIndexWriterEnum::Decrementing => Self::Decrementing(SpecificSpatialIndexer::new_specific_spatial_indexer(serial.dimensions)),
        })
    }
}

//endregion
