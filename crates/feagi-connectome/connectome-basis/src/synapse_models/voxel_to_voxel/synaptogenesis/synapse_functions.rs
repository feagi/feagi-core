use serde::de::DeserializeOwned;
use serde::Serialize;
use crate::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::voxel_to_voxel_connectivity_rule_generator::VoxelToVoxelGeneratedSynapseMapping;
use crate::synapse_models::voxel_to_voxel::VoxelToVoxelSynapseModelDefinition;


//region Synapse Internal Generation

pub trait VoxelToVoxelSynapseInternalGeneration<FIQ, SM>:
Clone + core::fmt::Debug + Send + Sync + Default + Serialize + DeserializeOwned + Sized
where
    FIQ: FeagiIndexQuantization,
    SM: VoxelToVoxelSynapseModelDefinition,
{
    /// This function only runs if this is true, otherwise Internal is assumed to be
    /// empty units and skipped
    const HAS_INTERNAL: bool = true;

    /// Generates the internal data per synapse
    fn generate_synapse_internal(
        synapse_mapping: &VoxelToVoxelGeneratedSynapseMapping<FIQ>,
        source_layout: &NeuronLayoutVoxel<FIQ>,
        destination_layout: &NeuronLayoutVoxel<FIQ>,
    ) -> SM::SynapseDataInternal;
}

impl<FIQ, SM> VoxelToVoxelSynapseInternalGeneration<FIQ, SM> for ()
where
    FIQ: FeagiIndexQuantization,
    SM: VoxelToVoxelSynapseModelDefinition<SynapseDataInternal = ()>,
{
    const HAS_INTERNAL: bool = false;

    fn generate_synapse_internal(
        _synapse_mapping: &VoxelToVoxelGeneratedSynapseMapping<FIQ>,
        _source_layout: &NeuronLayoutVoxel<FIQ>,
        _destination_layout: &NeuronLayoutVoxel<FIQ>,
    ) -> SM::SynapseDataInternal {
    }
}

//endregion

//region Synapse Scratch Generation

pub trait VoxelToVoxelSynapseScratchGeneration<FIQ, SM>:
Clone + core::fmt::Debug + Send + Sync + Default + Serialize + DeserializeOwned + Sized
where
    FIQ: FeagiIndexQuantization,
    SM: VoxelToVoxelSynapseModelDefinition,
{
    /// This function only runs if this is true, otherwise Scratch is assumed to be
    /// empty units and skipped
    const HAS_SCRATCH: bool = true;

    /// Generates the scratch data per synapse
    fn generate_synapse_scratch(
        synapse_mapping: &VoxelToVoxelGeneratedSynapseMapping<FIQ>,
        source_layout: &NeuronLayoutVoxel<FIQ>,
        destination_layout: &NeuronLayoutVoxel<FIQ>,
    ) -> SM::SynapseDataScratch;
}

impl<FIQ, SM> VoxelToVoxelSynapseScratchGeneration<FIQ, SM> for ()
where
    FIQ: FeagiIndexQuantization,
    SM: VoxelToVoxelSynapseModelDefinition<SynapseDataScratch = ()>,
{
    const HAS_SCRATCH: bool = false;

    fn generate_synapse_scratch(
        _synapse_mapping: &VoxelToVoxelGeneratedSynapseMapping<FIQ>,
        _source_layout: &NeuronLayoutVoxel<FIQ>,
        _destination_layout: &NeuronLayoutVoxel<FIQ>,
    ) -> SM::SynapseDataScratch {
    }
}

//endregion

//region Synapse Variance Generation

pub trait VoxelToVoxelSynapseVarianceGeneration<FIQ, SM>:
Clone + core::fmt::Debug + Send + Sync + Default + Serialize + DeserializeOwned + Sized
where
    FIQ: FeagiIndexQuantization,
    SM: VoxelToVoxelSynapseModelDefinition,
{
    /// This function only runs if this is true, otherwise Variance is assumed to be
    /// empty units and skipped
    const HAS_VARIANCE: bool = true;

    /// Generates the variance data per synapse
    fn generate_synapse_variance(
        synapse_mapping: &VoxelToVoxelGeneratedSynapseMapping<FIQ>,
        source_layout: &NeuronLayoutVoxel<FIQ>,
        destination_layout: &NeuronLayoutVoxel<FIQ>,
        axon_bundle_variance: &SM::AxonBundleDataVariance,
    ) -> SM::SynapseDataVariance;
}

impl<FIQ, SM> VoxelToVoxelSynapseVarianceGeneration<FIQ, SM> for ()
where
    FIQ: FeagiIndexQuantization,
    SM: VoxelToVoxelSynapseModelDefinition<SynapseDataVariance = (),AxonBundleDataVariance=()>,
{
    const HAS_VARIANCE: bool = false;

    fn generate_synapse_variance(
        _synapse_mapping: &VoxelToVoxelGeneratedSynapseMapping<FIQ>,
        _source_layout: &NeuronLayoutVoxel<FIQ>,
        _destination_layout: &NeuronLayoutVoxel<FIQ>,
        _axon_bundle_variance: &SM::AxonBundleDataVariance,
    ) -> SM::SynapseDataVariance {
    }
}

//endregion
