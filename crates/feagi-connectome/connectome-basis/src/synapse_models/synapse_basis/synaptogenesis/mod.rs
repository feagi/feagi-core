// Stored synapse data is heap allocated
#[cfg(feature = "alloc")]
pub mod from_storage;
pub mod by_generator;
pub mod scratch_defaults;
pub mod validation;

#[cfg(feature = "alloc")]
use crate::synapse_models::synapse_basis::synaptogenesis::by_generator::{SynaptogenesisByGenerator, SynaptogenesisOtherDataForStorageOf};
#[cfg(feature = "alloc")]
use crate::synapse_models::synapse_basis::synaptogenesis::from_storage::SynaptogenesisByStorage;
use crate::synapse_models::synapse_basis::synaptogenesis::scratch_defaults::SynaptogenesisScratchDefaults;
use crate::synapse_models::synapse_basis::synaptogenesis::validation::SynaptogenesisValidationError;
use crate::synapse_models::synapse_basis::wrapped_indexing::{AxonBundleLocalSynapseCount, AxonBundleLocalSynapseIndex};
use crate::synapse_models::synapse_basis::SynapseModel;
use crate::neuron_layout::NeuronLayoutTag;
use crate::quantization_levels::FeagiIndexQuantization;
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
use serde::de::DeserializeOwned;
use serde::Serialize;

/// Returns the Neuron Layout of the source area of the given Synapse Model at the given index quantization
pub type SourceLayoutOf<FIQ, SM> = <<SM as SynapseModel>::SourceAreaLayoutTagRestriction as NeuronLayoutTag>::Layout<FIQ>;

/// Returns the Neuron Layout of the destination area of the given Synapse Model at the given index quantization
pub type DestinationLayoutOf<FIQ, SM> = <<SM as SynapseModel>::DestinationAreaLayoutTagRestriction as NeuronLayoutTag>::Layout<FIQ>;

/// The (source, destination) local neuron indexes a synapse connects. Mirrors
/// `connectivity_generator::LocalNeuronIndexPair`, which is only available with alloc
pub type SynapseNeuronIndexPair<FIQ> = (
    CorticalAreaNeuronLocalIndex<<FIQ as FeagiIndexQuantization>::NeuronIndexCountQuant>,
    CorticalAreaNeuronLocalIndex<<FIQ as FeagiIndexQuantization>::NeuronIndexCountQuant>,
);

/// How an axon bundle gets spawned, implemented by every precursor (the saveable form)
pub trait SynaptogenesisMethod<FIQ, SM>: Clone + core::fmt::Debug + Send + Sync + Serialize + DeserializeOwned
where
    FIQ: FeagiIndexQuantization,
    SM: SynapseModel
{
    // NOTE: Unlike neurogenesis, no layout is held here: the source and destination layouts are
    // owned by their cortical areas, and are passed in instead

    // NOTE: No universal axon bundle properties exist yet (mirroring
    // `NeuronModelUniversalCorticalProperties`)

    /// How many synapses this axon bundle spawns. Only guaranteed to fit the synapse index
    /// quantization once [`Self::check_against_layouts`] passed
    fn get_number_of_synapses(&self) -> AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>;

    fn get_model_axon_bundle_properties(&self) -> &SM::AxonBundleDataProperties;

    fn get_model_axon_bundle_internal(&self) -> &SM::AxonBundleDataInternal;

    // NOTE: No axon bundle variance exists yet (mirroring `get_model_cortical_variance`)

    fn into_model_axon_bundle_data(self) -> (SM::AxonBundleDataProperties, SM::AxonBundleDataInternal);

    /// Structural checks against the layouts of the source and destination areas, run on every
    /// validation. Accepts everything by default
    fn check_against_layouts(
        &self,
        _source_layout: &SourceLayoutOf<FIQ, SM>,
        _destination_layout: &DestinationLayoutOf<FIQ, SM>,
    ) -> Result<(), SynaptogenesisValidationError> {
        Ok(())
    }

    // NOTE: `SD` stands in for a `SynapseModel::SynaptogenesisScratchDefaults` associated type,
    // which does not exist yet (`NeuronModel::NeurogenesisScratchVarianceDefaults` in neurogenesis)
    fn spawn_synapse_data_at<SD: SynaptogenesisScratchDefaults<FIQ, SM>>(
        &self,
        source_layout: &SourceLayoutOf<FIQ, SM>,
        destination_layout: &DestinationLayoutOf<FIQ, SM>,
        index: &AxonBundleLocalSynapseIndex<FIQ::SynapseIndexCountQuant>,
    ) -> (SynapseNeuronIndexPair<FIQ>, SM::SynapseDataInternal, SM::SynapseDataScratch);
}

/// Either kind of saveable synaptogenesis data of an axon bundle
///
// NOTE: `G` stands in for a `SynapseModel::SynaptogenesisByGenerator` associated type, which does
// not exist yet (`NeuronModel::NeurogenesisByGenerator` in neurogenesis)
#[cfg(feature = "alloc")]
#[derive(Clone, Debug, Serialize, ::serde::Deserialize)]
#[serde(bound = "")]
pub enum SynaptogenesisStorageOrGenerator<FIQ, SM, G>
where
    FIQ: FeagiIndexQuantization,
    SM: SynapseModel,
    G: SynaptogenesisByGenerator<FIQ, SM>,
{
    Storage(SynaptogenesisByStorage<FIQ, SM>),
    Generator(G),
}

#[cfg(feature = "alloc")]
impl<FIQ, SM, G> SynaptogenesisStorageOrGenerator<FIQ, SM, G>
where
    FIQ: FeagiIndexQuantization,
    SM: SynapseModel,
    G: SynaptogenesisByGenerator<FIQ, SM>,
{
    /// Copies this as a generator. Storage is converted using `other_data`, a generator is cloned
    pub fn copy_as_generator(&self, other_data: SynaptogenesisOtherDataForStorageOf<FIQ, SM, G>) -> G {
        match self {
            Self::Storage(storage) => storage.to_generator::<G>(other_data),
            Self::Generator(generator) => generator.clone(),
        }
    }
}

// NOTE: Do not write From / Into the enum variants to here since it depends on the SM, causing compiler uncertainty
