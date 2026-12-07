use serde::{Deserialize, Serialize};
use crate::basis::connectivity_rule::ConnectivityRuleID;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;


#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GenomeInterfaceRequestAugmentCorticalMappings {
    source_area: CorticalIdentifier,
    destination_area: CorticalIdentifier,
    //adding_mappings: ,
    deleting_mappings: Vec<ConnectivityRuleID>
    // TODO
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GenomeInterfaceRequestAugmentCorticalMapping {
    // TODO Modulators vector (vec mod ids)
    // TODO delay (uint min 1)

    // TODO enum constructor
}


#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GenomeInterfaceResponseAugmentCorticalMappings {
    mappings_changed: Vec<CorticalMappingEntryChange>
}

/// Defines if a CorticalMapping Was Added, Removed, or Untouched
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum CorticalMappingEntryChange {
    NoChange(ConnectivityRuleID),
    Added(ConnectivityRuleID),
    Removed(ConnectivityRuleID),
}