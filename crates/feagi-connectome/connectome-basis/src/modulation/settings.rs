//! What a modulator is: its kind, how strong its signal is and how long it lasts

use serde::{Deserialize, Serialize};

/// What a modulator changes. Each kind acts on one kind of target
///
/// The previous engine has two more, which wait for what they act on: recording in memory areas, and forgetting. They go at the end, so
/// that the numbers of the others stay, which genome files hold
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ModulatorKind {
    /// Threshold of the neurons of an area
    FiringThreshold,
    /// Leak share of the neurons of an area
    Leak,
    /// Charge a neuron loses per burst, whatever its charge
    ConstantLeak,
    /// Excitability of the neurons of an area
    FiringProbability,
    /// What a synapse passes on
    TransmissionGain,
    /// Whether a synapse passes anything on. Closed without a signal
    Gate,
    /// Reward for learning
    Reward,
    /// Learning rate. At 0 or below, learning stops
    LearningRate,
    /// Whether a memory area forms new memory neurons
    MemoryFormation,
    /// Freezes a memory area
    MemoryFreeze,
}

/// What a kind of modulator acts on
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModulatorTarget {
    /// A mapping entry
    Mapping,
    /// The neurons of an area
    NeuronArea,
    /// A memory area
    MemoryArea,
}

impl ModulatorKind {
    /// The kind of target this kind of modulator is listed on
    pub const fn target(self) -> ModulatorTarget {
        match self {
            Self::FiringThreshold | Self::Leak | Self::ConstantLeak | Self::FiringProbability => {
                ModulatorTarget::NeuronArea
            }
            Self::TransmissionGain | Self::Gate | Self::Reward | Self::LearningRate => {
                ModulatorTarget::Mapping
            }
            Self::MemoryFormation | Self::MemoryFreeze => ModulatorTarget::MemoryArea,
        }
    }
}

/// How strong the signal is when the driver fires
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ModulatorStrength {
    /// Always the full magnitude
    Fixed,
    /// Follows the potential the driver fired with. At `full_scale` and above, the full magnitude
    Graded { full_scale: f32 },
}

/// How long the effect of one fire of the driver lasts
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModulatorTiming {
    /// The bursts the signal is there, from the one the driver fired in. At least 1
    pub duration_bursts: u16,
    /// The bursts after the effect in which a fire of the driver starts nothing
    pub pause_bursts: u16,
}

impl ModulatorTiming {
    /// The signal is there in exactly the bursts the driver fires in
    pub const EVERY_FIRE: Self = Self {
        duration_bursts: 1,
        pause_bursts: 0,
    };
}

/// Why the settings of a modulator are refused
#[derive(Debug, thiserror::Error, Clone, Copy, PartialEq, Eq)]
pub enum ModulatorSettingsError {
    /// Not a number
    #[error("magnitude must be a finite number")]
    MagnitudeNotFinite,
    /// Below -100 percent, which would turn a factor negative
    #[error("magnitude must be at least -100 percent")]
    MagnitudeBelowMinus100,
    /// A freeze needs a magnitude above 0
    #[error("a freeze needs a magnitude above 0")]
    FreezeMagnitudeNotPositive,
    /// A duration of 0 bursts would never fire
    #[error("duration must be at least 1 burst")]
    DurationZero,
    /// A graded modulator needs a full scale above 0
    #[error("a graded modulator needs a full scale above 0")]
    FullScaleNotPositive,
}

/// One modulator, checked. Which area drives it, and who lists it, are kept elsewhere
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModulatorSettings {
    kind: ModulatorKind,
    magnitude_percent: f32,
    strength: ModulatorStrength,
    timing: ModulatorTiming,
}

impl ModulatorSettings {
    /// Checks the settings
    pub fn new(
        kind: ModulatorKind,
        magnitude_percent: f32,
        strength: ModulatorStrength,
        timing: ModulatorTiming,
    ) -> Result<Self, ModulatorSettingsError> {
        if !magnitude_percent.is_finite() {
            return Err(ModulatorSettingsError::MagnitudeNotFinite);
        }
        if magnitude_percent < -100.0 {
            return Err(ModulatorSettingsError::MagnitudeBelowMinus100);
        }
        if kind == ModulatorKind::MemoryFreeze && magnitude_percent <= 0.0 {
            return Err(ModulatorSettingsError::FreezeMagnitudeNotPositive);
        }
        if timing.duration_bursts == 0 {
            return Err(ModulatorSettingsError::DurationZero);
        }
        if let ModulatorStrength::Graded { full_scale } = strength {
            if !(full_scale.is_finite() && full_scale > 0.0) {
                return Err(ModulatorSettingsError::FullScaleNotPositive);
            }
        }
        Ok(Self {
            kind,
            magnitude_percent,
            strength,
            timing,
        })
    }

    pub const fn kind(&self) -> ModulatorKind {
        self.kind
    }

    /// Signal at full strength, in percent
    pub const fn magnitude_percent(&self) -> f32 {
        self.magnitude_percent
    }

    pub const fn strength(&self) -> ModulatorStrength {
        self.strength
    }

    pub const fn timing(&self) -> ModulatorTiming {
        self.timing
    }

    /// The signal of one burst: the magnitude as a fraction, times the strength. 0 without an effect.
    /// `potential` is the charge the driver fired with and only matters if graded
    pub fn signal(&self, is_in_effect: bool, potential: f32) -> f32 {
        if !is_in_effect {
            return 0.0;
        }
        let strength = match self.strength {
            ModulatorStrength::Fixed => 1.0,
            ModulatorStrength::Graded { full_scale } => (potential / full_scale).min(1.0),
        };
        (self.magnitude_percent / 100.0) * strength
    }
}
