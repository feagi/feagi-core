//! Settings of a constant leak and a self-tuning leak (homeostat) of the legacy model.
//! The engines compute them

use feagi_basis::prelude::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};
use feagi_basis::quantization::quantizable::{QuantizedDecimalUnwrappedTrait, QuantizedUnsignedIntegerUnwrappedTrait};
use crate::neuron_models::neuron_models::feagi_legacy::NMFeagiLegacyTrait;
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
    /// A proportional leak moves in every n-th burst. 0 counts as 1. Genome files hold the burst counts and the levels as `u32`
    pub update_every_n_bursts: u32,
    /// Per neuron set point: bursts spent measuring the own rate of each neuron
    pub arm_bursts: u32,
    /// Time constant of the average while arming. None: a quarter of `arm_bursts`
    pub arm_tau_bursts: Option<NM::Period>,
    /// Per neuron set point: a neuron with a measured rate below this counts as silent
    pub min_target_firing_per_burst: NM::MembranePotentialQuant,
    /// Counter: number of levels between `min` and `max`, at least 2
    pub leak_levels: u32,
    /// Counter: silent bursts that cost one level, at least 1
    pub counter_timeout_bursts: u32,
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
        if counts.into_iter().any(|count| bursts_from_count::<NM>(count).is_err()) {
            return Err(LeakRegulationError::BurstsNotWhole);
        }
        if self.arm_bursts == 0 {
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
            if !(2.0..=<NM::MembranePotentialQuant as QuantizedDecimalUnwrappedTrait>::MAX_CONSECUTIVE_INTEGER.quant_to_f64()).contains(&f64::from(self.leak_levels)) {
                return Err(LeakRegulationError::LevelsNotWhole);
            }
            if self.counter_timeout_bursts < 1 {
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
            update_every_n_bursts: 1,
            arm_bursts: 500,
            arm_tau_bursts: None,
            min_target_firing_per_burst: 0.001,
            leak_levels: 2,
            counter_timeout_bursts: 1,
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
        s.leak_levels = 1;
        assert_eq!(s.check(0.1), Err(LeakRegulationError::LevelsNotWhole));
        s.leak_levels = 4;
        s.counter_timeout_bursts = 0;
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
