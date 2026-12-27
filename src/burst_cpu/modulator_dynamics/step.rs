//! The step of one modulator

use crate::connectome_basis::modulation::{ModulatorSettings, ModulatorState, ModulatorStrength, ModulatorTiming};

/// One burst of one modulator. `fired` is the charge its driver fired with in this burst. True while the effect lasts, which includes the
/// burst it starts in. A fire during the effect or the pause starts nothing
pub fn step_modulator(state: &mut ModulatorState, timing: ModulatorTiming, fired: Option<f32>) -> bool {
    if state.effect_left == 0 {
        if state.pause_left > 0 {
            state.pause_left -= 1;
            return false;
        }
        let Some(potential) = fired else { return false };
        state.held_potential = potential;
        state.effect_left = timing.duration_bursts;
    }
    state.effect_left -= 1;
    if state.effect_left == 0 {
        state.pause_left = timing.pause_bursts;
    }
    true
}

/// The signal of one burst: the magnitude as a fraction, times the strength, or 0 without an effect.
/// `potential` is the charge the driver fired with, and only matters if graded
pub fn modulator_signal(settings: &ModulatorSettings, is_in_effect: bool, potential: f32) -> f32 {
    if !is_in_effect {
        return 0.0;
    }
    let strength = match settings.strength() {
        ModulatorStrength::Fixed => 1.0,
        ModulatorStrength::Graded { full_scale } => (potential / full_scale).min(1.0),
    };
    (settings.magnitude_percent() / 100.0) * strength
}
