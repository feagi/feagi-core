use serde::{Deserialize, Serialize};
use feagi_basis::feagi_id::feagi_id;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::{SynaptogenesisTag};

#[cfg(feature = "alloc")]
pub mod connectivity_rule;

feagi_id! {
    /// Defines a specific mapping entry within the mapping between 2 cortical areas
    pub MappingEntryID: 8,
    random,
    base64 = Base64EncodedMappingEntryID,
}

#[cfg(feature = "std")]
pub mod container {
    use std::collections::HashMap;
    use serde::{Deserialize, Serialize};
    use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
    use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
    use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SynaptogenesisTag;
    use crate::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::ConnectivityRuleIdentifier;
    use crate::basis::cortical_mapping::voxel_to_voxel::MappingEntryID;

    /// Stores cortical mappings between dimensional voxel areas. Generic'd by SYN to control what
    /// synaptogenesis (generator, storage, or either)
    #[derive(Serialize, Deserialize)]
    #[serde(bound(
        serialize = "SMV2VData<SYN>: Serialize",
        deserialize = "SMV2VData<SYN>: Deserialize<'de>"
    ))]
    pub struct CorticalMappingVoxelToVoxelContainer<FIQ: FeagiIndexQuantization, SYN: SynaptogenesisTag<FIQ>> {
        mappings: HashMap<MappingEntryID, CorticalMappingEntryContainer<FIQ, SYN>>
    }

    impl<FIQ: FeagiIndexQuantization, SYN: SynaptogenesisTag<FIQ>> CorticalMappingVoxelToVoxelContainer<FIQ, SYN> {
        pub fn new(mappings: HashMap<MappingEntryID, CorticalMappingEntryContainer<FIQ, SYN>>) -> Self {
            Self { mappings }
        }

        pub fn get_mappings(&self) -> &HashMap<MappingEntryID, CorticalMappingEntryContainer<FIQ, SYN>> {
            &self.mappings
        }

        pub fn get_mappings_mut(&mut self) -> &mut HashMap<MappingEntryID, CorticalMappingEntryContainer<FIQ, SYN>> {
            &mut self.mappings
        }

        pub fn is_empty(&self) -> bool {
            self.mappings.is_empty()
        }
    }

    impl<FIQ: FeagiIndexQuantization, SYN: SynaptogenesisTag<FIQ>> Clone for CorticalMappingVoxelToVoxelContainer<FIQ, SYN>
    where
        SMV2VData<SYN>: Clone,
    {
        fn clone(&self) -> Self {
            Self { mappings: self.mappings.clone() }
        }
    }

    impl<FIQ: FeagiIndexQuantization, SYN: SynaptogenesisTag<FIQ>> core::fmt::Debug for CorticalMappingVoxelToVoxelContainer<FIQ, SYN>
    where
        SMV2VData<SYN>: core::fmt::Debug,
    {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.debug_struct("CorticalMappingVoxelToVoxelContainer")
                .field("mappings", &self.mappings)
                .finish()
        }
    }


    /// A singular entry of `CorticalMappingVoxelToVoxel`
    #[derive(Serialize, Deserialize)] // TODO PartialEq / hash (needed to update mappings)
    #[serde(bound(
        serialize = "SMV2VData<SYN>: Serialize",
        deserialize = "SMV2VData<SYN>: Deserialize<'de>"
    ))]
    pub struct CorticalMappingEntryContainer<FIQ: FeagiIndexQuantization, SYN: SynaptogenesisTag<FIQ>> {
        connectivity_rule_id: ConnectivityRuleIdentifier,
        synapse_model_parameters: SMV2VData<SYN>,
        #[serde(skip)]
        _p: core::marker::PhantomData<FIQ>
    }

    impl<FIQ: FeagiIndexQuantization, SYN: SynaptogenesisTag<FIQ>> Clone for CorticalMappingEntryContainer<FIQ, SYN>
    where
        SMV2VData<SYN>: Clone,
    {
        fn clone(&self) -> Self {
            Self {
                connectivity_rule_id: self.connectivity_rule_id.clone(),
                synapse_model_parameters: self.synapse_model_parameters.clone(),
                _p: core::marker::PhantomData,
            }
        }
    }

    impl<FIQ: FeagiIndexQuantization, SYN: SynaptogenesisTag<FIQ>> core::fmt::Debug for CorticalMappingEntryContainer<FIQ, SYN>
    where
        SMV2VData<SYN>: core::fmt::Debug,
    {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.debug_struct("CorticalMappingEntryContainer")
                .field("connectivity_rule_id", &self.connectivity_rule_id)
                .field("synapse_model_parameters", &self.synapse_model_parameters)
                .finish()
        }
    }
}











