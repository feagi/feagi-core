use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::neuron_layout::NeuronLayoutParameters;
use crate::synapse_models::synapse_basis::synaptogenesis::by_generator::{SynaptogenesisByGenerator, SynaptogenesisOtherDataForStorageOf};
use crate::synapse_models::synapse_basis::synaptogenesis::scratch_defaults::SynaptogenesisScratchDefaults;
use crate::synapse_models::synapse_basis::synaptogenesis::validation::SynaptogenesisValidationError;
use crate::synapse_models::synapse_basis::synaptogenesis::{DestinationLayoutOf, SourceLayoutOf, SynapseNeuronIndexPair, SynaptogenesisMethod};
use crate::synapse_models::synapse_basis::wrapped_indexing::{AxonBundleLocalSynapseCount, AxonBundleLocalSynapseIndex};
use crate::synapse_models::synapse_basis::SynapseModel;
use crate::quantization_levels::FeagiIndexQuantization;



/// The saved synapse data of an axon bundle, spawning it as it was. Taken from a running bundle or a
/// file, never from defaults. The neuron indexes and synapse count are checked during validation
#[derive(Clone, Debug, ::serde::Serialize, ::serde::Deserialize)]
// Every field is serializable through the traits of FIQ and SM, not the bounds serde infers
#[serde(bound = "")]
pub struct SynaptogenesisByStorage<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: SynapseModel,
{
    axon_bundle_properties: SM::AxonBundleDataProperties,
    axon_bundle_internal: SM::AxonBundleDataInternal,
    synapses: Vec<(SynapseNeuronIndexPair<FIQ>, SM::SynapseDataInternal)>, // TODO dont use vec!
}

impl<FIQ, SM> SynaptogenesisByStorage<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: SynapseModel,
{
    pub fn new(
        axon_bundle_properties: SM::AxonBundleDataProperties,
        axon_bundle_internal: SM::AxonBundleDataInternal,
        synapses: Vec<(SynapseNeuronIndexPair<FIQ>, SM::SynapseDataInternal)>,
    ) -> Self {
        Self {
            axon_bundle_properties,
            axon_bundle_internal,
            synapses,
        }
    }

    /// Creates the generator `G` of this synapse model from this storage, with the other data it needs
    pub fn to_generator<G: SynaptogenesisByGenerator<FIQ, SM>>(&self, other_data: SynaptogenesisOtherDataForStorageOf<FIQ, SM, G>) -> G {
        G::new_from_storage(self, other_data)
    }
}

impl<FIQ, SM> SynaptogenesisMethod<FIQ, SM> for SynaptogenesisByStorage<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: SynapseModel,
{
    fn get_number_of_synapses(&self) -> AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant> {
        AxonBundleLocalSynapseCount::quant_from_usize_unchecked(self.synapses.len())
    }

    fn get_model_axon_bundle_properties(&self) -> &SM::AxonBundleDataProperties {
        &self.axon_bundle_properties
    }

    fn get_model_axon_bundle_internal(&self) -> &SM::AxonBundleDataInternal {
        &self.axon_bundle_internal
    }

    fn into_model_axon_bundle_data(self) -> (SM::AxonBundleDataProperties, SM::AxonBundleDataInternal) {
        (self.axon_bundle_properties, self.axon_bundle_internal)
    }

    fn check_against_layouts(
        &self,
        source_layout: &SourceLayoutOf<FIQ, SM>,
        destination_layout: &DestinationLayoutOf<FIQ, SM>,
    ) -> Result<(), SynaptogenesisValidationError> {
        if AxonBundleLocalSynapseCount::<FIQ::SynapseIndexCountQuant>::quant_try_from_usize(self.synapses.len()).is_err() {
            return Err(SynaptogenesisValidationError::TooManySynapses);
        }
        let source_count = source_layout.get_number_neurons_to_allocate_for().quant_to_usize();
        let destination_count = destination_layout.get_number_neurons_to_allocate_for().quant_to_usize();
        for ((source, destination), _) in &self.synapses {
            if source.quant_to_usize() >= source_count {
                return Err(SynaptogenesisValidationError::SourceNeuronOutOfBounds);
            }
            if destination.quant_to_usize() >= destination_count {
                return Err(SynaptogenesisValidationError::DestinationNeuronOutOfBounds);
            }
        }
        Ok(())
    }

    fn spawn_synapse_data_at<SD: SynaptogenesisScratchDefaults<FIQ, SM>>(
        &self,
        source_layout: &SourceLayoutOf<FIQ, SM>,
        destination_layout: &DestinationLayoutOf<FIQ, SM>,
        index: &AxonBundleLocalSynapseIndex<FIQ::SynapseIndexCountQuant>,
    ) -> (SynapseNeuronIndexPair<FIQ>, SM::SynapseDataInternal, SM::SynapseDataScratch) {
        let (neuron_pair, internal) = self.synapses[index.quant_to_usize()].clone();
        let scratch = SD::static_get_synapse_scratch(index, &neuron_pair, source_layout, destination_layout, &internal);
        (neuron_pair, internal, scratch)
    }
}
