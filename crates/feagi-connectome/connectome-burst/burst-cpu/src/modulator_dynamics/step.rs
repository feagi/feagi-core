//! The step of one modulator

use connectome_basis::modulation::{ModulatorState, ModulatorTiming};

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
