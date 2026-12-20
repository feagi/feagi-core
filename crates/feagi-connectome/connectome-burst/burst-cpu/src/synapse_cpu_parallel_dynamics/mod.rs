pub mod voxel_multiplier;
pub mod voxel_plastic;

use connectome_basis::spike_train::SpikeTrain;
use connectome_basis::modulation::MappingModulation;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseIndex, SynapseV2VModelDefinition};
use feagi_basis::neurons::CorticalAreaNeuronPotential;
use feagi_basis::prelude::QuantizedDecimalUnwrappedTrait;
use feagi_basis::BurstIndex;

// TODO should we also have BurstDelta in here?

/// Marker type the CPU parallel burst engine implements per synapse model dynamics on. `Kind` is
/// the `SM*QuantKind` of the synapse model, so each model gets one implementation generic over its
/// quantizations
pub struct CPUParallelSynapseDynamics<FIQ: FeagiIndexQuantization, Kind>(core::marker::PhantomData<(FIQ, Kind)>);

/// What decides if and how strongly an axon bundle learns in a burst, apart from its own data
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxonBundleLearningInputs {
    /// From what fired in the burst before
    pub modulation: MappingModulation,
    /// For how many bursts it is known which neurons fired, the current one included
    pub bursts_recorded: u32,
}

/// Per voxel to voxel synapse model dynamics for the CPU parallel burst engine
pub trait SynapseCPUParallelDynamics<FIQ, SM> // TODO : SynapseBurstEngineDynamics<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: SynapseV2VModelDefinition,
{
    /// Called per axon bundle, before any of its synapses are processed
    fn process_model_axon_bundle_dynamics(
        burst_index: &BurstIndex,
        learning: &AxonBundleLearningInputs,
        axon_bundle_properties: &SM::AxonBundleDataProperties,
        axon_bundle_internal: &mut SM::AxonBundleDataInternal,
        axon_bundle_scratch: &mut SM::AxonBundleDataScratch,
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
        synapse_internal: &mut SM::SynapseDataInternal,
        synapse_scratch: &mut SM::SynapseDataScratch,
        synapse_variance: &SM::SynapseDataVariance,
    ); // No return type

    /// If the synapses of an axon bundle learn in this burst. Only asked for trainable models, before
    /// anything is looked up that only learning needs
    fn is_axon_bundle_learning(_axon_bundle_scratch: &SM::AxonBundleDataScratch) -> bool {
        false
    }

    /// Called per synapse of an axon bundle that learns in this burst, no matter if its source neuron
    /// fired. Runs after the synapse passed on what it got, so changes show from the next burst on
    fn process_model_synapse_learning(
        _source: SpikeTrain<'_>,
        _destination: SpikeTrain<'_>,
        _axon_bundle_scratch: &SM::AxonBundleDataScratch,
        _synapse_internal: &mut SM::SynapseDataInternal,
    ) {
    }
}
