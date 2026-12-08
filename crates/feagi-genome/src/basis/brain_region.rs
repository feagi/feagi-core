use std::hash::Hash;
use serde::{Deserialize, Serialize};
use feagi_basis::feagi_id::feagi_id;

// TODO remove the PartialEQ stuff, as it can cause confusion (or at least have an explicit method)

feagi_id! {
    /// The ID of a region. This is created fresh with the current timestamp whenever a Brain Region
    /// is created, regardless of its new or if its from an almagamation
    pub BrainRegionID: 16,
    uuid = v7,
    base64 = Base64EncodedBrainRegionID,
}

impl BrainRegionID {

    #[cfg(feature = "std")]
    /// Rerolls the ID, should effectively never be needed
    pub fn reroll_id(mut self) -> Self {
        self = Self::new_now();
        self
    }
}


feagi_id! {
    /// The "Original" ID of a region. A new one is created only on the first creation of a
    /// brain region. On almagamation, this is preserved.
    pub BrainRegionAncestryID: 16,
    uuid = v7,
    base64 = Base64EncodedBrainRegionAncestryID,
}

impl From<BrainRegionID> for BrainRegionAncestryID {
    fn from(value: BrainRegionID) -> Self {
        Self(value.0)
    }
}   