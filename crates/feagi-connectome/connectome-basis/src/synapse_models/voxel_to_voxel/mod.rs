use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::synaptogenesis::synapse_functions::{
    VoxelToVoxelSynapseInternalGeneration, VoxelToVoxelSynapseScratchGeneration, VoxelToVoxelSynapseVarianceGeneration,
};
use crate::synapse_models::voxel_to_voxel::voxel_to_voxel_connectivity_rule_generator::VoxelToVoxelConnectivityRuleGeneratorEnum;
use crate::synapse_models::{SynapseModelDefinition, SynapseModelParameters};
use synaptogenesis::generator::VoxelToVoxelSynaptogenesisGenerator;

pub mod synaptogenesis;
pub mod voxel_to_voxel_connectivity_rule_generator;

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

    /// Used by `VoxelToVoxelSynaptogenesis` to spawn individual synapse internal data
    type SynapseInternalGeneration<FIQ: FeagiIndexQuantization>: VoxelToVoxelSynapseInternalGeneration<FIQ, Self>;
    /// Used by `VoxelToVoxelSynaptogenesis` to spawn individual synapse scratch data
    type SynapseScratchGeneration<FIQ: FeagiIndexQuantization>: VoxelToVoxelSynapseScratchGeneration<FIQ, Self>;
    /// Used by `VoxelToVoxelSynaptogenesis` to spawn individual synapse variance
    type SynapseVarianceGeneration<FIQ: FeagiIndexQuantization>: VoxelToVoxelSynapseVarianceGeneration<FIQ, Self>;

    /// Spawn default synaptogenesis for this voxel to voxel synapse model
    fn default_voxel_to_voxel_synaptogenesis<FIQ: FeagiIndexQuantization>(
        connectivity_generator: VoxelToVoxelConnectivityRuleGeneratorEnum<FIQ>,
    ) -> VoxelToVoxelSynaptogenesisGenerator<
        // TODO move to enum?
        FIQ,
        Self,
        Self::SynapseInternalGeneration<FIQ>,
    >;
}
