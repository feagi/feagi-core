//! What modulators make of how the neurons of an area fire

/// The factors of the modulators an area lists, for one burst. None if it lists no such kind. A factor of 1 is not the same as none, as
/// the result is kept within its limits either way
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FiringFactors {
    /// For the threshold of each neuron, its offset included
    pub threshold: Option<f32>,
    /// For the chance of a neuron at its threshold to fire
    pub chance: Option<f32>,
}

impl FiringFactors {
    pub const NONE: Self = Self {
        threshold: None,
        chance: None,
    };
}
