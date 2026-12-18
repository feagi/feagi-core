// TODO maybe rename Innate to system? Built-In?

//region Identifier

use std::fmt::Debug;
use serde::{Deserialize, Serialize};
use serde::de::DeserializeOwned;
use feagi_basis::feagi_basis_proc_common::feagi_id;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapper, ConnectivityRuleMapperEnum, ConnectivityRuleMapperInitError, ConnectivityRuleMapperInitParameters, ConnectivityRuleMapperUserDefined};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_voxel::ConnectivityRuleMapperAllToVoxel;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::known_list::ConnectivityRuleMapperKnownList;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::pattern::ConnectivityRuleMapperPattern;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::single_voxel_map::ConnectivityRuleMapperSingleVoxelMap;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::vector::ConnectivityRuleMapperVector;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::voxel_to_all::ConnectivityRuleMapperVoxelToAll;
use crate::data::containers::GenomeObjectMetadata;

/// Specifies some form of connectivity rule, either an innate one or a user defined one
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
}

feagi_id! {
    /// Specifies a user defined connectivity mapping rule that describes the pattern of how
    /// synapses are connected between cortical areas in a mapping entry. Unique across all
    /// connectivity mapping ina  genome, regardless of type
    pub UserDefinedConnectivityRuleID: 8,
    random,
    base64 = Base64UserDefinedConnectivityRuleID,
}

//endregion


//region Container Enum

/// Every connectivity rule a genome can hold, innate or user defined
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub enum ConnectivityRuleContainerEnum<FIQ: FeagiIndexQuantization> {
    /// Innate, has no parameters
    AllToAll(ConnectivityRuleMappingInnateAllToAll),
    AllToVoxel(ConnectivityRuleMappingUserContainer<FIQ, ConnectivityRuleMapperAllToVoxel<FIQ>>),
    Pattern(ConnectivityRuleMappingUserContainer<FIQ, ConnectivityRuleMapperPattern<FIQ>>),
    KnownList(ConnectivityRuleMappingUserContainer<FIQ, ConnectivityRuleMapperKnownList<FIQ>>),
    SingleVoxelMap(ConnectivityRuleMappingUserContainer<FIQ, ConnectivityRuleMapperSingleVoxelMap<FIQ>>),
    VoxelToAll(ConnectivityRuleMappingUserContainer<FIQ, ConnectivityRuleMapperVoxelToAll<FIQ>>),
    Vector(ConnectivityRuleMappingUserContainer<FIQ, ConnectivityRuleMapperVector<FIQ>>),
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleContainerEnum<FIQ> {

    /// Get the name of this connectivity rule
    pub fn get_name(&self) -> &str {
        match &self {
            ConnectivityRuleContainerEnum::AllToAll(a) => {<ConnectivityRuleMappingInnateAllToAll as ConnectivityRuleContainer<FIQ>>::get_name(a)}
            ConnectivityRuleContainerEnum::AllToVoxel(a) => {a.get_name()}
            ConnectivityRuleContainerEnum::Pattern(a) => {a.get_name()}
            ConnectivityRuleContainerEnum::KnownList(a) => {a.get_name()}
            ConnectivityRuleContainerEnum::SingleVoxelMap(a) => {a.get_name()}
            ConnectivityRuleContainerEnum::VoxelToAll(a) => {a.get_name()}
            ConnectivityRuleContainerEnum::Vector(a) => {a.get_name()}
        }
    }

    /// Get the description of this connectivity rule
    pub fn get_description(&self) -> &str {
        match &self {
            ConnectivityRuleContainerEnum::AllToAll(a) => {<ConnectivityRuleMappingInnateAllToAll as ConnectivityRuleContainer<FIQ>>::get_description(a)}
            ConnectivityRuleContainerEnum::AllToVoxel(a) => {a.get_description()}
            ConnectivityRuleContainerEnum::Pattern(a) => {a.get_description()}
            ConnectivityRuleContainerEnum::KnownList(a) => {a.get_description()}
            ConnectivityRuleContainerEnum::SingleVoxelMap(a) => {a.get_description()}
            ConnectivityRuleContainerEnum::VoxelToAll(a) => {a.get_description()}
            ConnectivityRuleContainerEnum::Vector(a) => {a.get_description()}
        }
    }

    /// if true, this rule can be stored in the genome, otherwise it cannot (as it is innate)
    pub fn can_be_stored_in_genome(&self) -> bool {
        match &self {
            ConnectivityRuleContainerEnum::AllToAll(a) => {can_be_stored_in_genome::<FIQ, _>(a)}
            ConnectivityRuleContainerEnum::AllToVoxel(a) => {can_be_stored_in_genome::<FIQ, _>(a)}
            ConnectivityRuleContainerEnum::Pattern(a) => {can_be_stored_in_genome::<FIQ, _>(a)}
            ConnectivityRuleContainerEnum::KnownList(a) => {can_be_stored_in_genome::<FIQ, _>(a)}
            ConnectivityRuleContainerEnum::SingleVoxelMap(a) => {can_be_stored_in_genome::<FIQ, _>(a)}
            ConnectivityRuleContainerEnum::VoxelToAll(a) => {can_be_stored_in_genome::<FIQ, _>(a)}
            ConnectivityRuleContainerEnum::Vector(a) => {can_be_stored_in_genome::<FIQ, _>(a)}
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
            ConnectivityRuleContainerEnum::AllToAll(_) => {
                <ConnectivityRuleMappingInnateAllToAll as ConnectivityRuleContainer<FIQ>>::spawn_mapper(source_layout, destination_layout, ()).map(Into::into)
            }
            ConnectivityRuleContainerEnum::AllToVoxel(a) => {
                a.spawn_own_mapper(source_layout, destination_layout).map(Into::into)
            }
            ConnectivityRuleContainerEnum::Pattern(a) => {
                a.spawn_own_mapper(source_layout, destination_layout).map(Into::into)
            }
            ConnectivityRuleContainerEnum::KnownList(a) => {
                a.spawn_own_mapper(source_layout, destination_layout).map(Into::into)
            }
            ConnectivityRuleContainerEnum::SingleVoxelMap(a) => {
                a.spawn_own_mapper(source_layout, destination_layout).map(Into::into)
            }
            ConnectivityRuleContainerEnum::VoxelToAll(a) => {
                a.spawn_own_mapper(source_layout, destination_layout).map(Into::into)
            }
            ConnectivityRuleContainerEnum::Vector(a) => {
                a.spawn_own_mapper(source_layout, destination_layout).map(Into::into)
            }
        }
    }

    /// The metadata of this connectivity rule, if it has any (innate rules have none)
    pub fn edit_metadata(&mut self) -> Option<&mut GenomeObjectMetadata> {
        match self {
            ConnectivityRuleContainerEnum::AllToAll(_) => {None}
            ConnectivityRuleContainerEnum::AllToVoxel(a) => {Some(a.edit_metadata())}
            ConnectivityRuleContainerEnum::Pattern(a) => {Some(a.edit_metadata())}
            ConnectivityRuleContainerEnum::KnownList(a) => {Some(a.edit_metadata())}
            ConnectivityRuleContainerEnum::SingleVoxelMap(a) => {Some(a.edit_metadata())}
            ConnectivityRuleContainerEnum::VoxelToAll(a) => {Some(a.edit_metadata())}
            ConnectivityRuleContainerEnum::Vector(a) => {Some(a.edit_metadata())}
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

//endregion

//region User Defined Connectivity Rules

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct ConnectivityRuleMappingUserContainer<FIQ, CRM>
where
    FIQ: FeagiIndexQuantization,
    CRM: ConnectivityRuleMapper<FIQ> + ConnectivityRuleMapperUserDefined,
{
    metadata: GenomeObjectMetadata,
    parameters: CRM::InitParameters,
    #[serde(skip)]
    _p: core::marker::PhantomData<FIQ>,
}

impl<FIQ, CRM> ConnectivityRuleMappingUserContainer<FIQ, CRM>
where
    FIQ: FeagiIndexQuantization,
    CRM: ConnectivityRuleMapper<FIQ> + ConnectivityRuleMapperUserDefined,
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
    CRM: ConnectivityRuleMapper<FIQ> + ConnectivityRuleMapperUserDefined,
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
    F: FnMut((ConnectivityRuleIdentifier, ConnectivityRuleContainerEnum<FIQ>))
{
    func((ConnectivityRuleIdentifier::AllToAll, ConnectivityRuleContainerEnum::AllToAll(ConnectivityRuleMappingInnateAllToAll)));
}