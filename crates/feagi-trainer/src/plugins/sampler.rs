//! Sampler axis: deterministic ordering of a split, a pure function of sample count and seed.

use crate::contracts::common::PluginRef;

/// Produces a deterministic visitation order over a split's samples.
pub trait SamplerPlugin {
    /// Identifies this sampler (axis provenance).
    fn plugin_ref(&self) -> PluginRef;

    /// The visit order, a permutation of `0..sample_count`; MUST be deterministic in `(sample_count, seed)`.
    fn plan(&self, sample_count: usize, seed: u64) -> Vec<usize>;
}
