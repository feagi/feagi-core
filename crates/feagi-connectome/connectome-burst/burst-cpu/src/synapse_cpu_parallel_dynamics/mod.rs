pub mod voxel_multiplier;

use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::synapse_models::voxel_to_voxel::VoxelToVoxelSynapseModelDefinition;
use connectome_basis::synapse_models::wrapped_indexing::AxonBundleLocalSynapseIndex;
use connectome_basis::synapse_models::SynapseBurstEngineDynamics;
use feagi_basis::neurons::CorticalAreaNeuronPotential;
use feagi_basis::prelude::QuantizedDecimalUnwrappedTrait;
use feagi_basis::BurstIndex;

// TODO should we also have BurstDelta in here?

/// Marker type the CPU parallel burst engine implements per synapse model dynamics on. `Kind` is
/// the `SM*QuantKind` of the synapse model, so each model gets one implementation generic over its
/// quantizations
pub struct CPUParallelSynapseDynamics<FIQ: FeagiIndexQuantization, Kind>(core::marker::PhantomData<(FIQ, Kind)>);

/// Per voxel to voxel synapse model dynamics for the CPU parallel burst engine
pub trait SynapseCPUParallelDynamics<FIQ, SM>: SynapseBurstEngineDynamics<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: VoxelToVoxelSynapseModelDefinition,
{
    /// Called per axon bundle, before any of its synapses are processed
    fn process_model_axon_bundle_dynamics(
        burst_index: &BurstIndex,
        axon_bundle_properties: &SM::AxonBundleDataProperties,
        axon_bundle_internal: &mut SM::AxonBundleDataInternal,
        axon_bundle_scratch: &mut SM::AxonBundleDataScratch,
    ); // no return type

    /// Called per synapse whose source neuron fired. Adds the contribution of the synapse to
    /// `destination_potential`, which accumulates the incoming potential of the destination neuron
    /// across all synapses targeting it
    fn process_model_synapse_dynamics<
        SourceQuant: QuantizedDecimalUnwrappedTrait,
        DestinationQuant: QuantizedDecimalUnwrappedTrait,
    >(
        // The outgoing (post PSP processing) potential of the firing source neuron
        source_potential: &CorticalAreaNeuronPotential<SourceQuant>,
        destination_potential: &mut CorticalAreaNeuronPotential<DestinationQuant>,
        burst_index: &BurstIndex,
        synapse_index: &AxonBundleLocalSynapseIndex<FIQ::SynapseIndexCountQuant>,
        axon_bundle_properties: &SM::AxonBundleDataProperties,
        axon_bundle_internal: &SM::AxonBundleDataInternal,
        axon_bundle_scratch: &SM::AxonBundleDataScratch,
        synapse_internal: &mut SM::SynapseDataInternal,
        synapse_scratch: &mut SM::SynapseDataScratch,
        synapse_variance: &SM::SynapseDataVariance,
    ); // No return type
}
