use serde::{Deserialize, Serialize};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::genome::genome_object::GenomeObjectMetadata;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GenomeInterfaceRequestAugmentConnectivityRule<FIQ: FeagiIndexQuantization> {
    metadata: GenomeObjectMetadata,
    // TODO enum
}


pub struct GenomeInterfaceResponseAugmentConnectivityRule {
    // TODO ID
}




pub enum  GenomeEditRequestAugmentConnectivityRuleValidationError{
    #[error("Given Parameters are invalid!")]
    InvalidParameters
    // TODO Duplicate Parameters (prevent the creation of multiple connectivity rules with the same params)
}