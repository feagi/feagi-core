pub mod cortical_identifiers;
pub mod foundation;
pub mod processing;

use crate::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNG;
use crate::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierParseError, FauxCorticalIdentifier};
use crate::basis::cortical_area::foundation::{CTFoundationEnum, CTFoundationKind};
use crate::basis::cortical_area::processing::{CTProcessingEnum, CTProcessingKind};
use core::marker::PhantomData;
use cortical_identifiers::inner::CorticalIdentifierInner;
use cortical_identifiers::inner::CorticalIdentifierInnerEncoder;
#[cfg(feature = "alloc")]
use feagi_connectome::connectome_basis::neuron_model::neurogenesis::by_generator::NeurogenesisOtherDataForStorageOf;
#[cfg(feature = "alloc")]
use feagi_connectome::connectome_basis::neuron_model::neurogenesis::from_storage::NeurogenesisByStorage;
#[cfg(feature = "alloc")]
use feagi_connectome::connectome_basis::neuron_model::neurogenesis::NeurogenesisStorageOrGenerator;
use feagi_connectome::connectome_basis::neuron_model::neuron_layout::{NeuronLayoutOf, NeuronLayoutRestrictor, NeuronLayoutTag};
use feagi_connectome::connectome_basis::neuron_model::NeuronModel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_models::neuron_models::models::kind::NMKind;
use feagi_connectome::connectome_models::neuron_models::models::{NMEnum, NMNeurogenesisGeneratorTag, NMPayloadTag, NeuronModelExtension};
#[cfg(feature = "alloc")]
use feagi_connectome::connectome_models::neuron_models::models::{NMNeurogenesisStorageOrGeneratorTag, NMNeurogenesisStorageTag};
use serde::{Deserialize, Serialize};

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
    fn map_nm_payload<P: NMPayloadTag, Q: NMPayloadTag, M: CSTNMMap<Self, P, Q>>(
        data: Self::SubTypeNMEnum<P>,
        mapper: M,
    ) -> Self::SubTypeNMEnum<Q>;

    /// [`Self::map_nm_payload`], without consuming the data
    fn map_nm_payload_ref<P: NMPayloadTag, Q: NMPayloadTag, M: CSTNMMapRef<Self, P, Q>>(
        data: &Self::SubTypeNMEnum<P>,
        mapper: M,
    ) -> Self::SubTypeNMEnum<Q>;
    
    /// What neuron layout is this cortical subtype restricted to?
    type NeuronLayoutTag: NeuronLayoutTag;

    /// What restrictions, if any, should be on the neuron layout? Layout types must match
    type NeuronLayoutRestrictor<FIQ: FeagiIndexQuantization>
    : NeuronLayoutRestrictor<FIQ, NeuronLayout = <Self::NeuronLayoutTag as NeuronLayoutTag>::Layout<FIQ>, >;

    /// What method of inner ID encoding is used for this cortical subtype
    type InnerCorticalIDEncoder: CorticalIdentifierInnerEncoder;

    /// What regions is this cortical subtype allowed within the genome?
    const ALLOWED_REGIONS: CorticalAllowedRegions;

    /// If this given cortical subtype can be added by Augmenting Genome Interface Requests
    const ALLOWED_TO_BE_ADDED_BY_AUGMENT: bool;

    



    /// Given a relevant cortical ID Inner, wraps it for this cortical subtype
    fn wrap_cortical_identifier_inner(inner: CorticalIdentifierInner<Self::InnerCorticalIDEncoder>) -> CorticalIdentifier;

    fn wrap_faux_cortical_identifier_inner(inner: CorticalIdentifierInner<Self::InnerCorticalIDEncoder>) -> FauxCorticalIdentifier;



    //region Default impls

    /// Copies any neurogenesis source of this subtype (a generator, a storage, or either) as a
    /// generator, converting it first if it is a storage
    fn copy_as_generator<FIQ: FeagiIndexQuantization, P: NMNeurogenesisSource<FIQ>>(
        data: &Self::SubTypeNMEnum<P>,
    ) -> Self::SubTypeNMEnum<NMNeurogenesisGeneratorTag<FIQ>> {
        Self::map_nm_payload_ref::<P, NMNeurogenesisGeneratorTag<FIQ>, _>(data, NMMapCopyAsGenerator)
    }

    /// Holds any neurogenesis source of this subtype (a generator, a storage, or either) as a
    /// storage or generator
    #[cfg(feature = "alloc")]
    fn into_storage_or_generator<FIQ: FeagiIndexQuantization, P: NMNeurogenesisSource<FIQ>>(
        data: Self::SubTypeNMEnum<P>,
    ) -> Self::SubTypeNMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>> {
        Self::map_nm_payload::<P, NMNeurogenesisStorageOrGeneratorTag<FIQ>, _>(data, NMMapIntoStorageOrGenerator)
    }

    /// Creates the spawning request of a cortical area of this subtype, from any neurogenesis
    /// source (a generator, a storage, or either) and the parameters of its cortical identifier
    #[cfg(feature = "alloc")]
    fn new_spawning_request<FIQ: FeagiIndexQuantization, P: NMNeurogenesisSource<FIQ>>(
        neurogenesis: Self::SubTypeNMEnum<P>,
        cortical_id_inner_parameters: <Self::InnerCorticalIDEncoder as CorticalIdentifierInnerEncoder>::ContainedData,
    ) -> CorticalTypedSpawningRequest<FIQ> {
        let request = CorticalSubTypeSpawningRequest {
            neurogenesis: Self::into_storage_or_generator::<FIQ, P>(neurogenesis),
            cortical_id_inner_parameters,
        };
        Self::wrap::<CSTSpawningRequestTag<FIQ>>(request).into()
    }

    /// Wrap a Cortical Identifier for this Cortical SubType, after ensuring validity
    fn wrap_cortical_identifier_from_data_and_context<RNG: CorticalIDInnerRNG>(
        data: <Self::InnerCorticalIDEncoder as CorticalIdentifierInnerEncoder>::ContainedData,
        rng: &RNG,
    ) -> Result<CorticalIdentifier, CorticalIdentifierParseError> {
        CorticalIdentifier::try_new_id_from_data_and_context::<Self, RNG>(data, rng)
    }

    /// Try to init from bytes, after ensuring validity
    fn wrap_cortical_identifier_from_bytes(
        bytes: [u8; 6]
    ) -> Result<CorticalIdentifier, CorticalIdentifierParseError>
    {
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
pub trait CorticalSubTypeNM<CST: CorticalSubType>: NeuronModelExtension {
    /// Spawns the generator, effectively the default parameters for creating a cortical area
    fn spawn_neurogenesis_generator<
        FIQ: FeagiIndexQuantization,
        Res: NeuronLayoutRestrictor<FIQ, NeuronLayout = NeuronLayoutOf<FIQ, Self>>,
    >() -> Self::NeurogenesisByGenerator<FIQ>;

    /// Wraps data of this neuron model in the subtype's enum
    fn wrap_for_subtype<P: NMPayloadTag>(data: P::Of<Self>) -> CST::SubTypeNMEnum<P>;

    /// The data a generator needs beyond what a storage holds, as this subtype defaults it
    #[cfg(feature = "alloc")]
    fn storage_other_data<FIQ: FeagiIndexQuantization>() -> NeurogenesisOtherDataForStorageOf<FIQ, Self>;

    //region Default Impls

    /// [`Self::spawn_neurogenesis_generator`], wrapped in the subtype's enum
    fn spawn_neurogenesis_generator_wrapped<
        FIQ: FeagiIndexQuantization,
        Res: NeuronLayoutRestrictor<FIQ, NeuronLayout = NeuronLayoutOf<FIQ, Self>>,
    >() -> CST::SubTypeNMEnum<NMNeurogenesisGeneratorTag<FIQ>> {
        Self::wrap_for_subtype::<NMNeurogenesisGeneratorTag<FIQ>>(Self::spawn_neurogenesis_generator::<FIQ, Res>())
    }

    //endregion
}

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
}

/// Data of subtype payload tag `S`, for any cortical type, with a nested enum specifying the subtype
#[derive(Serialize, Deserialize)]
#[serde(bound(
    serialize = "CTFoundationEnum<S>: Serialize, CTProcessingEnum<S>: Serialize",
    deserialize = "CTFoundationEnum<S>: Deserialize<'de>, CTProcessingEnum<S>: Deserialize<'de>"
))]
pub enum CorticalTypedEnum<S: CSTPayloadTag> {
    Foundation(CTFoundationEnum<S>),
    Processing(CTProcessingEnum<S>),
}

//region Cortical Type Enum Internal impls

impl<S: CSTPayloadTag> CorticalTypedEnum<S> {

    /// Runs `read` against the data held, whichever subtype it is of
    pub fn read<V: CSTRead<S>>(&self, readee: V) -> V::Out {
        match self {
            Self::Foundation(inner) => inner.read(readee),
            Self::Processing(inner) => inner.read(readee),
        }
    }

    /// Runs `consumer` against the data held, whichever subtype it is of
    pub fn consume<V: CSTConsume<S>>(self, consumer: V) -> V::Out {
        match self {
            Self::Foundation(inner) => inner.consume(consumer),
            Self::Processing(inner) => inner.consume(consumer),
        }
    }

    /// Converts the data held to payload `T`, whichever subtype it is of
    pub fn map<T: CSTPayloadTag, M: CSTMap<S, T>>(self, mapper: M) -> CorticalTypedEnum<T> {
        match self {
            Self::Foundation(inner) => CorticalTypedEnum::Foundation(inner.map::<T, M>(mapper)),
            Self::Processing(inner) => CorticalTypedEnum::Processing(inner.map::<T, M>(mapper)),
        }
    }

    /// [`Self::map`], without consuming the data
    pub fn map_ref<T: CSTPayloadTag, M: CSTMapRef<S, T>>(&self, mapper: M) -> CorticalTypedEnum<T> {
        match self {
            Self::Foundation(inner) => CorticalTypedEnum::Foundation(inner.map_ref::<T, M>(mapper)),
            Self::Processing(inner) => CorticalTypedEnum::Processing(inner.map_ref::<T, M>(mapper)),
        }
    }
}

impl<S: CSTPayloadTag> Clone for CorticalTypedEnum<S>
where
    CTFoundationEnum<S>: Clone,
    CTProcessingEnum<S>: Clone,
{
    fn clone(&self) -> Self {
        match self {
            Self::Foundation(inner) => Self::Foundation(inner.clone()),
            Self::Processing(inner) => Self::Processing(inner.clone()),
        }
    }
}

impl<S: CSTPayloadTag> core::fmt::Debug for CorticalTypedEnum<S>
where
    CTFoundationEnum<S>: core::fmt::Debug,
    CTProcessingEnum<S>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Foundation(inner) => f.debug_tuple("Foundation").field(inner).finish(),
            Self::Processing(inner) => f.debug_tuple("Processing").field(inner).finish(),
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
    cortical_id_inner_parameters: <CST::InnerCorticalIDEncoder as CorticalIdentifierInnerEncoder>::ContainedData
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
impl<FIQ: FeagiIndexQuantization> CSTMap<CSTSpawningRequestTag<FIQ>, CSTNeurogenesisTag<NMNeurogenesisStorageOrGeneratorTag<FIQ>>> for CSTMapExportNeurogenesis {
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
        P: NMNeurogenesisSource<FIQ>,
    {
        self.map_ref(CSTMapCopyAsGenerator)
    }



    // TODO Get / Set Properties
}

/// Aids in converting the CST level tag into the NM level one
#[doc(hidden)]
pub struct CSTNeurogenesisTag<P>(PhantomData<P>);

impl<P: NMPayloadTag> CSTPayloadTag for CSTNeurogenesisTag<P> {
    type Of<CST: CorticalSubType> = CST::SubTypeNMEnum<P>;
}

/// Parameters to spawn the neuron model of a given cortical area. Can be in the form
/// of a generator, storage (all data saved), or either (enum)
pub trait NMNeurogenesisSource<FIQ: FeagiIndexQuantization>: NMPayloadTag {
    /// Holds the data as a storage or generator
    #[cfg(feature = "alloc")]
    fn into_storage_or_generator<NM: NeuronModel>(data: Self::Of<NM>) -> NeurogenesisStorageOrGenerator<FIQ, NM>;

    /// Copies the data as a generator. `other_data` is what a generator needs beyond what a storage
    /// holds, only called if a storage is being converted
    fn copy_as_generator<NM: NeuronModel>(
        data: &Self::Of<NM>,
        #[cfg(feature = "alloc")] other_data: impl FnOnce() -> NeurogenesisOtherDataForStorageOf<FIQ, NM>,
    ) -> NM::NeurogenesisByGenerator<FIQ>;
}

impl<FIQ: FeagiIndexQuantization> NMNeurogenesisSource<FIQ> for NMNeurogenesisGeneratorTag<FIQ> {
    #[cfg(feature = "alloc")]
    fn into_storage_or_generator<NM: NeuronModel>(data: NM::NeurogenesisByGenerator<FIQ>) -> NeurogenesisStorageOrGenerator<FIQ, NM> {
        NeurogenesisStorageOrGenerator::Generator(data)
    }

    fn copy_as_generator<NM: NeuronModel>(
        data: &NM::NeurogenesisByGenerator<FIQ>,
        #[cfg(feature = "alloc")] _other_data: impl FnOnce() -> NeurogenesisOtherDataForStorageOf<FIQ, NM>,
    ) -> NM::NeurogenesisByGenerator<FIQ> {
        data.clone()
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> NMNeurogenesisSource<FIQ> for NMNeurogenesisStorageTag<FIQ> {
    fn into_storage_or_generator<NM: NeuronModel>(data: NeurogenesisByStorage<FIQ, NM>) -> NeurogenesisStorageOrGenerator<FIQ, NM> {
        NeurogenesisStorageOrGenerator::Storage(data)
    }

    fn copy_as_generator<NM: NeuronModel>(
        data: &NeurogenesisByStorage<FIQ, NM>,
        other_data: impl FnOnce() -> NeurogenesisOtherDataForStorageOf<FIQ, NM>,
    ) -> NM::NeurogenesisByGenerator<FIQ> {
        data.to_generator(other_data())
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> NMNeurogenesisSource<FIQ> for NMNeurogenesisStorageOrGeneratorTag<FIQ> {
    fn into_storage_or_generator<NM: NeuronModel>(data: NeurogenesisStorageOrGenerator<FIQ, NM>) -> NeurogenesisStorageOrGenerator<FIQ, NM> {
        data
    }

    fn copy_as_generator<NM: NeuronModel>(
        data: &NeurogenesisStorageOrGenerator<FIQ, NM>,
        other_data: impl FnOnce() -> NeurogenesisOtherDataForStorageOf<FIQ, NM>,
    ) -> NM::NeurogenesisByGenerator<FIQ> {
        match data {
            NeurogenesisStorageOrGenerator::Storage(storage) => storage.to_generator(other_data()),
            NeurogenesisStorageOrGenerator::Generator(generator) => generator.clone(),
        }
    }
}

/// Copies any neurogenesis source as a generator. Storage is converted using the defaults the
/// subtype sets for the neuron model
struct NMMapCopyAsGenerator;

impl<CST: CorticalSubType, FIQ: FeagiIndexQuantization, P: NMNeurogenesisSource<FIQ>> CSTNMMapRef<CST, P, NMNeurogenesisGeneratorTag<FIQ>>
for NMMapCopyAsGenerator
{
    fn map_ref<NM: CorticalSubTypeNM<CST>>(self, data: &P::Of<NM>) -> NM::NeurogenesisByGenerator<FIQ> {
        #[cfg(feature = "alloc")]
        return <P as NMNeurogenesisSource<FIQ>>::copy_as_generator::<NM>(data, || NM::storage_other_data::<FIQ>());
        #[cfg(not(feature = "alloc"))]
        return <P as NMNeurogenesisSource<FIQ>>::copy_as_generator::<NM>(data);
    }
}

/// Holds any neurogenesis source as a storage or generator
#[cfg(feature = "alloc")]
struct NMMapIntoStorageOrGenerator;

#[cfg(feature = "alloc")]
impl<CST: CorticalSubType, FIQ: FeagiIndexQuantization, P: NMNeurogenesisSource<FIQ>> CSTNMMap<CST, P, NMNeurogenesisStorageOrGeneratorTag<FIQ>>
for NMMapIntoStorageOrGenerator
{
    fn map<NM: CorticalSubTypeNM<CST>>(self, data: P::Of<NM>) -> NeurogenesisStorageOrGenerator<FIQ, NM> {
        <P as NMNeurogenesisSource<FIQ>>::into_storage_or_generator::<NM>(data)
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

/// Copies the neurogenesis held as a generator, converting it if needed. From any neurogenesis
/// source, or from the neurogenesis of a spawning request
struct CSTMapCopyAsGenerator;

impl<FIQ: FeagiIndexQuantization, P: NMNeurogenesisSource<FIQ>> CSTMapRef<CSTNeurogenesisTag<P>, CSTNeurogenesisTag<NMNeurogenesisGeneratorTag<FIQ>>>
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
    fn map_ref<CST: CorticalSubType>(
        self,
        data: &CorticalSubTypeSpawningRequest<FIQ, CST>,
    ) -> CST::SubTypeNMEnum<NMNeurogenesisGeneratorTag<FIQ>> {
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
