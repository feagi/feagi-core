//! Learned mappings: from a memory area to another area, without links until the engine makes them; no connectivity rule or entries.

use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::modulator::ModulatorID;
use core::num::NonZeroU32;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticDataAxonBundleProperties;
use serde::{Deserialize, Serialize};

/// Names a learned mapping: the memory area that is its source, and the area its links lead to. A pair has
/// at most one
#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorticalMappingLearnedMappingIdentifier {
    pub source: CorticalIdentifier,
    pub destination: CorticalIdentifier,
}

impl CorticalMappingLearnedMappingIdentifier {
    /// The bytes the identifier encodes to. Learned mappings are put in order by these, in a file and
    /// when they are loaded into the engine
    #[cfg(feature = "std")]
    pub(in crate::feagi_genome) fn sort_key(&self) -> Result<Vec<u8>, postcard::Error> {
        postcard::to_allocvec(self)
    }
}

/// What a learned mapping holds besides the two areas it names
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CorticalMappingLearnedMapping {
    /// Plastic bundle settings; `is_associative` must be on. `start_weight` has no effect for learned mappings but is saved as typed.
    pub properties: SMV2VPlasticDataAxonBundleProperties,
    /// When what its links pass on arrives
    pub delay: SynapticDelay,
    /// The most links it holds. `None`: the engine's default of 1 million
    pub most_links: Option<NonZeroU32>,
    /// The modulators that act on it, in the order their effects are combined
    pub modulators: Vec<ModulatorID>,
}
