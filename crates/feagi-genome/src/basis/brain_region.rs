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

feagi_id! {
    /// A Brain Region ID that is specific for an inner (a non-root) brain region. Nothing
    /// unique about the data, just separated at compile time
    pub InnerBrainRegionID: 16,
    uuid = v7,
}

impl From<BrainRegionID> for InnerBrainRegionID {
    fn from(value: BrainRegionID) -> Self {
        Self(value.0)
    }
}

impl From<InnerBrainRegionID> for BrainRegionID {
    fn from(value: InnerBrainRegionID) -> Self {
        Self(value.0)
    }
}

impl PartialEq<BrainRegionID> for InnerBrainRegionID {
    fn eq(&self, other: &BrainRegionID) -> bool {
        self.0 == other.0
    }
}

feagi_id! {
    /// A Brain Region ID that is specific to the root brain region. Nothing
    /// unique about the data, just separated at compile time
    pub RootBrainRegionID: 16,
    uuid = v7,
}

impl From<BrainRegionID> for RootBrainRegionID {
    fn from(value: BrainRegionID) -> Self {
        Self(value.0)
    }
}

impl From<RootBrainRegionID> for BrainRegionID {
    fn from(value: RootBrainRegionID) -> Self {
        Self(value.0)
    }
}

impl PartialEq<BrainRegionID> for RootBrainRegionID {
    fn eq(&self, other: &BrainRegionID) -> bool {
        self.0 == other.0
    }
}

impl PartialEq<RootBrainRegionID> for InnerBrainRegionID {
    fn eq(&self, other: &RootBrainRegionID) -> bool {
        self.0 == other.0
    }
}