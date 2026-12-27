use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::feagi_id::feagi_id;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SynaptogenesisTag;
use serde::{Deserialize, Serialize};

#[cfg(feature = "alloc")]
pub mod connectivity_rule;
#[cfg(feature = "alloc")]

/// Defines a directional mapping between 2 dimensional cortical areas (or to itself)
#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq, ::serde::Serialize, ::serde::Deserialize)]
pub struct CorticalMappingVoxelToVoxelIdentifier {
    pub source: CorticalIdentifier,
    pub destination: CorticalIdentifier,
}

feagi_id! {
    /// Defines a specific mapping entry within the mapping between 2 cortical areas
    pub MappingEntryID: 8,
    random,
    base64 = Base64EncodedMappingEntryID,
}

#[cfg(feature = "std")]
pub mod container {
    use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::ConnectivityRuleIdentifier;
    use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::MappingEntryID;
    use crate::feagi_genome::basis::modulator::ModulatorID;
    use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
    use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
    use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
    use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SynaptogenesisTag;
    use serde::{Deserialize, Serialize};
    use std::collections::HashMap;

    /// Stores cortical mappings between dimensional voxel areas. Generic'd by SYN to control what
    /// synaptogenesis (generator, storage, or either)
    #[derive(Serialize, Deserialize)]
    #[serde(bound(serialize = "SMV2VData<SYN>: Serialize", deserialize = "SMV2VData<SYN>: Deserialize<'de>"))]
    pub struct CorticalMappingVoxelToVoxelContainer<FIQ: FeagiIndexQuantization, SYN: SynaptogenesisTag<FIQ>> {
        mappings: HashMap<MappingEntryID, CorticalMappingEntryContainer<FIQ, SYN>>,
    }

    impl<FIQ: FeagiIndexQuantization, SYN: SynaptogenesisTag<FIQ>> CorticalMappingVoxelToVoxelContainer<FIQ, SYN> {
        pub fn new(mappings: HashMap<MappingEntryID, CorticalMappingEntryContainer<FIQ, SYN>>) -> Self {
            // TODO enforce no empty
            Self { mappings }
        }

        pub fn get_mappings(&self) -> &HashMap<MappingEntryID, CorticalMappingEntryContainer<FIQ, SYN>> {
            &self.mappings
        }

        pub(in crate::feagi_genome) fn get_mappings_mut(&mut self) -> &mut HashMap<MappingEntryID, CorticalMappingEntryContainer<FIQ, SYN>> {
            &mut self.mappings
        }

        pub(in crate::feagi_genome) fn into_mappings(self) -> HashMap<MappingEntryID, CorticalMappingEntryContainer<FIQ, SYN>> {
            self.mappings
        }

        pub fn contains(&self, mapping: &MappingEntryID) -> bool {
            self.mappings.contains_key(mapping)
        }

        pub fn is_empty(&self) -> bool {
            self.mappings.is_empty()
        }

        pub(in crate::feagi_genome) fn new_empty() -> Self {
            Self { mappings: HashMap::new() }
        }

        /// Converts the synaptogenesis of every mapping entry, keeping their IDs and connectivity rules
        pub(in crate::feagi_genome) fn convert_synaptogenesis<To: SynaptogenesisTag<FIQ>>(
            self,
            convert: impl Fn(SMV2VData<SYN>) -> SMV2VData<To>,
        ) -> CorticalMappingVoxelToVoxelContainer<FIQ, To> {
            CorticalMappingVoxelToVoxelContainer {
                mappings: self
                    .mappings
                    .into_iter()
                    .map(|(id, entry)| {
                        (id, CorticalMappingEntryContainer::new(entry.connectivity_rule_id, convert(entry.synapse_model_parameters), entry.delay, entry.modulators))
                    })
                    .collect(),
            }
        }
    }

    impl<FIQ: FeagiIndexQuantization, SYN: SynaptogenesisTag<FIQ>> Clone for CorticalMappingVoxelToVoxelContainer<FIQ, SYN>
    where
        SMV2VData<SYN>: Clone,
    {
        fn clone(&self) -> Self {
            Self {
                mappings: self.mappings.clone(),
            }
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

    // TODO make this hashable for comparisons, this is a legacy requirement only!

    /// A singular entry of `CorticalMappingVoxelToVoxel`
    #[derive(Serialize, Deserialize)] // TODO PartialEq / hash (needed to update mappings)
    #[serde(bound(serialize = "SMV2VData<SYN>: Serialize", deserialize = "SMV2VData<SYN>: Deserialize<'de>"))]
    pub struct CorticalMappingEntryContainer<FIQ: FeagiIndexQuantization, SYN: SynaptogenesisTag<FIQ>> {
        connectivity_rule_id: ConnectivityRuleIdentifier,
        synapse_model_parameters: SMV2VData<SYN>,
        /// How many bursts after its source fired the output of the synapses arrives
        delay: SynapticDelay,
        /// The modulators that act on it, in the order their effects are combined
        modulators: Vec<ModulatorID>,
        #[serde(skip)]
        _p: core::marker::PhantomData<FIQ>,
    }


    impl<FIQ: FeagiIndexQuantization, SYN: SynaptogenesisTag<FIQ>> CorticalMappingEntryContainer<FIQ, SYN> {
        pub fn new(
            connectivity_rule_id: ConnectivityRuleIdentifier,
            synapse_model_parameters: SMV2VData<SYN>,
            delay: SynapticDelay,
            modulators: Vec<ModulatorID>,
        ) -> Self {
            Self {
                connectivity_rule_id,
                synapse_model_parameters,
                delay,
                modulators,
                _p: Default::default()
            }
        }

        pub fn connectivity_rule_id(&self) -> ConnectivityRuleIdentifier {
            self.connectivity_rule_id
        }

        pub fn synapse_model_parameters(&self) -> &SMV2VData<SYN> {
            &self.synapse_model_parameters
        }

        pub fn delay(&self) -> SynapticDelay {
            self.delay
        }

        /// The modulators that act on it, in the order their effects are combined
        pub fn modulators(&self) -> &[ModulatorID] {
            &self.modulators
        }

        pub(in crate::feagi_genome) fn set_modulators(&mut self, modulators: Vec<ModulatorID>) {
            self.modulators = modulators;
        }

        pub(in crate::feagi_genome) fn into_synapse_model_parameters(self) -> SMV2VData<SYN> {
            self.synapse_model_parameters
        }
    }

    impl<FIQ: FeagiIndexQuantization, SYN: SynaptogenesisTag<FIQ>> CorticalMappingEntryContainer<FIQ, SYN> {}

    impl<FIQ: FeagiIndexQuantization, SYN: SynaptogenesisTag<FIQ>> Clone for CorticalMappingEntryContainer<FIQ, SYN>
    where
        SMV2VData<SYN>: Clone,
    {
        fn clone(&self) -> Self {
            Self {
                connectivity_rule_id: self.connectivity_rule_id.clone(),
                synapse_model_parameters: self.synapse_model_parameters.clone(),
                delay: self.delay,
                modulators: self.modulators.clone(),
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
                .field("delay", &self.delay)
                .field("modulators", &self.modulators)
                .finish()
        }
    }
}
