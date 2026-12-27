//! The leak that adjusts itself, as the old interface wrote it: a `rate_modulated_leak` block with other names, words and defaults. An
//! edit with one becomes an edit of the genome's own `neuron_leak_homeostat`, and reading an area gives the block beside that

use super::in_properties::InProperties;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::{LeakRule, LeakSetPoint, LeakTarget, SilentNeurons};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::{
    CorticalAreaInfo, NeuronLeakHomeostat, NeuronLeakHomeostatChanges,
};
use crate::feagi_genome::genome_worker::genome_server::requests::unread::{UnknownKeys, Unread};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// The name of the block
pub(super) const OLD_LEAK: &str = "rate_modulated_leak";

//region The old words and defaults

// The self regulating leak of an old area: the words the old core takes, and what it uses for a
// setting that is not given
const OLD_LEAK_ONE_SIDED: &str = "one_sided";
const OLD_LEAK_UNREGULATED: &str = "unregulated";
const OLD_LEAK_AREA: &str = "area";
const OLD_LEAK_PER_NEURON: &str = "per_neuron";
const OLD_LEAK_PROPORTIONAL: &str = "proportional";
const OLD_LEAK_COUNTER: &str = "counter";
const OLD_LEAK_COEFFICIENT: &str = "coefficient";
const OLD_LEAK_CURRENT: &str = "current";
const OLD_LEAK_TARGET_RATE: f32 = 0.1;
const OLD_LEAK_RATE_TAU: f32 = 50.0;
const OLD_LEAK_GAIN: f32 = 0.2;
const OLD_LEAK_MIN: f32 = 0.02;
const OLD_LEAK_MAX: f32 = 0.5;
const OLD_LEAK_UPDATE_EVERY: u32 = 1;
const OLD_LEAK_ARM_BURSTS: u32 = 500;
const OLD_LEAK_MIN_TARGET_RATE: f32 = 0.001;
const OLD_LEAK_LEVELS: u32 = 2;
const OLD_LEAK_COUNTER_TIMEOUT: u32 = 1;

//endregion

//region An edit

/// A key that is there, so that null differs from a missing one
pub(super) fn given<'de, D: Deserializer<'de>, T: Deserialize<'de>>(deserializer: D) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

/// The old interface's `rate_modulated_leak` block. Each setting is missing (kept), null (its default) or a value
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RateLeakChange {
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub enabled: Option<Option<bool>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub target_firing_per_burst: Option<Option<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub rate_ema_tau_bursts: Option<Option<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub gain: Option<Option<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub leak_min: Option<Option<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub leak_max: Option<Option<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub update_every_n_bursts: Option<Option<u32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub target_mode: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub arm_bursts: Option<Option<u32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub arm_tau_bursts: Option<Option<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub min_target_firing_per_burst: Option<Option<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub silent_neurons: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub update_rule: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub leak_levels: Option<Option<u32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub counter_timeout_bursts: Option<Option<u32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub leak_target: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub leak_current_min: Option<Option<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub leak_current_max: Option<Option<f32>>,
    /// Settings that are not known, among them `arm_epoch`. Refused unless null
    #[serde(flatten)]
    pub others: UnknownKeys,
}

/// What the old blocks of an edit ask of one area
#[derive(Default)]
pub(super) struct LeakAsked {
    /// For the genome's edit. Every setting is given, as the defaults are those of the old interface
    pub change: Option<Option<NeuronLeakHomeostatChanges>>,
    /// The names the genome is to refuse
    pub refused: Vec<String>,
    /// A word that is not known, or a setting that has to be given
    pub is_invalid: bool,
}

/// `blocks` are those for the area, each on top of the one before, and None in them switches the leak off. `info` is what the area is
/// now, if it could be read
pub(super) fn asked_of_area(blocks: &[&Option<RateLeakChange>], info: Option<&CorticalAreaInfo>) -> LeakAsked {
    let mut asked = LeakAsked::default();
    if blocks.is_empty() {
        return asked;
    }
    if blocks.iter().all(|block| block.is_none()) {
        asked.change = Some(None);
        return asked;
    }
    let unknown = blocks.iter().copied().flatten().flat_map(|block| &block.others.0);
    asked.refused = unknown
        .filter(|(_, value)| **value == Unread::Given)
        .map(|(key, _)| format!("{OLD_LEAK}.{key}"))
        .collect();
    let Some(info) = info.filter(|info| info.cortical_type != "memory") else {
        asked.refused.push(OLD_LEAK.to_string());
        return asked;
    };
    let mut homeostat = info.neuron_leak_homeostat;
    for block in blocks {
        homeostat = match block {
            None => None,
            Some(change) => match changed_homeostat(change, homeostat) {
                Some(changed) => changed,
                None => {
                    asked.is_invalid = true;
                    return asked;
                }
            },
        };
    }
    asked.change = Some(homeostat.map(Into::into));
    asked
}

/// The homeostat of an area once `change` is applied to the one it has. None for one that is switched off. Fails on a word that is
/// not known, or a setting that has to be given. The genome checks the limits
fn changed_homeostat(change: &RateLeakChange, now: Option<NeuronLeakHomeostat>) -> Option<Option<NeuronLeakHomeostat>> {
    /// The old interface kept 32 bits, so what they round to counts
    fn wide(given: Option<Option<f32>>) -> Option<Option<f64>> {
        given.map(|value| value.map(f64::from))
    }
    /// Kept if missing, the default if null
    fn pick<T: Clone>(given: &Option<Option<T>>, now: Option<T>, default: T) -> T {
        match given {
            None => now.unwrap_or(default),
            Some(value) => value.clone().unwrap_or(default),
        }
    }
    /// A setting without a default
    fn needed<T: Copy>(given: &Option<Option<T>>, now: Option<T>) -> Option<T> {
        match given {
            None => now,
            Some(value) => *value,
        }
    }
    /// Kept if missing, the first of the words if null
    fn word<T: Copy>(given: &Option<Option<String>>, now: Option<T>, words: [(&str, T); 2]) -> Option<T> {
        match given {
            None => Some(now.unwrap_or(words[0].1)),
            Some(None) => Some(words[0].1),
            Some(Some(word)) => words.iter().find(|(name, _)| name == word).map(|(_, value)| *value),
        }
    }

    if !pick(&change.enabled, now.map(|_| true), false) {
        return Some(None);
    }
    let rule = word(
        &change.update_rule,
        now.map(|now| now.rule),
        [(OLD_LEAK_PROPORTIONAL, LeakRule::Proportional), (OLD_LEAK_COUNTER, LeakRule::Counter)],
    )?;
    let target = word(
        &change.leak_target,
        now.map(|now| now.target),
        [(OLD_LEAK_COEFFICIENT, LeakTarget::Coefficient), (OLD_LEAK_CURRENT, LeakTarget::Current)],
    )?;
    let set_point = word(
        &change.target_mode,
        now.map(|now| now.set_point),
        [(OLD_LEAK_AREA, LeakSetPoint::Area), (OLD_LEAK_PER_NEURON, LeakSetPoint::PerNeuron)],
    )?;
    let silent_neurons = word(
        &change.silent_neurons,
        now.map(|now| now.silent_neurons),
        [
            (OLD_LEAK_ONE_SIDED, SilentNeurons::OneSided),
            (OLD_LEAK_UNREGULATED, SilentNeurons::Unregulated),
        ],
    )?;
    // The bounds of the other target are of another unit
    let bounds = now.filter(|now| now.target == target);
    let (min, max) = match target {
        LeakTarget::Coefficient => (
            pick(&wide(change.leak_min), bounds.map(|now| now.min), OLD_LEAK_MIN.into()),
            pick(&wide(change.leak_max), bounds.map(|now| now.max), OLD_LEAK_MAX.into()),
        ),
        LeakTarget::Current => (
            needed(&wide(change.leak_current_min), bounds.map(|now| now.min))?,
            needed(&wide(change.leak_current_max), bounds.map(|now| now.max))?,
        ),
    };
    // Only a counter reads these, and it has to give both
    let counter = now.filter(|now| now.rule == LeakRule::Counter);
    let (leak_levels, counter_timeout_bursts) = match rule {
        LeakRule::Counter => (
            needed(&change.leak_levels, counter.map(|now| now.leak_levels))?,
            needed(&change.counter_timeout_bursts, counter.map(|now| now.counter_timeout_bursts))?,
        ),
        LeakRule::Proportional => (
            pick(&change.leak_levels, now.map(|now| now.leak_levels), OLD_LEAK_LEVELS),
            pick(
                &change.counter_timeout_bursts,
                now.map(|now| now.counter_timeout_bursts),
                OLD_LEAK_COUNTER_TIMEOUT,
            ),
        ),
    };
    if leak_levels < 2 || counter_timeout_bursts < 1 {
        return None;
    }
    let arm_tau_bursts = match change.arm_tau_bursts {
        None => now.and_then(|now| now.arm_tau_bursts),
        Some(value) => value.map(f64::from),
    };
    Some(Some(NeuronLeakHomeostat {
        rule,
        target,
        set_point,
        silent_neurons,
        target_firing_per_burst: pick(
            &wide(change.target_firing_per_burst),
            now.map(|now| now.target_firing_per_burst),
            OLD_LEAK_TARGET_RATE.into(),
        ),
        rate_ema_tau_bursts: pick(&wide(change.rate_ema_tau_bursts), now.map(|now| now.rate_ema_tau_bursts), OLD_LEAK_RATE_TAU.into()),
        gain: pick(&wide(change.gain), now.map(|now| now.gain), OLD_LEAK_GAIN.into()),
        min,
        max,
        update_every_n_bursts: pick(
            &change.update_every_n_bursts,
            now.map(|now| now.update_every_n_bursts),
            OLD_LEAK_UPDATE_EVERY,
        ),
        arm_bursts: pick(&change.arm_bursts, now.map(|now| now.arm_bursts), OLD_LEAK_ARM_BURSTS),
        arm_tau_bursts,
        min_target_firing_per_burst: pick(
            &wide(change.min_target_firing_per_burst),
            now.map(|now| now.min_target_firing_per_burst),
            OLD_LEAK_MIN_TARGET_RATE.into(),
        ),
        leak_levels,
        counter_timeout_bursts,
    }))
}

//endregion

//region Reading

/// The block that reading an area gives. The bounds have the names of what the leak drives
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OldLeakBlock {
    enabled: bool,
    update_rule: String,
    leak_target: String,
    target_mode: String,
    silent_neurons: String,
    target_firing_per_burst: f64,
    rate_ema_tau_bursts: f64,
    gain: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    leak_min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    leak_max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    leak_current_min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    leak_current_max: Option<f64>,
    #[serde(deserialize_with = "whole")]
    update_every_n_bursts: u32,
    #[serde(deserialize_with = "whole")]
    arm_bursts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    arm_tau_bursts: Option<f64>,
    min_target_firing_per_burst: f64,
    #[serde(deserialize_with = "whole")]
    leak_levels: u32,
    #[serde(deserialize_with = "whole")]
    counter_timeout_bursts: u32,
}

/// The Brain Visualizer writes every number as a fraction
fn whole<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    let value = f64::deserialize(deserializer)?;
    let number = value as u32;
    if f64::from(number) == value {
        Ok(number)
    } else {
        Err(serde::de::Error::custom("not a whole number of 32 bits"))
    }
}

impl OldLeakBlock {
    /// None if the area has no such leak
    pub(super) fn of(info: &CorticalAreaInfo) -> Option<Self> {
        let now = info.neuron_leak_homeostat?;
        let is_share = now.target == LeakTarget::Coefficient;
        let of_share = |bound: f64| is_share.then_some(bound);
        let of_current = |bound: f64| (!is_share).then_some(bound);
        let word = |word: &str| word.to_string();
        Some(Self {
            enabled: true,
            update_rule: word(match now.rule {
                LeakRule::Proportional => OLD_LEAK_PROPORTIONAL,
                LeakRule::Counter => OLD_LEAK_COUNTER,
            }),
            leak_target: word(if is_share { OLD_LEAK_COEFFICIENT } else { OLD_LEAK_CURRENT }),
            target_mode: word(match now.set_point {
                LeakSetPoint::Area => OLD_LEAK_AREA,
                LeakSetPoint::PerNeuron => OLD_LEAK_PER_NEURON,
            }),
            silent_neurons: word(match now.silent_neurons {
                SilentNeurons::OneSided => OLD_LEAK_ONE_SIDED,
                SilentNeurons::Unregulated => OLD_LEAK_UNREGULATED,
            }),
            target_firing_per_burst: now.target_firing_per_burst,
            rate_ema_tau_bursts: now.rate_ema_tau_bursts,
            gain: now.gain,
            leak_min: of_share(now.min),
            leak_max: of_share(now.max),
            leak_current_min: of_current(now.min),
            leak_current_max: of_current(now.max),
            update_every_n_bursts: now.update_every_n_bursts,
            arm_bursts: now.arm_bursts,
            arm_tau_bursts: now.arm_tau_bursts,
            min_target_firing_per_burst: now.min_target_firing_per_burst,
            leak_levels: now.leak_levels,
            counter_timeout_bursts: now.counter_timeout_bursts,
        })
    }
}

#[derive(Serialize)]
struct NamedBlock {
    rate_modulated_leak: OldLeakBlock,
}

/// An area as its message writes it, with the old block in its `properties` if it has this leak
pub(super) struct AreaWithOldLeak<'a>(pub &'a CorticalAreaInfo);

impl Serialize for AreaWithOldLeak<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let Some(block) = OldLeakBlock::of(self.0) else {
            return self.0.serialize(serializer);
        };
        let block = NamedBlock { rate_modulated_leak: block };
        self.0.serialize(InProperties { serializer, block })
    }
}

//endregion
