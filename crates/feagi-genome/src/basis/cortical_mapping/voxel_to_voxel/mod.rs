use std::collections::HashMap;
use serde::{Deserialize, Serialize};
use feagi_basis::feagi_id::feagi_id;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::{SynaptogenesisTag};
use crate::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::ConnectivityRuleIdentifier;

#[cfg(feature = "std")]
pub mod connectivity_rule;

pub mod implementations;


feagi_id! {
    /// Defines a specific mapping entry within the mapping between 2 cortical areas
    pub MappingEntryID: 8,
    random,
    base64 = Base64EncodedMappingEntryID,
}

/// Stores cortical mappings between dimensional voxel areas
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct CorticalMappingVoxelToVoxelContainer<FIQ: FeagiIndexQuantization, SYN: SynaptogenesisTag<FIQ>> {
    mappings: HashMap<MappingEntryID, CorticalMappingEntryContainer<FIQ, SYN>>
}



/// A singular entry of `CorticalMappingVoxelToVoxel`
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct CorticalMappingEntryContainer<FIQ: FeagiIndexQuantization, SYN: SynaptogenesisTag<FIQ>> {
    connectivity_rule_id: ConnectivityRuleIdentifier,
    synapse_model_parameters: SMV2VData<SYN>,
    #[serde(skip)]
    _p: core::marker::PhantomData<FIQ>
}












