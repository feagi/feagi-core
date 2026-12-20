//! Recognizing which pattern a memory area sees: one number per burst and source, and a window over the last bursts
//!
//! Nothing here allocates. The window lives in a slice that the caller owns.
use serde::{Deserialize, Serialize};

/// The increment of SplitMix64. Added before the finalizer so that the value 0 doesn't map to 0, which would make neuron 0 invisible
const SPLITMIX_INCREMENT: u64 = 0x9E37_79B9_7F4A_7C15;
/// First multiplier of the SplitMix64 finalizer
const SPLITMIX_MULTIPLIER_FIRST: u64 = 0xBF58_476D_1CE4_E5B9;
/// Second multiplier of the SplitMix64 finalizer
const SPLITMIX_MULTIPLIER_SECOND: u64 = 0x94D0_49BB_1331_11EB;
/// Shift of the first xor step of the SplitMix64 finalizer
const SPLITMIX_SHIFT_FIRST: u32 = 30;
/// Shift of the second xor step of the SplitMix64 finalizer
const SPLITMIX_SHIFT_SECOND: u32 = 27;
/// Shift of the last xor step of the SplitMix64 finalizer
const SPLITMIX_SHIFT_LAST: u32 = 31;
/// Where the fold over a window starts. An arbitrary fixed number (the first hexadecimal digits of the fraction of pi), so that an empty fold isn't 0
const WINDOW_FOLD_SEED: u64 = 0x243F_6A88_85A3_08D3;

/// SplitMix64's finalizer, after its usual increment so that 0 doesn't map to 0. A fixed and well known function, the same on every platform
const fn mix(value: u64) -> u64 {
    let mut z = value.wrapping_add(SPLITMIX_INCREMENT);
    z = (z ^ (z >> SPLITMIX_SHIFT_FIRST)).wrapping_mul(SPLITMIX_MULTIPLIER_FIRST);
    z = (z ^ (z >> SPLITMIX_SHIFT_SECOND)).wrapping_mul(SPLITMIX_MULTIPLIER_SECOND);
    z ^ (z >> SPLITMIX_SHIFT_LAST)
}

/// Which neurons of one source fired in one burst, as a number. Adding in any order (and merging parts in any order) gives the same,
/// so the result doesn't depend on how many threads summed it
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FiringFingerprint {
    sum: u64,
    count: u32,
}

impl FiringFingerprint {
    /// Adds one fired neuron. The token is its index in its area, or its birth number if the source is itself a memory area.
    /// The sum wraps and the count saturates, so there is no failure
    pub fn add(&mut self, token: u32) {
        self.sum = self.sum.wrapping_add(mix(u64::from(token)));
        self.count = self.count.saturating_add(1);
    }

    /// Joins the fingerprints of two parts of the same source
    pub fn merge(self, other: Self) -> Self {
        Self {
            sum: self.sum.wrapping_add(other.sum),
            count: self.count.saturating_add(other.count),
        }
    }

    /// True if no neuron fired. The count is what tells silence from any fire, whatever the sum is
    pub const fn is_silent(&self) -> bool {
        self.count == 0
    }
}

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

/// Everything a memory area sees in one burst: all its sources, as one number
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BurstFingerprint {
    sum: u64,
    has_fires: bool,
}

impl BurstFingerprint {
    /// Adds what one source fired. Any order of sources gives the same result. A silent source adds nothing, so a burst in
    /// which nothing fired is the same number whatever the sources are
    pub fn add_source(&mut self, key: SourceKey, fires: FiringFingerprint) {
        if fires.is_silent() {
            return;
        }
        let sources_fires = mix(fires.sum.wrapping_add(mix(u64::from(fires.count))));
        self.sum = self.sum.wrapping_add(mix(key.0 ^ sources_fires));
        self.has_fires = true;
    }

    /// True if any source fired
    pub const fn has_fires(&self) -> bool {
        self.has_fires
    }
}

/// What a window of bursts adds up to. Two windows give the same id if the same neurons fired in the same bursts, in the same order
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PatternId(u64);

impl PatternId {
    /// The number itself. The pattern index takes its low bits as the place to start looking
    pub const fn value(&self) -> u64 {
        self.0
    }
}

/// Where the ring stands. Kept beside the ring, so the ring itself is a plain slice
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PatternWindowPosition {
    /// Where the next burst goes. Also where the oldest burst is, once the ring is full
    next: u32,
    /// How many bursts the ring holds, up to its length
    recorded: u32,
    /// How many bursts in a row had no fires, up to the maximum of the type
    quiet_bursts: u32,
}

/// The last bursts of an area, as many as `bursts` is long. The pattern folds them from the oldest to the newest, so order counts and
/// silent bursts count too
pub struct PatternWindow<'a> {
    bursts: &'a mut [u64],
    position: &'a mut PatternWindowPosition,
}

impl<'a> PatternWindow<'a> {
    /// Borrows a ring and the place where it stands. A fresh ring (all zero, default position) starts empty
    pub fn new(bursts: &'a mut [u64], position: &'a mut PatternWindowPosition) -> Self {
        Self { bursts, position }
    }

    /// Takes the next burst. Gives the pattern the window now holds. None until the window was filled once, and while it holds no
    /// fires (the old core after a load behaves the same). A window length of 0 always gives None
    pub fn push(&mut self, burst: BurstFingerprint) -> Option<PatternId> {
        let length = self.bursts.len();
        if length == 0 {
            return None;
        }
        // A position that is out of range (the ring was made shorter) is taken as a wrap
        let place = self.position.next as usize % length;
        self.bursts[place] = burst.sum;
        let following = (place + 1) % length;
        // `length` fits in `u32` for every real window; if it ever doesn't, the window stays "not full" rather than wrong
        let length_u32 = u32::try_from(length).unwrap_or(u32::MAX);
        self.position.next = u32::try_from(following).unwrap_or(0);
        self.position.recorded = self.position.recorded.saturating_add(1).min(length_u32);
        self.position.quiet_bursts = if burst.has_fires { 0 } else { self.position.quiet_bursts.saturating_add(1) };

        if self.position.recorded < length_u32 || self.position.quiet_bursts >= length_u32 {
            return None;
        }
        // The ring is full, so the oldest burst is the one that comes next
        let mut folded = WINDOW_FOLD_SEED;
        for age in 0..length {
            folded = mix(folded ^ self.bursts[(following + age) % length]);
        }
        Some(PatternId(folded))
    }
}
