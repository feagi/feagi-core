pub mod plasticity;
pub mod voxel_multiplier;
pub mod voxel_plastic;

use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseIndex, SynapseV2VModelDefinition};
use crate::basis::neurons::CorticalAreaNeuronPotential;
use crate::basis::prelude::QuantizedDecimalUnwrappedTrait;
use crate::basis::BurstIndex;

/// A synapse model with what the CPU engine keeps of an axon bundle of it
pub trait SynapseCPUBundleState: SynapseV2VModelDefinition {
    /// What the CPU engine works out for an axon bundle of this model. Never saved. Starts from its default, and starts again when the
    /// bundle gets other settings. `()` for a model that keeps nothing
    type BundleState: Clone + Default + core::fmt::Debug + PartialEq + Send + Sync;
}

// TODO should we also have BurstDelta in here?

/// Marker type the CPU parallel burst engine implements per synapse model dynamics on. `Kind` is
/// the `SM*QuantKind` of the synapse model, so each model gets one implementation generic over its
/// quantizations
pub struct CPUParallelSynapseDynamics<FIQ: FeagiIndexQuantization, Kind>(core::marker::PhantomData<(FIQ, Kind)>);

/// Per voxel to voxel synapse model dynamics for the CPU parallel burst engine
pub trait SynapseCPUParallelDynamics<FIQ, SM> // TODO : SynapseBurstEngineDynamics<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: SynapseCPUBundleState,
{
    /// Called per axon bundle, before any of its synapses are processed
    fn process_model_axon_bundle_dynamics(
        burst_index: &BurstIndex,
        axon_bundle_properties: &SM::AxonBundleDataProperties,
        axon_bundle_internal: &mut SM::AxonBundleDataInternal,
        axon_bundle_scratch: &mut SM::AxonBundleDataScratch,
        bundle_state: &mut SM::BundleState,
    ); // no return type

    /// Called per synapse whose source neuron fired. Adds the contribution of the synapse to
    /// `destination_potential`, which starts at 0 and is for this synapse alone. The destination neuron
    /// adds those of all its synapses together afterwards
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
        bundle_state: &SM::BundleState,
        synapse_internal: &mut SM::SynapseDataInternal,
        synapse_scratch: &mut SM::SynapseDataScratch,
        synapse_variance: &SM::SynapseDataVariance,
    ); // No return type
}
