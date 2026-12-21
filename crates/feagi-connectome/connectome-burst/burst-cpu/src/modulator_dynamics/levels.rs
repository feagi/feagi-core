//! What the modulators of a list make of their targets in this burst

use connectome_basis::modulation::{ModulatedStrength, ModulatorIndex, ModulatorKind, ModulatorListIndex};
use feagi_basis::quantization::quantizable::{QuantizedUnsignedIntegerTrait, QuantizedUnsignedIntegerUnwrappedTrait};

/// What a modulator says from the burst its signal was worked out in, until the next one is
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModulatorSignal {
    pub kind: ModulatorKind,
    /// Its magnitude as a fraction, times its strength. 0 without an effect
    pub signal: f32,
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

    /// Adds what one modulator of the list says. In the order of the list, as that decides the last digit
    fn add(&mut self, ModulatorSignal { kind, signal }: ModulatorSignal) {
        match kind {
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

    /// Adds what one modulator of the list says. In the order of the list, as that decides the last digit
    fn add(&mut self, ModulatorSignal { kind, signal }: ModulatorSignal) {
        match kind {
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
}

impl MemoryModulation {
    pub const NONE: Self = Self {
        formation: 1.0,
        freeze: 0.0,
    };

    /// Closed: the area forms no new memory neurons. Known patterns still fire
    pub fn formation(&self) -> ModulatedStrength {
        ModulatedStrength::from_factor(self.formation.clamp(0.0, 1.0))
    }

    /// The area is a full snapshot: nothing is created, ages, expires or is promoted
    pub fn is_frozen(&self) -> bool {
        self.freeze > 0.0
    }

    /// Adds what one modulator of the list says. In the order of the list, as that decides the last digit
    fn add(&mut self, ModulatorSignal { kind, signal }: ModulatorSignal) {
        match kind {
            ModulatorKind::MemoryFormation => self.formation *= 1.0 + signal,
            ModulatorKind::MemoryFreeze => self.freeze += signal,
            _ => {}
        }
    }
}

/// The signals of all modulators and who is on which list, for reading. List `i` is `entries[list_starts[i]..list_starts[i + 1]]`,
/// and list 0 is empty. An index that is out of range stops the program: the edit that sets the lists checks them
///
/// Every target goes through its own list where it needs it. A list holds a few modulators, so this is no loop to split up
#[derive(Debug, Clone, Copy)]
pub struct ModulationLevels<'a> {
    signals: &'a [ModulatorSignal],
    list_starts: &'a [u32],
    entries: &'a [ModulatorIndex<u32>],
}

impl<'a> ModulationLevels<'a> {
    pub fn new(signals: &'a [ModulatorSignal], list_starts: &'a [u32], entries: &'a [ModulatorIndex<u32>]) -> Self {
        Self {
            signals,
            list_starts,
            entries,
        }
    }

    /// What the modulators of a list say, in its order
    fn of<Q: QuantizedUnsignedIntegerUnwrappedTrait>(&self, list: ModulatorListIndex<Q>) -> impl Iterator<Item = ModulatorSignal> + 'a {
        let list = list.quant_to_usize();
        let (start, end) = (self.list_starts[list] as usize, self.list_starts[list + 1] as usize);
        let signals = self.signals;
        self.entries[start..end]
            .iter()
            .map(move |modulator| signals[modulator.quant_to_usize()])
    }

    /// What a mapping entry gets. Kinds that act on other targets change nothing, so a list without a gate leaves it open
    pub fn mapping<Q: QuantizedUnsignedIntegerUnwrappedTrait>(&self, list: ModulatorListIndex<Q>) -> MappingModulation {
        let mut level = MappingModulation::NONE;
        if list != ModulatorListIndex::NONE {
            self.of(list).for_each(|signal| level.add(signal));
        }
        level
    }

    /// What the neurons of an area get
    pub fn neuron<Q: QuantizedUnsignedIntegerUnwrappedTrait>(&self, list: ModulatorListIndex<Q>) -> NeuronModulation {
        let mut level = NeuronModulation::NONE;
        if list != ModulatorListIndex::NONE {
            self.of(list).for_each(|signal| level.add(signal));
        }
        level
    }

    /// What a memory area gets
    pub fn memory<Q: QuantizedUnsignedIntegerUnwrappedTrait>(&self, list: ModulatorListIndex<Q>) -> MemoryModulation {
        let mut level = MemoryModulation::NONE;
        if list != ModulatorListIndex::NONE {
            self.of(list).for_each(|signal| level.add(signal));
        }
        level
    }
}
