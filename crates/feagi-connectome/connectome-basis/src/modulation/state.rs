//! What a modulator remembers from burst to burst

/// Where a modulator is in its effect or in the pause after it. At most one of the two counters is above 0. Every engine steps it in its
/// own way, once per burst
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModulatorState {
    /// The bursts the effect goes on for after this one
    pub effect_left: u16,
    /// The bursts of pause still to come
    pub pause_left: u16,
    /// The charge the driver fired with when the effect started, held for all of it. The signal is
    /// worked out from it with the settings of the burst, so an edit of the magnitude acts at once
    pub held_potential: f32,
}

impl ModulatorState {
    /// Nothing has fired yet
    pub const IDLE: Self = Self {
        effect_left: 0,
        pause_left: 0,
        held_potential: 0.0,
    };
}
