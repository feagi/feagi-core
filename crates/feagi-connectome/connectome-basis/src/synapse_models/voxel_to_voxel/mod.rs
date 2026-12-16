use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::{SynapseModelDefinition, SynapseModelParameters};
use crate::synapse_models::voxel_to_voxel::synaptogenesis::synapse_functions::{VoxelToVoxelSynapseDataFunction, VoxelToVoxelSynapseVarianceFunction};
use crate::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::synapse_models::voxel_to_voxel::voxel_to_voxel_connectivity_rule_generator::VoxelToVoxelConnectivityRuleGeneratorEnum;

pub mod voxel_to_voxel_connectivity_rule_generator;
pub mod synaptogenesis;

/// Synapse Model Definition type for all synapse models that map voxel cortical areas to
/// voxel cortical areas
pub trait VoxelToVoxelSynapseModelDefinition: SynapseModelDefinition {

    /// The axon bundle level data that should be exposed to genome developers. Not mutable during
    /// axon bundle  processing
    type AxonBundleDataProperties: SynapseModelParameters<Self>;
    /// The axon bundle level data that is for mutable internal processing, will not be
    /// exposed to genome developers but is saved in the connectome
    type AxonBundleDataInternal: SynapseModelParameters<Self>;
    /// The axon bundle level data that is used for runtime processing, is not exposed to
    /// genome developers nor is it saved (starts clean with every init)
    type AxonBundleDataScratch: SynapseModelParameters<Self>;
    /// Not directly used as an axon bundle level property, but is used to configure `SynapseDataScratch`
    type AxonBundleDataVariance: SynapseModelParameters<Self>;
    
    // NOTE: unlike cortical areas, Neuron models are generally unique their uses, so we dont need
    // to abstract over an external type

    /// The per synapse level data that should be saved to the connectome
    type SynapseDataInternal: SynapseModelParameters<Self>;
    /// The per synapse level data that should not be saved to the connectome
    /// (starts clean with every init)
    type SynapseDataScratch: SynapseModelParameters<Self>;
    /// data that is set per synapse but is calculated by `AxonBundleDataVariance`
    type SynapseDataVariance: SynapseModelParameters<Self>;
    
    /// Used by `VoxelToVoxelSynaptogenesis` to spawn individual synapses sans the variance
    type SynapseDataFunction<FIQ: FeagiIndexQuantization>: VoxelToVoxelSynapseDataFunction<FIQ, Self>;
    /// Used by `VoxelToVoxelSynaptogenesis` to spawn individual synapse variance
    type SynapseVarianceFunction<FIQ: FeagiIndexQuantization>: VoxelToVoxelSynapseVarianceFunction<FIQ, Self>;
    
    /// Spawn default synaptogenesis for this voxel to voxel synapse model
    fn default_voxel_to_voxel_synaptogenesis<FIQ: FeagiIndexQuantization>(connectivity_generator: VoxelToVoxelConnectivityRuleGeneratorEnum<FIQ>)
                                                                          -> VoxelToVoxelSynaptogenesis< // TODO move to enum?
        FIQ, Self, Self::SynapseDataFunction<FIQ>, Self::SynapseVarianceFunction<FIQ>
    >;
}
