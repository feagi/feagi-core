pub mod voxel_to_voxel;

use std::fmt::Debug;
use std::hash::Hash;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use feagi_basis::feagi_basis_proc_common::{bit_struct_builder, feagi_id};
use feagi_connectome::connectome_basis::connectivity_generator::{ConnectivityGenerator, ConnectivityGeneratorEnum, ConnectivityGeneratorInitError};
use feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutParameters;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::connectivity_rule::voxel_to_voxel::{ConnectivityRuleContainerVoxelToVoxelEnum, ConnectivityRuleIdentifierVoxelToVoxelEnum};
use crate::basis::connectivity_rule::voxel_to_voxel::all_to_all::ConnectivityRuleAllToAll;
use crate::data::containers::GenomeObjectMetadata;


//region Identifier

feagi_id! {
    /// Specifies a user defined connectivity mapping rule that describes the pattern of how
    /// synapses are connected between cortical areas in a mapping entry. Unique across all
    /// connectivity mapping ina  genome, regardless of type
    pub UserDefinedConnectivityRuleID: 8,
    random,
    base64 = Base64UserDefinedConnectivityRuleID,
}

/// Specifies some form of connectivity rule, either an innate one or a user defined one
#[derive(Clone, Debug, Hash, PartialEq, Eq, Copy, Serialize, Deserialize)]
pub enum ConnectivityRuleIdentifier
{
    VoxelToVoxel(ConnectivityRuleIdentifierVoxelToVoxelEnum)
}

//endregion

//region Connectivity Rule Parameters Typing

/// A defines how neurons map to each other between cortical areas within a mapping entry. Also contains
/// the actual parameters to do so (if user defined)
pub trait ConnectivityRuleParameters<FIQ: FeagiIndexQuantization>:
Clone + Debug + Serialize + DeserializeOwned + Sized {

    /// If the Connectivity Rule is included on genome init (IE, core) instead of user defined. Innate has "()" parameters
    const IS_INNATE: bool; // Innate is legacy class "core", not innate is "custom"

    const LEGACY_TYPE: ConnectivityRuleLegacyType;

    const INITIAL_FLAGS: ConnectivityRuleFlags;

    type MappingInputLayout: NeuronLayoutParameters<FIQ>;
    type MappingOutputLayout: NeuronLayoutParameters<FIQ>;
    type Generator: ConnectivityGenerator<FIQ,MappingInputLayout=Self::MappingInputLayout, MappingOutputLayout=Self::MappingOutputLayout>;

    /// The (if) metadata that is saved. Is GenomeMetadata for UserDefined, and () for Innate
    type SavedMetadata: Clone + Debug + Serialize + DeserializeOwned;

    /// Spawns this rule's generator, which validates the rule against the given layouts. The layouts are
    /// passed whole (not just their cortical context) due to neuron index ordering
    fn spawn_generator(
        &self,
        input_layout: &Self::MappingInputLayout,
        output_layout: &Self::MappingOutputLayout,
    ) -> Result<Self::Generator, ConnectivityGeneratorInitError>;

    /// Wrap into a container enum
    fn wrap_into_container_enum(container: ConnectivityRuleContainer<FIQ, Self>) -> ConnectivityRuleContainerEnum<FIQ>;

    fn get_metadata(container: &ConnectivityRuleContainer<FIQ, Self>) -> &GenomeObjectMetadata;

    fn spawn_generator_enum(
        &self,
        input_layout: &Self::MappingInputLayout,
        output_layout: &Self::MappingOutputLayout,
    ) -> Result<ConnectivityGeneratorEnum<FIQ>, ConnectivityGeneratorInitError> {
        Ok(self.spawn_generator(input_layout, output_layout)?.into())
    }
}

pub trait UserDefinedConnectivityRuleParameters<FIQ: FeagiIndexQuantization>: ConnectivityRuleParameters<FIQ, SavedMetadata=GenomeObjectMetadata> {

}

pub trait InnateConnectivityRuleParameters<FIQ: FeagiIndexQuantization>: ConnectivityRuleParameters<FIQ , SavedMetadata=()> + Default {
    /// The single Identifier this can be (has no 'UserDefinedConnectivityRuleID' field)
    const IDENTIFIER: ConnectivityRuleIdentifier;

    fn init_id_and_container() -> (ConnectivityRuleIdentifier, ConnectivityRuleContainerEnum<FIQ>) {
        let container = ConnectivityRuleContainer::init_innate(Self::INITIAL_FLAGS);
        (Self::IDENTIFIER, Self::wrap_into_container_enum(container))
    }
}

//endregion

//region Container

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct ConnectivityRuleContainer<FIQ: FeagiIndexQuantization, CR: ConnectivityRuleParameters<FIQ>> {
    metadata: CR::SavedMetadata,
    parameters: CR,
    flags: ConnectivityRuleFlags
    // source always says "genome" so dont bother storing
}

impl<FIQ: FeagiIndexQuantization, CR: ConnectivityRuleParameters<FIQ>> ConnectivityRuleContainer<FIQ, CR> {
    pub fn get_metadata(&self) -> &GenomeObjectMetadata {
        CR::get_metadata(&self)
    }

    pub fn wrap_into_enum(self) -> ConnectivityRuleContainerEnum<FIQ> {
        CR::wrap_into_container_enum(self)
    }

    pub fn is_pinned(&self) -> bool {
        self.flags.pinned()
    }

    pub fn set_pinned(&mut self, pinned: bool) {
        self.flags.set_pinned(pinned)
    }

    pub fn is_added_by_quick_connect(&self) -> bool {
        self.flags.added_by_quick_connect()
    }
    
}

impl<FIQ: FeagiIndexQuantization, CR: UserDefinedConnectivityRuleParameters<FIQ>> ConnectivityRuleContainer<FIQ, CR> {
    pub fn new_user_defined(metadata: GenomeObjectMetadata, parameters: CR, flags: ConnectivityRuleFlags) -> Self {
        ConnectivityRuleContainer {metadata, parameters, flags}
    }

    pub fn get_metadata_mut(&mut self) -> &mut GenomeObjectMetadata {
        &mut self.metadata
    }

    pub fn get_connectivity_rule_parameters(&self) -> &CR {
        &self.parameters
    }

    pub fn get_parameters_mut(&mut self) -> &mut CR {
        &mut self.parameters
    }
}

impl<FIQ: FeagiIndexQuantization, CR: InnateConnectivityRuleParameters<FIQ>> ConnectivityRuleContainer<FIQ, CR> where CR: InnateConnectivityRuleParameters<FIQ>  {

    pub(crate) fn init_innate(flags: ConnectivityRuleFlags) -> Self {
        ConnectivityRuleContainer {metadata: (), parameters: CR::default(), flags }
    }
}

impl<FIQ: FeagiIndexQuantization, CR: ConnectivityRuleParameters<FIQ>> From<ConnectivityRuleContainer<FIQ, CR>> for ConnectivityRuleContainerEnum<FIQ> {
    fn from(value: ConnectivityRuleContainer<FIQ, CR>) -> Self {
        value.wrap_into_enum()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub enum ConnectivityRuleContainerEnum<FIQ: FeagiIndexQuantization> {
    VoxelToVoxel(ConnectivityRuleContainerVoxelToVoxelEnum<FIQ>)
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleContainerEnum<FIQ> {
    
    pub fn get_metadata(&self) -> &GenomeObjectMetadata {
        match &self { 
            ConnectivityRuleContainerEnum::VoxelToVoxel(r) => r.get_metadata() 
        }
    }
    
}

//endregion

bit_struct_builder! {
    u8,
    pub ConnectivityRuleFlags,
    #[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
    /// Any bit flags for the connectivity rule. Some are for the user to set for things like
    /// UI functionality, others are for system book-keeping. None impact computation!
    {
        pinned, // Pinned / starred, user would like to see this at the top
        added_by_quick_connect, // Generated by quick connect. Should probably be hidden in most contexts as the user unlikely cares about the specifics here
    }
}

/// The type to report itself as to legacy applications // TODO remove me in the future
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum ConnectivityRuleLegacyType {
    Pattern,
    Vector,
    Function,
}

/// Loops over all innate connectivity rules, calling the given function to insert / set them. Use
/// this for init and to enforce existence / state of existing innate connectivity rules
pub(crate) fn add_innate_connectivity_rules<FIQ, F>(mut adder: F) where
    FIQ: FeagiIndexQuantization,
    F: FnMut((ConnectivityRuleIdentifier, ConnectivityRuleContainerEnum<FIQ>))
{
    adder(ConnectivityRuleAllToAll::init_id_and_container());
    // TODO add other innate connectivity rules as they get made here
}
