//! The step of one modulator: once per burst, what its driver did becomes its signal

use super::settings::{ModulatorSettings, ModulatorTiming};

/// What the engine saw of the driver area of one modulator in the burst that just ran
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DriverFiring {
    /// Whether the driver fired. A driver of several neurons has fired if one did
    pub fired: bool,
    /// The charge the driver fired with. Only read by a graded modulator
    pub potential: f32,
}

impl DriverFiring {
    pub const SILENT: Self = Self {
        fired: false,
        potential: 0.0,
    };
}

/// What the driver of a modulator has to do in the next burst
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriverCommand {
    /// Whatever it does on its own
    Free,
    /// Fires in the next burst, whatever its input
    Fire,
    /// Stays silent in the next burst and discards its input
    Rest,
}

/// Where a modulator with its own timing is
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Waiting for the driver to fire
    Idle,
    /// The driver was made to fire. This many more bursts of effect after this one
    Effect { left: u16 },
    /// The driver was made to rest. This many more bursts of rest after this one
    Rest { left: u16 },
}

/// What a modulator remembers from burst to burst
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModulatorState {
    phase: Phase,
    /// Potential the driver fired with in the first burst of the effect, held for the whole
    /// duration. The signal is worked out from it with the settings of the burst, so an edit of
    /// the magnitude acts at once
    held_potential: f32,
}

impl ModulatorState {
    /// Nothing has fired yet
    pub const IDLE: Self = Self {
        phase: Phase::Idle,
        held_potential: 0.0,
    };
}

/// One burst of one modulator: its signal, and what its driver has to do next. It only turns numbers into numbers and never touches a
/// neuron: the engine carries out the command
pub fn step_modulator(
    settings: &ModulatorSettings,
    state: &mut ModulatorState,
    firing: &DriverFiring,
) -> (f32, DriverCommand) {
    let ModulatorTiming::Own {
        duration_bursts,
        rest_bursts,
    } = settings.timing()
    else {
        return (settings.signal(firing.fired, firing.potential), DriverCommand::Free);
    };
    let rest = rest_bursts.max(1);
    match state.phase {
        Phase::Idle => {
            if !firing.fired {
                return (0.0, DriverCommand::Free);
            }
            state.held_potential = firing.potential;
            (settings.signal(true, state.held_potential), effect_left(state, duration_bursts - 1, rest))
        }
        Phase::Effect { left } => {
            if !firing.fired {
                // The driver was told to fire and did not. The effect is over
                state.phase = Phase::Idle;
                return (0.0, DriverCommand::Free);
            }
            (settings.signal(true, state.held_potential), effect_left(state, left - 1, rest))
        }
        // Stimulated while it rests: it fired, so its signal counts in this burst, as in the previous engine, where the
        // signal depends only on whether the driver fired. No new effect starts, and the rest does not count down
        Phase::Rest { .. } if firing.fired => (settings.signal(true, firing.potential), DriverCommand::Rest),
        Phase::Rest { left } if left <= 1 => {
            state.phase = Phase::Idle;
            (0.0, DriverCommand::Free)
        }
        Phase::Rest { left } => {
            state.phase = Phase::Rest { left: left - 1 };
            (0.0, DriverCommand::Rest)
        }
    }
}

/// After a burst of effect with `left` more to go: carry on, or start to rest
fn effect_left(state: &mut ModulatorState, left: u16, rest: u16) -> DriverCommand {
    if left > 0 {
        state.phase = Phase::Effect { left };
        DriverCommand::Fire
    } else {
        state.phase = Phase::Rest { left: rest };
        DriverCommand::Rest
    }
}
