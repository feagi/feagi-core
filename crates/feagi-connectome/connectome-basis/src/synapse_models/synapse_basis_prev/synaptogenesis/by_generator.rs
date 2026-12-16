#[cfg(feature = "alloc")]
use crate::synapse_models::synapse_basis::synaptogenesis::from_storage::SynaptogenesisByStorage;
use crate::synapse_models::synapse_basis::synaptogenesis::SynaptogenesisMethod;
use crate::synapse_models::synapse_basis::SynapseModel;
use crate::quantization_levels::FeagiIndexQuantization;


/// The saveable data an axon bundle is generated from, rather than read back from storage. Its
/// defaults are set by the mapping, not the synapse model
pub trait SynaptogenesisByGenerator<FIQ, SM>: SynaptogenesisMethod<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: SynapseModel
{
    // new() gets defined by the impl itself

    /// Any other fields needed to create this from a storage generator
    #[cfg(feature = "alloc")]
    type OtherDataNeededForFromStorage;

    #[cfg(feature = "alloc")]
    fn new_from_storage(
        storage: &SynaptogenesisByStorage<FIQ, SM>,
        other_data: Self::OtherDataNeededForFromStorage
    ) -> Self;
}

/// The other data the generator `G` of synapse model `SM` needs to be created from storage
// NOTE: Takes `G` as `SynapseModel` has no `SynaptogenesisByGenerator` associated type yet
#[cfg(feature = "alloc")]
pub type SynaptogenesisOtherDataForStorageOf<FIQ, SM, G> =
    <G as SynaptogenesisByGenerator<FIQ, SM>>::OtherDataNeededForFromStorage;
