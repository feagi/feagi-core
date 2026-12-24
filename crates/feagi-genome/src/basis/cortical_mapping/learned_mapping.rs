//! Learned mappings: connections from a memory area to another area that start with no links. The engine
//! makes them while the brain runs, when memories of the source and neurons of the destination fire
//! together. A learned mapping is no voxel to voxel mapping: it has no connectivity rule and no entries

use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::modulator::ModulatorID;
use core::num::NonZeroU32;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticDataAxonBundleProperties;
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
    pub(crate) fn sort_key(&self) -> Result<Vec<u8>, postcard::Error> {
        postcard::to_allocvec(self)
    }
}

/// What a learned mapping holds besides the two areas it names
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CorticalMappingLearnedMapping {
    /// The settings of a plastic axon bundle. `is_associative` must be on. `start_weight` does nothing for a
    /// learned mapping, as a new link starts with the size of one learning step, but it is kept and saved as
    /// typed, like the other numbers. The size of the multipliers stays as typed too
    pub properties: SMV2VPlasticDataAxonBundleProperties,
    /// When what its links pass on arrives
    pub delay: SynapticDelay,
    /// The most links it holds. `None`: the engine's default of 1 million
    pub most_links: Option<NonZeroU32>,
    /// The modulators that act on it, in the order their effects are combined
    pub modulators: Vec<ModulatorID>,
}
