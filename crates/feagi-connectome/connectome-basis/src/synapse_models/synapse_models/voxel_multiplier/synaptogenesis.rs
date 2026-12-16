//! How the scratch data of `VoxelMultiplier` synapses is generated. Not yet reachable through
//! `SynapseModel`, which has no `SynaptogenesisScratchDefaults` associated type: pass it as the
//! `SD` of `SynaptogenesisMethod::spawn_synapse_data_at`

use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::synapse_basis::synaptogenesis::scratch_defaults::SynaptogenesisScratchDefaults;
use crate::synapse_models::synapse_basis::synaptogenesis::{DestinationLayoutOf, SourceLayoutOf, SynapseNeuronIndexPair};
use crate::synapse_models::synapse_basis::wrapped_indexing::AxonBundleLocalSynapseIndex;
use crate::synapse_models::synapse_models::voxel_multiplier::SMVoxelMultiplierTrait;
use core::marker::PhantomData;

//region Scratch Defaults

/// Generates the scratch data of `VoxelMultiplier` synapses
#[derive(Clone, Debug)]
pub struct VoxelMultiplierScratchDefaults<FIQ, SM>(PhantomData<fn() -> (FIQ, SM)>);

impl<FIQ, SM> SynaptogenesisScratchDefaults<FIQ, SM> for VoxelMultiplierScratchDefaults<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: SMVoxelMultiplierTrait,
{
    fn static_get_axon_bundle_scratch(
        _source_layout: &SourceLayoutOf<FIQ, SM>,
        _destination_layout: &DestinationLayoutOf<FIQ, SM>,
        _axon_bundle_properties: &SM::AxonBundleDataProperties,
        _axon_bundle_internal: &SM::AxonBundleDataInternal,
    ) -> SM::AxonBundleDataScratch {
        SM::AxonBundleDataScratch::default() // no fields
    }

    fn static_get_synapse_scratch(
        _index: &AxonBundleLocalSynapseIndex<FIQ::SynapseIndexCountQuant>,
        _neuron_pair: &SynapseNeuronIndexPair<FIQ>,
        _source_layout: &SourceLayoutOf<FIQ, SM>,
        _destination_layout: &DestinationLayoutOf<FIQ, SM>,
        _internal_synapse_data: &SM::SynapseDataInternal,
    ) -> SM::SynapseDataScratch {
        SM::SynapseDataScratch::default() // no fields
    }
}

//endregion
