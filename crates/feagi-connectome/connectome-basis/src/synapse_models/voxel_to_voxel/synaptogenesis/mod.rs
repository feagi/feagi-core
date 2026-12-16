pub mod synapse_functions;

use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::synaptogenesis::synapse_functions::{VoxelToVoxelSynapseDataFunction, VoxelToVoxelSynapseVarianceFunction};
use crate::synapse_models::voxel_to_voxel::voxel_to_voxel_connectivity_rule_generator::{VoxelToVoxelConnectivityRuleGeneratorEnum, };
use crate::synapse_models::voxel_to_voxel::VoxelToVoxelSynapseModelDefinition;
use crate::synapse_models::wrapped_indexing::{AxonBundleLocalSynapseCount};


//region Spawner
pub struct VoxelToVoxelSynaptogenesis<FIQ, SM, SSF, SVF>
where
    FIQ: FeagiIndexQuantization,
    SM: VoxelToVoxelSynapseModelDefinition,
    SSF: VoxelToVoxelSynapseDataFunction<FIQ, SM>,
    SVF: VoxelToVoxelSynapseVarianceFunction<FIQ, SM>,
{
    connectivity_rule_generator: VoxelToVoxelConnectivityRuleGeneratorEnum<FIQ>,
    axon_bundle_properties: SM::AxonBundleDataProperties,
    axon_bundle_internal: SM::AxonBundleDataInternal,
    axon_bundle_scratch: SM::AxonBundleDataScratch,
    axon_bundle_variance: SM::AxonBundleDataVariance,
    _p: core::marker::PhantomData<(SM, SSF, SVF)>,
}

impl<FIQ, SM, SSF, SVF> VoxelToVoxelSynaptogenesis<FIQ, SM, SSF, SVF>
where
    FIQ: FeagiIndexQuantization,
    SM: VoxelToVoxelSynapseModelDefinition,
    SSF: VoxelToVoxelSynapseDataFunction<FIQ, SM>,
    SVF: VoxelToVoxelSynapseVarianceFunction<FIQ, SM>,
{
    pub fn new(
        connectivity_rule_generator: VoxelToVoxelConnectivityRuleGeneratorEnum<FIQ>,
        axon_bundle_properties: SM::AxonBundleDataProperties,
        axon_bundle_internal: SM::AxonBundleDataInternal,
        axon_bundle_scratch: SM::AxonBundleDataScratch,
        axon_bundle_variance: SM::AxonBundleDataVariance,
    ) -> Self {
        Self {
            connectivity_rule_generator,
            axon_bundle_properties,
            axon_bundle_internal,
            axon_bundle_scratch,
            axon_bundle_variance,
            _p: Default::default(),
        }
    }
    
    pub fn get_number_synapses_to_allocate(&self) -> AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant> {
        self.connectivity_rule_generator.number_of_neuron_pairs()
    }
    
    pub fn axon_bundle_properties(&self) -> &SM::AxonBundleDataProperties {
        &self.axon_bundle_properties
    }

    pub fn axon_bundle_internal(&self) -> &SM::AxonBundleDataInternal {
        &self.axon_bundle_internal
    }

    pub fn axon_bundle_scratch(&self) -> &SM::AxonBundleDataScratch {
        &self.axon_bundle_scratch
    }

    pub fn axon_bundle_variance(&self) -> &SM::AxonBundleDataVariance {
        &self.axon_bundle_variance
    }
    
    pub fn has_synapse_internal_or_scratch_data() -> bool {
        SSF::HAS_INTERNAL_OR_SCRATCH_DATA
    }
    
    pub fn has_synapse_variance_data() -> bool {
        SVF::HAS_VARIANCE
    }
    
    // TODO iter over
}
//endregion

