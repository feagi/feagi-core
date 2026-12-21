//! Leak that is not a fixed share: a constant leak, and a leak that tunes itself
//!
//! A constant leak takes a fixed charge from a neuron in every burst. A self-tuning leak (the
//! homeostat) moves the leak of each neuron so that the neuron fires at a target rate: a neuron
//! that fires too often leaks more, one that is too quiet leaks less. It either drives the leak
//! share of the neuron, or a leak current that adds to the constant leak.
//!
//! Everything here is a pure function over numbers: each neuron updates only its own state, so a
//! caller may step the neurons of an area on any number of threads and get the same bits.
//!
//! The same brain also gets the same bits on every platform: the exponential function is from
//! `libm` and powers are multiplied out here, as the standard library takes both from the platform.

use feagi_basis::create_wrapped_quantized_unsigned_integer;
use feagi_basis::quantization::quantizable::QuantizedUnsignedIntegerUnwrappedTrait;
use serde::{Deserialize, Serialize};

create_wrapped_quantized_unsigned_integer!(
    /// Which leak regulation the neurons of an area use. 0 is none: a plain leak share
    pub LeakRegulationIndex
);

impl<Q: QuantizedUnsignedIntegerUnwrappedTrait> LeakRegulationIndex<Q> {
    /// The area has no leak regulation
    pub const NONE: Self = Self::QUANT_ZERO;
}

/// How the leak follows the firing record
///
/// Genome files store the variant by its place in this list, so the order is part of the file format
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LeakRule {
    /// The leak moves by the gain times the error of the firing rate, every n bursts
    Proportional,
    /// The leak is one of a number of levels. A spike moves it one level up, and a stretch of
    /// silent bursts moves it one level down. Every burst, whatever the cadence
    Counter,
}

/// What the homeostat drives
///
/// Genome files store the variant by its place in this list, so the order is part of the file format
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LeakTarget {
    /// The leak share of each neuron
    Coefficient,
    /// A leak current of each neuron, which adds to the constant leak of the area
    Current,
}

/// Where the firing rate that a neuron is held to comes from
///
/// Genome files store the variant by its place in this list, so the order is part of the file format
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LeakSetPoint {
    /// One rate for every neuron of the area
    Area,
    /// The rate each neuron has on its own, measured first during the arming bursts
    PerNeuron,
}

/// What to do with a neuron whose own rate, measured while arming, is below the minimum
///
/// Genome files store the variant by its place in this list, so the order is part of the file format
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SilentNeurons {
    /// Its target is 0. Its leak rises above the base when it fires and falls back to the base
    /// (never below) when it is silent
    OneSided,
    /// Not regulated: its leak stays at the base
    Unregulated,
}

/// Why leak settings are refused
#[derive(Debug, thiserror::Error, Clone, Copy, PartialEq, Eq)]
pub enum LeakRegulationError {
    /// The base leak or the constant leak is not a number, or the constant leak is negative
    #[error("base leak and constant leak must be numbers, constant leak at least 0")]
    BaseNotValid,
    /// The time constant of the firing rate is not above 0
    #[error("the time constant of the firing rate must be above 0")]
    RateTauNotPositive,
    /// The gain is negative or not a number
    #[error("gain must be a number, at least 0")]
    GainNotValid,
    /// The target firing rate is not between 0 and 1
    #[error("target firing rate must be between 0 and 1")]
    TargetRateOutOfRange,
    /// The smallest and largest value of the driven leak are not numbers in range, or are the
    /// wrong way round
    #[error("smallest and largest leak must be in range and in order")]
    BoundsNotValid,
    /// The arming time is 0 bursts
    #[error("arming needs at least 1 burst")]
    ArmBurstsZero,
    /// The time constant of arming is not above 0
    #[error("the time constant of arming must be above 0")]
    ArmTauNotPositive,
    /// The smallest target rate is not between 0 and 1
    #[error("smallest target rate must be between 0 and 1")]
    MinTargetRateOutOfRange,
    /// A counter needs at least 2 levels
    #[error("a counter needs at least 2 levels")]
    LevelsBelowTwo,
    /// A counter needs a window of at least 1 burst
    #[error("a counter needs a window of at least 1 burst")]
    TimeoutZero,
}

/// What the genome says about the homeostat of an area
///
/// Genome files store the fields in this order and without their names, so the order is part of the file format
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LeakHomeostatSettings {
    pub rule: LeakRule,
    pub target: LeakTarget,
    pub set_point: LeakSetPoint,
    pub silent_neurons: SilentNeurons,
    /// Share of bursts in which a neuron should fire, 0 to 1. Used by an area set point
    pub target_firing_per_burst: f32,
    /// Time constant, in bursts, of the running average of the firing of a neuron
    pub rate_ema_tau_bursts: f32,
    /// How far the leak moves per unit of rate error. For a leak current, as a share of its range
    pub gain: f32,
    /// Smallest value of the driven leak. A share from 0 to 1, or a current of at least 0
    pub min: f32,
    /// Largest value of the driven leak, in the same unit
    pub max: f32,
    /// A proportional leak moves in every n-th burst. 0 counts as 1
    pub update_every_n_bursts: u32,
    /// Per neuron set point: bursts spent measuring the own rate of each neuron
    pub arm_bursts: u32,
    /// Time constant of the average while arming. None: a quarter of `arm_bursts`
    pub arm_tau_bursts: Option<f32>,
    /// Per neuron set point: a neuron with a measured rate below this counts as silent
    pub min_target_firing_per_burst: f32,
    /// Counter: number of levels between `min` and `max`, at least 2
    pub leak_levels: u32,
    /// Counter: silent bursts that cost one level, at least 1
    pub counter_timeout_bursts: u32,
}

/// The settings of a homeostat, checked, with the numbers that need `exp` worked out
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LeakHomeostat {
    rule: LeakRule,
    target: LeakTarget,
    set_point: LeakSetPoint,
    silent_neurons: SilentNeurons,
    target_rate: f32,
    /// Share of the average that a burst replaces: `1 - exp(-1 / tau)`
    alpha_rate: f32,
    /// The same for the average while arming
    alpha_arm: f32,
    /// What a started-at-0 average of `arm_bursts` samples has reached: `1 - (1 - alpha_arm)^n`
    arm_bias: f32,
    gain: f32,
    min: f32,
    max: f32,
    /// Value every neuron starts at, and one-sided neurons fall back to
    base: f32,
    base_level: u32,
    levels: u32,
    timeout: u32,
    every: u32,
    arm_bursts: u32,
    min_target_rate: f32,
}

/// Per neuron class of a homeostat
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NeuronClass {
    /// Not regulated (yet): arming, or measured silent and left alone
    Unregulated,
    /// Held to its own rate, up and down
    TwoSided,
    /// Measured silent: target 0, and its leak does not go below the base
    OneSided,
}

/// What every neuron of an area needs to know about this burst. Made once per burst by
/// `LeakHomeostat::burst`
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeakHomeostatBurst {
    /// A proportional leak moves in this burst
    step_due: bool,
    /// Neurons measure their own rate, and the leak stays
    arming: bool,
    /// The last arming burst: the measured rates become the targets
    freezing: bool,
}

/// What the homeostat keeps of one neuron
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LeakHomeostatNeuron {
    /// Running average of the firing, 0 to 1
    average: f32,
    /// The driven leak: a share, or a current
    leak: f32,
    /// While arming, the running average used to measure the own rate. After: the target
    target: f32,
    /// Counter: the level
    level: u32,
    /// Counter: bursts since the last spike or step down
    silent_bursts: u32,
    class: NeuronClass,
}

/// What the genome says about the leak of an area besides its leak share: a constant leak, and whether it tunes itself
///
/// Genome files store the fields in this order and without their names, so the order is part of the file format
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LeakRegulationSettings {
    /// Charge lost per burst by every neuron, 0 or more
    pub constant_leak: f32,
    pub homeostat: Option<LeakHomeostatSettings>,
}

/// The leak of the neurons of one area, when it is not a fixed share
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LeakRegulation {
    base_leak: f32,
    constant_leak: f32,
    homeostat: Option<LeakHomeostat>,
}

impl LeakRegulation {
    /// `base_leak` is the leak share of the area. It is a copy: the neuron model owns it
    pub fn new(
        base_leak: f32,
        constant_leak: f32,
        homeostat: Option<LeakHomeostat>,
    ) -> Result<Self, LeakRegulationError> {
        if !base_leak.is_finite() || !constant_leak.is_finite() || constant_leak < 0.0 {
            return Err(LeakRegulationError::BaseNotValid);
        }
        Ok(Self {
            base_leak,
            constant_leak,
            homeostat,
        })
    }

    pub const fn base_leak(&self) -> f32 {
        self.base_leak
    }

    /// Charge lost per burst by every neuron of the area
    pub const fn constant_leak(&self) -> f32 {
        self.constant_leak
    }

    pub const fn homeostat(&self) -> Option<&LeakHomeostat> {
        self.homeostat.as_ref()
    }
}

impl LeakHomeostat {
    /// Checks the settings and works out the shares of the running averages. `base_leak` is the leak
    /// share of the area
    pub fn new(
        settings: &LeakHomeostatSettings,
        base_leak: f32,
    ) -> Result<Self, LeakRegulationError> {
        check(settings, base_leak)?;
        let alpha_rate = 1.0 - libm::expf(-1.0 / settings.rate_ema_tau_bursts);
        let alpha_arm = 1.0 - libm::expf(-1.0 / arm_tau(settings));
        let arm_bias = 1.0 - power(1.0 - alpha_arm, settings.arm_bursts);
        Self::from_computed(settings, base_leak, alpha_rate, alpha_arm, arm_bias)
    }

    /// The same, with the three numbers `new` works out given. To repeat what was recorded where the
    /// exponential function has other last digits, and for a chip that gets its plan ready made
    pub fn from_computed(
        settings: &LeakHomeostatSettings,
        base_leak: f32,
        alpha_rate: f32,
        alpha_arm: f32,
        arm_bias: f32,
    ) -> Result<Self, LeakRegulationError> {
        check(settings, base_leak)?;
        let (min, max) = match settings.target {
            LeakTarget::Coefficient => (settings.min.clamp(0.0, 1.0), settings.max.clamp(0.0, 1.0)),
            LeakTarget::Current => (settings.min.max(0.0), settings.max.max(0.0)),
        };
        let base = match settings.target {
            LeakTarget::Current => 0.5 * (min + max),
            LeakTarget::Coefficient => base_leak.clamp(0.0, 1.0),
        };
        let levels = settings.leak_levels.max(2);
        Ok(Self {
            rule: settings.rule,
            target: settings.target,
            set_point: settings.set_point,
            silent_neurons: settings.silent_neurons,
            target_rate: settings.target_firing_per_burst.clamp(0.0, 1.0),
            alpha_rate,
            alpha_arm,
            arm_bias,
            gain: settings.gain,
            min,
            max,
            base,
            base_level: nearest_level(min, max, levels, base),
            levels,
            timeout: settings.counter_timeout_bursts.max(1),
            every: settings.update_every_n_bursts.max(1),
            arm_bursts: settings.arm_bursts,
            min_target_rate: settings.min_target_firing_per_burst,
        })
    }

    /// What the leak of the neurons of this area is
    pub const fn target(&self) -> LeakTarget {
        self.target
    }

    /// Where every neuron starts: the base leak, or the middle of the range of a leak current
    pub const fn base(&self) -> f32 {
        self.base
    }

    /// What burst number `number` means for the neurons of the area, counted from 1 since it was set up. Every neuron can
    /// work this out, so nothing has to run per area and burst
    pub fn burst(&self, number: u64) -> LeakHomeostatBurst {
        let arm_bursts = u64::from(self.arm_bursts);
        let measures_first = self.set_point == LeakSetPoint::PerNeuron;
        LeakHomeostatBurst {
            step_due: number.is_multiple_of(u64::from(self.every)),
            arming: measures_first && number <= arm_bursts,
            freezing: measures_first && number == arm_bursts,
        }
    }

    fn is_counter(&self) -> bool {
        self.rule == LeakRule::Counter
    }

    fn is_current(&self) -> bool {
        self.target == LeakTarget::Current
    }

    fn classify(&self, target: f32) -> NeuronClass {
        if target >= self.min_target_rate {
            NeuronClass::TwoSided
        } else if self.silent_neurons == SilentNeurons::OneSided {
            NeuronClass::OneSided
        } else {
            NeuronClass::Unregulated
        }
    }
}

impl LeakHomeostatNeuron {
    /// A neuron at the start of its area: at the base leak, with no firing record
    pub fn new(area: &LeakHomeostat) -> Self {
        Self {
            average: 0.0,
            leak: area.base,
            target: 0.0,
            level: if area.is_counter() { area.base_level } else { 0 },
            silent_bursts: 0,
            // With an area set point every neuron is held to the same rate from the start
            class: if area.set_point == LeakSetPoint::Area {
                NeuronClass::TwoSided
            } else {
                NeuronClass::Unregulated
            },
        }
    }

    /// The area's base leak changed: the leak starts again from the base of the new area (`area`), and every count of
    /// silent bursts starts again. The running average of the firing, and what was measured while arming, stay. The old
    /// core does the same (`reseed_leak`)
    pub fn restart_from_base(&mut self, area: &LeakHomeostat) {
        self.leak = area.base;
        self.level = if area.is_counter() { area.base_level } else { 0 };
        self.silent_bursts = 0;
    }

    /// The leak to use in the next step: a share, or a current, as the area's target says
    pub const fn leak(&self) -> f32 {
        self.leak
    }

    /// Running average of the firing of the neuron, 0 to 1
    pub const fn average(&self) -> f32 {
        self.average
    }

    /// Whether the leak of the neuron is being adjusted now
    pub const fn is_regulated(&self) -> bool {
        !matches!(self.class, NeuronClass::Unregulated)
    }
}

/// One burst of the homeostat for one neuron. `fired` is whether the neuron fired in this burst
pub fn step_leak_homeostat(
    area: &LeakHomeostat,
    burst: &LeakHomeostatBurst,
    neuron: &mut LeakHomeostatNeuron,
    fired: bool,
) {
    let spike: f32 = if fired { 1.0 } else { 0.0 };
    neuron.average = (1.0 - area.alpha_rate) * neuron.average + area.alpha_rate * spike;
    let mut one_sided = false;
    let target = if area.set_point == LeakSetPoint::PerNeuron {
        if burst.arming {
            neuron.target = (1.0 - area.alpha_arm) * neuron.target + area.alpha_arm * spike;
            if burst.freezing {
                let measured = if area.arm_bias > 0.0 {
                    neuron.target / area.arm_bias
                } else {
                    0.0
                };
                neuron.target = measured.clamp(0.0, 1.0);
                neuron.class = area.classify(neuron.target);
            }
            return;
        }
        match neuron.class {
            NeuronClass::Unregulated => return,
            NeuronClass::OneSided => {
                one_sided = true;
                0.0
            }
            NeuronClass::TwoSided => neuron.target,
        }
    } else {
        area.target_rate
    };
    if area.is_counter() {
        step_counter(area, neuron, fired, one_sided);
        return;
    }
    if !burst.step_due {
        return;
    }
    let error: f32 = neuron.average - target;
    let gain_step = if area.is_current() {
        area.gain * (area.max - area.min)
    } else {
        area.gain
    };
    if one_sided {
        // The floor is the base leak, kept inside the range
        let floor = area.base.clamp(area.min, area.max);
        let next = if neuron.average >= area.min_target_rate {
            neuron.leak + gain_step * error
        } else {
            neuron.leak - area.gain * (neuron.leak - area.base)
        };
        neuron.leak = next.clamp(floor, area.max);
    } else {
        neuron.leak = (neuron.leak + gain_step * error).clamp(area.min, area.max);
    }
}

/// The counter rule: a spike steps the level up, a full silent window steps it down once
fn step_counter(area: &LeakHomeostat, neuron: &mut LeakHomeostatNeuron, fired: bool, one_sided: bool) {
    let floor = if one_sided { area.base_level } else { 0 };
    let top = area.levels - 1;
    let mut level = neuron.level.min(top);
    if fired {
        level = (level + 1).min(top);
        neuron.silent_bursts = 0;
    } else {
        neuron.silent_bursts += 1;
        if neuron.silent_bursts >= area.timeout {
            level = level.saturating_sub(1).max(floor.min(top));
            neuron.silent_bursts = 0;
        }
    }
    neuron.level = level;
    let value = grid_value(area.min, area.max, area.levels, level);
    neuron.leak = if area.is_current() {
        value
    } else {
        value.clamp(0.0, 1.0)
    };
}

/// Value of grid level `i` of `levels` between `lo` and `hi`
fn grid_value(lo: f32, hi: f32, levels: u32, i: u32) -> f32 {
    let steps = levels.saturating_sub(1).max(1) as f32;
    lo + (i as f32) * (hi - lo) / steps
}

/// Grid level nearest to `value`
fn nearest_level(lo: f32, hi: f32, levels: u32, value: f32) -> u32 {
    let top = levels.saturating_sub(1);
    if hi <= lo || top == 0 {
        return 0;
    }
    let level = round_half_away((value - lo) / (hi - lo) * top as f32);
    if level.is_finite() {
        (level.max(0.0) as u32).min(top)
    } else {
        0
    }
}

/// `f32::round` without `std`: halves go away from 0
fn round_half_away(x: f32) -> f32 {
    // Above 2^23 every f32 is a whole number already
    if !(-8_388_608.0..=8_388_608.0).contains(&x) {
        return x;
    }
    let whole = (x as i32) as f32;
    let rest = x - whole;
    if rest >= 0.5 {
        whole + 1.0
    } else if rest <= -0.5 {
        whole - 1.0
    } else {
        whole
    }
}

/// `base` to the power of `exponent`, by squaring. In this fixed order the digits are the same everywhere
fn power(mut base: f32, mut exponent: u32) -> f32 {
    let mut result = 1.0;
    while exponent > 0 {
        if exponent % 2 == 1 {
            result *= base;
        }
        base *= base;
        exponent /= 2;
    }
    result
}

fn arm_tau(settings: &LeakHomeostatSettings) -> f32 {
    settings
        .arm_tau_bursts
        .unwrap_or_else(|| (settings.arm_bursts.max(1) as f32) / 4.0)
        .max(1e-3)
}

fn check(settings: &LeakHomeostatSettings, base_leak: f32) -> Result<(), LeakRegulationError> {
    if !base_leak.is_finite() {
        return Err(LeakRegulationError::BaseNotValid);
    }
    if !settings.rate_ema_tau_bursts.is_finite() || settings.rate_ema_tau_bursts <= 0.0 {
        return Err(LeakRegulationError::RateTauNotPositive);
    }
    if !settings.gain.is_finite() || settings.gain < 0.0 {
        return Err(LeakRegulationError::GainNotValid);
    }
    if !(0.0..=1.0).contains(&settings.target_firing_per_burst) {
        return Err(LeakRegulationError::TargetRateOutOfRange);
    }
    let in_range = match settings.target {
        LeakTarget::Coefficient => {
            (0.0..=1.0).contains(&settings.min) && (0.0..=1.0).contains(&settings.max)
        }
        LeakTarget::Current => {
            settings.min.is_finite()
                && settings.max.is_finite()
                && settings.min >= 0.0
                && settings.max >= 0.0
        }
    };
    if !in_range || settings.min > settings.max {
        return Err(LeakRegulationError::BoundsNotValid);
    }
    if settings.arm_bursts == 0 {
        return Err(LeakRegulationError::ArmBurstsZero);
    }
    if let Some(tau) = settings.arm_tau_bursts {
        if !tau.is_finite() || tau <= 0.0 {
            return Err(LeakRegulationError::ArmTauNotPositive);
        }
    }
    if !(0.0..=1.0).contains(&settings.min_target_firing_per_burst) {
        return Err(LeakRegulationError::MinTargetRateOutOfRange);
    }
    if settings.rule == LeakRule::Counter {
        if settings.leak_levels < 2 {
            return Err(LeakRegulationError::LevelsBelowTwo);
        }
        if settings.counter_timeout_bursts < 1 {
            return Err(LeakRegulationError::TimeoutZero);
        }
    }
    Ok(())
}

/// Membrane charge after `idle_bursts` bursts of leak without input: a share `leak` of the charge
/// and a constant `constant_leak` per burst, which does not take a charge below 0 and does not
/// touch a negative charge
///
/// With no constant leak, `charge * (1 - leak)^idle_bursts`. Otherwise the closed form, worked out
/// in `f64` and rounded to `f32`.
pub fn leak_charge(charge: f32, leak: f32, constant_leak: f32, idle_bursts: u16) -> f32 {
    let elapsed = u64::from(idle_bursts);
    if constant_leak == 0.0 {
        return charge * leak_retention(leak, elapsed);
    }
    leak_charge_f64(
        f64::from(charge),
        f64::from(leak),
        f64::from(constant_leak),
        elapsed,
    ) as f32
}

/// Share of the charge that survives `elapsed` bursts of leak
fn leak_retention(leak: f32, elapsed: u64) -> f32 {
    if elapsed == 0 || leak == 0.0 {
        return 1.0;
    }
    let base = 1.0 - leak;
    if elapsed == 1 {
        return base;
    }
    power_f64(f64::from(base), elapsed) as f32
}

fn leak_charge_f64(charge: f64, leak: f64, constant_leak: f64, elapsed: u64) -> f64 {
    if elapsed == 0 {
        return charge;
    }
    let retention = power_f64(1.0 - leak, elapsed);
    if charge < 0.0 || constant_leak == 0.0 {
        return charge * retention;
    }
    let drained = if leak == 0.0 {
        charge - elapsed as f64 * constant_leak
    } else {
        charge * retention - constant_leak * (1.0 - retention) / leak
    };
    if drained > 0.0 {
        drained
    } else {
        0.0
    }
}

/// `base ^ exponent` by squaring, in `f64`
fn power_f64(base: f64, exponent: u64) -> f64 {
    let mut result = 1.0_f64;
    let mut factor = base;
    let mut n = exponent;
    while n > 0 {
        if n & 1 == 1 {
            result *= factor;
        }
        n >>= 1;
        if n > 0 {
            factor *= factor;
        }
    }
    result
}
