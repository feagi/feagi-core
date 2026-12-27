pub mod cortical_identifiers;
pub mod foundation;
pub mod processing;
pub mod sensor;
pub mod motor;

use crate::feagi_genome::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNG;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierParseError, FauxCorticalIdentifier};
use crate::feagi_genome::basis::cortical_area::foundation::{CTFoundationEnum, CTFoundationKind};
use crate::feagi_genome::basis::cortical_area::processing::{CTProcessingEnum, CTProcessingKind};
use crate::feagi_genome::basis::cortical_area::sensor::{CTSensorEnum, CTSensorKind};
use crate::feagi_genome::basis::cortical_area::motor::{CTMotorEnum, CTMotorKind};
use core::marker::PhantomData;
use cortical_identifiers::inner::CorticalIdentifierInner;
use cortical_identifiers::inner::CorticalIdentifierInnerEncoder;
#[cfg(feature = "alloc")]
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
#[cfg(feature = "alloc")]
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::from_storage::NeurogenesisByStorage;
#[cfg(feature = "alloc")]
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMInternalDataTag;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::{NMEnum, NMKind, NMNeurogenesisTagType};
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::model_data::NeuronModelEditableCorticalProperties;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::by_generator::NeurogenesisByGenerator;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisMethod;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::NeuronModel;
use serde::{Deserialize, Serialize};
use crate::basis::collections::spatial::writer::SpatialIndexerWriter;
use crate::basis::neurons::{CorticalAreaNeuronCount, DimensionalCorticalAreaDimensions};
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_basis::neuron_layout::{CorticalLayoutContextEnum, NeuronLayoutOf, NeuronLayoutParameters, NeuronLayoutTag};
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_layout::linear::NeuronLayoutLinear;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::{NMCorticalPropertiesTag, NMNeurogenesisGeneratorTag, NMPayloadTag};
#[cfg(feature = "alloc")]
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::{NMNeurogenesisStorageOrGeneratorTag, NMNeurogenesisStorageTag};
use crate::feagi_genome::basis::cortical_unit::CorticalUnitChannelCount;
// TODO for IDs, we should probably use a seperate enum of const for setting byte indexing

/// A cortical subtype is a higher level description of a cortical area, such as Power or
/// Interconnect. It sits under a cortical type (which may restrict it through its own trait), and
/// is implemented by an enum where each variant is a neuron model / quant that subtype supports
pub trait CorticalSubType: Sized + Copy + Into<NMKind> {
    /// Data of subtype payload tag `S`, for any subtype of the cortical type this subtype is under
    type TypeEnum<S: CSTPayloadTag>: Into<CorticalTypedEnum<S>>;

    /// Data of neuron model payload tag `P`, for any neuron model / quant this subtype supports
    type SubTypeNMEnum<P: NMPayloadTag>: Into<NMEnum<P>>;

    /// Wraps data of this subtype in the enum of its cortical type
    fn wrap<S: CSTPayloadTag>(data: S::Of<Self>) -> Self::TypeEnum<S>;

    /// Converts the data held from payload `P` to payload `Q`, whichever neuron model / quant is
    /// held. Every conversion between payloads goes through this or [`Self::map_nm_payload_ref`]
    fn map_nm_payload<P: NMPayloadTag, Q: NMPayloadTag, M: CSTNMMap<Self, P, Q>>(data: Self::SubTypeNMEnum<P>, mapper: M) -> Self::SubTypeNMEnum<Q>;

    /// [`Self::map_nm_payload`], without consuming the data
    fn map_nm_payload_ref<P: NMPayloadTag, Q: NMPayloadTag, M: CSTNMMapRef<Self, P, Q>>(
        data: &Self::SubTypeNMEnum<P>,
        mapper: M,
    ) -> Self::SubTypeNMEnum<Q>;

    /// Get the neuron layout at the cortical level (dimensions, single step, etc) as an enum
    fn get_layout_cortical_context<FIQ: FeagiIndexQuantization, P: NMNeurogenesisTagType<FIQ>>(
        data: &Self::SubTypeNMEnum<P>,
    ) -> CorticalLayoutContextEnum<FIQ>;

    /// What neuron layout is this cortical subtype restricted to?
    type NeuronLayoutTag: NeuronLayoutTag;

    /// The default neuron layout of this cortical subtype. Layout types must match
    type NeuronLayoutDefault<FIQ: FeagiIndexQuantization>: CorticalSubTypeLayoutDefault<
        FIQ,
        NeuronLayout = <Self::NeuronLayoutTag as NeuronLayoutTag>::Layout<FIQ>,
    >;

    /// What restrictions, if any, should be on the neuron layout? Layout types must match
    type NeuronLayoutGateKeeper<FIQ: FeagiIndexQuantization>: NeuronLayoutGateKeeper<
        FIQ,
        Self::NeuronLayoutDefault<FIQ>,
        NeuronLayout = <Self::NeuronLayoutTag as NeuronLayoutTag>::Layout<FIQ>,
    >;

    /// The second byte in a cortical identifier, identifies this type within a group
    const CORTICAL_IDENTIFIER_SUB_TYPE_IDENTIFIER: u8;
    
    /// What method of inner ID encoding is used for this cortical subtype
    type InnerCorticalIDEncoder: CorticalIdentifierInnerEncoder;

    /// What regions is this cortical subtype allowed within the genome?
    const ALLOWED_REGIONS: CorticalAllowedRegions;

    /// If this given cortical subtype can be added by Augmenting Genome Interface Requests
    const ALLOWED_TO_BE_ADDED_BY_AUGMENT: bool;

    fn spawn_default_generator<FIQ: FeagiIndexQuantization>(self) -> Self::SubTypeNMEnum<NMNeurogenesisGeneratorTag<FIQ>>;

    /// Wraps a specific neurogenesis generator into an enum
    fn wrap_generator<FIQ: FeagiIndexQuantization>(generator: Self::SubTypeNMEnum<NMNeurogenesisGeneratorTag<FIQ>>) -> CorticalTypedGenerator<FIQ> {
        Self::wrap::<CSTNeurogenesisTag<NMNeurogenesisGeneratorTag<FIQ>>>(generator).into()
    }

    /// Given a relevant cortical ID Inner, wraps it for this cortical subtype
    fn wrap_cortical_identifier_inner(inner: CorticalIdentifierInner<Self::InnerCorticalIDEncoder>) -> CorticalIdentifier;

    fn wrap_faux_cortical_identifier_inner(inner: CorticalIdentifierInner<Self::InnerCorticalIDEncoder>) -> FauxCorticalIdentifier;

    /// If the given cortical identifier is one of this cortical subtype
    fn owns_cortical_identifier(id: &CorticalIdentifier) -> bool;

    //region Default impls

    /// Copies any neurogenesis source of this subtype (a generator, a storage, or either) as a
    /// generator, converting it first if it is a storage
    fn copy_as_generator<FIQ: FeagiIndexQuantization, P: NMNeurogenesisTagType<FIQ>>(
        data: &Self::SubTypeNMEnum<P>,
    ) -> Self::SubTypeNMEnum<NMNeurogenesisGeneratorTag<FIQ>> {
        Self::map_nm_payload_ref::<P, NMNeurogenesisGeneratorTag<FIQ>, _>(data, NMMapCopyAsGenerator)
    }

    /// Holds any neurogenesis source of this subtype (a generator, a storage, or either) as a
    /// storage or generator
    #[cfg(feature = "alloc")]
    fn into_storage_or_generator<FIQ: FeagiIndexQuantization, P: NMNeurogenesisTagType<FIQ>>(
        data: Self::SubTypeNMEnum<P>,
    ) -> Self::SubTypeNMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
        Self::map_nm_payload::<P, NMNeurogenesisStorageOrGeneratorTag<FIQ>, _>(data, NMMapIntoStorageOrGenerator)
    }

    /// Creates the spawning request of a cortical area of this subtype, from any neurogenesis
    /// source (a generator, a storage, or either) and the parameters of its cortical identifier
    #[cfg(feature = "alloc")]
    fn new_spawning_request<FIQ: FeagiIndexQuantization, P: NMNeurogenesisTagType<FIQ>>(
        neurogenesis: Self::SubTypeNMEnum<P>,
        cortical_id_inner_parameters: <Self::InnerCorticalIDEncoder as CorticalIdentifierInnerEncoder>::ContainedData,
    ) -> CorticalTypedSpawningRequest<FIQ> {
        let request = CorticalSubTypeSpawningRequest {
            neurogenesis: Self::into_storage_or_generator::<FIQ, P>(neurogenesis),
            cortical_id_inner_parameters,
        };
        Self::wrap::<CSTSpawningRequestTag<FIQ>>(request).into()
    }

    #[cfg(feature = "alloc")]
    fn new_default_spawning_request<FIQ: FeagiIndexQuantization>(
        self,
        cortical_id_inner_parameters: <Self::InnerCorticalIDEncoder as CorticalIdentifierInnerEncoder>::ContainedData,
    ) -> CorticalTypedSpawningRequest<FIQ> {
        Self::new_spawning_request::<FIQ, NMNeurogenesisGeneratorTag<FIQ>>(self.spawn_default_generator::<FIQ>(), cortical_id_inner_parameters)
    }

    #[cfg(feature = "alloc")]
    fn new_default_spawning_request_for<FIQ: FeagiIndexQuantization, NM: CorticalSubTypeNM<Self>>(
        cortical_id_inner_parameters: <Self::InnerCorticalIDEncoder as CorticalIdentifierInnerEncoder>::ContainedData,
    ) -> CorticalTypedSpawningRequest<FIQ>
    where
        Self::NeuronLayoutDefault<FIQ>: CorticalSubTypeLayoutDefault<FIQ, NeuronLayout = NeuronLayoutOf<FIQ, NM>>,
    {
        let generator = NM::spawn_neurogenesis_generator_wrapped::<FIQ, Self::NeuronLayoutDefault<FIQ>>();
        Self::new_spawning_request::<FIQ, NMNeurogenesisGeneratorTag<FIQ>>(generator, cortical_id_inner_parameters)
    }

    /// Wrap a Cortical Identifier for this Cortical SubType, after ensuring validity
    fn wrap_cortical_identifier_from_data_and_context<RNG: CorticalIDInnerRNG>(
        data: <Self::InnerCorticalIDEncoder as CorticalIdentifierInnerEncoder>::ContainedData,
        rng: &RNG,
    ) -> Result<CorticalIdentifier, CorticalIdentifierParseError> {
        CorticalIdentifier::try_new_id_from_data_and_context::<Self, RNG>(data, rng)
    }

    /// Try to init from bytes, after ensuring validity
    fn wrap_cortical_identifier_from_bytes(bytes: [u8; 6]) -> Result<CorticalIdentifier, CorticalIdentifierParseError> {
        CorticalIdentifier::try_new_id_from_bytes::<Self>(bytes)
    }

    /// Get what neuron model / quant is being used here but using the generic NMKind enum
    fn into_neuron_model_enum_generic(self) -> NMKind {
        self.into()
    }
    //endregion
}

/// A neuron model at a quantization that cortical subtype `CST` supports. Implementing this is what
/// allows the neuron model under the subtype, and it holds the defaults the subtype sets for it
pub trait CorticalSubTypeNM<CST: CorticalSubType>: NeuronModel {
    /// Spawns the generator, effectively the default parameters for creating a cortical area
    fn spawn_neurogenesis_generator<
        FIQ: FeagiIndexQuantization,
        Def: CorticalSubTypeLayoutDefault<FIQ, NeuronLayout = NeuronLayoutOf<FIQ, Self>>,
    >() -> Self::NeurogenesisByGenerator<FIQ>;

    /// Wraps data of this neuron model in the subtype's enum
    fn wrap_for_subtype<P: NMPayloadTag>(data: P::Of<Self>) -> CST::SubTypeNMEnum<P>;

    //region Default Impls

    fn wrap_generator<FIQ: FeagiIndexQuantization>(generator: Self::NeurogenesisByGenerator<FIQ>) -> CorticalTypedGenerator<FIQ> {
        CST::wrap_generator(Self::wrap_for_subtype::<NMNeurogenesisGeneratorTag<FIQ>>(generator))
    }

    /// [`Self::spawn_neurogenesis_generator`], wrapped in the subtype's enum
    fn spawn_neurogenesis_generator_wrapped<
        FIQ: FeagiIndexQuantization,
        Def: CorticalSubTypeLayoutDefault<FIQ, NeuronLayout = NeuronLayoutOf<FIQ, Self>>,
    >() -> CST::SubTypeNMEnum<NMNeurogenesisGeneratorTag<FIQ>> {
        Self::wrap_for_subtype::<NMNeurogenesisGeneratorTag<FIQ>>(Self::spawn_neurogenesis_generator::<FIQ, Def>())
    }

    //endregion
}

//region LayoutGateKeeper

/// Defines the default neuron layout of an cortical subtype. Defining the whole layout is
/// important since some layouts (such as voxel) may have different internal orderings not seen
/// from the outside
pub trait CorticalSubTypeLayoutDefault<FIQ: FeagiIndexQuantization> {
    type NeuronLayout: NeuronLayoutParameters<FIQ>;

    fn default_neuron_layout() -> Self::NeuronLayout;
}

#[derive(Debug, Clone)]
pub struct SizedVoxelLayoutDefault<
    FIQ: FeagiIndexQuantization,
    Order: SpatialIndexerWriter<FIQ::NeuronIndexCountQuant, 4>,
    const X: usize, const Y: usize, const Z: usize, const P: usize>
(core::marker::PhantomData<(FIQ, Order)>);

impl<
    FIQ: FeagiIndexQuantization,
    Order: SpatialIndexerWriter<FIQ::NeuronIndexCountQuant, 4>,
    const X: usize, const Y: usize, const Z: usize, const P: usize
> CorticalSubTypeLayoutDefault<FIQ> for SizedVoxelLayoutDefault<FIQ, Order, X,Y, Z, P> {
    type NeuronLayout = NeuronLayoutVoxel<FIQ>;

    fn default_neuron_layout() -> Self::NeuronLayout {
        let dimensions = DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([X, Y, Z, P]);
        NeuronLayoutVoxel::new_with_writer::<Order>(dimensions)
    }
}

pub trait NeuronLayoutGateKeeper<FIQ, DefLayout>
where
    FIQ: FeagiIndexQuantization,
    DefLayout: CorticalSubTypeLayoutDefault<FIQ, NeuronLayout=Self::NeuronLayout>,
{
    type NeuronLayout: NeuronLayoutParameters<FIQ>;

    fn validate_and_export_neuron_layout(self) -> Result<Self::NeuronLayout, ()>; // TODO Err

    fn default_neuron_layout() -> Self::NeuronLayout {
        DefLayout::default_neuron_layout()
    }
}

#[derive(Debug, Clone)]
pub struct NeuronLayoutGateKeeperVoxelUnbounded<FIQ, DefLayout, Order>
where
    FIQ: FeagiIndexQuantization,
    DefLayout: CorticalSubTypeLayoutDefault<FIQ, NeuronLayout=NeuronLayoutVoxel<FIQ>>,
    Order: SpatialIndexerWriter<FIQ::NeuronIndexCountQuant, 4>,
{
    pub dimensions: DimensionalCorticalAreaDimensions<FIQ::NeuronIndexCountQuant>,
    _p: core::marker::PhantomData<(DefLayout, Order)>,
}


impl<FIQ, DefLayout, Order> NeuronLayoutGateKeeper<FIQ, DefLayout> for NeuronLayoutGateKeeperVoxelUnbounded<FIQ, DefLayout, Order>
where
    FIQ: FeagiIndexQuantization,
    DefLayout: CorticalSubTypeLayoutDefault<FIQ, NeuronLayout=NeuronLayoutVoxel<FIQ>>,
    Order: SpatialIndexerWriter<FIQ::NeuronIndexCountQuant, 4>,
{
    type NeuronLayout = NeuronLayoutVoxel<FIQ>;

    fn validate_and_export_neuron_layout(self) -> Result<Self::NeuronLayout, ()> {
        // TODO at least quant checks
        Ok(NeuronLayoutVoxel::new_with_writer::<Order>(self.dimensions))
    }
}

/// Restricts XYZP dimensions to a specific range, lower inclusive higher exclusive
#[derive(Debug, Clone)]
pub struct NeuronLayoutGateKeeperVoxelBounded<FIQ, DefLayout, Order,
    const X_MIN: usize, const Y_MIN: usize, const Z_MIN: usize, const P_MIN: usize,
    const X_MAX: usize, const Y_MAX: usize, const Z_MAX: usize, const P_MAX: usize>
where
    FIQ: FeagiIndexQuantization,
    DefLayout: CorticalSubTypeLayoutDefault<FIQ, NeuronLayout=NeuronLayoutVoxel<FIQ>>,
    Order: SpatialIndexerWriter<FIQ::NeuronIndexCountQuant, 4>,
{
    pub dimensions: DimensionalCorticalAreaDimensions<FIQ::NeuronIndexCountQuant>,
    _p: core::marker::PhantomData<(DefLayout, Order)>,
}

impl<FIQ, DefLayout, Order,
    const X_MIN: usize, const Y_MIN: usize, const Z_MIN: usize, const P_MIN: usize,
    const X_MAX: usize, const Y_MAX: usize, const Z_MAX: usize, const P_MAX: usize>
NeuronLayoutGateKeeperVoxelBounded<FIQ, DefLayout, Order, X_MIN, Y_MIN, Z_MIN, P_MIN, X_MAX, Y_MAX, Z_MAX, P_MAX>
where
    FIQ: FeagiIndexQuantization,
    DefLayout: CorticalSubTypeLayoutDefault<FIQ, NeuronLayout=NeuronLayoutVoxel<FIQ>>,
    Order: SpatialIndexerWriter<FIQ::NeuronIndexCountQuant, 4>,
{
    pub fn new(dimensions: DimensionalCorticalAreaDimensions<FIQ::NeuronIndexCountQuant>) -> Self {
        Self { dimensions, _p: core::marker::PhantomData }
    }
}

impl<FIQ, DefLayout, Order,
    const X_MIN: usize, const Y_MIN: usize, const Z_MIN: usize, const P_MIN: usize,
    const X_MAX: usize, const Y_MAX: usize, const Z_MAX: usize, const P_MAX: usize>
NeuronLayoutGateKeeper<FIQ, DefLayout>
for NeuronLayoutGateKeeperVoxelBounded<FIQ, DefLayout, Order, X_MIN, Y_MIN, Z_MIN, P_MIN, X_MAX, Y_MAX, Z_MAX, P_MAX>
where
    FIQ: FeagiIndexQuantization,
    DefLayout: CorticalSubTypeLayoutDefault<FIQ, NeuronLayout=NeuronLayoutVoxel<FIQ>>,
    Order: SpatialIndexerWriter<FIQ::NeuronIndexCountQuant, 4>,
{
    type NeuronLayout = NeuronLayoutVoxel<FIQ>;

    fn validate_and_export_neuron_layout(self) -> Result<Self::NeuronLayout, ()> {
        // TODO at least quant checks
        let mins = [X_MIN, Y_MIN, Z_MIN, P_MIN];
        let maxes = [X_MAX, Y_MAX, Z_MAX, P_MAX];
        let in_bounds = self.dimensions.as_slice().iter().zip(mins.iter().zip(maxes.iter()))
            .all(|(axis, (min, max))| (*min..*max).contains(&axis.quant_to_usize()));
        if !in_bounds {
            return Err(());
        }
        Ok(NeuronLayoutVoxel::new_with_writer::<Order>(self.dimensions))
    }
}


/// The default layout of a linear area: `NEURONS` neurons in a line
#[derive(Debug, Clone)]
pub struct SizedLinearLayoutDefault<FIQ: FeagiIndexQuantization, const NEURONS: usize>(core::marker::PhantomData<FIQ>);

impl<FIQ: FeagiIndexQuantization, const NEURONS: usize> CorticalSubTypeLayoutDefault<FIQ> for SizedLinearLayoutDefault<FIQ, NEURONS> {
    type NeuronLayout = NeuronLayoutLinear<FIQ>;

    fn default_neuron_layout() -> Self::NeuronLayout {
        NeuronLayoutLinear::new(CorticalAreaNeuronCount::quant_from_usize_unchecked(NEURONS))
    }
}

/// Lets any number of neurons through a linear layout but none at all
#[derive(Debug, Clone)]
pub struct NeuronLayoutGateKeeperLinear<FIQ, DefLayout>
where
    FIQ: FeagiIndexQuantization,
    DefLayout: CorticalSubTypeLayoutDefault<FIQ, NeuronLayout=NeuronLayoutLinear<FIQ>>,
{
    pub neuron_count: CorticalAreaNeuronCount<FIQ::NeuronIndexCountQuant>,
    _p: core::marker::PhantomData<DefLayout>,
}

impl<FIQ, DefLayout> NeuronLayoutGateKeeperLinear<FIQ, DefLayout>
where
    FIQ: FeagiIndexQuantization,
    DefLayout: CorticalSubTypeLayoutDefault<FIQ, NeuronLayout=NeuronLayoutLinear<FIQ>>,
{
    pub fn new(neuron_count: CorticalAreaNeuronCount<FIQ::NeuronIndexCountQuant>) -> Self {
        Self { neuron_count, _p: core::marker::PhantomData }
    }
}

impl<FIQ, DefLayout> NeuronLayoutGateKeeper<FIQ, DefLayout> for NeuronLayoutGateKeeperLinear<FIQ, DefLayout>
where
    FIQ: FeagiIndexQuantization,
    DefLayout: CorticalSubTypeLayoutDefault<FIQ, NeuronLayout=NeuronLayoutLinear<FIQ>>,
{
    type NeuronLayout = NeuronLayoutLinear<FIQ>;

    fn validate_and_export_neuron_layout(self) -> Result<Self::NeuronLayout, ()> {
        if self.neuron_count.is_zero() {
            return Err(());
        }
        Ok(NeuronLayoutLinear::new(self.neuron_count))
    }
}

// TODO fix the public access causing risks
#[derive(Debug, Clone)]
pub struct NeuronLayoutGateKeeperVoxelChannels<FIQ, DefLayout, Order,
    const X_MIN: usize, const Y_MIN: usize, const Z_MIN: usize, const P_MIN: usize,
    const X_MAX: usize, const Y_MAX: usize, const Z_MAX: usize, const P_MAX: usize>
where
    FIQ: FeagiIndexQuantization,
    DefLayout: CorticalSubTypeLayoutDefault<FIQ, NeuronLayout=NeuronLayoutVoxel<FIQ>>,
    Order: SpatialIndexerWriter<FIQ::NeuronIndexCountQuant, 4>,
{
    pub dimensions: DimensionalCorticalAreaDimensions<FIQ::NeuronIndexCountQuant>,
    pub number_of_channels: CorticalUnitChannelCount,
    _p: core::marker::PhantomData<(DefLayout, Order)>,
}

impl<FIQ, DefLayout, Order,
    const X_MIN: usize, const Y_MIN: usize, const Z_MIN: usize, const P_MIN: usize,
    const X_MAX: usize, const Y_MAX: usize, const Z_MAX: usize, const P_MAX: usize>
NeuronLayoutGateKeeperVoxelChannels<FIQ, DefLayout, Order, X_MIN, Y_MIN, Z_MIN, P_MIN, X_MAX, Y_MAX, Z_MAX, P_MAX>
where
    FIQ: FeagiIndexQuantization,
    DefLayout: CorticalSubTypeLayoutDefault<FIQ, NeuronLayout=NeuronLayoutVoxel<FIQ>>,
    Order: SpatialIndexerWriter<FIQ::NeuronIndexCountQuant, 4>,
{
    pub fn new(channel_dimensions: DimensionalCorticalAreaDimensions<FIQ::NeuronIndexCountQuant>, number_of_channels: CorticalUnitChannelCount) -> Self {
        let a = FIQ::NeuronIndexCountQuant::quant_from_usize_unchecked(number_of_channels as usize);
        let a = a.into();
        let mut dims = channel_dimensions.unwrap_to_array();
        dims[0] *= a;
        let dimensions = DimensionalCorticalAreaDimensions::new(dims).unwrap(); // TODO
        
        
        Self { dimensions, number_of_channels, _p: core::marker::PhantomData }
    }
}



//endregion

//region Tagging Traits

/// A tag selecting a kind of data held per cortical subtype, such as its spawning request. A tag
/// holds no data itself: [`CorticalTypedEnum`] and the enum of each cortical type hold the data it
/// selects
pub trait CSTPayloadTag {
    /// The data held for cortical subtype `CST`
    type Of<CST: CorticalSubType>;
}

/// An operation reading the data of subtype payload, whichever subtype is held
pub trait CSTRead<P: CSTPayloadTag> {
    type Out;
    fn visit<CST: CorticalSubType>(self, data: &P::Of<CST>) -> Self::Out;
}

/// An operation consuming the data of subtype payload `S`, whichever subtype is held
pub trait CSTConsume<P: CSTPayloadTag> {
    type Out;
    fn consume<CST: CorticalSubType>(self, data: P::Of<CST>) -> Self::Out;
}

/// A conversion of the data of subtype payload `S` to payload `T`, whichever subtype is held
pub trait CSTMap<S: CSTPayloadTag, T: CSTPayloadTag> {
    fn map<CST: CorticalSubType>(self, data: S::Of<CST>) -> T::Of<CST>;
}

/// [`CSTMap`], without consuming the data
pub trait CSTMapRef<S: CSTPayloadTag, T: CSTPayloadTag> {
    fn map_ref<CST: CorticalSubType>(self, data: &S::Of<CST>) -> T::Of<CST>;
}

/// A conversion of the data of neuron model payload `P` to payload `Q`, for any neuron model
/// cortical subtype `CST` supports. Used with [`CorticalSubType::map_nm_payload`]
pub trait CSTNMMap<CST: CorticalSubType, P: NMPayloadTag, Q: NMPayloadTag> {
    fn map<NM: CorticalSubTypeNM<CST>>(self, data: P::Of<NM>) -> Q::Of<NM>;
}

/// [`CSTNMMap`], without consuming the data. Used with [`CorticalSubType::map_nm_payload_ref`]
pub trait CSTNMMapRef<CST: CorticalSubType, P: NMPayloadTag, Q: NMPayloadTag> {
    fn map_ref<NM: CorticalSubTypeNM<CST>>(self, data: &P::Of<NM>) -> Q::Of<NM>;
}

//endregion

//region Data Enums

/// A nested enum representing the type and the subtype of a cortical area
#[repr(C, u8)]
#[derive(Copy, Clone, Debug)]
pub enum CorticalTypedKind {
    Foundation(CTFoundationKind) = 0,
    Processing(CTProcessingKind) = 1,
    Sensor(CTSensorKind) = 2,
    Motor(CTMotorKind) = 3,
}

/// Data of subtype payload tag `S`, for any cortical type, with a nested enum specifying the subtype
#[derive(Serialize, Deserialize)]
#[serde(bound(
    serialize = "CTFoundationEnum<S>: Serialize, CTProcessingEnum<S>: Serialize, CTSensorEnum<S>: Serialize, CTMotorEnum<S>: Serialize",
    deserialize = "CTFoundationEnum<S>: Deserialize<'de>, CTProcessingEnum<S>: Deserialize<'de>, CTSensorEnum<S>: Deserialize<'de>, CTMotorEnum<S>: Deserialize<'de>"
))]
pub enum CorticalTypedEnum<S: CSTPayloadTag> {
    Foundation(CTFoundationEnum<S>),
    Processing(CTProcessingEnum<S>),
    Sensor(CTSensorEnum<S>),
    Motor(CTMotorEnum<S>),
}

//region Cortical Type Enum Internal impls

impl<S: CSTPayloadTag> CorticalTypedEnum<S> {
    /// Which kinds of brain region the subtype held is allowed in
    pub fn get_allowed_regions(&self) -> CorticalAllowedRegions {
        self.read(CSTReadAllowedRegions)
    }

    /// Runs `read` against the data held, whichever subtype it is of
    pub fn read<V: CSTRead<S>>(&self, readee: V) -> V::Out {
        match self {
            Self::Foundation(inner) => inner.read(readee),
            Self::Processing(inner) => inner.read(readee),
            Self::Sensor(inner) => inner.read(readee),
            Self::Motor(inner) => inner.read(readee),
        }
    }

    /// Runs `consumer` against the data held, whichever subtype it is of
    pub fn consume<V: CSTConsume<S>>(self, consumer: V) -> V::Out {
        match self {
            Self::Foundation(inner) => inner.consume(consumer),
            Self::Processing(inner) => inner.consume(consumer),
            Self::Sensor(inner) => inner.consume(consumer),
            Self::Motor(inner) => inner.consume(consumer),
        }
    }

    /// Converts the data held to payload `T`, whichever subtype it is of
    pub fn map<T: CSTPayloadTag, M: CSTMap<S, T>>(self, mapper: M) -> CorticalTypedEnum<T> {
        match self {
            Self::Foundation(inner) => CorticalTypedEnum::Foundation(inner.map::<T, M>(mapper)),
            Self::Processing(inner) => CorticalTypedEnum::Processing(inner.map::<T, M>(mapper)),
            Self::Sensor(inner) => CorticalTypedEnum::Sensor(inner.map::<T, M>(mapper)),
            Self::Motor(inner) => CorticalTypedEnum::Motor(inner.map::<T, M>(mapper)),
        }
    }

    /// [`Self::map`], without consuming the data
    pub fn map_ref<T: CSTPayloadTag, M: CSTMapRef<S, T>>(&self, mapper: M) -> CorticalTypedEnum<T> {
        match self {
            Self::Foundation(inner) => CorticalTypedEnum::Foundation(inner.map_ref::<T, M>(mapper)),
            Self::Processing(inner) => CorticalTypedEnum::Processing(inner.map_ref::<T, M>(mapper)),
            Self::Sensor(inner) => CorticalTypedEnum::Sensor(inner.map_ref::<T, M>(mapper)),
            Self::Motor(inner) => CorticalTypedEnum::Motor(inner.map_ref::<T, M>(mapper)),
        }
    }
}

/// Reads where the subtype held is allowed, whatever data is held for it
struct CSTReadAllowedRegions;

impl<S: CSTPayloadTag> CSTRead<S> for CSTReadAllowedRegions {
    type Out = CorticalAllowedRegions;

    fn visit<CST: CorticalSubType>(self, _data: &S::Of<CST>) -> CorticalAllowedRegions {
        CST::ALLOWED_REGIONS
    }
}

impl<S: CSTPayloadTag> Clone for CorticalTypedEnum<S>
where
    CTFoundationEnum<S>: Clone,
    CTProcessingEnum<S>: Clone,
    CTSensorEnum<S>: Clone,
    CTMotorEnum<S>: Clone,
{
    fn clone(&self) -> Self {
        match self {
            Self::Foundation(inner) => Self::Foundation(inner.clone()),
            Self::Processing(inner) => Self::Processing(inner.clone()),
            Self::Sensor(inner) => Self::Sensor(inner.clone()),
            Self::Motor(inner) => Self::Motor(inner.clone()),
        }
    }
}

impl<S: CSTPayloadTag> core::fmt::Debug for CorticalTypedEnum<S>
where
    CTFoundationEnum<S>: core::fmt::Debug,
    CTProcessingEnum<S>: core::fmt::Debug,
    CTSensorEnum<S>: core::fmt::Debug,
    CTMotorEnum<S>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Foundation(inner) => f.debug_tuple("Foundation").field(inner).finish(),
            Self::Processing(inner) => f.debug_tuple("Processing").field(inner).finish(),
            Self::Sensor(inner) => f.debug_tuple("Sensor").field(inner).finish(),
            Self::Motor(inner) => f.debug_tuple("Motor").field(inner).finish(),
        }
    }
}

impl<P: NMPayloadTag> From<CorticalTypedEnum<CSTNeurogenesisTag<P>>> for NMEnum<P> {
    fn from(value: CorticalTypedEnum<CSTNeurogenesisTag<P>>) -> Self {
        value.consume(CSTConsumeIntoNMEnum)
    }
}

//endregion

/// CT Enum of spawning request, which includes the neurogenesis and cortical id parameters needed
/// to init a cortical area of a specific cortical subtype and neuron model. Created with
/// [`CorticalSubType::new_spawning_request`]
#[cfg(feature = "alloc")]
pub type CorticalTypedSpawningRequest<FIQ> = CorticalTypedEnum<CSTSpawningRequestTag<FIQ>>;

//region Cortical Typed Spawning Internals

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> CorticalTypedSpawningRequest<FIQ> {
    /// Create a valid cortical identifier using the internal parameters. Does not check for collisions
    pub fn roll_valid_cortical_identifier<RNG: CorticalIDInnerRNG>(&self, rng: &RNG) -> Result<CorticalIdentifier, CorticalIdentifierParseError> {
        self.read(CSTVReadRollCorticalIdentifier(rng))
    }

    /// Copy out the neurogenesis method as a generator, converting it if needed
    pub fn copy_neurogenesis_as_generator(&self) -> CorticalTypedGenerator<FIQ> {
        self.map_ref(CSTMapCopyAsGenerator)
    }

    /// Export whatever form of neurogenesis was in this request without conversion
    pub fn export_internal_neurogenesis(self) -> CorticalTypedStorageOrGenerator<FIQ> {
        self.map(CSTMapExportNeurogenesis)
    }
}

/// Tag selecting the spawning request of a cortical subtype
#[doc(hidden)]
#[cfg(feature = "alloc")]
pub struct CSTSpawningRequestTag<FIQ>(PhantomData<FIQ>);

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> CSTPayloadTag for CSTSpawningRequestTag<FIQ> {
    type Of<CST: CorticalSubType> = CorticalSubTypeSpawningRequest<FIQ, CST>;
}

/// The spawning request of a single cortical subtype, as held by [`CorticalTypedSpawningRequest`].
/// Public only as the data of its tag: it is created with [`CorticalSubType::new_spawning_request`]
/// and used through the methods of [`CorticalTypedSpawningRequest`]
#[doc(hidden)]
#[cfg(feature = "alloc")]
#[derive(Serialize, Deserialize)]
#[serde(bound(
    serialize = "CST::SubTypeNMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>: Serialize",
    deserialize = "CST::SubTypeNMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>: Deserialize<'de>"
))]
pub struct CorticalSubTypeSpawningRequest<FIQ, CST>
where
    FIQ: FeagiIndexQuantization,
    CST: CorticalSubType,
{
    neurogenesis: CST::SubTypeNMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>,
    cortical_id_inner_parameters: <CST::InnerCorticalIDEncoder as CorticalIdentifierInnerEncoder>::ContainedData,
}

#[cfg(feature = "alloc")]
impl<FIQ, CST> CorticalSubTypeSpawningRequest<FIQ, CST>
where
    FIQ: FeagiIndexQuantization,
    CST: CorticalSubType,
{
    /// Create a valid cortical identifier using the internal parameters. Does not check for collisions
    fn roll_valid_cortical_identifier<RNG: CorticalIDInnerRNG>(&self, rng: &RNG) -> Result<CorticalIdentifier, CorticalIdentifierParseError> {
        CST::wrap_cortical_identifier_from_data_and_context(self.cortical_id_inner_parameters.clone(), rng)
    }

    /// Copy out the neurogenesis method as a generator, converting it if needed
    fn copy_neurogenesis_as_generator(&self) -> CST::SubTypeNMEnum<NMNeurogenesisGeneratorTag<FIQ>> {
        CST::copy_as_generator::<FIQ, NMNeurogenesisStorageOrGeneratorTag<FIQ>>(&self.neurogenesis)
    }
}

#[cfg(feature = "alloc")]
impl<FIQ, CST> Clone for CorticalSubTypeSpawningRequest<FIQ, CST>
where
    FIQ: FeagiIndexQuantization,
    CST: CorticalSubType,
    CST::SubTypeNMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>: Clone,
{
    fn clone(&self) -> Self {
        Self {
            neurogenesis: self.neurogenesis.clone(),
            cortical_id_inner_parameters: self.cortical_id_inner_parameters.clone(),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ, CST> core::fmt::Debug for CorticalSubTypeSpawningRequest<FIQ, CST>
where
    FIQ: FeagiIndexQuantization,
    CST: CorticalSubType,
    CST::SubTypeNMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CorticalSubTypeSpawningRequest")
            .field("neurogenesis", &self.neurogenesis)
            .field("cortical_id_inner_parameters", &self.cortical_id_inner_parameters)
            .finish()
    }
}

//region Roll Cortical Identifier

/// Rolls a valid cortical identifier for the spawning request of any subtype
#[cfg(feature = "alloc")]
struct CSTVReadRollCorticalIdentifier<'a, RNG>(&'a RNG);

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization, RNG: CorticalIDInnerRNG> CSTRead<CSTSpawningRequestTag<FIQ>> for CSTVReadRollCorticalIdentifier<'_, RNG> {
    type Out = Result<CorticalIdentifier, CorticalIdentifierParseError>;

    fn visit<CST: CorticalSubType>(self, data: &CorticalSubTypeSpawningRequest<FIQ, CST>) -> Self::Out {
        data.roll_valid_cortical_identifier(self.0)
    }
}

//endregion

//region Export Neurogenesis

/// Exports the neurogenesis of the spawning request of any subtype, as it was held
#[cfg(feature = "alloc")]
struct CSTMapExportNeurogenesis;

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> CSTMap<CSTSpawningRequestTag<FIQ>, CSTNeurogenesisTag<NMNeurogenesisStorageOrGeneratorTag<FIQ>>>
    for CSTMapExportNeurogenesis
{
    fn map<CST: CorticalSubType>(
        self,
        data: CorticalSubTypeSpawningRequest<FIQ, CST>,
    ) -> CST::SubTypeNMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
        data.neurogenesis
    }
}

//endregion

//endregion

/// The generator of a cortical area, of any cortical type
pub type CorticalTypedGenerator<FIQ> = CorticalTypedEnum<CSTNeurogenesisTag<NMNeurogenesisGeneratorTag<FIQ>>>;

/// The stored neuron data of a cortical area, of any cortical type
#[cfg(feature = "alloc")]
pub type CorticalTypedStorage<FIQ> = CorticalTypedEnum<CSTNeurogenesisTag<NMNeurogenesisStorageTag<FIQ>>>;

/// The stored neuron data or the generator of a cortical area, of any cortical type
#[cfg(feature = "alloc")]
pub type CorticalTypedStorageOrGenerator<FIQ> = CorticalTypedEnum<CSTNeurogenesisTag<NMNeurogenesisStorageOrGeneratorTag<FIQ>>>;

//region Neurogenesis Internals

impl<P: NMPayloadTag> CorticalTypedEnum<CSTNeurogenesisTag<P>> {
    /// Copy out the neurogenesis as a generator, converting it if needed. For any neurogenesis
    /// source: a generator, a storage, or either
    pub fn copy_neurogenesis_as_generator<FIQ: FeagiIndexQuantization>(&self) -> CorticalTypedGenerator<FIQ>
    where
        P: NMNeurogenesisTagType<FIQ>,
    {
        self.map_ref(CSTMapCopyAsGenerator)
    }

    /// Holds the neurogenesis as a storage or generator, without converting it. For any
    /// neurogenesis source: a generator, a storage, or either
    #[cfg(feature = "alloc")]
    pub fn into_storage_or_generator<FIQ: FeagiIndexQuantization>(self) -> CorticalTypedStorageOrGenerator<FIQ>
    where
        P: NMNeurogenesisTagType<FIQ>,
    {
        self.map(CSTMapIntoStorageOrGenerator)
    }

    pub fn get_layout_cortical_context<FIQ: FeagiIndexQuantization>(&self) -> CorticalLayoutContextEnum<FIQ>
    where
        P: NMNeurogenesisTagType<FIQ>,
    {
        self.read(CSTReadLayoutCorticalContext(PhantomData))
    }

    /// If the given cortical identifier is of the same cortical type and subtype as this neurogenesis
    pub fn matches_cortical_identifier(&self, id: &CorticalIdentifier) -> bool {
        self.read(CSTReadOwnsCorticalIdentifier(id))
    }

    // TODO Get / Set Properties
}

/// Aids in converting the CST level tag into the NM level one
#[doc(hidden)]
pub struct CSTNeurogenesisTag<P>(PhantomData<P>);

impl<P: NMPayloadTag> CSTPayloadTag for CSTNeurogenesisTag<P> {
    type Of<CST: CorticalSubType> = CST::SubTypeNMEnum<P>;
}

/// Copies any neurogenesis source as a generator. Storage gives the generator it was made from
struct NMMapCopyAsGenerator;

impl<CST: CorticalSubType, FIQ: FeagiIndexQuantization, P: NMNeurogenesisTagType<FIQ>> CSTNMMapRef<CST, P, NMNeurogenesisGeneratorTag<FIQ>>
    for NMMapCopyAsGenerator
{
    fn map_ref<NM: CorticalSubTypeNM<CST>>(self, data: &P::Of<NM>) -> NM::NeurogenesisByGenerator<FIQ> {
        <P as NMNeurogenesisTagType<FIQ>>::copy_as_generator::<NM>(data)
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> CorticalTypedEnum<CSTNeurogenesisTag<NMNeurogenesisStorageOrGeneratorTag<FIQ>>> {
    /// False if this holds stored neuron data that does not have one value per neuron of its layout
    pub(in crate::feagi_genome) fn stored_neurons_match_layout(&self) -> bool {
        let mut matches = true;
        let _: CorticalTypedEnum<CSTNeurogenesisTag<NMNothingTag>> = self.map_ref(CSTMapCheckStored::<FIQ>(&mut matches, PhantomData));
        matches
    }
}

/// Reads if the neuron model learns, as the model says
#[cfg(feature = "alloc")]
struct CSTReadIsTrainable;

#[cfg(feature = "alloc")]
impl<P: NMPayloadTag> CSTRead<CSTNeurogenesisTag<P>> for CSTReadIsTrainable {
    type Out = bool;

    fn visit<CST: CorticalSubType>(self, data: &CST::SubTypeNMEnum<P>) -> bool {
        let mut is_trainable = false;
        CST::map_nm_payload_ref::<P, NMNothingTag, _>(data, NMReadIsTrainable(&mut is_trainable));
        is_trainable
    }
}

#[cfg(feature = "alloc")]
struct NMReadIsTrainable<'a>(&'a mut bool);

#[cfg(feature = "alloc")]
impl<CST: CorticalSubType, P: NMPayloadTag> CSTNMMapRef<CST, P, NMNothingTag> for NMReadIsTrainable<'_> {
    fn map_ref<NM: CorticalSubTypeNM<CST>>(self, _data: &P::Of<NM>) {
        *self.0 = NM::IS_TRAINABLE;
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> CorticalTypedEnum<CSTNeurogenesisTag<NMNeurogenesisGeneratorTag<FIQ>>> {
    /// If the neurons of this hold something learned
    pub(in crate::feagi_genome) fn is_trainable(&self) -> bool {
        self.read(CSTReadIsTrainable)
    }

    /// The bytes of what its area and neurons hold beyond this
    pub(in crate::feagi_genome) fn internal_data_bytes(&self) -> usize {
        self.read(CSTReadInternalDataBytes)
    }

    /// This holding `data` instead of its start data. None if the data is of another neuron model, or not one value per neuron
    pub(in crate::feagi_genome) fn with_internal_data(
        &self,
        data: NMEnum<NMInternalDataTag>,
    ) -> Option<CorticalTypedEnum<CSTNeurogenesisTag<NMNeurogenesisStorageOrGeneratorTag<FIQ>>>> {
        let mut joined = true;
        let neurogenesis = self.map_ref(CSTMapJoinInternalData(data, &mut joined));
        joined.then_some(neurogenesis)
    }
}

#[cfg(feature = "alloc")]
struct CSTReadInternalDataBytes;

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> CSTRead<CSTNeurogenesisTag<NMNeurogenesisGeneratorTag<FIQ>>> for CSTReadInternalDataBytes {
    type Out = usize;

    fn visit<CST: CorticalSubType>(self, data: &CST::SubTypeNMEnum<NMNeurogenesisGeneratorTag<FIQ>>) -> usize {
        let mut bytes = 0;
        CST::map_nm_payload_ref::<NMNeurogenesisGeneratorTag<FIQ>, NMNothingTag, _>(data, NMReadInternalDataBytes(&mut bytes));
        bytes
    }
}

#[cfg(feature = "alloc")]
struct NMReadInternalDataBytes<'a>(&'a mut usize);

#[cfg(feature = "alloc")]
impl<CST: CorticalSubType, FIQ: FeagiIndexQuantization> CSTNMMapRef<CST, NMNeurogenesisGeneratorTag<FIQ>, NMNothingTag>
    for NMReadInternalDataBytes<'_>
{
    fn map_ref<NM: CorticalSubTypeNM<CST>>(self, data: &NM::NeurogenesisByGenerator<FIQ>) {
        let neurons = data.get_neuron_layout().get_number_neurons_to_allocate_for().quant_to_usize();
        *self.0 = neurons
            .saturating_mul(core::mem::size_of::<NM::NeuronDataInternal>())
            .saturating_add(core::mem::size_of::<NM::CorticalDataInternal>());
    }
}

#[cfg(feature = "alloc")]
struct CSTMapJoinInternalData<'a>(NMEnum<NMInternalDataTag>, &'a mut bool);

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization>
    CSTMapRef<CSTNeurogenesisTag<NMNeurogenesisGeneratorTag<FIQ>>, CSTNeurogenesisTag<NMNeurogenesisStorageOrGeneratorTag<FIQ>>>
    for CSTMapJoinInternalData<'_>
{
    fn map_ref<CST: CorticalSubType>(
        self,
        data: &CST::SubTypeNMEnum<NMNeurogenesisGeneratorTag<FIQ>>,
    ) -> CST::SubTypeNMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
        CST::map_nm_payload_ref::<NMNeurogenesisGeneratorTag<FIQ>, NMNeurogenesisStorageOrGeneratorTag<FIQ>, _>(data, self)
    }
}

#[cfg(feature = "alloc")]
impl<CST: CorticalSubType, FIQ: FeagiIndexQuantization>
    CSTNMMapRef<CST, NMNeurogenesisGeneratorTag<FIQ>, NMNeurogenesisStorageOrGeneratorTag<FIQ>> for CSTMapJoinInternalData<'_>
{
    fn map_ref<NM: CorticalSubTypeNM<CST>>(self, data: &NM::NeurogenesisByGenerator<FIQ>) -> NeurogenesisStorageOrGenerator<FIQ, NM> {
        let neurons = data.get_neuron_layout().get_number_neurons_to_allocate_for().quant_to_usize();
        let storage = NM::QuantEnum::<NMInternalDataTag>::try_from(self.0)
            .ok()
            .and_then(|read| NM::try_unwrap::<NMInternalDataTag>(read).ok())
            // Counted here too, as a storage takes one item without bytes for all neurons
            .filter(|read| read.neurons.len() == neurons)
            .and_then(|read| NeurogenesisByStorage::from_generator(data, read.cortical, read.neurons).ok());
        match storage {
            Some(storage) => NeurogenesisStorageOrGenerator::Storage(storage),
            None => {
                *self.1 = false;
                NeurogenesisStorageOrGenerator::Generator(data.clone())
            }
        }
    }
}

/// Selects no data, for a walk over neurogenesis that only reads
#[cfg(feature = "alloc")]
struct NMNothingTag;

#[cfg(feature = "alloc")]
impl NMPayloadTag for NMNothingTag {
    type Of<NM: NeuronModel> = ();
}

#[cfg(feature = "alloc")]
struct CSTMapCheckStored<'a, FIQ>(&'a mut bool, PhantomData<FIQ>);

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization>
    CSTMapRef<CSTNeurogenesisTag<NMNeurogenesisStorageOrGeneratorTag<FIQ>>, CSTNeurogenesisTag<NMNothingTag>> for CSTMapCheckStored<'_, FIQ>
{
    fn map_ref<CST: CorticalSubType>(
        self,
        data: &CST::SubTypeNMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>,
    ) -> CST::SubTypeNMEnum<NMNothingTag> {
        CST::map_nm_payload_ref::<NMNeurogenesisStorageOrGeneratorTag<FIQ>, NMNothingTag, _>(data, NMMapCheckStored::<FIQ>(self.0, PhantomData))
    }
}

#[cfg(feature = "alloc")]
struct NMMapCheckStored<'a, FIQ>(&'a mut bool, PhantomData<FIQ>);

#[cfg(feature = "alloc")]
impl<CST: CorticalSubType, FIQ: FeagiIndexQuantization> CSTNMMapRef<CST, NMNeurogenesisStorageOrGeneratorTag<FIQ>, NMNothingTag>
    for NMMapCheckStored<'_, FIQ>
{
    fn map_ref<NM: CorticalSubTypeNM<CST>>(self, data: &NeurogenesisStorageOrGenerator<FIQ, NM>) {
        if let NeurogenesisStorageOrGenerator::Storage(storage) = data {
            *self.0 &= storage.check_against_layout(storage.get_neuron_layout()).is_ok();
        }
    }
}

/// Holds any neurogenesis source as a storage or generator
#[cfg(feature = "alloc")]
struct NMMapIntoStorageOrGenerator;

#[cfg(feature = "alloc")]
impl<CST: CorticalSubType, FIQ: FeagiIndexQuantization, P: NMNeurogenesisTagType<FIQ>> CSTNMMap<CST, P, NMNeurogenesisStorageOrGeneratorTag<FIQ>>
    for NMMapIntoStorageOrGenerator
{
    fn map<NM: CorticalSubTypeNM<CST>>(self, data: P::Of<NM>) -> NeurogenesisStorageOrGenerator<FIQ, NM> {
        <P as NMNeurogenesisTagType<FIQ>>::neurogenesis_to_storage_or_generator::<NM>(data)
    }
}

/// Holds the neurogenesis of any subtype as a storage or generator
#[cfg(feature = "alloc")]
struct CSTMapIntoStorageOrGenerator;

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization, P: NMNeurogenesisTagType<FIQ>>
    CSTMap<CSTNeurogenesisTag<P>, CSTNeurogenesisTag<NMNeurogenesisStorageOrGeneratorTag<FIQ>>> for CSTMapIntoStorageOrGenerator
{
    fn map<CST: CorticalSubType>(self, data: CST::SubTypeNMEnum<P>) -> CST::SubTypeNMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
        CST::into_storage_or_generator::<FIQ, P>(data)
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> CorticalTypedGenerator<FIQ> {
    /// Copies everything that can be edited at the cortical level
    pub fn copy_editable_cortical_properties(&self) -> NMEnum<NMCorticalPropertiesTag> {
        self.map_ref(CSTMapCopyCorticalProperties(PhantomData::<FIQ>)).into()
    }

    /// A copy with everything that can be edited at the cortical level replaced. None if the
    /// properties are of another neuron model or quantization
    pub fn with_editable_cortical_properties(&self, properties: NMEnum<NMCorticalPropertiesTag>) -> Option<Self> {
        if self.copy_editable_cortical_properties().kind() != properties.kind() {
            return None;
        }
        Some(self.map_ref(CSTMapSetCorticalProperties(properties)))
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> CorticalTypedStorageOrGenerator<FIQ> {
    /// As for a generator, keeping stored neurons as they are
    pub fn with_editable_cortical_properties(&self, properties: NMEnum<NMCorticalPropertiesTag>) -> Option<Self> {
        if self.copy_neurogenesis_as_generator::<FIQ>().copy_editable_cortical_properties().kind() != properties.kind() {
            return None;
        }
        Some(self.map_ref(CSTMapSetCorticalProperties(properties)))
    }
}

/// Copies the editable cortical properties of the generator of any subtype and neuron model
struct CSTMapCopyCorticalProperties<FIQ>(PhantomData<FIQ>);

impl<FIQ: FeagiIndexQuantization> CSTMapRef<CSTNeurogenesisTag<NMNeurogenesisGeneratorTag<FIQ>>, CSTNeurogenesisTag<NMCorticalPropertiesTag>>
    for CSTMapCopyCorticalProperties<FIQ>
{
    fn map_ref<CST: CorticalSubType>(self, data: &CST::SubTypeNMEnum<NMNeurogenesisGeneratorTag<FIQ>>) -> CST::SubTypeNMEnum<NMCorticalPropertiesTag> {
        CST::map_nm_payload_ref::<NMNeurogenesisGeneratorTag<FIQ>, NMCorticalPropertiesTag, _>(data, self)
    }
}

impl<CST: CorticalSubType, FIQ: FeagiIndexQuantization> CSTNMMapRef<CST, NMNeurogenesisGeneratorTag<FIQ>, NMCorticalPropertiesTag>
    for CSTMapCopyCorticalProperties<FIQ>
{
    fn map_ref<NM: CorticalSubTypeNM<CST>>(self, data: &NM::NeurogenesisByGenerator<FIQ>) -> NeuronModelEditableCorticalProperties<NM> {
        data.copy_editable_cortical_properties()
    }
}

/// Copies the neurogenesis of any subtype and neuron model, with the properties held
struct CSTMapSetCorticalProperties(NMEnum<NMCorticalPropertiesTag>);

impl<FIQ: FeagiIndexQuantization> CSTMapRef<CSTNeurogenesisTag<NMNeurogenesisGeneratorTag<FIQ>>, CSTNeurogenesisTag<NMNeurogenesisGeneratorTag<FIQ>>>
    for CSTMapSetCorticalProperties
{
    fn map_ref<CST: CorticalSubType>(
        self,
        data: &CST::SubTypeNMEnum<NMNeurogenesisGeneratorTag<FIQ>>,
    ) -> CST::SubTypeNMEnum<NMNeurogenesisGeneratorTag<FIQ>> {
        CST::map_nm_payload_ref::<NMNeurogenesisGeneratorTag<FIQ>, NMNeurogenesisGeneratorTag<FIQ>, _>(data, self)
    }
}

impl<CST: CorticalSubType, FIQ: FeagiIndexQuantization> CSTNMMapRef<CST, NMNeurogenesisGeneratorTag<FIQ>, NMNeurogenesisGeneratorTag<FIQ>>
    for CSTMapSetCorticalProperties
{
    fn map_ref<NM: CorticalSubTypeNM<CST>>(self, data: &NM::NeurogenesisByGenerator<FIQ>) -> NM::NeurogenesisByGenerator<FIQ> {
        let mut generator = data.clone();
        let properties = NM::QuantEnum::<NMCorticalPropertiesTag>::try_from(self.0)
            .ok()
            .and_then(|properties| NM::try_unwrap::<NMCorticalPropertiesTag>(properties).ok())
            .expect("The neuron model was already checked to match");
        generator.set_editable_cortical_properties(properties);
        generator
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization>
    CSTMapRef<CSTNeurogenesisTag<NMNeurogenesisStorageOrGeneratorTag<FIQ>>, CSTNeurogenesisTag<NMNeurogenesisStorageOrGeneratorTag<FIQ>>>
    for CSTMapSetCorticalProperties
{
    fn map_ref<CST: CorticalSubType>(
        self,
        data: &CST::SubTypeNMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>,
    ) -> CST::SubTypeNMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
        CST::map_nm_payload_ref::<NMNeurogenesisStorageOrGeneratorTag<FIQ>, NMNeurogenesisStorageOrGeneratorTag<FIQ>, _>(data, self)
    }
}

#[cfg(feature = "alloc")]
impl<CST: CorticalSubType, FIQ: FeagiIndexQuantization>
    CSTNMMapRef<CST, NMNeurogenesisStorageOrGeneratorTag<FIQ>, NMNeurogenesisStorageOrGeneratorTag<FIQ>> for CSTMapSetCorticalProperties
{
    fn map_ref<NM: CorticalSubTypeNM<CST>>(self, data: &NeurogenesisStorageOrGenerator<FIQ, NM>) -> NeurogenesisStorageOrGenerator<FIQ, NM> {
        let mut neurogenesis = data.clone();
        let properties = NM::QuantEnum::<NMCorticalPropertiesTag>::try_from(self.0)
            .ok()
            .and_then(|properties| NM::try_unwrap::<NMCorticalPropertiesTag>(properties).ok())
            .expect("The neuron model was already checked to match");
        match &mut neurogenesis {
            NeurogenesisStorageOrGenerator::Storage(storage) => storage.set_editable_cortical_properties(properties),
            NeurogenesisStorageOrGenerator::Generator(generator) => generator.set_editable_cortical_properties(properties),
        }
        neurogenesis
    }
}

/// Unwraps neurogenesis data of any subtype to the enum of every neuron model
struct CSTConsumeIntoNMEnum;

impl<P: NMPayloadTag> CSTConsume<CSTNeurogenesisTag<P>> for CSTConsumeIntoNMEnum {
    type Out = NMEnum<P>;

    fn consume<CST: CorticalSubType>(self, data: CST::SubTypeNMEnum<P>) -> NMEnum<P> {
        data.into()
    }
}

/// Checks if a cortical identifier is of the subtype of the neurogenesis held
struct CSTReadOwnsCorticalIdentifier<'a>(&'a CorticalIdentifier);

impl<P: NMPayloadTag> CSTRead<CSTNeurogenesisTag<P>> for CSTReadOwnsCorticalIdentifier<'_> {
    type Out = bool;

    fn visit<CST: CorticalSubType>(self, _data: &CST::SubTypeNMEnum<P>) -> bool {
        CST::owns_cortical_identifier(self.0)
    }
}

struct CSTReadLayoutCorticalContext<FIQ>(PhantomData<FIQ>);

impl<FIQ: FeagiIndexQuantization, P: NMNeurogenesisTagType<FIQ>> CSTRead<CSTNeurogenesisTag<P>> for CSTReadLayoutCorticalContext<FIQ> {
    type Out = CorticalLayoutContextEnum<FIQ>;

    fn visit<CST: CorticalSubType>(self, data: &CST::SubTypeNMEnum<P>) -> Self::Out {
        CST::get_layout_cortical_context::<FIQ, P>(data)
    }
}

/// Copies the neurogenesis held as a generator, converting it if needed. From any neurogenesis
/// source, or from the neurogenesis of a spawning request
struct CSTMapCopyAsGenerator;

impl<FIQ: FeagiIndexQuantization, P: NMNeurogenesisTagType<FIQ>> CSTMapRef<CSTNeurogenesisTag<P>, CSTNeurogenesisTag<NMNeurogenesisGeneratorTag<FIQ>>>
    for CSTMapCopyAsGenerator
{
    fn map_ref<CST: CorticalSubType>(self, data: &CST::SubTypeNMEnum<P>) -> CST::SubTypeNMEnum<NMNeurogenesisGeneratorTag<FIQ>> {
        CST::copy_as_generator::<FIQ, P>(data)
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> CSTMapRef<CSTSpawningRequestTag<FIQ>, CSTNeurogenesisTag<NMNeurogenesisGeneratorTag<FIQ>>>
    for CSTMapCopyAsGenerator
{
    fn map_ref<CST: CorticalSubType>(self, data: &CorticalSubTypeSpawningRequest<FIQ, CST>) -> CST::SubTypeNMEnum<NMNeurogenesisGeneratorTag<FIQ>> {
        data.copy_neurogenesis_as_generator()
    }
}

//endregion

//endregion

/// Allows specifying where a cortical area of the given subtype can reside in the genome
#[repr(u8)]
#[derive(Copy, Clone, Debug, Hash)]
pub enum CorticalAllowedRegions {
    RootOnly,
    InnerOnly,
    RootOrInner, // look, its a bitset!
}

impl CorticalAllowedRegions {
    pub fn is_root_allowed(&self) -> bool {
        !matches!(self, CorticalAllowedRegions::InnerOnly)
    }

    pub fn is_inner_allowed(&self) -> bool {
        !matches!(self, CorticalAllowedRegions::RootOnly)
    }
}
