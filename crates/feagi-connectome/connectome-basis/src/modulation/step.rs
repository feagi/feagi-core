//! The level step: once per burst, the fires of the drivers become the levels of the next burst

use feagi_basis::quantization::quantizable::{
    QuantizedUnsignedIntegerTrait, QuantizedUnsignedIntegerUnwrappedTrait,
};

use super::levels::{MappingModulation, MemoryModulation, ModulationLevels, NeuronModulation};
use super::settings::{ModulatorSettings, ModulatorTarget, ModulatorTiming};
use super::ModulatorIndex;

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
    /// Signal of the burst that was stepped last
    signal: f32,
}

impl ModulatorState {
    /// Nothing has fired yet
    pub const IDLE: Self = Self {
        phase: Phase::Idle,
        held_potential: 0.0,
        signal: 0.0,
    };

    /// Signal of the last step
    pub const fn signal(&self) -> f32 {
        self.signal
    }
}

/// One modulator on one list. Lists of one kind of target are numbered separately. A modulator
/// is listed on a list of the target of its kind
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subscription<Q: QuantizedUnsignedIntegerUnwrappedTrait> {
    pub list: Q,
    pub modulator: ModulatorIndex<Q>,
}

/// The tables of levels. Index 0 of each is `NONE`
#[derive(Debug)]
pub struct LevelsMut<'a> {
    mapping: &'a mut [MappingModulation],
    neuron: &'a mut [NeuronModulation],
    memory: &'a mut [MemoryModulation],
}

impl<'a> LevelsMut<'a> {
    pub fn new(
        mapping: &'a mut [MappingModulation],
        neuron: &'a mut [NeuronModulation],
        memory: &'a mut [MemoryModulation],
    ) -> Self {
        Self {
            mapping,
            neuron,
            memory,
        }
    }

    /// The same tables, for reading
    pub fn view(&self) -> ModulationLevels<'_> {
        ModulationLevels::new(self.mapping, self.neuron, self.memory)
    }

    /// Every list empty, then the signals of the subscriptions added in their order
    fn combine<Q: QuantizedUnsignedIntegerUnwrappedTrait>(
        &mut self,
        modulators: &[ModulatorSettings],
        signals: impl Fn(usize) -> f32,
        subscriptions: &[Subscription<Q>],
    ) {
        self.mapping.fill(MappingModulation::NONE);
        self.neuron.fill(NeuronModulation::NONE);
        self.memory.fill(MemoryModulation::NONE);
        for subscription in subscriptions {
            let list = subscription.list.quant_to_usize();
            assert!(
                list != 0,
                "a subscription on list 0, which always holds no modulators"
            );
            let settings = &modulators[subscription.modulator.quant_to_usize()];
            let signal = signals(subscription.modulator.quant_to_usize());
            match settings.kind().target() {
                ModulatorTarget::Mapping => self.mapping[list].add(settings, signal),
                ModulatorTarget::NeuronArea => self.neuron[list].add(settings, signal),
                ModulatorTarget::MemoryArea => self.memory[list].add(settings, signal),
            }
        }
    }
}

/// Why a plan of subscriptions is refused
#[derive(Debug, thiserror::Error, Clone, Copy, PartialEq, Eq)]
pub enum SubscriptionError {
    /// List 0 always holds no modulators
    #[error("subscription {index} is on list 0, which always holds no modulators")]
    ListZero { index: usize },
    /// The list is not in the table of its kind of target
    #[error("subscription {index} is on a list that does not exist")]
    ListOutOfRange { index: usize },
    /// There is no such modulator
    #[error("subscription {index} names a modulator that does not exist")]
    ModulatorOutOfRange { index: usize },
}

/// Checks a plan when it is set, so that the step can index directly. A list is valid from 1 to
/// the length of its table minus 1 (`number_*_lists` is the length of the table, with its entry
/// 0 for `NONE`). The table is the one of the target of the kind of the modulator
pub fn check_subscriptions<Q: QuantizedUnsignedIntegerUnwrappedTrait>(
    modulators: &[ModulatorSettings],
    subscriptions: &[Subscription<Q>],
    number_mapping_lists: usize,
    number_neuron_lists: usize,
    number_memory_lists: usize,
) -> Result<(), SubscriptionError> {
    for (index, subscription) in subscriptions.iter().enumerate() {
        let Some(settings) = modulators.get(subscription.modulator.quant_to_usize()) else {
            return Err(SubscriptionError::ModulatorOutOfRange { index });
        };
        let list = subscription.list.quant_to_usize();
        let table = match settings.kind().target() {
            ModulatorTarget::Mapping => number_mapping_lists,
            ModulatorTarget::NeuronArea => number_neuron_lists,
            ModulatorTarget::MemoryArea => number_memory_lists,
        };
        if list == 0 {
            return Err(SubscriptionError::ListZero { index });
        }
        if list >= table {
            return Err(SubscriptionError::ListOutOfRange { index });
        }
    }
    Ok(())
}

/// The levels before any burst ran, or after a load: the levels of a step in which no driver
/// fired. Gates are closed, rewards are 0, and the rest is open
pub fn reset_modulators<Q: QuantizedUnsignedIntegerUnwrappedTrait>(
    modulators: &[ModulatorSettings],
    states: &mut [ModulatorState],
    subscriptions: &[Subscription<Q>],
    mut levels: LevelsMut<'_>,
    commands: &mut [DriverCommand],
) {
    assert_eq!(modulators.len(), states.len());
    assert_eq!(modulators.len(), commands.len());
    states.fill(ModulatorState::IDLE);
    commands.fill(DriverCommand::Free);
    levels.combine(modulators, |_| 0.0, subscriptions);
}

/// Works the levels out again from the signals the states kept, with the plan as it is now. For after an edit
/// of the plan: a list that got another number never reads the level of another list, and a gate that is new is
/// closed from the start, as its modulator has not fired
pub fn refresh_levels<Q: QuantizedUnsignedIntegerUnwrappedTrait>(
    modulators: &[ModulatorSettings],
    states: &[ModulatorState],
    subscriptions: &[Subscription<Q>],
    mut levels: LevelsMut<'_>,
) {
    assert_eq!(modulators.len(), states.len());
    levels.combine(modulators, |index| states[index].signal, subscriptions);
}

/// The level step. The fires of this burst become the levels the next burst reads
///
/// 1. Each modulator turns what its driver did into a signal, and says what the driver has to do
///    next (`commands`)
/// 2. Every list goes to its resting value
/// 3. The subscriptions are walked once, in order, and each adds its signal to its list
///
/// All slices of modulators must have one entry per modulator. The step only turns numbers into
/// numbers. It never touches the flags or the potentials of a neuron: the engine carries out the
/// commands.
pub fn step_modulators<Q: QuantizedUnsignedIntegerUnwrappedTrait>(
    modulators: &[ModulatorSettings],
    states: &mut [ModulatorState],
    firing: &[DriverFiring],
    subscriptions: &[Subscription<Q>],
    mut levels: LevelsMut<'_>,
    commands: &mut [DriverCommand],
) {
    assert_eq!(modulators.len(), states.len());
    assert_eq!(modulators.len(), firing.len());
    assert_eq!(modulators.len(), commands.len());
    for (((settings, state), firing), command) in modulators
        .iter()
        .zip(states.iter_mut())
        .zip(firing.iter())
        .zip(commands.iter_mut())
    {
        *command = step_one(settings, state, firing);
    }
    levels.combine(modulators, |index| states[index].signal, subscriptions);
}

/// One modulator: its signal for this burst, and what its driver has to do next
fn step_one(
    settings: &ModulatorSettings,
    state: &mut ModulatorState,
    firing: &DriverFiring,
) -> DriverCommand {
    let ModulatorTiming::Own {
        duration_bursts,
        rest_bursts,
    } = settings.timing()
    else {
        state.signal = settings.signal(firing.fired, firing.potential);
        return DriverCommand::Free;
    };
    let rest = rest_bursts.max(1);
    match state.phase {
        Phase::Idle => {
            if !firing.fired {
                state.signal = 0.0;
                return DriverCommand::Free;
            }
            state.held_potential = firing.potential;
            state.signal = settings.signal(true, state.held_potential);
            effect_left(state, duration_bursts - 1, rest)
        }
        Phase::Effect { left } => {
            if !firing.fired {
                // The driver was told to fire and did not. The effect is over
                state.signal = 0.0;
                state.phase = Phase::Idle;
                return DriverCommand::Free;
            }
            state.signal = settings.signal(true, state.held_potential);
            effect_left(state, left - 1, rest)
        }
        Phase::Rest { .. } if firing.fired => {
            // Stimulated while it rests: it fired, so its signal counts in this burst, as in the previous engine, where the
            // signal depends only on whether the driver fired. No new effect starts, and the rest does not count down
            state.signal = settings.signal(true, firing.potential);
            DriverCommand::Rest
        }
        Phase::Rest { left } => {
            state.signal = 0.0;
            if left <= 1 {
                state.phase = Phase::Idle;
                DriverCommand::Free
            } else {
                state.phase = Phase::Rest { left: left - 1 };
                DriverCommand::Rest
            }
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
