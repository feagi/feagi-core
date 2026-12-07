use serde::{Deserialize, Serialize};
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;


#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GenomeInterfaceRequestAugmentCorticalMappings {
    source_area: CorticalIdentifier,
    destination_area: CorticalIdentifier,
    // TODO
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GenomeInterfaceResponseAugmentCorticalMappings {
    mappings_added: ()
    // TODO
}




#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GenomeInterfaceRequestAugmentCorticalMapping {
    // TODO Modulators vector (vec mod ids)
    // TODO delay (uint min 1)

    // TODO enum constructor
}