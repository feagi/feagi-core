//! The bridge from the old interface's `rate_modulated_leak` block to the homeostat of an area. The names, defaults and checks are
//! those of the old core

use crate::basis::old_leak::*;
use crate::genome_worker::genome_server::requests::categories::cortical_area::RateLeakChange;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::{
    bursts_from_count, levels_from_count, LeakHomeostatSettings, LeakRule, LeakSetPoint, LeakTarget, SilentNeurons,
};
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;

/// The homeostat of an area once `change` is applied to the one it has. None for one that is switched off. Fails on a word that is
/// not known, or a setting that has to be given. The limits are checked by the homeostat itself
pub(super) fn changed_homeostat(change: &RateLeakChange, now: Option<LeakHomeostatSettings<NMFeagiLegacyQuantStandard32Bit>>) -> Option<Option<LeakHomeostatSettings<NMFeagiLegacyQuantStandard32Bit>>> {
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
    // Counts of bursts and levels arrive as whole numbers, and are kept in the types of the model
    let period = |given: &Option<Option<u32>>| match given {
        Some(Some(count)) => bursts_from_count::<NMFeagiLegacyQuantStandard32Bit>(*count).ok().map(|bursts| Some(Some(bursts))),
        other => Some(other.as_ref().map(|_| None)),
    };
    let update_every = period(&change.update_every_n_bursts)?;
    let arm_bursts = period(&change.arm_bursts)?;
    let timeout = period(&change.counter_timeout_bursts)?;
    let levels = match &change.leak_levels {
        Some(Some(count)) => Some(Some(levels_from_count::<NMFeagiLegacyQuantStandard32Bit>(*count).ok()?)),
        other => other.as_ref().map(|_| None),
    };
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
            pick(&change.leak_min, bounds.map(|now| now.min), OLD_LEAK_MIN),
            pick(&change.leak_max, bounds.map(|now| now.max), OLD_LEAK_MAX),
        ),
        LeakTarget::Current => (
            needed(&change.leak_current_min, bounds.map(|now| now.min))?,
            needed(&change.leak_current_max, bounds.map(|now| now.max))?,
        ),
    };
    // Only a counter reads these, and it has to give both
    let counter = now.filter(|now| now.rule == LeakRule::Counter);
    let (leak_levels, counter_timeout_bursts) = match rule {
        LeakRule::Counter => (
            needed(&levels, counter.map(|now| now.leak_levels))?,
            needed(&timeout, counter.map(|now| now.counter_timeout_bursts))?,
        ),
        LeakRule::Proportional => (
            pick(&levels, now.map(|now| now.leak_levels), OLD_LEAK_LEVELS as f32),
            pick(
                &timeout,
                now.map(|now| now.counter_timeout_bursts),
                OLD_LEAK_COUNTER_TIMEOUT as f32,
            ),
        ),
    };
    if leak_levels < 2.0 || counter_timeout_bursts < 1.0 {
        return None;
    }
    let arm_tau_bursts = match change.arm_tau_bursts {
        None => now.and_then(|now| now.arm_tau_bursts),
        Some(value) => value,
    };
    Some(Some(LeakHomeostatSettings {
        rule,
        target,
        set_point,
        silent_neurons,
        target_firing_per_burst: pick(
            &change.target_firing_per_burst,
            now.map(|now| now.target_firing_per_burst),
            OLD_LEAK_TARGET_RATE,
        ),
        rate_ema_tau_bursts: pick(&change.rate_ema_tau_bursts, now.map(|now| now.rate_ema_tau_bursts), OLD_LEAK_RATE_TAU),
        gain: pick(&change.gain, now.map(|now| now.gain), OLD_LEAK_GAIN),
        min,
        max,
        update_every_n_bursts: pick(
            &update_every,
            now.map(|now| now.update_every_n_bursts),
            OLD_LEAK_UPDATE_EVERY as f32,
        ),
        arm_bursts: pick(&arm_bursts, now.map(|now| now.arm_bursts), OLD_LEAK_ARM_BURSTS as f32),
        arm_tau_bursts,
        min_target_firing_per_burst: pick(
            &change.min_target_firing_per_burst,
            now.map(|now| now.min_target_firing_per_burst),
            OLD_LEAK_MIN_TARGET_RATE,
        ),
        leak_levels,
        counter_timeout_bursts,
    }))
}
