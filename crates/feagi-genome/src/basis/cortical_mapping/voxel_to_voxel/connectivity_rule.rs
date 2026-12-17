/*
pub mod all_to_all;
pub mod all_to_voxel;
pub mod known_list;
pub mod pattern;
pub mod single_voxel;
pub mod vector;
pub mod voxel_to_all;

 */

// TODO maybe rename Innate to system? Built-In?

//region Identifier

use std::fmt::Debug;
use serde::{Deserialize, Serialize};
use serde::de::DeserializeOwned;
use feagi_basis::feagi_basis_proc_common::feagi_id;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapper, ConnectivityRuleMapperInitError, ConnectivityRuleMapperInitParameters, ConnectivityRuleMapperUserDefined};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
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

pub trait ConnectivityRuleMappingContainer<FIQ: FeagiIndexQuantization>: Clone + Debug + Serialize + DeserializeOwned {
    /// The mapping function that actually maps the voxel to voxel synapses
    type Mapper: ConnectivityRuleMapper<FIQ>;

    /// Get the name of this connectivity rule
    fn get_name(&self) -> &str;

    /// Get the description of this connectivity rule
    fn get_description(&self) -> &str;

    /// If true, then this connectivity rule is universally available to all genomes, has
    /// no parameters, and
    fn is_innate() -> bool {
        <Self::Mapper as ConnectivityRuleMapper<FIQ>>::InitParameters::IS_INNATE
    }

    /// Spawn a mapper used by connectome to actually create the synapse neuron pairings
    fn spawn_mapper(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        parameters: <Self::Mapper as ConnectivityRuleMapper<FIQ>>::InitParameters,
    ) -> Result<Self::Mapper, ConnectivityRuleMapperInitError>;
}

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

    pub fn edit_metadata(&mut self) -> &GenomeObjectMetadata {
        &mut self.metadata
    }
}

impl<FIQ, CRM> ConnectivityRuleMappingContainer<FIQ> for ConnectivityRuleMappingUserContainer<FIQ, CRM>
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

//region Built-In Connectivity Rules

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConnectivityRuleMappingInnateAllToAll;

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMappingContainer<FIQ> for ConnectivityRuleMappingInnateAllToAll {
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





