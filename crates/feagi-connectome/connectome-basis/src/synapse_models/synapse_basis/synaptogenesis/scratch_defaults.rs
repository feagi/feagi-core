use crate::synapse_models::synapse_basis::synaptogenesis::{DestinationLayoutOf, SourceLayoutOf, SynapseNeuronIndexPair};
use crate::synapse_models::synapse_basis::wrapped_indexing::AxonBundleLocalSynapseIndex;
use crate::synapse_models::synapse_basis::SynapseModel;
use crate::quantization_levels::FeagiIndexQuantization;

// NOTE: Mirrors `NeurogenesisScratchVarianceDefaults`, without variance as `SynapseModel` has no
// variance data yet

/// Shared static generator for initing scratch data defaults
pub trait SynaptogenesisScratchDefaults<FIQ, SM>: Clone + core::fmt::Debug + Send + Sync
where
    FIQ: FeagiIndexQuantization,
    SM: SynapseModel
{
    fn static_get_axon_bundle_scratch(
        source_layout: &SourceLayoutOf<FIQ, SM>,
        destination_layout: &DestinationLayoutOf<FIQ, SM>,
        axon_bundle_properties: &SM::AxonBundleDataProperties,
        axon_bundle_internal: &SM::AxonBundleDataInternal,
    ) -> SM::AxonBundleDataScratch;

    fn static_get_synapse_scratch(
        index: &AxonBundleLocalSynapseIndex<FIQ::SynapseIndexCountQuant>,
        neuron_pair: &SynapseNeuronIndexPair<FIQ>,
        source_layout: &SourceLayoutOf<FIQ, SM>,
        destination_layout: &DestinationLayoutOf<FIQ, SM>,
        internal_synapse_data: &SM::SynapseDataInternal
    ) -> SM::SynapseDataScratch;
}
