//! The requests / responses that are used to edit genomes in a safe and verified manner

// TODO this is meant to outright replace the current requests / responses used by BV and others, but for now an inbetween translation will be needed

pub mod augment_brain_region;
pub mod augment_cortical_areas;
pub mod augment_connectivity_rule;
pub mod read_genome_summary;

use std::fmt::Debug;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::data::genomes::designer::GenomeDesigner;
use crate::data::genomes::Genome;


/// A serializable request to read / edit the genome in some way
pub(crate) trait GenomeInterfaceRequest<FIQ: FeagiIndexQuantization>:
Clone + Debug + Serialize + DeserializeOwned + Sized
{
    const IMPACT: GenomeInterfaceRequestImpact;

    type ValidationError: core::error::Error;
    type Response: GenomeInterfaceResponse<FIQ>;

    /// Should be run first, validates this request is sensible for the given genome
    fn validate(&self, genome: &impl Genome<FIQ>) -> Result<(), Self::ValidationError>;

    // TODO upon storage genome

    /// Calls Validate internally, then if successful, applies the change // TODO connectome?
    async fn interface_with_designer_genome(self, genome: &mut GenomeDesigner<FIQ>) -> Result<Self::Response, GenomeInterfaceRequestError<Self::ValidationError>>; // TODO Any error here likely indicates corruption
}

/// If the accompanying request succeeded, the data that is returned to the requester (otherwise return `GenomeInterfaceRequestError<T>`)
pub trait GenomeInterfaceResponse<FIQ: FeagiIndexQuantization>:
Clone + Debug + Serialize + DeserializeOwned + Sized
{
    // TODO apply_to_cache_genome which requesters often contain, this allows updating their side easily
}

// TODO request enum / response enum for commands


/// Whats the impact (the cost) of running this request?
#[repr(u8)]
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum GenomeInterfaceRequestImpact {
    /// Only the high level genome is read
    GenomeRead,
    /// Only the genome is edited
    GenomeEdited,
    /// The connectome needs to be read
    ConnectomeRead,
    /// The connectome is edited in place, but no memory needs to be allocated
    ConnectomeInPlaceEdited,
    /// The connectome will need to reallocate memory, which is expensive and not supported by all
    /// burst engines
    ConnectomeReallocating,
}



/// Wraps a specific error with some universal ones for making an interface request
#[derive(Debug, thiserror::Error)]
pub enum GenomeInterfaceRequestError<ValidationErr: core::error::Error> {
    #[error("The client lacks permission for this interface request!")]
    NoPermission,

    // TODO other errors, hardware lock, crash, etc
    
    #[error(transparent)]
    Validation(ValidationErr)
}

impl<ValidationErr: core::error::Error> From<ValidationErr> for GenomeInterfaceRequestError<ValidationErr> {
    fn from(value: ValidationErr) -> Self {
        GenomeInterfaceRequestError::Validation(value)
    }
}


