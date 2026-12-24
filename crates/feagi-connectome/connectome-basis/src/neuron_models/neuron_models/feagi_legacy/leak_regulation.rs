//! Settings of a constant leak and a self-tuning leak (homeostat) of the legacy model.
//! The engines compute them

use feagi_basis::prelude::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};
use feagi_basis::quantization::quantizable::{DataValueQuantizationError, QuantizedDecimalUnwrappedTrait, QuantizedUnsignedIntegerUnwrappedTrait};
use crate::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::neuron_models::neuron_models::feagi_legacy::NMFeagiLegacyTrait;
use feagi_basis::neurons::CorticalAreaNeuronPotential;
use serde::{Deserialize, Serialize};

/// How the leak follows the firing record.
/// Genome files store the variant by its place in this list, so keep the order
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LeakRule {
    /// The leak moves by the gain times the error of the firing rate, every n bursts
    Proportional,
    /// The leak is one of a number of levels. A spike moves it one level up, and a stretch of
    /// silent bursts moves it one level down. Every burst, whatever the cadence
    Counter,
}

/// What the homeostat drives.
/// Genome files store the variant by its place in this list, so keep the order
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LeakTarget {
    /// The leak share of each neuron
    Coefficient,
    /// A leak current of each neuron, which adds to the constant leak of the area
    Current,
}

/// Where the firing rate a neuron is held to comes from.
/// Genome files store the variant by its place in this list, so keep the order
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LeakSetPoint {
    /// One rate for every neuron of the area
    Area,
    /// The rate each neuron has on its own, measured first during the arming bursts
    PerNeuron,
}

/// What to do with a neuron whose own rate, measured while arming, is below the minimum.
/// Genome files store the variant by its place in this list, so keep the order
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SilentNeurons {
    /// Target 0: its leak rises above the base when it fires, and never falls below the base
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
    /// The smallest and largest driven leak are out of range, or in the wrong order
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
    /// The levels of a counter are not a whole number of at least 2 that the potential type holds
    #[error("the levels of a counter must be a whole number of at least 2 that the potential type holds")]
    LevelsNotWhole,
    /// A count of bursts is not a whole number the periods of the model hold
    #[error("a count of bursts must be a whole number the periods of the model hold")]
    BurstsNotWhole,
    /// A counter needs a window of at least 1 burst
    #[error("a counter needs a window of at least 1 burst")]
    TimeoutZero,
}

/// A count of bursts as a period of the model. Refused above the largest whole number its periods hold
pub fn bursts_from_count<NM: NMFeagiLegacyTrait>(count: impl QuantizedUnsignedIntegerUnwrappedTrait) -> Result<NM::Period, LeakRegulationError> {
    let count = count.quant_to_u64_unchecked();
    if count > <NM::Period as QuantizedDecimalUnwrappedTrait>::MAX_CONSECUTIVE_INTEGER.quant_to_f64() as u64 {
        return Err(LeakRegulationError::BurstsNotWhole);
    }
    Ok(NM::Period::from_quantization(count as f64))
}

/// A count of levels as a value of the potential type. Refused above the largest whole number the type holds
pub fn levels_from_count<NM: NMFeagiLegacyTrait>(count: impl QuantizedUnsignedIntegerUnwrappedTrait) -> Result<NM::MembranePotentialQuant, LeakRegulationError> {
    let count = count.quant_to_u64_unchecked();
    if count > <NM::MembranePotentialQuant as QuantizedDecimalUnwrappedTrait>::MAX_CONSECUTIVE_INTEGER.quant_to_f64() as u64 {
        return Err(LeakRegulationError::LevelsNotWhole);
    }
    Ok(NM::MembranePotentialQuant::from_quantization(count as f64))
}

/// What the genome says about the homeostat of an area.
/// Genome files store the fields in this order and without their names, so keep the order
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LeakHomeostatSettings<NM: NMFeagiLegacyTrait> {
    pub rule: LeakRule,
    pub target: LeakTarget,
    pub set_point: LeakSetPoint,
    pub silent_neurons: SilentNeurons,
    /// Share of bursts in which a neuron should fire, 0 to 1. Used by an area set point
    pub target_firing_per_burst: NM::MembranePotentialQuant,
    /// Time constant, in bursts, of the running average of the firing of a neuron
    pub rate_ema_tau_bursts: NM::Period,
    /// How far the leak moves per unit of rate error. For a leak current, as a share of its range
    pub gain: NM::MembranePotentialQuant,
    /// Smallest value of the driven leak. A share from 0 to 1, or a current of at least 0
    pub min: NM::MembranePotentialQuant,
    /// Largest value of the driven leak, in the same unit
    pub max: NM::MembranePotentialQuant,
    /// A proportional leak moves in every n-th burst. 0 counts as 1
    pub update_every_n_bursts: NM::Period,
    /// Per neuron set point: bursts spent measuring the own rate of each neuron
    pub arm_bursts: NM::Period,
    /// Time constant of the average while arming. None: a quarter of `arm_bursts`
    pub arm_tau_bursts: Option<NM::Period>,
    /// Per neuron set point: a neuron with a measured rate below this counts as silent
    pub min_target_firing_per_burst: NM::MembranePotentialQuant,
    /// Counter: number of levels between `min` and `max`, at least 2
    pub leak_levels: NM::MembranePotentialQuant,
    /// Counter: silent bursts that cost one level, at least 1
    pub counter_timeout_bursts: NM::Period,
}

/// The leak of an area besides its leak share: a constant leak, and whether it tunes itself.
/// Genome files store the fields in this order and without their names, so keep the order
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LeakRegulationSettings<NM: NMFeagiLegacyTrait> {
    /// Charge lost per burst by every neuron, 0 or more
    pub constant_leak: NM::MembranePotentialQuant,
    #[serde(bound = "")]
    pub homeostat: Option<LeakHomeostatSettings<NM>>,
}

impl<NM: NMFeagiLegacyTrait> LeakHomeostatSettings<NM> {
    /// Converts to another decimal type. Returns an error if a decimal becomes infinite or NaN
    pub fn try_to_quantization<To: NMFeagiLegacyTrait>(&self) -> Result<LeakHomeostatSettings<To>, DataValueQuantizationError> {
        let convert = QuantizedDecimalTrait::try_to_quantization::<To::MembranePotentialQuant>;
        let period = QuantizedDecimalTrait::try_to_quantization::<To::Period>;
        Ok(LeakHomeostatSettings {
            rule: self.rule,
            target: self.target,
            set_point: self.set_point,
            silent_neurons: self.silent_neurons,
            target_firing_per_burst: convert(self.target_firing_per_burst)?,
            rate_ema_tau_bursts: period(self.rate_ema_tau_bursts)?,
            gain: convert(self.gain)?,
            min: convert(self.min)?,
            max: convert(self.max)?,
            update_every_n_bursts: period(self.update_every_n_bursts)?,
            arm_bursts: period(self.arm_bursts)?,
            arm_tau_bursts: self.arm_tau_bursts.map(period).transpose()?,
            min_target_firing_per_burst: convert(self.min_target_firing_per_burst)?,
            leak_levels: convert(self.leak_levels)?,
            counter_timeout_bursts: period(self.counter_timeout_bursts)?,
        })
    }

    /// Refuses settings no homeostat can be made from. `base_leak` is the leak share of the area
    pub fn check(&self, base_leak: NM::MembranePotentialQuant) -> Result<(), LeakRegulationError> {
        // Widening holds every value exactly, infinities and NaN included
        let rate_tau = self.rate_ema_tau_bursts.quant_to_f64();
        let [gain, min, max, target_rate, min_target_rate] = [
            self.gain,
            self.min,
            self.max,
            self.target_firing_per_burst,
            self.min_target_firing_per_burst,
        ]
        .map(QuantizedDecimalTrait::quant_to_f64);
        if !base_leak.quant_to_f64().is_finite() {
            return Err(LeakRegulationError::BaseNotValid);
        }
        if !rate_tau.is_finite() || rate_tau <= 0.0 {
            return Err(LeakRegulationError::RateTauNotPositive);
        }
        if !gain.is_finite() || gain < 0.0 {
            return Err(LeakRegulationError::GainNotValid);
        }
        if !(0.0..=1.0).contains(&target_rate) {
            return Err(LeakRegulationError::TargetRateOutOfRange);
        }
        let in_range = match self.target {
            LeakTarget::Coefficient => (0.0..=1.0).contains(&min) && (0.0..=1.0).contains(&max),
            LeakTarget::Current => min.is_finite() && max.is_finite() && min >= 0.0 && max >= 0.0,
        };
        if !in_range || min > max {
            return Err(LeakRegulationError::BoundsNotValid);
        }
        let counts = [self.update_every_n_bursts, self.arm_bursts, self.counter_timeout_bursts];
        let whole = |bursts: NM::Period| {
            let count = bursts.quant_to_f64();
            count >= 0.0 && count == (count as u64) as f64 && bursts_from_count::<NM>(count as u64).is_ok()
        };
        if !counts.into_iter().all(whole) {
            return Err(LeakRegulationError::BurstsNotWhole);
        }
        if self.arm_bursts.quant_to_f64() < 1.0 {
            return Err(LeakRegulationError::ArmBurstsZero);
        }
        if let Some(tau) = self.arm_tau_bursts.map(QuantizedDecimalTrait::quant_to_f64) {
            if !tau.is_finite() || tau <= 0.0 {
                return Err(LeakRegulationError::ArmTauNotPositive);
            }
        }
        if !(0.0..=1.0).contains(&min_target_rate) {
            return Err(LeakRegulationError::MinTargetRateOutOfRange);
        }
        if self.rule == LeakRule::Counter {
            // A level is kept in the potential type
            let levels = self.leak_levels.quant_to_f64();
            if levels != (levels as u64) as f64 || !(2.0..=<NM::MembranePotentialQuant as QuantizedDecimalUnwrappedTrait>::MAX_CONSECUTIVE_INTEGER.quant_to_f64()).contains(&levels) {
                return Err(LeakRegulationError::LevelsNotWhole);
            }
            if self.counter_timeout_bursts.quant_to_f64() < 1.0 {
                return Err(LeakRegulationError::TimeoutZero);
            }
        }
        Ok(())
    }
}

impl<NM: NMFeagiLegacyTrait> LeakRegulationSettings<NM> {
    /// Refuses what an area with the leak share `base_leak` can't have
    pub fn check(&self, base_leak: NM::MembranePotentialQuant) -> Result<(), LeakRegulationError> {
        if let Some(homeostat) = &self.homeostat {
            homeostat.check(base_leak)?;
        }
        let constant_leak = self.constant_leak.quant_to_f64();
        if !base_leak.quant_to_f64().is_finite() || !constant_leak.is_finite() || constant_leak < 0.0 {
            return Err(LeakRegulationError::BaseNotValid);
        }
        Ok(())
    }
}

/// The leak of an area where it is more than a fixed share, with what its modulators make of it in this burst
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LeakTerms<P> {
    /// Share of the charge lost per burst, 0 to 1
    pub share: P,
    /// What a share driven by a homeostat is multiplied with
    pub share_factor: P,
    /// Charge lost per burst besides the share, 0 or more
    pub constant_leak: P,
}

/// What the homeostat keeps of one neuron, a part of the neuron's internal data
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LeakNeuronState<NM: NMFeagiLegacyTrait> {
    /// Running average of the firing, 0 to 1
    pub average: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
    /// Per neuron set point: the average that measures the own rate of the neuron, and after arming that rate
    pub target: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
    /// The driven leak of a proportional rule, or the level of a counter as a whole number
    pub drive: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
    /// Counter: bursts since the last spike or step down
    pub silent_bursts: Period<NM::Period>,
}

impl<NM: NMFeagiLegacyTrait> LeakNeuronState<NM> {
    /// Converts to another decimal type. Returns an error if a decimal becomes infinite or NaN
    pub fn try_to_quantization<To: NMFeagiLegacyTrait>(&self) -> Result<LeakNeuronState<To>, DataValueQuantizationError> {
        Ok(LeakNeuronState {
            average: QuantizedDecimalTrait::try_to_quantization(self.average)?,
            target: QuantizedDecimalTrait::try_to_quantization(self.target)?,
            drive: QuantizedDecimalTrait::try_to_quantization(self.drive)?,
            silent_bursts: QuantizedDecimalTrait::try_to_quantization(self.silent_bursts)?,
        })
    }
}

/// All zero: a neuron of an area without a homeostat, or one it has not started
impl<NM: NMFeagiLegacyTrait> Default for LeakNeuronState<NM> {
    fn default() -> Self {
        Self {
            average: CorticalAreaNeuronPotential::QUANT_ZERO,
            target: CorticalAreaNeuronPotential::QUANT_ZERO,
            drive: CorticalAreaNeuronPotential::QUANT_ZERO,
            silent_bursts: Period::QUANT_ZERO,
        }
    }
}

/// The homeostat of an area as the bursts read it: checked settings and what follows from them. The engines compute it
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LeakHomeostat<NM: NMFeagiLegacyTrait> {
    pub rule: LeakRule,
    pub target: LeakTarget,
    pub set_point: LeakSetPoint,
    pub silent_neurons: SilentNeurons,
    pub target_rate: NM::MembranePotentialQuant,
    /// Share of the average that a burst replaces: `1 - exp(-1 / tau)`
    pub alpha_rate: NM::MembranePotentialQuant,
    /// The same for the average while arming
    pub alpha_arm: NM::MembranePotentialQuant,
    /// What an average started at 0 has reached after `arm_bursts`: `1 - (1 - alpha_arm)^n`
    pub arm_bias: NM::MembranePotentialQuant,
    pub gain: NM::MembranePotentialQuant,
    pub min: NM::MembranePotentialQuant,
    pub max: NM::MembranePotentialQuant,
    /// Value every neuron starts at, and one-sided neurons fall back to
    pub base: NM::MembranePotentialQuant,
    pub base_level: NM::MembranePotentialQuant,
    pub levels: NM::MembranePotentialQuant,
    pub timeout: NM::Period,
    pub every: NM::Period,
    pub arm_bursts: NM::Period,
    pub min_target_rate: NM::MembranePotentialQuant,
}

/// What every neuron of an area needs to know about one burst of its homeostat
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LeakHomeostatBurst {
    /// A proportional leak moves in this burst
    pub step_due: bool,
    /// Neurons measure their own rate, and the leak stays
    pub arming: bool,
    /// The last arming burst: the measured rates become the targets
    pub freezing: bool,
}

//region Tests
#[cfg(test)]
mod tests {
    use super::*;
    use crate::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;

    fn defaults() -> LeakHomeostatSettings<NMFeagiLegacyQuantStandard32Bit> {
        LeakHomeostatSettings {
            rule: LeakRule::Proportional,
            target: LeakTarget::Coefficient,
            set_point: LeakSetPoint::Area,
            silent_neurons: SilentNeurons::OneSided,
            target_firing_per_burst: 0.1,
            rate_ema_tau_bursts: 50.0,
            gain: 0.2,
            min: 0.02,
            max: 0.5,
            update_every_n_bursts: 1.0,
            arm_bursts: 500.0,
            arm_tau_bursts: None,
            min_target_firing_per_burst: 0.001,
            leak_levels: 2.0,
            counter_timeout_bursts: 1.0,
        }
    }

    #[test]
    fn settings_are_checked() {
        let mut s = defaults();
        assert!(s.check(0.1).is_ok());
        s.rate_ema_tau_bursts = 0.0;
        assert_eq!(s.check(0.1), Err(LeakRegulationError::RateTauNotPositive));
        s = defaults();
        s.min = 0.6;
        assert_eq!(s.check(0.1), Err(LeakRegulationError::BoundsNotValid));
        s = defaults();
        s.rule = LeakRule::Counter;
        s.leak_levels = 1.0;
        assert_eq!(s.check(0.1), Err(LeakRegulationError::LevelsNotWhole));
        s.leak_levels = 4.0;
        s.counter_timeout_bursts = 0.0;
        assert_eq!(s.check(0.1), Err(LeakRegulationError::TimeoutZero));
        s = defaults();
        s.target = LeakTarget::Current;
        s.min = 0.0;
        s.max = 3.0;
        assert!(s.check(0.1).is_ok());
        let area = |constant_leak| LeakRegulationSettings::<NMFeagiLegacyQuantStandard32Bit> {
            constant_leak,
            homeostat: None,
        };
        assert_eq!(area(0.0).check(f32::NAN), Err(LeakRegulationError::BaseNotValid));
        assert_eq!(area(-1.0).check(0.1), Err(LeakRegulationError::BaseNotValid));
    }
}
//endregion
