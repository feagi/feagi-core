use serde::de::DeserializeOwned;
use serde::Serialize;
use crate::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::voxel_to_voxel_connectivity_rule_generator::VoxelToVoxelGeneratedSynapseMapping;
use crate::synapse_models::voxel_to_voxel::VoxelToVoxelSynapseModelDefinition;

//region Synapse Spawner Function
pub trait VoxelToVoxelSynapseDataFunction<FIQ, SM>:
Clone + core::fmt::Debug + Send + Sync + Default + Serialize + DeserializeOwned + Sized
where
    FIQ: FeagiIndexQuantization,
    SM: VoxelToVoxelSynapseModelDefinition,
{
    /// This function only runs if this is true, otherwise both internal and
    /// scratch data are assumed empty and skipped
    const HAS_INTERNAL_OR_SCRATCH_DATA: bool = true;

    fn generate_synapse(
        synapse_mapping: VoxelToVoxelGeneratedSynapseMapping<FIQ>,
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
    ) -> (SM::SynapseDataInternal, SM::SynapseDataScratch);
}

impl<FIQ, SM> VoxelToVoxelSynapseDataFunction<FIQ, SM> for ()
where
    FIQ: FeagiIndexQuantization,
    SM: VoxelToVoxelSynapseModelDefinition<SynapseDataInternal = (), SynapseDataScratch = ()>,
{
    const HAS_INTERNAL_OR_SCRATCH_DATA: bool = false;

    fn generate_synapse(
        _synapse_mapping: VoxelToVoxelGeneratedSynapseMapping<FIQ>,
        _source_layout: NeuronLayoutVoxel<FIQ>,
        _destination_layout: NeuronLayoutVoxel<FIQ>,
    ) -> (SM::SynapseDataInternal, SM::SynapseDataScratch) {
        ((), ())
    }
}

//endregion

//region Synapse Variance Function

pub trait VoxelToVoxelSynapseVarianceFunction<FIQ, SM>:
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

impl<FIQ, SM> VoxelToVoxelSynapseVarianceFunction<FIQ, SM> for ()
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
