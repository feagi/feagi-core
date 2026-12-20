// TODO maybe rename Innate to system? Built-In?

//region Identifier

use std::fmt::Debug;
use serde::{Deserialize, Serialize};
use serde::de::DeserializeOwned;
use feagi_basis::feagi_basis_proc_common::feagi_id;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapper, ConnectivityRuleMapperEnum, ConnectivityRuleMapperInitError, ConnectivityRuleMapperInitParameters};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_voxel::ConnectivityRuleMapperAllToVoxel;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::function::{ConnectivityFunction, ConnectivityRuleMapperFunction};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::known_list::ConnectivityRuleMapperKnownList;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::pattern::ConnectivityRuleMapperPattern;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::projector::{ConnectivityRuleMapperProjector, ProjectorAxes};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::randomizer::ConnectivityRuleMapperRandomizer;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::single_voxel_map::ConnectivityRuleMapperSingleVoxelMap;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::vector::ConnectivityRuleMapperVector;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::voxel_to_all::ConnectivityRuleMapperVoxelToAll;
use crate::data::containers::GenomeObjectMetadata;

/// Specifies some form of connectivity rule, either an innate one or a user defined one. Saved by
/// position in this list, so only ever append to it!
#[derive(Clone, Debug, Hash, PartialEq, Eq, Copy, Serialize, Deserialize)]
#[serde(bound = "")]
pub enum ConnectivityRuleIdentifier {
    AllToAll,
    AllToVoxel(UserDefinedConnectivityRuleID),
    SingleVoxel(UserDefinedConnectivityRuleID),
    VoxelToAll(UserDefinedConnectivityRuleID),
    Vector(UserDefinedConnectivityRuleID),
    Pattern(UserDefinedConnectivityRuleID),
    KnownList(UserDefinedConnectivityRuleID),
    Projector(ProjectorAxes),
    Function(ConnectivityFunction),
    Randomizer(UserDefinedConnectivityRuleID),
}

feagi_id! {
    /// Specifies a user defined connectivity mapping rule that describes the pattern of how
    /// synapses are connected between cortical areas in a mapping entry. Unique across all
    /// connectivity mapping ina  genome, regardless of type
    pub UserDefinedConnectivityRuleID: 8,
    random,
    base64 = Base64UserDefinedConnectivityRuleID,
}

/// Writes the kind of rule, followed by the ID if it is user defined, or by which of the innate ones it is
impl std::fmt::Display for ConnectivityRuleIdentifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConnectivityRuleIdentifier::AllToAll => f.write_str("AllToAll"),
            ConnectivityRuleIdentifier::AllToVoxel(id) => write!(f, "AllToVoxel({id})"),
            ConnectivityRuleIdentifier::SingleVoxel(id) => write!(f, "SingleVoxel({id})"),
            ConnectivityRuleIdentifier::VoxelToAll(id) => write!(f, "VoxelToAll({id})"),
            ConnectivityRuleIdentifier::Vector(id) => write!(f, "Vector({id})"),
            ConnectivityRuleIdentifier::Pattern(id) => write!(f, "Pattern({id})"),
            ConnectivityRuleIdentifier::KnownList(id) => write!(f, "KnownList({id})"),
            ConnectivityRuleIdentifier::Projector(axes) => write!(f, "Projector({axes:?})"),
            ConnectivityRuleIdentifier::Function(function) => write!(f, "Function({function:?})"),
            ConnectivityRuleIdentifier::Randomizer(id) => write!(f, "Randomizer({id})"),
        }
    }
}

impl ConnectivityRuleIdentifier {
    /// If true, the connectivity rule is built in
    pub fn is_built_in_connectivity_rule(&self) -> bool {
        match &self {
            ConnectivityRuleIdentifier::AllToAll
            | ConnectivityRuleIdentifier::Projector(_)
            | ConnectivityRuleIdentifier::Function(_) => true,
            ConnectivityRuleIdentifier::AllToVoxel(_)
            | ConnectivityRuleIdentifier::SingleVoxel(_)
            | ConnectivityRuleIdentifier::VoxelToAll(_)
            | ConnectivityRuleIdentifier::Vector(_)
            | ConnectivityRuleIdentifier::Pattern(_)
            | ConnectivityRuleIdentifier::KnownList(_)
            | ConnectivityRuleIdentifier::Randomizer(_) => false,
        }
    }
}

//endregion


//region Container Enum

/// Every connectivity rule a genome can hold, innate or user defined
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub enum ConnectivityRuleMappingContainerEnum<FIQ: FeagiIndexQuantization> {
    /// Innate, has no parameters
    AllToAll(ConnectivityRuleMappingInnateAllToAll),
    AllToVoxel(ConnectivityRuleMappingUserContainer<FIQ, ConnectivityRuleMapperAllToVoxel<FIQ>>),
    Pattern(ConnectivityRuleMappingUserContainer<FIQ, ConnectivityRuleMapperPattern<FIQ>>),
    KnownList(ConnectivityRuleMappingUserContainer<FIQ, ConnectivityRuleMapperKnownList<FIQ>>),
    SingleVoxelMap(ConnectivityRuleMappingUserContainer<FIQ, ConnectivityRuleMapperSingleVoxelMap<FIQ>>),
    VoxelToAll(ConnectivityRuleMappingUserContainer<FIQ, ConnectivityRuleMapperVoxelToAll<FIQ>>),
    Vector(ConnectivityRuleMappingUserContainer<FIQ, ConnectivityRuleMapperVector<FIQ>>),
    /// Innate, its only parameter is built in
    Projector(ConnectivityRuleMappingInnateProjector),
    /// Innate, its only parameter is built in
    Function(ConnectivityRuleMappingInnateFunction),
    Randomizer(ConnectivityRuleMappingUserContainer<FIQ, ConnectivityRuleMapperRandomizer<FIQ>>),
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMappingContainerEnum<FIQ> {

    /// Get the name of this connectivity rule
    pub fn get_name(&self) -> &str {
        match &self {
            ConnectivityRuleMappingContainerEnum::AllToAll(a) => {<ConnectivityRuleMappingInnateAllToAll as ConnectivityRuleContainer<FIQ>>::get_name(a)}
            ConnectivityRuleMappingContainerEnum::AllToVoxel(a) => {a.get_name()}
            ConnectivityRuleMappingContainerEnum::Pattern(a) => {a.get_name()}
            ConnectivityRuleMappingContainerEnum::KnownList(a) => {a.get_name()}
            ConnectivityRuleMappingContainerEnum::SingleVoxelMap(a) => {a.get_name()}
            ConnectivityRuleMappingContainerEnum::VoxelToAll(a) => {a.get_name()}
            ConnectivityRuleMappingContainerEnum::Vector(a) => {a.get_name()}
            ConnectivityRuleMappingContainerEnum::Projector(a) => {<ConnectivityRuleMappingInnateProjector as ConnectivityRuleContainer<FIQ>>::get_name(a)}
            ConnectivityRuleMappingContainerEnum::Function(a) => {<ConnectivityRuleMappingInnateFunction as ConnectivityRuleContainer<FIQ>>::get_name(a)}
            ConnectivityRuleMappingContainerEnum::Randomizer(a) => {a.get_name()}
        }
    }

    /// Get the description of this connectivity rule
    pub fn get_description(&self) -> &str {
        match &self {
            ConnectivityRuleMappingContainerEnum::AllToAll(a) => {<ConnectivityRuleMappingInnateAllToAll as ConnectivityRuleContainer<FIQ>>::get_description(a)}
            ConnectivityRuleMappingContainerEnum::AllToVoxel(a) => {a.get_description()}
            ConnectivityRuleMappingContainerEnum::Pattern(a) => {a.get_description()}
            ConnectivityRuleMappingContainerEnum::KnownList(a) => {a.get_description()}
            ConnectivityRuleMappingContainerEnum::SingleVoxelMap(a) => {a.get_description()}
            ConnectivityRuleMappingContainerEnum::VoxelToAll(a) => {a.get_description()}
            ConnectivityRuleMappingContainerEnum::Vector(a) => {a.get_description()}
            ConnectivityRuleMappingContainerEnum::Projector(a) => {<ConnectivityRuleMappingInnateProjector as ConnectivityRuleContainer<FIQ>>::get_description(a)}
            ConnectivityRuleMappingContainerEnum::Function(a) => {<ConnectivityRuleMappingInnateFunction as ConnectivityRuleContainer<FIQ>>::get_description(a)}
            ConnectivityRuleMappingContainerEnum::Randomizer(a) => {a.get_description()}
        }
    }

    /// if true, this rule can be stored in the genome, otherwise it cannot (as it is innate)
    pub fn can_be_stored_in_genome(&self) -> bool {
        match &self {
            ConnectivityRuleMappingContainerEnum::AllToAll(a) => {can_be_stored_in_genome::<FIQ, _>(a)}
            ConnectivityRuleMappingContainerEnum::AllToVoxel(a) => {can_be_stored_in_genome::<FIQ, _>(a)}
            ConnectivityRuleMappingContainerEnum::Pattern(a) => {can_be_stored_in_genome::<FIQ, _>(a)}
            ConnectivityRuleMappingContainerEnum::KnownList(a) => {can_be_stored_in_genome::<FIQ, _>(a)}
            ConnectivityRuleMappingContainerEnum::SingleVoxelMap(a) => {can_be_stored_in_genome::<FIQ, _>(a)}
            ConnectivityRuleMappingContainerEnum::VoxelToAll(a) => {can_be_stored_in_genome::<FIQ, _>(a)}
            ConnectivityRuleMappingContainerEnum::Vector(a) => {can_be_stored_in_genome::<FIQ, _>(a)}
            ConnectivityRuleMappingContainerEnum::Projector(a) => {can_be_stored_in_genome::<FIQ, _>(a)}
            ConnectivityRuleMappingContainerEnum::Function(a) => {can_be_stored_in_genome::<FIQ, _>(a)}
            ConnectivityRuleMappingContainerEnum::Randomizer(a) => {can_be_stored_in_genome::<FIQ, _>(a)}
        }
    }

    /// Spawn the mapper of this rule for the given layouts, used by the connectome to actually
    /// create the synapse neuron pairings
    pub fn spawn_mapper(
        &self,
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
    ) -> Result<ConnectivityRuleMapperEnum<FIQ>, ConnectivityRuleMapperInitError> {
        match &self {
            ConnectivityRuleMappingContainerEnum::AllToAll(_) => {
                <ConnectivityRuleMappingInnateAllToAll as ConnectivityRuleContainer<FIQ>>::spawn_mapper(source_layout, destination_layout, ()).map(Into::into)
            }
            ConnectivityRuleMappingContainerEnum::AllToVoxel(a) => {
                a.spawn_own_mapper(source_layout, destination_layout).map(Into::into)
            }
            ConnectivityRuleMappingContainerEnum::Pattern(a) => {
                a.spawn_own_mapper(source_layout, destination_layout).map(Into::into)
            }
            ConnectivityRuleMappingContainerEnum::KnownList(a) => {
                a.spawn_own_mapper(source_layout, destination_layout).map(Into::into)
            }
            ConnectivityRuleMappingContainerEnum::SingleVoxelMap(a) => {
                a.spawn_own_mapper(source_layout, destination_layout).map(Into::into)
            }
            ConnectivityRuleMappingContainerEnum::VoxelToAll(a) => {
                a.spawn_own_mapper(source_layout, destination_layout).map(Into::into)
            }
            ConnectivityRuleMappingContainerEnum::Vector(a) => {
                a.spawn_own_mapper(source_layout, destination_layout).map(Into::into)
            }
            ConnectivityRuleMappingContainerEnum::Projector(a) => {
                <ConnectivityRuleMappingInnateProjector as ConnectivityRuleContainer<FIQ>>::spawn_mapper(source_layout, destination_layout, a.0).map(Into::into)
            }
            ConnectivityRuleMappingContainerEnum::Function(a) => {
                <ConnectivityRuleMappingInnateFunction as ConnectivityRuleContainer<FIQ>>::spawn_mapper(source_layout, destination_layout, a.0).map(Into::into)
            }
            ConnectivityRuleMappingContainerEnum::Randomizer(a) => {
                a.spawn_own_mapper(source_layout, destination_layout).map(Into::into)
            }
        }
    }

    /// The metadata of this connectivity rule, if it has any (innate rules have none)
    pub fn edit_metadata(&mut self) -> Option<&mut GenomeObjectMetadata> {
        match self {
            ConnectivityRuleMappingContainerEnum::AllToAll(_) => {None}
            ConnectivityRuleMappingContainerEnum::AllToVoxel(a) => {Some(a.edit_metadata())}
            ConnectivityRuleMappingContainerEnum::Pattern(a) => {Some(a.edit_metadata())}
            ConnectivityRuleMappingContainerEnum::KnownList(a) => {Some(a.edit_metadata())}
            ConnectivityRuleMappingContainerEnum::SingleVoxelMap(a) => {Some(a.edit_metadata())}
            ConnectivityRuleMappingContainerEnum::VoxelToAll(a) => {Some(a.edit_metadata())}
            ConnectivityRuleMappingContainerEnum::Vector(a) => {Some(a.edit_metadata())}
            ConnectivityRuleMappingContainerEnum::Projector(_) => {None}
            ConnectivityRuleMappingContainerEnum::Function(_) => {None}
            ConnectivityRuleMappingContainerEnum::Randomizer(a) => {Some(a.edit_metadata())}
        }
    }
}

/// Calls the static `can_be_stored_in_genome` of the container type of `_container`
fn can_be_stored_in_genome<FIQ: FeagiIndexQuantization, C: ConnectivityRuleContainer<FIQ>>(_container: &C) -> bool {
    C::can_be_stored_in_genome()
}


//endregion

pub trait ConnectivityRuleContainer<FIQ: FeagiIndexQuantization>: Clone + Debug + Serialize + DeserializeOwned {
    /// The mapping function that actually maps the voxel to voxel synapses
    type Mapper: ConnectivityRuleMapper<FIQ>;

    /// Get the name of this connectivity rule
    fn get_name(&self) -> &str;

    /// Get the description of this connectivity rule
    fn get_description(&self) -> &str;

    /// if true, this type can be stored in the genome, otherwise it cannot
    fn can_be_stored_in_genome() -> bool {
        !<Self::Mapper as ConnectivityRuleMapper<FIQ>>::InitParameters::IS_INNATE
    }

    /// Spawn a mapper used by connectome to actually create the synapse neuron pairings
    fn spawn_mapper(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        parameters: <Self::Mapper as ConnectivityRuleMapper<FIQ>>::InitParameters,
    ) -> Result<Self::Mapper, ConnectivityRuleMapperInitError>;
}


//region Built-In Connectivity Rules

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConnectivityRuleMappingInnateAllToAll;

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleContainer<FIQ> for ConnectivityRuleMappingInnateAllToAll {
    type Mapper = ConnectivityRuleMapperAllToAll<FIQ>;

    fn get_name(&self) -> &str {
        "All to All"
    }

    fn get_description(&self) -> &str {
        "Maps every voxel of the source area to every neuron of the destination area. Expensive."
    }

    fn spawn_mapper(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        parameters: <Self::Mapper as ConnectivityRuleMapper<FIQ>>::InitParameters)
        -> Result<Self::Mapper, ConnectivityRuleMapperInitError> {
        ConnectivityRuleMapperAllToAll::init_generator(
            source_layout,
            destination_layout,
            parameters
        )
    }
}

/// Holds which axes it swaps, if any
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConnectivityRuleMappingInnateProjector(pub ProjectorAxes);

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleContainer<FIQ> for ConnectivityRuleMappingInnateProjector {
    type Mapper = ConnectivityRuleMapperProjector<FIQ>;

    fn get_name(&self) -> &str {
        match self.0 {
            ProjectorAxes::Straight => "Projector",
            ProjectorAxes::SwappedXY => "Transpose XY",
            ProjectorAxes::SwappedYZ => "Transpose YZ",
            ProjectorAxes::SwappedXZ => "Transpose XZ",
        }
    }

    fn get_description(&self) -> &str {
        match self.0 {
            ProjectorAxes::Straight => "Scales the source area onto the destination area, each axis on its own.",
            ProjectorAxes::SwappedXY => "Scales the source area onto the destination area, with X and Y swapped.",
            ProjectorAxes::SwappedYZ => "Scales the source area onto the destination area, with Y and Z swapped.",
            ProjectorAxes::SwappedXZ => "Scales the source area onto the destination area, with X and Z swapped.",
        }
    }

    fn spawn_mapper(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        parameters: <Self::Mapper as ConnectivityRuleMapper<FIQ>>::InitParameters)
        -> Result<Self::Mapper, ConnectivityRuleMapperInitError> {
        ConnectivityRuleMapperProjector::init_generator(
            source_layout,
            destination_layout,
            parameters
        )
    }
}

/// Holds which function it is
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConnectivityRuleMappingInnateFunction(pub ConnectivityFunction);

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleContainer<FIQ> for ConnectivityRuleMappingInnateFunction {
    type Mapper = ConnectivityRuleMapperFunction<FIQ>;

    fn get_name(&self) -> &str {
        match self.0 {
            ConnectivityFunction::LastToFirst => "Last to First",
            ConnectivityFunction::FirstToLast => "First to Last",
            ConnectivityFunction::Sweeper => "Sweeper",
            ConnectivityFunction::Tile => "Tile",
            ConnectivityFunction::RotatorZ => "Rotator Z",
        }
    }

    fn get_description(&self) -> &str {
        match self.0 {
            ConnectivityFunction::LastToFirst => "Connects only the last voxel of the source area, to the first voxel of the destination area.",
            ConnectivityFunction::FirstToLast => "Connects only the first voxel of the source area, to the last voxel of the destination area.",
            ConnectivityFunction::Sweeper => "Connects every voxel to the next one, along X first, then Y, then Z.",
            ConnectivityFunction::Tile => "Folds a larger source area into the destination area, or repeats a smaller one across it.",
            ConnectivityFunction::RotatorZ => "Shows the source area turned around its center in every Z layer of the destination area, from -90 to 90 degrees.",
        }
    }

    fn spawn_mapper(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        parameters: <Self::Mapper as ConnectivityRuleMapper<FIQ>>::InitParameters)
        -> Result<Self::Mapper, ConnectivityRuleMapperInitError> {
        ConnectivityRuleMapperFunction::init_generator(
            source_layout,
            destination_layout,
            parameters
        )
    }
}

//endregion

//region User Defined Connectivity Rules

/// Marker Trait just to easily label which connectivity rules have user parameters
pub trait ConnectivityRuleMapperUserDefined<FIQ: FeagiIndexQuantization>: ConnectivityRuleMapper<FIQ> {
    fn custom_id_to_enum(id: UserDefinedConnectivityRuleID) -> ConnectivityRuleIdentifier;
    
    fn parameters_into_container_enum(metadata: GenomeObjectMetadata, parameters: Self::InitParameters) -> ConnectivityRuleMappingContainerEnum<FIQ>;
    
    fn parameters_into_container(metadata: GenomeObjectMetadata, parameters: Self::InitParameters) -> ConnectivityRuleMappingUserContainer<FIQ, Self> {
        ConnectivityRuleMappingUserContainer::new(parameters, metadata)
    }
    
    
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperUserDefined<FIQ> for ConnectivityRuleMapperAllToVoxel<FIQ> {
    fn custom_id_to_enum(id: UserDefinedConnectivityRuleID) -> ConnectivityRuleIdentifier {
        ConnectivityRuleIdentifier::AllToVoxel(id)
    }

    fn parameters_into_container_enum(metadata: GenomeObjectMetadata, parameters: Self::InitParameters) -> ConnectivityRuleMappingContainerEnum<FIQ> {
        ConnectivityRuleMappingContainerEnum::AllToVoxel(Self::parameters_into_container(metadata, parameters))
    }
}
impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperUserDefined<FIQ> for ConnectivityRuleMapperPattern<FIQ> {
    fn custom_id_to_enum(id: UserDefinedConnectivityRuleID) -> ConnectivityRuleIdentifier {
        ConnectivityRuleIdentifier::Pattern(id)
    }

    fn parameters_into_container_enum(metadata: GenomeObjectMetadata, parameters: Self::InitParameters) -> ConnectivityRuleMappingContainerEnum<FIQ> {
        ConnectivityRuleMappingContainerEnum::Pattern(Self::parameters_into_container(metadata, parameters))
    }
}
impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperUserDefined<FIQ> for ConnectivityRuleMapperKnownList<FIQ> {
    fn custom_id_to_enum(id: UserDefinedConnectivityRuleID) -> ConnectivityRuleIdentifier {
        ConnectivityRuleIdentifier::KnownList(id)
    }

    fn parameters_into_container_enum(metadata: GenomeObjectMetadata, parameters: Self::InitParameters) -> ConnectivityRuleMappingContainerEnum<FIQ> {
        ConnectivityRuleMappingContainerEnum::KnownList(Self::parameters_into_container(metadata, parameters))
    }
}
impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperUserDefined<FIQ> for ConnectivityRuleMapperSingleVoxelMap<FIQ> {
    fn custom_id_to_enum(id: UserDefinedConnectivityRuleID) -> ConnectivityRuleIdentifier {
        ConnectivityRuleIdentifier::SingleVoxel(id)
    }

    fn parameters_into_container_enum(metadata: GenomeObjectMetadata, parameters: Self::InitParameters) -> ConnectivityRuleMappingContainerEnum<FIQ> {
        ConnectivityRuleMappingContainerEnum::SingleVoxelMap(Self::parameters_into_container(metadata, parameters))
    }
}
impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperUserDefined<FIQ> for ConnectivityRuleMapperVoxelToAll<FIQ> {
    fn custom_id_to_enum(id: UserDefinedConnectivityRuleID) -> ConnectivityRuleIdentifier {
        ConnectivityRuleIdentifier::VoxelToAll(id)
    }

    fn parameters_into_container_enum(metadata: GenomeObjectMetadata, parameters: Self::InitParameters) -> ConnectivityRuleMappingContainerEnum<FIQ> {
        ConnectivityRuleMappingContainerEnum::VoxelToAll(Self::parameters_into_container(metadata, parameters))
    }
}
impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperUserDefined<FIQ> for ConnectivityRuleMapperVector<FIQ> {
    fn custom_id_to_enum(id: UserDefinedConnectivityRuleID) -> ConnectivityRuleIdentifier {
        ConnectivityRuleIdentifier::Vector(id)
    }

    fn parameters_into_container_enum(metadata: GenomeObjectMetadata, parameters: Self::InitParameters) -> ConnectivityRuleMappingContainerEnum<FIQ> {
        ConnectivityRuleMappingContainerEnum::Vector(Self::parameters_into_container(metadata, parameters))
    }
}
impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperUserDefined<FIQ> for ConnectivityRuleMapperRandomizer<FIQ> {
    fn custom_id_to_enum(id: UserDefinedConnectivityRuleID) -> ConnectivityRuleIdentifier {
        ConnectivityRuleIdentifier::Randomizer(id)
    }

    fn parameters_into_container_enum(metadata: GenomeObjectMetadata, parameters: Self::InitParameters) -> ConnectivityRuleMappingContainerEnum<FIQ> {
        ConnectivityRuleMappingContainerEnum::Randomizer(Self::parameters_into_container(metadata, parameters))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct ConnectivityRuleMappingUserContainer<FIQ, CRM>
where
    FIQ: FeagiIndexQuantization,
    CRM: ConnectivityRuleMapper<FIQ> + ConnectivityRuleMapperUserDefined<FIQ>,
{
    metadata: GenomeObjectMetadata,
    parameters: CRM::InitParameters,
    #[serde(skip)]
    _p: core::marker::PhantomData<FIQ>,
}

impl<FIQ, CRM> ConnectivityRuleMappingUserContainer<FIQ, CRM>
where
    FIQ: FeagiIndexQuantization,
    CRM: ConnectivityRuleMapper<FIQ> + ConnectivityRuleMapperUserDefined<FIQ>,
{
    pub fn new(parameters: CRM::InitParameters, metadata: GenomeObjectMetadata) -> Self {
        Self {
            metadata,
            parameters,
            _p: Default::default(),
        }
    }

    pub fn get_metadata(&self) -> &GenomeObjectMetadata {
        &self.metadata
    }

    pub fn edit_metadata(&mut self) -> &mut GenomeObjectMetadata {
        &mut self.metadata
    }

    pub fn get_parameters(&self) -> &CRM::InitParameters { &self.parameters }

    pub fn get_parameters_mut(&mut self) -> &mut CRM::InitParameters {&mut self.parameters}

    /// Spawn the mapper for the given layouts using the stored parameters
    pub fn spawn_own_mapper(
        &self,
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
    ) -> Result<CRM, ConnectivityRuleMapperInitError> {
        CRM::init_generator(source_layout, destination_layout, self.parameters.clone())
    }
}

impl<FIQ, CRM> ConnectivityRuleContainer<FIQ> for ConnectivityRuleMappingUserContainer<FIQ, CRM>
where
    FIQ: FeagiIndexQuantization,
    CRM: ConnectivityRuleMapper<FIQ> + ConnectivityRuleMapperUserDefined<FIQ>,
{
    type Mapper = CRM;

    fn get_name(&self) -> &str {
        &self.metadata.name
    }

    fn get_description(&self) -> &str {
        &self.metadata.description
    }

    fn spawn_mapper(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        parameters: <Self::Mapper as ConnectivityRuleMapper<FIQ>>::InitParameters,
    ) -> Result<Self::Mapper, ConnectivityRuleMapperInitError> {
        CRM::init_generator(
            source_layout,
            destination_layout,
            parameters
        )
    }
}


//endregion

/// Adds innate rules
pub(crate) fn add_innate_connectivity_rules<FIQ, F>(mut func: F)
where
    FIQ: FeagiIndexQuantization,
    F: FnMut((ConnectivityRuleIdentifier, ConnectivityRuleMappingContainerEnum<FIQ>))
{
    func((ConnectivityRuleIdentifier::AllToAll, ConnectivityRuleMappingContainerEnum::AllToAll(ConnectivityRuleMappingInnateAllToAll)));
    for axes in [ProjectorAxes::Straight, ProjectorAxes::SwappedXY, ProjectorAxes::SwappedYZ, ProjectorAxes::SwappedXZ] {
        func((ConnectivityRuleIdentifier::Projector(axes), ConnectivityRuleMappingContainerEnum::Projector(ConnectivityRuleMappingInnateProjector(axes))));
    }
    for function in [ConnectivityFunction::LastToFirst, ConnectivityFunction::FirstToLast, ConnectivityFunction::Sweeper, ConnectivityFunction::Tile, ConnectivityFunction::RotatorZ] {
        func((ConnectivityRuleIdentifier::Function(function), ConnectivityRuleMappingContainerEnum::Function(ConnectivityRuleMappingInnateFunction(function))));
    }
}