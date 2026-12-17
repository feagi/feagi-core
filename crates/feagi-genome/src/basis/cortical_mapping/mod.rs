//! Cortical Mappings describe how neurons of one cortical area connect to another. 
pub mod voxel_to_voxel;

use std::fmt::Debug;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use feagi_basis::feagi_basis_proc_common::feagi_id;
use feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutTag;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::cortical_area::CorticalSubType;
use crate::basis::cortical_mapping::voxel_to_voxel::CorticalMappingVoxelToVoxelContainer;
// NOTE: Due to the extreme differences between cortical mapping types, do not consolidate them
// via shared traits accessors

/// Defines a directional mapping between 2 cortical areas (or to itself)
#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq, ::serde::Serialize, ::serde::Deserialize)]
pub struct CorticalMappingID {
    pub source: CorticalIdentifier,
    pub destination: CorticalIdentifier,
}

#[derive(Debug, Clone, ::serde::Serialize, ::serde::Deserialize)]
pub enum CorticalMappingContainerEnum<FIQ: FeagiIndexQuantization> {
    VoxelToVoxel(CorticalMappingVoxelToVoxelContainer<FIQ>)
}


/*

//region Identifiers


feagi_id! {
    /// Defines a specific mapping entry within the mapping between 2 cortical areas
    pub MappingEntryID: 8,
    random,
    base64 = Base64EncodedMappingEntryID,
}



impl CorticalMappingID {
    pub const fn new(source: CorticalIdentifier, destination: CorticalIdentifier) -> Self {
        Self { source, destination }
    }

    pub fn get_source(&self) -> &CorticalIdentifier {
        &self.source
    }

    pub fn get_destination(&self) -> &CorticalIdentifier {
        &self.destination
    }

    /// If the mapping points to itself
    pub fn is_circular(&self) -> bool {
        self.source == self.destination
    }
}

//endregion

pub trait CorticalMapping<FIQ: FeagiIndexQuantization>: Clone + Debug
+ DeserializeOwned + Serialize + Sized {

    /// What neuron layout is supported for the source(s)
    type SupportedSourceNeuronLayout: NeuronLayoutTag;

    /// What neuron layout is supported for the destination(s)
    type SupportedDestinationNeuronLayout: NeuronLayoutTag;
    
}



 */