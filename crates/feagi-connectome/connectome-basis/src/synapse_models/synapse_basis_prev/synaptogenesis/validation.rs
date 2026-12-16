use crate::synapse_models::synapse_basis::synaptogenesis::SynaptogenesisMethod;
use crate::synapse_models::synapse_basis::SynapseModel;
use crate::quantization_levels::FeagiIndexQuantization;

/// Checks a precursor before it can be spawned. Implemented on zero sized structs, typically one per
/// mapping type
pub trait SynaptogenesisValidator<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: SynapseModel,
{
    /// Any further checks, run after the layouts are checked. Accepts everything by default
    fn validate<P: SynaptogenesisMethod<FIQ, SM>>(_precursor: &P) -> Result<(), SynaptogenesisValidationError> {
        // default impl
        Ok(())
    }
}


#[derive(Debug, thiserror::Error, Clone, Copy, Hash)]
pub enum SynaptogenesisValidationError {
    #[error("Number of synapses exceeds the synapse index quantization!")]
    TooManySynapses,
    #[error("A synapse references a source neuron outside of the source layout!")]
    SourceNeuronOutOfBounds,
    #[error("A synapse references a destination neuron outside of the destination layout!")]
    DestinationNeuronOutOfBounds,
    #[error("Rejected by validator: {0}")]
    Rejected(&'static str),
}
