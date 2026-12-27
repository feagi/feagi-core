//! Cortical Mappings describe how neurons of one cortical area connect to another. 
pub mod voxel_to_voxel;
pub mod learned_mapping;
pub mod memory_input;

use std::collections::HashSet;
use std::fmt::Debug;
use std::hash::{Hash, Hasher};
use serde::{Deserialize, Serialize};
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;



/// An end of a cortical mapping, for errors to say which one they are about
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MappingEnd {
    Source,
    Destination,
}

impl core::fmt::Display for MappingEnd {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            MappingEnd::Source => f.write_str("source"),
            MappingEnd::Destination => f.write_str("destination"),
        }
    }
}

// NOTE: Due to the extreme differences between cortical mapping types, do not consolidate them
// via shared traits accessors

/*

/// Defines a mapping where multiple cortical areas feed into a single one
#[derive(Debug, Clone, PartialEq, Eq, ::serde::Serialize, ::serde::Deserialize)]
pub struct CorticalMappingConsolidatingID {
    pub sources: HashSet<CorticalIdentifier>,
    pub destination: CorticalIdentifier
}

impl Hash for CorticalMappingConsolidatingID {
    fn hash<H: Hasher>(&self, state: &mut H) {
        todo!()
    }
}


 */


// I dont think this actually makes sense to have???
/*

#[cfg(feature = "std")]
pub mod container {
    use serde::{Deserialize, Serialize};
    use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
    use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
    use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SynaptogenesisTag;
    use crate::basis::cortical_mapping::voxel_to_voxel::container::CorticalMappingVoxelToVoxelContainer;

    #[derive(Serialize, Deserialize)]
    #[serde(bound(
        serialize = "SMV2VData<SYN>: Serialize",
        deserialize = "SMV2VData<SYN>: Deserialize<'de>"
    ))]
    pub enum CorticalMappingContainerEnum<FIQ: FeagiIndexQuantization, SYN: SynaptogenesisTag<FIQ>> {
        VoxelToVoxel(CorticalMappingVoxelToVoxelContainer<FIQ, SYN>)
    }

    impl<FIQ: FeagiIndexQuantization, SYN: SynaptogenesisTag<FIQ>> Clone for CorticalMappingContainerEnum<FIQ, SYN>
    where
        SMV2VData<SYN>: Clone,
    {
        fn clone(&self) -> Self {
            match self {
                Self::VoxelToVoxel(v) => Self::VoxelToVoxel(v.clone()),
            }
        }
    }

    impl<FIQ: FeagiIndexQuantization, SYN: SynaptogenesisTag<FIQ>> core::fmt::Debug for CorticalMappingContainerEnum<FIQ, SYN>
    where
        SMV2VData<SYN>: core::fmt::Debug,
    {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            match self {
                Self::VoxelToVoxel(v) => f.debug_tuple("VoxelToVoxel").field(v).finish(),
            }
        }
    }
}


 */
