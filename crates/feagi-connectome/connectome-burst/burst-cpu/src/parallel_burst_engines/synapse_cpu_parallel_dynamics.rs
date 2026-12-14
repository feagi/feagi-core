use feagi_basis::BurstIndex;
use feagi_basis::neurons::CorticalAreaNeuronPotential;
use feagi_basis::prelude::QuantizedDecimalUnwrappedTrait;
use connectome_basis::quantization_levels::{FeagiIndexQuantization};
use connectome_basis::synapse_model::{SynapseBurstEngineDynamics, SynapseModel};
use connectome_basis::synapse_model::wrapped_indexing::{AxonBundleLocalSynapseIndex};

// TODO should we also have BurstDelta in here?

pub trait SynapseCPUParallelDynamics<FIQ, SM>: SynapseBurstEngineDynamics<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: SynapseModel
{

    /// Called per axon bundle before the synapse call
    fn process_model_axon_bundle_dynamics<
        IncomingQuant: QuantizedDecimalUnwrappedTrait,
        OutgoingQuant: QuantizedDecimalUnwrappedTrait
    > (
        burst_index: &BurstIndex,
        axon_bundle_data: (
            &SM::AxonBundleDataProperties,
            &mut SM::AxonBundleDataInternal,
            &mut SM::AxonBundleDataScratch,
        )
    ); // no return type

    fn process_model_synapse_dynamics<
        IncomingQuant: QuantizedDecimalUnwrappedTrait,
        OutgoingQuant: QuantizedDecimalUnwrappedTrait
    > (
        incoming_potential: &CorticalAreaNeuronPotential<IncomingQuant>,
        outgoing_potential: &mut CorticalAreaNeuronPotential<IncomingQuant>,
        burst_index: &BurstIndex,
        synapse_linear_index: &AxonBundleLocalSynapseIndex<FIQ::SynapseIndexCountQuant>,
        axon_bundle_data: (
            &SM::AxonBundleDataProperties,
            &SM::AxonBundleDataInternal,
            &SM::AxonBundleDataScratch,
        ),
        synapse_data: (
            &mut SM::SynapseDataInternal,
            &mut SM::SynapseDataScratch,
        )
    ); // No return type




}