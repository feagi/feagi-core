use serde::{Deserialize, Serialize};
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::SynapseModelParameters;
use crate::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::synapse_models::voxel_to_voxel::voxel_to_voxel_connectivity_rule_generator::VoxelToVoxelConnectivityRuleGeneratorEnum;
use crate::synapse_models::voxel_to_voxel::VoxelToVoxelSynapseModelDefinition;
use crate::synapse_models::wrapped_indexing::AxonBundleLocalSynapseCount;

/// The minimum needed to rebuild a voxel mapping entry directly as it was.
pub struct VoxelToVoxelSynaptogenesisStorage<FIQ: FeagiIndexQuantization, SM: VoxelToVoxelSynapseModelDefinition> {
    synapse_internal_data: VoxelToVoxelSynapseInternalStorage<SM>,
    connectivity_rule_generator: VoxelToVoxelConnectivityRuleGeneratorEnum<FIQ>,
    axon_bundle_properties: SM::AxonBundleDataProperties,
    axon_bundle_internal: SM::AxonBundleDataInternal,
    axon_bundle_scratch: SM::AxonBundleDataScratch,
    axon_bundle_variance: SM::AxonBundleDataVariance,
}

// TODO ensure lengths of internal data and what is produced match

impl<FIQ: FeagiIndexQuantization, SM: VoxelToVoxelSynapseModelDefinition> VoxelToVoxelSynaptogenesisStorage<FIQ, SM> {
    pub fn new(
        synapse_internal_data: VoxelToVoxelSynapseInternalStorage<SM>,
        connectivity_rule_generator: VoxelToVoxelConnectivityRuleGeneratorEnum<FIQ>,
        axon_bundle_properties: SM::AxonBundleDataProperties,
        axon_bundle_internal: SM::AxonBundleDataInternal,
        axon_bundle_scratch: SM::AxonBundleDataScratch,
        axon_bundle_variance: SM::AxonBundleDataVariance,
    ) -> Self {
        Self {
            synapse_internal_data,
            connectivity_rule_generator,
            axon_bundle_properties,
            axon_bundle_internal,
            axon_bundle_scratch,
            axon_bundle_variance,
        }
    }
}

impl<FIQ: FeagiIndexQuantization, SM: VoxelToVoxelSynapseModelDefinition>
VoxelToVoxelSynaptogenesis<FIQ, SM> for
VoxelToVoxelSynaptogenesisStorage<FIQ, SM>
{
    fn get_number_synapses_to_allocate(&self) -> AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant> {
        todo!()
    }

    fn axon_bundle_properties(&self) -> &SM::AxonBundleDataProperties {
        todo!()
    }

    fn axon_bundle_internal(&self) -> &SM::AxonBundleDataInternal {
        todo!()
    }

    fn axon_bundle_scratch(&self) -> &SM::AxonBundleDataScratch {
        todo!()
    }

    fn axon_bundle_variance(&self) -> &SM::AxonBundleDataVariance {
        todo!()
    }

    fn has_synapse_internal_data() -> bool {
        todo!()
    }

    fn has_synapse_scratch_data() -> bool {
        todo!()
    }

    fn has_synapse_variance_data() -> bool {
        todo!()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VoxelToVoxelSynapseInternalStorage<SM: VoxelToVoxelSynapseModelDefinition>(pub Vec<SM::SynapseDataInternal>);

impl<SM: VoxelToVoxelSynapseModelDefinition> SynapseModelParameters<SM> for VoxelToVoxelSynapseInternalStorage<SM> {

}


