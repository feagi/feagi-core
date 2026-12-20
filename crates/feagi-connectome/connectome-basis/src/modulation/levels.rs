//! What the modulators of a list have made of their targets in this burst

use feagi_basis::quantization::quantizable::{
    QuantizedUnsignedIntegerTrait, QuantizedUnsignedIntegerUnwrappedTrait,
};

use super::settings::{ModulatorKind, ModulatorSettings};
use super::{MappingModulationIndex, MemoryModulationIndex, NeuronModulationIndex};

/// Whether something may act this burst, and how strongly
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ModulatedStrength {
    /// As if nothing modulated it
    Open,
    /// Not at all
    Closed,
    /// Multiplied by this. Always above 0 and never exactly 1
    Scaled(f32),
}

impl ModulatedStrength {
    /// 1 is open, 0 or less (or not a number) is closed, anything else scales
    pub fn from_factor(factor: f32) -> Self {
        if factor == 1.0 {
            Self::Open
        } else if factor > 0.0 {
            Self::Scaled(factor)
        } else {
            Self::Closed
        }
    }

    /// 1, 0 or the factor
    pub const fn factor(self) -> f32 {
        match self {
            Self::Open => 1.0,
            Self::Closed => 0.0,
            Self::Scaled(factor) => factor,
        }
    }

    pub fn apply(self, value: f32) -> f32 {
        match self {
            Self::Open => value,
            Self::Closed => 0.0,
            Self::Scaled(factor) => value * factor,
        }
    }

    pub const fn is_closed(self) -> bool {
        matches!(self, Self::Closed)
    }
}

/// What one mapping entry gets from its modulators this burst
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MappingModulation {
    /// Product of the gains, from 1
    gain: f32,
    /// Largest signal of the gates, from 0
    gate: f32,
    has_gate: bool,
    /// Product of the learning rates, from 1
    learning_rate: f32,
    /// Sum of the rewards, from 0
    reward: f32,
    has_reward: bool,
}

impl MappingModulation {
    /// Lists no modulators
    pub const NONE: Self = Self {
        gain: 1.0,
        gate: 0.0,
        has_gate: false,
        learning_rate: 1.0,
        reward: 0.0,
        has_reward: false,
    };

    /// Gain and gate together. Scales what a synapse passes on
    pub fn transmission(&self) -> ModulatedStrength {
        let mut factor = self.gain;
        if self.has_gate {
            factor *= self.gate;
        }
        ModulatedStrength::from_factor(factor)
    }

    /// Closed is a full stop: no trace update, no weight change, no new synapses
    pub fn learning_rate(&self) -> ModulatedStrength {
        ModulatedStrength::from_factor(self.learning_rate)
    }

    /// None: lists no reward modulator. Some(0.0): lists one, and it is silent
    pub fn reward(&self) -> Option<f32> {
        if self.has_reward {
            Some(self.reward)
        } else {
            None
        }
    }

    /// What a weight change is multiplied with: reward x learning rate if the mapping waits for
    /// reward (its mode asks for it, or it lists a reward modulator), otherwise the learning rate
    pub fn learning_signal(&self, mode_needs_reward: bool) -> f32 {
        let learning_rate = self.learning_rate().factor();
        match self.reward() {
            Some(reward) => reward * learning_rate,
            None if mode_needs_reward => 0.0,
            None => learning_rate,
        }
    }

    /// Adds the signal of one modulator of this list, in the order of the genome
    pub(super) fn add(&mut self, settings: &ModulatorSettings, signal: f32) {
        match settings.kind() {
            ModulatorKind::TransmissionGain => self.gain *= 1.0 + signal,
            ModulatorKind::Gate => {
                self.gate = self.gate.max(signal);
                self.has_gate = true;
            }
            ModulatorKind::Reward => {
                self.reward += signal;
                self.has_reward = true;
            }
            ModulatorKind::LearningRate => self.learning_rate *= 1.0 + signal,
            _ => {}
        }
    }
}

/// What the neurons of one area get from their modulators this burst. The `modulate_*` functions
/// apply a factor to a value with the limits of that value
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NeuronModulation {
    threshold: f32,
    leak: f32,
    constant_leak: f32,
    excitability: f32,
}

impl NeuronModulation {
    pub const NONE: Self = Self {
        threshold: 1.0,
        leak: 1.0,
        constant_leak: 1.0,
        excitability: 1.0,
    };

    /// A threshold after modulation: times the factor, and not below 0
    pub fn modulate_threshold(&self, threshold: f32) -> f32 {
        (threshold * self.threshold).max(0.0)
    }

    /// A leak share after modulation: times the factor, kept from 0 to 1
    pub fn modulate_leak(&self, leak: f32) -> f32 {
        (leak * self.leak).clamp(0.0, 1.0)
    }

    /// A constant leak after modulation: times the factor, and not below 0
    pub fn modulate_constant_leak(&self, constant_leak: f32) -> f32 {
        (constant_leak * self.constant_leak).max(0.0)
    }

    /// An excitability after modulation: times the factor, kept from 0 to 1
    pub fn modulate_excitability(&self, excitability: f32) -> f32 {
        (excitability * self.excitability).clamp(0.0, 1.0)
    }

    /// Adds the signal of one modulator of this list, in the order of the genome
    pub(super) fn add(&mut self, settings: &ModulatorSettings, signal: f32) {
        match settings.kind() {
            ModulatorKind::FiringThreshold => self.threshold *= 1.0 + signal,
            ModulatorKind::Leak => self.leak *= 1.0 + signal,
            ModulatorKind::ConstantLeak => self.constant_leak *= 1.0 + signal,
            ModulatorKind::FiringProbability => self.excitability *= 1.0 + signal,
            _ => {}
        }
    }
}

/// What one memory area gets from its modulators this burst
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MemoryModulation {
    /// Product of the formation factors, from 1. Limited to 0 to 1 when read
    formation: f32,
    /// Sum of the freeze signals
    freeze: f32,
    /// Sum of the capture signals
    capture: f32,
    /// Largest magnitude of the listed captures, active or not, in percent
    capture_percent: f32,
    /// Sum of the forget signals
    forget: f32,
    /// Longest window of the active forgets that set one. Only if `has_window`
    forget_window: u32,
    has_window: bool,
    forget_uses_initial_lifespan: bool,
    lists_forget: bool,
}

impl MemoryModulation {
    pub const NONE: Self = Self {
        formation: 1.0,
        freeze: 0.0,
        capture: 0.0,
        capture_percent: 0.0,
        forget: 0.0,
        forget_window: 0,
        has_window: false,
        forget_uses_initial_lifespan: false,
        lists_forget: false,
    };

    /// Closed: the area forms no new memory neurons. Known patterns still fire
    pub fn formation(&self) -> ModulatedStrength {
        ModulatedStrength::from_factor(self.formation.clamp(0.0, 1.0))
    }

    /// The area is a full snapshot: nothing is created, ages, expires or is promoted
    pub fn is_frozen(&self) -> bool {
        self.freeze > 0.0
    }

    /// Some(strength in percent, 1 to 100) while the area records
    pub fn capture(&self) -> Option<f32> {
        if self.capture > 0.0 {
            Some(self.capture_percent)
        } else {
            None
        }
    }

    /// Some while a forget signal is active
    pub fn forget(&self) -> Option<MemoryForget> {
        if self.forget > 0.0 {
            Some(MemoryForget {
                signal: self.forget,
                recency_window_bursts: if self.has_window {
                    Some(self.forget_window)
                } else {
                    None
                },
                uses_initial_lifespan: self.forget_uses_initial_lifespan,
            })
        } else {
            None
        }
    }

    /// Whether the area lists a forget modulator at all, active or not
    pub fn lists_forget(&self) -> bool {
        self.lists_forget
    }

    /// Adds the signal of one modulator of this list, in the order of the genome
    pub(super) fn add(&mut self, settings: &ModulatorSettings, signal: f32) {
        match settings.kind() {
            ModulatorKind::MemoryFormation => self.formation *= 1.0 + signal,
            ModulatorKind::MemoryFreeze => self.freeze += signal,
            ModulatorKind::MemoryCapture => {
                self.capture += signal;
                self.capture_percent = self.capture_percent.max(settings.magnitude_percent());
            }
            ModulatorKind::MemoryForget => {
                self.lists_forget = true;
                self.forget += signal;
                if signal > 0.0 {
                    match settings.recency_window_bursts() {
                        Some(window) => {
                            self.forget_window = if self.has_window {
                                self.forget_window.max(window)
                            } else {
                                window
                            };
                            self.has_window = true;
                        }
                        None => self.forget_uses_initial_lifespan = true,
                    }
                }
            }
            _ => {}
        }
    }
}

/// What a memory area does when its forget modulators are active
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MemoryForget {
    /// Sum of the signals. Above 0
    pub signal: f32,
    /// The longest recall window of the active modulators that set one
    pub recency_window_bursts: Option<u32>,
    /// An active modulator set no window, which means the initial lifespan of the area
    pub uses_initial_lifespan: bool,
}

/// The tables of levels, for reading. Index 0 of each is `NONE`. An index that is out of range
/// stops the program: the plan was checked when it was set (`check_subscriptions`)
#[derive(Debug, Clone, Copy)]
pub struct ModulationLevels<'a> {
    mapping: &'a [MappingModulation],
    neuron: &'a [NeuronModulation],
    memory: &'a [MemoryModulation],
}

impl<'a> ModulationLevels<'a> {
    pub fn new(
        mapping: &'a [MappingModulation],
        neuron: &'a [NeuronModulation],
        memory: &'a [MemoryModulation],
    ) -> Self {
        Self {
            mapping,
            neuron,
            memory,
        }
    }

    /// What a mapping entry gets
    pub fn mapping<Q: QuantizedUnsignedIntegerUnwrappedTrait>(
        &self,
        index: MappingModulationIndex<Q>,
    ) -> MappingModulation {
        self.mapping[index.quant_to_usize()]
    }

    /// What the neurons of an area get
    pub fn neuron<Q: QuantizedUnsignedIntegerUnwrappedTrait>(
        &self,
        index: NeuronModulationIndex<Q>,
    ) -> NeuronModulation {
        self.neuron[index.quant_to_usize()]
    }

    /// What a memory area gets
    pub fn memory<Q: QuantizedUnsignedIntegerUnwrappedTrait>(
        &self,
        index: MemoryModulationIndex<Q>,
    ) -> MemoryModulation {
        self.memory[index.quant_to_usize()]
    }
}
