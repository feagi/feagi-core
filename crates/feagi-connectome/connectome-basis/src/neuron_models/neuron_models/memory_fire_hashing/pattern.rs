//! What is stored of the patterns a memory area sees, and how their numbers come about
//!
//! These numbers are saved with a brain, as a memory neuron is found again by its [`PatternId`]. So every burst engine has to work them
//! out in this way. All sums and products are of `u64` and wrap.
//!
//! - `mix(v)` is SplitMix64: `z = v + 0x9E3779B97F4A7C15`, `z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9`,
//!   `z = (z ^ (z >> 27)) * 0x94D049BB133111EB`, and the result is `z ^ (z >> 31)`
//! - A source in one burst: `sum` is the sum of `mix(token)` over its fired neurons and `count` their number, a `u32` that stops at its
//!   highest number. The token of a neuron is its index in its area, or its birth number if the area is a memory area
//! - A burst: the sum of `mix(key ^ mix(sum + mix(count)))` over the sources with fires, where `key` is the [`SourceKey`]. 0 without fires
//! - A window: it starts at `0x243F6A8885A308D3`, and each of its bursts, from the oldest to the newest, makes it `mix(number ^ burst)`.
//!   There is no pattern until the window was filled once, nor while it holds no fires
//!
//! Numbers to check against, as `burst of (key: tokens)`:
//! - a window of one burst (1: 0) is `1503484933290097231`
//! - a window of one burst (1: 0, 1, 2, 4000000) is `7676858184363754048`
//! - a window of the bursts (1: 3), (1: 5, 8), (1: 13) is `4822811761104724311`
//! - a window of an empty burst and (1: 3) is `2676507908887085032`
use serde::{Deserialize, Serialize};

/// Tells the sources of an area apart. It comes from the area's id in the genome, so it is stable across reloads
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SourceKey(u64);

impl SourceKey {
    /// Wraps the number the genome gives the source
    pub const fn new(key: u64) -> Self {
        Self(key)
    }

    /// The number the genome gave the source
    pub const fn value(&self) -> u64 {
        self.0
    }
}

/// What a window of bursts adds up to. Two windows give the same id if the same neurons fired in the same bursts, in the same order
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PatternId(u64);

impl PatternId {
    /// Wraps the number an engine worked out by the rule above
    pub const fn new(number: u64) -> Self {
        Self(number)
    }

    /// The number itself. The pattern index takes its low bits as the place to start looking
    pub const fn value(&self) -> u64 {
        self.0
    }
}
