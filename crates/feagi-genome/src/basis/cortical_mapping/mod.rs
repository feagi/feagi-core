//! Cortical Mappings describe how neurons of one cortical area connect to another. They are
//! quite diverse in implementation, so 

pub mod voxel_to_voxel;



use std::fmt::Debug;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use feagi_basis::feagi_basis_proc_common::feagi_id;
use feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutTag;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::cortical_area::CorticalSubType;





/*

//region Identifiers


feagi_id! {
    /// Defines a specific mapping entry within the mapping between 2 cortical areas
    pub MappingEntryID: 8,
    random,
    base64 = Base64EncodedMappingEntryID,
}

/// Defines a directional mapping between 2 cortical areas (or to itself)
#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq, ::serde::Serialize, ::serde::Deserialize)]
pub struct CorticalMappingID {
    pub source: CorticalIdentifier,
    pub destination: CorticalIdentifier,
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