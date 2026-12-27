//! Memory inputs: the neurons of a source area that fire become patterns of a memory area. A memory
//! input makes no synapses, so it is not a voxel to voxel mapping

use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use serde::{Deserialize, Serialize};

/// Names a memory input: the area whose fires the memory area remembers, and the memory area
#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorticalMappingMemoryInputIdentifier {
    pub source: CorticalIdentifier,
    pub memory: CorticalIdentifier,
}

impl CorticalMappingMemoryInputIdentifier {
    /// The bytes the identifier encodes to. Memory inputs are put in order by these, in a file and
    /// when they are loaded into the engine, so that a loaded brain always numbers its twins the same way
    #[cfg(feature = "std")]
    pub(in crate::feagi_genome) fn sort_key(&self) -> Result<Vec<u8>, postcard::Error> {
        postcard::to_allocvec(self)
    }
}

/// What a memory input holds besides the two areas it names
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorticalMappingMemoryInput {
    /// Plays back what the memory area saw in the source. A twin without its input can't exist,
    /// which is why it is in this record and not a record of its own
    pub twin: Option<CorticalIdentifier>,
}
