//! What a modulator is: its kind, how strong its signal is and how long it lasts

/// What a modulator changes. Each kind acts on one kind of target
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    /// A memory area records
    MemoryCapture,
    /// A memory area forgets
    MemoryForget,
}

/// What a kind of modulator acts on, and so which table of levels it lands in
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
            Self::MemoryFormation
            | Self::MemoryFreeze
            | Self::MemoryCapture
            | Self::MemoryForget => ModulatorTarget::MemoryArea,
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

/// How long the effect of one firing of the driver lasts
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModulatorTiming {
    /// The signal is there in every burst in which the driver fires
    FollowsDriver,
    /// The driver is made to fire for `duration_bursts` bursts with the strength of the first, then
    /// it rests for `rest_bursts` bursts, and at least one
    Own {
        duration_bursts: u16,
        rest_bursts: u16,
    },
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
    /// A capture or forget needs a magnitude from 1 to 100
    #[error("a capture or forget needs a magnitude from 1 to 100")]
    MagnitudeOutOfRange,
    /// A duration of 0 bursts would never fire
    #[error("duration must be at least 1 burst")]
    DurationZero,
    /// A graded modulator needs a full scale above 0
    #[error("a graded modulator needs a full scale above 0")]
    FullScaleNotPositive,
    /// Only a forget has a recall window
    #[error("only a forget has a recall window")]
    WindowOnOtherKind,
    /// A recall window of 0 bursts recalls nothing
    #[error("a recall window must be at least 1 burst")]
    WindowZero,
}

/// One modulator, checked. Which area drives it, and who lists it, are kept elsewhere
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModulatorSettings {
    kind: ModulatorKind,
    magnitude_percent: f32,
    strength: ModulatorStrength,
    timing: ModulatorTiming,
    recency_window_bursts: Option<u32>,
}

impl ModulatorSettings {
    /// Checks the settings. `recency_window_bursts` is the recall window of a forget (at least 1).
    /// No other kind has one
    pub fn new(
        kind: ModulatorKind,
        magnitude_percent: f32,
        strength: ModulatorStrength,
        timing: ModulatorTiming,
        recency_window_bursts: Option<u32>,
    ) -> Result<Self, ModulatorSettingsError> {
        if !magnitude_percent.is_finite() {
            return Err(ModulatorSettingsError::MagnitudeNotFinite);
        }
        if magnitude_percent < -100.0 {
            return Err(ModulatorSettingsError::MagnitudeBelowMinus100);
        }
        match kind {
            ModulatorKind::MemoryFreeze if magnitude_percent <= 0.0 => {
                return Err(ModulatorSettingsError::FreezeMagnitudeNotPositive);
            }
            ModulatorKind::MemoryCapture | ModulatorKind::MemoryForget
                if !(1.0..=100.0).contains(&magnitude_percent) =>
            {
                return Err(ModulatorSettingsError::MagnitudeOutOfRange);
            }
            _ => {}
        }
        if let ModulatorTiming::Own {
            duration_bursts: 0, ..
        } = timing
        {
            return Err(ModulatorSettingsError::DurationZero);
        }
        if let ModulatorStrength::Graded { full_scale } = strength {
            if !(full_scale.is_finite() && full_scale > 0.0) {
                return Err(ModulatorSettingsError::FullScaleNotPositive);
            }
        }
        if let Some(window) = recency_window_bursts {
            if kind != ModulatorKind::MemoryForget {
                return Err(ModulatorSettingsError::WindowOnOtherKind);
            }
            if window == 0 {
                return Err(ModulatorSettingsError::WindowZero);
            }
        }
        Ok(Self {
            kind,
            magnitude_percent,
            strength,
            timing,
            recency_window_bursts,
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

    /// Recall window of a forget. None for every other kind, and for a forget that uses the
    /// initial lifespan of its area
    pub const fn recency_window_bursts(&self) -> Option<u32> {
        self.recency_window_bursts
    }

    /// The signal of one burst: the magnitude as a fraction, times the strength. 0 if the driver
    /// did not fire. `potential` is the charge the driver fired with and only matters if graded
    pub fn signal(&self, driver_fired: bool, potential: f32) -> f32 {
        if !driver_fired {
            return 0.0;
        }
        let strength = match self.strength {
            ModulatorStrength::Fixed => 1.0,
            ModulatorStrength::Graded { full_scale } => (potential / full_scale).min(1.0),
        };
        (self.magnitude_percent / 100.0) * strength
    }
}
