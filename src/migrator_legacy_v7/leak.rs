//! Bridge for the old core's constant and self regulating leak; blocks it refuses are refused here and the area leaks without.

use crate::migrator_legacy_v7::skip_reason::SkipReason;
use crate::migrator_legacy_v7::constants::*;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::{
    bursts_from_count, levels_from_count, LeakHomeostatSettings, LeakRegulationSettings, LeakRule, LeakSetPoint, LeakTarget, SilentNeurons,
};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use serde::de::IgnoredAny;
use serde::{Deserialize, Deserializer};

//region The old block

/// The `rate_modulated_leak` block of an old area
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum RateLeakBlock {
    /// Not an object. It comes first, as a struct would also be read from a list
    List(Vec<IgnoredAny>),
    Full(RateModulatedLeakV7),
    /// An object with a setting of the wrong type, of which only the switch is still read
    Switch(RateLeakSwitchV7),
    Other(IgnoredAny),
}

#[derive(Debug, Clone, Deserialize)]
pub struct RateLeakSwitchV7 {
    #[serde(default)]
    enabled: bool,
}

/// The block with every setting the old core reads; an `Option` where presence in the file matters.
#[derive(Debug, Clone, Deserialize)]
pub struct RateModulatedLeakV7 {
    #[serde(default)]
    enabled: bool,
    #[serde(default = "default_target")]
    target_firing_per_burst: f32,
    #[serde(default = "default_tau_r")]
    rate_ema_tau_bursts: f32,
    #[serde(default = "default_gain")]
    gain: f32,
    #[serde(default, deserialize_with = "given")]
    leak_min: Option<f32>,
    #[serde(default, deserialize_with = "given")]
    leak_max: Option<f32>,
    #[serde(default = "default_update_every")]
    update_every_n_bursts: u32,
    #[serde(default, deserialize_with = "given")]
    target_mode: Option<String>,
    #[serde(default = "default_arm_bursts")]
    arm_bursts: u32,
    #[serde(default)]
    arm_tau_bursts: Option<f32>,
    #[serde(default = "default_min_target")]
    min_target_firing_per_burst: f32,
    #[serde(default, deserialize_with = "given")]
    arm_epoch: Option<u32>,
    #[serde(default, deserialize_with = "given")]
    silent_neurons: Option<String>,
    #[serde(default, deserialize_with = "given")]
    update_rule: Option<String>,
    #[serde(default)]
    leak_levels: Option<u32>,
    #[serde(default)]
    counter_timeout_bursts: Option<u32>,
    #[serde(default, deserialize_with = "given")]
    leak_target: Option<String>,
    #[serde(default)]
    leak_current_min: Option<f32>,
    #[serde(default)]
    leak_current_max: Option<f32>,
}

/// A setting that is in the file, where `null` is a wrong type and not a missing setting
fn given<'de, D: Deserializer<'de>, T: Deserialize<'de>>(deserializer: D) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

fn default_target() -> f32 {
    OLD_LEAK_TARGET_RATE
}

fn default_tau_r() -> f32 {
    OLD_LEAK_RATE_TAU
}

fn default_gain() -> f32 {
    OLD_LEAK_GAIN
}

fn default_update_every() -> u32 {
    OLD_LEAK_UPDATE_EVERY
}

fn default_arm_bursts() -> u32 {
    OLD_LEAK_ARM_BURSTS
}

fn default_min_target() -> f32 {
    OLD_LEAK_MIN_TARGET_RATE
}

//endregion

//region Conversion

/// The leak of a converted area, and what the report says about it
#[derive(Debug, Default)]
pub struct ConvertedLeak {
    /// None for an area that has only its leak share
    pub settings: Option<LeakRegulationSettings<NMFeagiLegacyQuantStandard32Bit>>,
    pub notes: Vec<String>,
}

/// The two leaks of an area of the legacy neuron model. Fails on a constant leak that is negative or
/// too large
pub fn convert_leak(constant_leak: Option<f64>, block: Option<&RateLeakBlock>) -> Result<ConvertedLeak, SkipReason> {
    let constant_leak = constant_leak.unwrap_or(0.0) as f32;
    if !constant_leak.is_finite() || constant_leak < 0.0 {
        return Err(SkipReason::AreaSetting);
    }
    let mut notes = Vec::new();
    let homeostat = match block {
        None => None,
        Some(RateLeakBlock::Full(block)) if block.enabled => match block.checked() {
            Some(homeostat) => {
                block.note_what_is_left_out(&homeostat, &mut notes);
                Some(homeostat)
            }
            None => {
                notes.push(NOTE_LEAK_REFUSED.to_string());
                None
            }
        },
        Some(RateLeakBlock::Full(_) | RateLeakBlock::Switch(RateLeakSwitchV7 { enabled: false })) => {
            notes.push(NOTE_LEAK_SWITCHED_OFF.to_string());
            None
        }
        Some(RateLeakBlock::Switch(_) | RateLeakBlock::List(_) | RateLeakBlock::Other(_)) => {
            notes.push(NOTE_LEAK_REFUSED.to_string());
            None
        }
    };
    let settings = (constant_leak != 0.0 || homeostat.is_some()).then_some(LeakRegulationSettings { constant_leak, homeostat });
    Ok(ConvertedLeak { settings, notes })
}

impl RateModulatedLeakV7 {
    /// The settings of a block that is switched on, or None if the old core refuses it
    fn checked(&self) -> Option<LeakHomeostatSettings<NMFeagiLegacyQuantStandard32Bit>> {
        let silent_neurons = match self.silent_neurons.as_deref() {
            None | Some(OLD_LEAK_ONE_SIDED) => SilentNeurons::OneSided,
            Some(OLD_LEAK_UNREGULATED) => SilentNeurons::Unregulated,
            Some(_) => return None,
        };
        let set_point = match self.target_mode.as_deref() {
            None | Some(OLD_LEAK_AREA) => LeakSetPoint::Area,
            Some(OLD_LEAK_PER_NEURON) => LeakSetPoint::PerNeuron,
            Some(_) => return None,
        };
        let rule = match self.update_rule.as_deref() {
            None | Some(OLD_LEAK_PROPORTIONAL) => LeakRule::Proportional,
            Some(OLD_LEAK_COUNTER) => LeakRule::Counter,
            Some(_) => return None,
        };
        let target = match self.leak_target.as_deref() {
            None | Some(OLD_LEAK_COEFFICIENT) => LeakTarget::Coefficient,
            Some(OLD_LEAK_CURRENT) => LeakTarget::Current,
            Some(_) => return None,
        };
        if self.leak_levels.is_some_and(|levels| levels < 2) || self.counter_timeout_bursts.is_some_and(|timeout| timeout < 1) {
            return None;
        }
        if rule == LeakRule::Counter && (self.leak_levels.is_none() || self.counter_timeout_bursts.is_none()) {
            return None;
        }
        let share = 0.0..=1.0;
        if !self.rate_ema_tau_bursts.is_finite() || self.rate_ema_tau_bursts <= 0.0 || !self.gain.is_finite() || self.gain < 0.0 {
            return None;
        }
        if !share.contains(&self.target_firing_per_burst) {
            return None;
        }
        let (min, max) = match target {
            LeakTarget::Current => {
                let (min, max) = (self.leak_current_min?, self.leak_current_max?);
                if !min.is_finite() || min < 0.0 || !max.is_finite() || max < 0.0 {
                    return None;
                }
                (min, max)
            }
            LeakTarget::Coefficient => {
                let (min, max) = (self.leak_min.unwrap_or(OLD_LEAK_MIN), self.leak_max.unwrap_or(OLD_LEAK_MAX));
                if !share.contains(&min) || !share.contains(&max) {
                    return None;
                }
                (min, max)
            }
        };
        if min > max || self.arm_bursts == 0 {
            return None;
        }
        if self.arm_tau_bursts.is_some_and(|tau| !tau.is_finite() || tau <= 0.0) {
            return None;
        }
        if !share.contains(&self.min_target_firing_per_burst) {
            return None;
        }
        let period = |count: u32| bursts_from_count::<NMFeagiLegacyQuantStandard32Bit>(count).ok();
        Some(LeakHomeostatSettings {
            rule,
            target,
            set_point,
            silent_neurons,
            target_firing_per_burst: self.target_firing_per_burst,
            rate_ema_tau_bursts: self.rate_ema_tau_bursts,
            gain: self.gain,
            min,
            max,
            update_every_n_bursts: period(self.update_every_n_bursts)?,
            arm_bursts: period(self.arm_bursts)?,
            arm_tau_bursts: self.arm_tau_bursts,
            min_target_firing_per_burst: self.min_target_firing_per_burst,
            // What the old core falls back to. Only a counter reads them, and it has to give both
            leak_levels: levels_from_count::<NMFeagiLegacyQuantStandard32Bit>(self.leak_levels.unwrap_or(OLD_LEAK_LEVELS)).ok()?,
            counter_timeout_bursts: period(self.counter_timeout_bursts.unwrap_or(OLD_LEAK_COUNTER_TIMEOUT))?,
        })
    }

    fn note_what_is_left_out(&self, homeostat: &LeakHomeostatSettings<NMFeagiLegacyQuantStandard32Bit>, notes: &mut Vec<String>) {
        let unused_pair = match homeostat.target {
            LeakTarget::Current => self.leak_min.is_some() || self.leak_max.is_some(),
            LeakTarget::Coefficient => self.leak_current_min.is_some() || self.leak_current_max.is_some(),
        };
        if self.arm_epoch.is_some() || unused_pair {
            notes.push(NOTE_LEAK_NOT_CARRIED.to_string());
        }
        if (homeostat.rule, homeostat.target, homeostat.set_point) == (LeakRule::Proportional, LeakTarget::Coefficient, LeakSetPoint::Area) {
            notes.push(NOTE_LEAK_BETWEEN_INPUTS.to_string());
        }
    }
}

//endregion
