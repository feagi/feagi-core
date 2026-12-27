//! The maths of the constant leak and the self-tuning leak (homeostat) of the legacy model.
//! Pure functions of one neuron, with the same bits on every platform and thread count. They compute in `f32`, and the drain of a
//! constant leak in `f64`, as the old core did: its recordings compare bit for bit

use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::{
    LeakHomeostatSettings, LeakNeuronState, LeakRegulationError, LeakRule, LeakSetPoint,
    LeakTarget, SilentNeurons,
};
use super::FeagiLegacyAreaState;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::{NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyTrait};
use crate::connectome_basis::spike_train::SpikeTrain;
use crate::basis::neurons::CorticalAreaNeuronPotential;
use crate::basis::prelude::QuantizedDecimalTrait;
use crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait;

/// Checks the settings and derives the shares of the running averages
pub fn leak_homeostat<NM: NMFeagiLegacyTrait>(
    settings: &LeakHomeostatSettings<NM>,
    base_leak: NM::MembranePotentialQuant,
) -> Result<LeakHomeostat<NM>, LeakRegulationError> {
    settings.check(base_leak)?;
    let alpha_rate = 1.0 - libm::expf(-1.0 / settings.rate_ema_tau_bursts.quant_to_f32());
    let alpha_arm = 1.0 - libm::expf(-1.0 / arm_tau(settings));
    let arm_bias = 1.0 - power(1.0 - alpha_arm, whole(settings.arm_bursts));
    leak_homeostat_from_computed(settings, base_leak, number(alpha_rate), number(alpha_arm), number(arm_bias))
}

/// As `leak_homeostat`, with its three derived numbers given: to repeat a recording, or for a chip with no `exp`
pub fn leak_homeostat_from_computed<NM: NMFeagiLegacyTrait>(
    settings: &LeakHomeostatSettings<NM>,
    base_leak: NM::MembranePotentialQuant,
    alpha_rate: NM::MembranePotentialQuant,
    alpha_arm: NM::MembranePotentialQuant,
    arm_bias: NM::MembranePotentialQuant,
) -> Result<LeakHomeostat<NM>, LeakRegulationError> {
    settings.check(base_leak)?;
    let (set_min, set_max) = (settings.min.quant_to_f32(), settings.max.quant_to_f32());
    let (min, max) = match settings.target {
        LeakTarget::Coefficient => (set_min.clamp(0.0, 1.0), set_max.clamp(0.0, 1.0)),
        LeakTarget::Current => (set_min.max(0.0), set_max.max(0.0)),
    };
    let base = match settings.target {
        LeakTarget::Current => 0.5 * (min + max),
        LeakTarget::Coefficient => base_leak.quant_to_f32().clamp(0.0, 1.0),
    };
    let levels = whole(settings.leak_levels).max(2);
    Ok(LeakHomeostat {
        rule: settings.rule,
        target: settings.target,
        set_point: settings.set_point,
        silent_neurons: settings.silent_neurons,
        target_rate: number(settings.target_firing_per_burst.quant_to_f32().clamp(0.0, 1.0)),
        alpha_rate,
        alpha_arm,
        arm_bias,
        gain: settings.gain,
        min: number(min),
        max: number(max),
        base: number(base),
        base_level: number(nearest_level(min, max, levels, base) as f32),
        levels: number(levels as f32),
        timeout: number(settings.counter_timeout_bursts.quant_to_f32().max(1.0)),
        every: number(settings.update_every_n_bursts.quant_to_f32().max(1.0)),
        arm_bursts: settings.arm_bursts,
        min_target_rate: settings.min_target_firing_per_burst,
    })
}

/// What burst `number`, counted from 1 since set up, means for every neuron of the area
pub fn homeostat_burst<NM: NMFeagiLegacyTrait>(area: &LeakHomeostat<NM>, number: u64) -> LeakHomeostatBurst {
    let arm_bursts = whole(area.arm_bursts);
    let measures_first = area.set_point == LeakSetPoint::PerNeuron;
    LeakHomeostatBurst {
        step_due: number.is_multiple_of(whole(area.every)),
        arming: measures_first && number <= arm_bursts,
        freezing: measures_first && number == arm_bursts,
    }
}

/// The count of the burst after `bursts`. Before it would pass the highest value it goes down by a multiple of `every`, so that every
/// later burst means what it did: arming is over by then. It stays above `arm_bursts`, and so never 0, which means starting over
pub fn count_leak_burst<NM: NMFeagiLegacyTrait>(area: &LeakHomeostat<NM>, bursts: u32) -> u32 {
    bursts.checked_add(1).unwrap_or_else(|| {
        let next = u64::from(bursts) + 1;
        let every = whole(area.every);
        let lowest = whole(area.arm_bursts) + 1;
        // Settings with an arming or a step of billions of bursts leave no room to go down: the count stays
        u32::try_from(next - next.saturating_sub(lowest) / every * every).unwrap_or(bursts)
    })
}

/// A neuron at the start of its area: at the base leak, with no firing record
pub fn new_leak_state<NM: NMFeagiLegacyTrait>(area: &LeakHomeostat<NM>) -> LeakNeuronState<NM> {
    let mut state = LeakNeuronState::default();
    restart_from_base(area, &mut state);
    state
}

/// The base leak changed: leak, level and silent count restart from `area`. The firing average and what arming measured stay
pub fn restart_from_base<NM: NMFeagiLegacyTrait>(area: &LeakHomeostat<NM>, state: &mut LeakNeuronState<NM>) {
    state.drive = CorticalAreaNeuronPotential::new(if area.rule == LeakRule::Counter { area.base_level } else { area.base });
    state.silent_bursts = Period::QUANT_ZERO;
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

/// The homeostat of an area as the bursts read it: checked settings and what follows from them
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

/// What the homeostat of an area carries from burst to burst. Never saved
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeptLeakState<NM: NMFeagiLegacyTrait> {
    /// Bursts the homeostat of the area has set the leak of, from 1. It is kept small once arming is over, so it is not the total
    pub leak_bursts: u32,
    /// The homeostat settings and the leak share of the last burst, by which the area notices an edit
    pub homeostat_used: Option<LeakHomeostatSettings<NM>>,
    pub leak_share_used: Option<CorticalAreaNeuronPotential<NM::MembranePotentialQuant>>,
}

impl<NM: NMFeagiLegacyTrait> Default for KeptLeakState<NM> {
    fn default() -> Self {
        Self { leak_bursts: 0, homeostat_used: None, leak_share_used: None }
    }
}

/// What a burst means to the homeostat of an area and to its neurons
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AreaLeakStep {
    /// What this burst means to the homeostat
    pub burst: LeakHomeostatBurst,
    /// What the burst before meant to it, which each neuron takes in first. None: the homeostat starts over
    pub take_in: Option<LeakHomeostatBurst>,
    /// Each neuron restarts its leak from the base after taking in
    pub restarts: bool,
}

/// Once per burst and area, before its neurons. Notices an edit since the burst before: new homeostat settings start the
/// homeostat over, and its neurons with it, and a new leak share has each neuron restart its leak from it. Then says what the
/// neurons of an area with a homeostat take in of the burst before, and what this burst means to the homeostat
pub fn step_area_leak<NM: NMFeagiLegacyTrait>(
    properties: &NMFeagiLegacyDataCorticalProperties<NM>,
    homeostat: Option<&LeakHomeostat<NM>>,
    kept: &mut KeptLeakState<NM>,
) -> AreaLeakStep {
    let share_bits = |share: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>| share.deref().quant_to_f32().to_bits();
    if !is_same_homeostat(kept.homeostat_used.as_ref(), properties.homeostat.as_ref()) {
        kept.leak_bursts = 0;
    }
    let has_new_share = kept.leak_share_used.map(share_bits) != Some(share_bits(properties.leak_coefficient));
    kept.homeostat_used = properties.homeostat;
    kept.leak_share_used = Some(properties.leak_coefficient);

    let Some(homeostat) = homeostat else { return AreaLeakStep::default() };
    let take_in = (kept.leak_bursts > 0).then(|| homeostat_burst(homeostat, u64::from(kept.leak_bursts)));
    kept.leak_bursts = count_leak_burst(homeostat, kept.leak_bursts);
    AreaLeakStep { burst: homeostat_burst(homeostat, u64::from(kept.leak_bursts)), take_in, restarts: has_new_share }
}

/// Whether two areas have the homeostat set the same. A setting that is not a number counts as the same as itself, as it
/// would else start the homeostat over in every burst
fn is_same_homeostat<NM: NMFeagiLegacyTrait>(one: Option<&LeakHomeostatSettings<NM>>, other: Option<&LeakHomeostatSettings<NM>>) -> bool {
    fn same<D: QuantizedDecimalTrait>(one: D, other: D) -> bool {
        let (one, other) = (one.quant_to_f32(), other.quant_to_f32());
        one == other || (one.is_nan() && other.is_nan())
    }
    let (one, other) = match (one, other) {
        (Some(one), Some(other)) => (one, other),
        (one, other) => return one.is_none() && other.is_none(),
    };
    // Taken apart, so that a new setting can't be forgotten here
    let LeakHomeostatSettings {
        rule, target, set_point, silent_neurons, target_firing_per_burst, rate_ema_tau_bursts, gain, min, max,
        update_every_n_bursts, arm_bursts, arm_tau_bursts, min_target_firing_per_burst, leak_levels, counter_timeout_bursts,
    } = *one;
    rule == other.rule
        && target == other.target
        && set_point == other.set_point
        && silent_neurons == other.silent_neurons
        && same(target_firing_per_burst, other.target_firing_per_burst)
        && same(rate_ema_tau_bursts, other.rate_ema_tau_bursts)
        && same(gain, other.gain)
        && same(min, other.min)
        && same(max, other.max)
        && same(update_every_n_bursts, other.update_every_n_bursts)
        && same(arm_bursts, other.arm_bursts)
        && match (arm_tau_bursts, other.arm_tau_bursts) {
            (Some(one), Some(other)) => same(one, other),
            (one, other) => one.is_none() && other.is_none(),
        }
        && same(min_target_firing_per_burst, other.min_target_firing_per_burst)
        && same(leak_levels, other.leak_levels)
        && same(counter_timeout_bursts, other.counter_timeout_bursts)
}

/// First thing in the step of every neuron of an area with a homeostat: it takes in whether it fired in the burst before, as
/// its spike train says, or starts over
#[inline]
pub fn take_in_burst<NM: NMFeagiLegacyTrait>(area_state: &FeagiLegacyAreaState<NM>, state: &mut LeakNeuronState<NM>, spike_train: SpikeTrain<'_>) {
    let Some(homeostat) = &area_state.homeostat else { return };
    match &area_state.leak_take_in {
        Some(before) => {
            step_leak_homeostat(homeostat, before, state, spike_train.fired_ago(0));
        }
        None => *state = new_leak_state(homeostat),
    }
    if area_state.leak_restarts {
        restart_from_base(homeostat, state);
    }
}

/// The driven leak of a neuron, a share or a current as the area's target says, after its step of `burst`
pub fn current_leak<NM: NMFeagiLegacyTrait>(area: &LeakHomeostat<NM>, burst: &LeakHomeostatBurst, state: &LeakNeuronState<NM>) -> f32 {
    let drive = state.drive.deref().quant_to_f32();
    if area.rule != LeakRule::Counter {
        return drive;
    }
    // Until its counter moves it, a neuron is at the base, which need not be a level
    if burst.arming || (area.set_point == LeakSetPoint::PerNeuron && is_left_alone(area, state)) {
        return area.base.quant_to_f32();
    }
    let value = grid_value(area.min.quant_to_f32(), area.max.quant_to_f32(), whole(area.levels), drive as u64);
    if area.target == LeakTarget::Current { value } else { value.clamp(0.0, 1.0) }
}

/// One burst of the homeostat for one neuron, giving the leak to use. `fired` is whether the neuron fired in this burst
#[inline]
pub fn step_leak_homeostat<NM: NMFeagiLegacyTrait>(
    area: &LeakHomeostat<NM>,
    burst: &LeakHomeostatBurst,
    state: &mut LeakNeuronState<NM>,
    fired: bool,
) -> f32 {
    let spike: f32 = if fired { 1.0 } else { 0.0 };
    let alpha_rate = area.alpha_rate.quant_to_f32();
    let average = (1.0 - alpha_rate) * state.average.deref().quant_to_f32() + alpha_rate * spike;
    state.average = potential(average);
    let mut one_sided = false;
    let target = if area.set_point == LeakSetPoint::PerNeuron {
        if burst.arming {
            let alpha_arm = area.alpha_arm.quant_to_f32();
            let mut measured = (1.0 - alpha_arm) * state.target.deref().quant_to_f32() + alpha_arm * spike;
            if burst.freezing {
                let arm_bias = area.arm_bias.quant_to_f32();
                measured = if arm_bias > 0.0 { measured / arm_bias } else { 0.0 };
                measured = measured.clamp(0.0, 1.0);
            }
            state.target = potential(measured);
            return current_leak(area, burst, state);
        }
        // A neuron measured silent is left alone, or held at 0 with its leak not below the base
        if is_left_alone(area, state) {
            return current_leak(area, burst, state);
        }
        if is_silent(area, state) {
            one_sided = true;
            0.0
        } else {
            state.target.deref().quant_to_f32()
        }
    } else {
        area.target_rate.quant_to_f32()
    };
    if area.rule == LeakRule::Counter {
        step_counter(area, state, fired, one_sided);
        return current_leak(area, burst, state);
    }
    let leak = state.drive.deref().quant_to_f32();
    if !burst.step_due {
        return leak;
    }
    let error: f32 = average - target;
    let (gain, min, max) = (area.gain.quant_to_f32(), area.min.quant_to_f32(), area.max.quant_to_f32());
    let gain_step = if area.target == LeakTarget::Current { gain * (max - min) } else { gain };
    let next = if one_sided {
        // The floor is the base leak, kept inside the range
        let base = area.base.quant_to_f32();
        let floor = base.clamp(min, max);
        let next = if average >= area.min_target_rate.quant_to_f32() {
            leak + gain_step * error
        } else {
            leak - gain * (leak - base)
        };
        next.clamp(floor, max)
    } else {
        (leak + gain_step * error).clamp(min, max)
    };
    state.drive = potential(next);
    next
}

/// Whether the rate measured for a neuron counts as silent. Only for per neuron set points, after arming
fn is_silent<NM: NMFeagiLegacyTrait>(area: &LeakHomeostat<NM>, state: &LeakNeuronState<NM>) -> bool {
    state.target.deref().quant_to_f32() < area.min_target_rate.quant_to_f32()
}

/// Whether the area leaves such a neuron at the base leak
fn is_left_alone<NM: NMFeagiLegacyTrait>(area: &LeakHomeostat<NM>, state: &LeakNeuronState<NM>) -> bool {
    area.silent_neurons != SilentNeurons::OneSided && is_silent(area, state)
}

/// The counter rule: a spike steps the level up, a full silent window steps it down once
fn step_counter<NM: NMFeagiLegacyTrait>(area: &LeakHomeostat<NM>, state: &mut LeakNeuronState<NM>, fired: bool, one_sided: bool) {
    let floor = if one_sided { whole(area.base_level) } else { 0 };
    let top = whole(area.levels) - 1;
    let mut level = (state.drive.deref().quant_to_f32() as u64).min(top);
    let mut silent = 0.0_f32;
    if fired {
        level = (level + 1).min(top);
    } else {
        silent = state.silent_bursts.deref().quant_to_f32() + 1.0;
        if silent >= area.timeout.quant_to_f32() {
            level = level.saturating_sub(1).max(floor.min(top));
            silent = 0.0;
        }
    }
    state.silent_bursts = Period::new(number(silent));
    state.drive = potential(level as f32);
}

fn number<P: QuantizedDecimalUnwrappedTrait>(value: f32) -> P {
    P::from_quantization(value)
}

fn potential<P: QuantizedDecimalUnwrappedTrait>(value: f32) -> CorticalAreaNeuronPotential<P> {
    CorticalAreaNeuronPotential::new(number(value))
}

/// A count the area keeps in a decimal type, which is a whole number
fn whole<P: QuantizedDecimalUnwrappedTrait>(count: P) -> u64 {
    count.quant_to_f64() as u64
}

/// Value of grid level `i` of `levels` between `lo` and `hi`
fn grid_value(lo: f32, hi: f32, levels: u64, i: u64) -> f32 {
    let steps = levels.saturating_sub(1).max(1) as f32;
    lo + (i as f32) * (hi - lo) / steps
}

/// Grid level nearest to `value`
fn nearest_level(lo: f32, hi: f32, levels: u64, value: f32) -> u64 {
    let top = levels.saturating_sub(1);
    if hi <= lo || top == 0 {
        return 0;
    }
    let level = libm::roundf((value - lo) / (hi - lo) * top as f32);
    if level.is_finite() {
        (level.max(0.0) as u64).min(top)
    } else {
        0
    }
}

/// `base` to the power of `exponent`, by squaring. In this fixed order the digits are the same everywhere
fn power(mut base: f32, mut exponent: u64) -> f32 {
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

fn arm_tau<NM: NMFeagiLegacyTrait>(settings: &LeakHomeostatSettings<NM>) -> f32 {
    settings
        .arm_tau_bursts
        .map(QuantizedDecimalTrait::quant_to_f32)
        .unwrap_or_else(|| settings.arm_bursts.quant_to_f32().max(1.0) / 4.0)
        .max(1e-3)
}

/// The share leak of one burst, which the plain neuron step and `leak_charge` both apply
#[inline(always)]
pub(super) fn leak_by_share<T: core::ops::MulAssign + core::ops::Sub<Output = T>>(charge: &mut T, one: T, share: T) {
    *charge *= one - share;
}

/// Membrane charge after `idle_bursts` bursts without input, each taking the share `leak` and `constant_leak`.
/// The constant leak never takes a charge below 0, nor touches a negative one
pub fn leak_charge(mut charge: f32, leak: f32, constant_leak: f32, idle_bursts: u16) -> f32 {
    if constant_leak == 0.0 && idle_bursts == 1 {
        leak_by_share(&mut charge, 1.0, leak);
        return charge;
    }
    let elapsed = u64::from(idle_bursts);
    if constant_leak == 0.0 {
        return charge * leak_retention(leak, elapsed);
    }
    leak_charge_f64(f64::from(charge), f64::from(leak), f64::from(constant_leak), elapsed) as f32
}

/// Share of the charge that survives `elapsed` bursts of leak
fn leak_retention(leak: f32, elapsed: u64) -> f32 {
    if elapsed == 0 || leak == 0.0 {
        return 1.0;
    }
    power_f64(f64::from(1.0 - leak), elapsed) as f32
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

//region Tests
#[cfg(test)]
mod tests {
    use super::*;
    use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit as Legacy;
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct Golden {
        traces: Vec<Trace>,
    }

    #[derive(Deserialize)]
    struct Trace {
        name: String,
        #[serde(default)]
        settings: Option<Settings>,
        #[serde(default)]
        base_leak: f32,
        #[serde(default)]
        drive: f32,
        #[serde(default)]
        leak_min: f32,
        #[serde(default)]
        leak_max: f32,
        #[serde(default)]
        leak_levels: u32,
        #[serde(default)]
        counter_timeout_bursts: u32,
        rows: Vec<Row>,
    }

    #[derive(Deserialize)]
    struct Settings {
        target_mode: String,
        base_leak: f32,
        drive: f32,
        target_firing_per_burst: f32,
        rate_ema_tau_bursts: f32,
        gain: f32,
        leak_min: f32,
        leak_max: f32,
        update_every_n_bursts: u32,
        arm_bursts: u32,
        arm_tau_bursts: f32,
    }

    #[derive(Deserialize)]
    struct Row {
        burst: u64,
        fired: bool,
        membrane_potential: f32,
        rate_ema: f32,
        leak: f32,
        #[serde(default)]
        armed: bool,
    }

    fn defaults() -> LeakHomeostatSettings<Legacy> {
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

    /// The homeostat as recorded: the old core took `exp` from the platform, which differs from `libm` here
    fn recorded_homeostat(settings: &LeakHomeostatSettings<Legacy>, base_leak: f32) -> LeakHomeostat<Legacy> {
        assert_eq!(settings.rate_ema_tau_bursts, 20.0);
        let rate_share = f32::from_bits(0x3D47_C3B0);
        let (arm_share, arm_bias) = match (settings.arm_tau_bursts, settings.arm_bursts) {
            (Some(25.0), 100.0) => (f32::from_bits(0x3D20_9B40), f32::from_bits(0x3F7B4FAB)),
            (Some(125.0), 500.0) => (f32::from_bits(0x3C02_8C80), f32::from_bits(0x3F7B4FA9)),
            other => panic!("nothing recorded for {other:?}"),
        };
        leak_homeostat_from_computed(settings, base_leak, rate_share, arm_share, arm_bias).unwrap()
    }

    /// One neuron driven by a constant input, as the old tests do: leak, add the input, fire at 1
    fn run(settings: &LeakHomeostatSettings<Legacy>, base_leak: f32, drive: f32, bursts: usize) -> Vec<(bool, f32, f32, f32, bool)> {
        let area = recorded_homeostat(settings, base_leak);
        let mut neuron = new_leak_state::<Legacy>(&area);
        let mut leak = area.base;
        let mut potential = 0.0f32;
        let mut rows = Vec::new();
        for number in 1..=bursts as u64 {
            let sum = leak_charge(potential, leak, 0.0, 1) + drive;
            let fired = sum >= 1.0;
            potential = if fired { 0.0 } else { sum };
            leak = step_leak_homeostat(&area, &homeostat_burst(&area, number), &mut neuron, fired);
            // Still measuring, or left alone after it
            let is_measuring = number < settings.arm_bursts as u64 || is_left_alone(&area, &neuron);
            let armed = settings.set_point == LeakSetPoint::PerNeuron && is_measuring;
            rows.push((fired, potential + 0.0, neuron.average.deref(), leak, armed));
        }
        rows
    }

    fn load(name: &str) -> Golden {
        let path = format!("{}/src/feagi_connectome/tests/data/{name}-golden-traces.json", env!("CARGO_MANIFEST_DIR"));
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn the_state_of_a_neuron_is_16_bytes() {
        assert_eq!(core::mem::size_of::<LeakNeuronState<Legacy>>(), 16);
    }

    #[test]
    fn proportional_leak_matches_the_golden_traces_bit_for_bit() {
        let golden = load("self-tuning-leak");
        assert_eq!(golden.traces.len(), 4);
        let mut compared = 0;
        for trace in &golden.traces {
            let s = trace.settings.as_ref().unwrap();
            let mut settings = defaults();
            settings.target_firing_per_burst = s.target_firing_per_burst;
            settings.rate_ema_tau_bursts = s.rate_ema_tau_bursts;
            settings.gain = s.gain;
            settings.min = s.leak_min;
            settings.max = s.leak_max;
            settings.update_every_n_bursts = s.update_every_n_bursts as f32;
            settings.arm_bursts = s.arm_bursts as f32;
            settings.arm_tau_bursts = Some(s.arm_tau_bursts);
            settings.set_point = match s.target_mode.as_str() {
                "area" => LeakSetPoint::Area,
                "per_neuron" => LeakSetPoint::PerNeuron,
                other => panic!("{other}"),
            };
            let rows = run(&settings, s.base_leak, s.drive, trace.rows.len());
            for (want, got) in trace.rows.iter().zip(rows) {
                let at = format!("trace {} burst {}", trace.name, want.burst);
                assert_eq!(got.0, want.fired, "fired, {at}");
                assert_eq!(got.1.to_bits(), want.membrane_potential.to_bits(), "membrane, {at}");
                assert_eq!(got.2.to_bits(), want.rate_ema.to_bits(), "rate, {at}");
                assert_eq!(got.3.to_bits(), want.leak.to_bits(), "leak, {at}");
                assert_eq!(got.4, want.armed, "armed, {at}");
                compared += 5;
            }
        }
        assert_eq!(compared, 4 * 300 * 5);
    }

    #[test]
    fn counter_leak_matches_the_golden_trace_bit_for_bit() {
        let golden = load("self-tuning-leak-counter");
        assert_eq!(golden.traces.len(), 1);
        let trace = &golden.traces[0];
        let mut settings = defaults();
        settings.rule = LeakRule::Counter;
        settings.min = trace.leak_min;
        settings.max = trace.leak_max;
        settings.leak_levels = trace.leak_levels as f32;
        settings.counter_timeout_bursts = trace.counter_timeout_bursts as f32;
        settings.rate_ema_tau_bursts = 20.0;
        // Not used, as the area doesn't arm
        settings.arm_tau_bursts = Some(125.0);
        let rows = run(&settings, trace.base_leak, trace.drive, trace.rows.len());
        let mut compared = 0;
        for (want, got) in trace.rows.iter().zip(rows) {
            let at = format!("burst {}", want.burst);
            assert_eq!(got.0, want.fired, "fired, {at}");
            assert_eq!(got.1.to_bits(), want.membrane_potential.to_bits(), "membrane, {at}");
            assert_eq!(got.2.to_bits(), want.rate_ema.to_bits(), "rate, {at}");
            assert_eq!(got.3.to_bits(), want.leak.to_bits(), "leak, {at}");
            compared += 4;
        }
        assert_eq!(compared, 200 * 4);
    }

    /// The exact digits for every platform. If this fails on one, or with a newer `libm`, a brain leaks differently there!
    #[test]
    fn the_shares_are_the_same_on_every_platform() {
        // After one fire from 0, the average is the share itself
        for (tau, share) in [
            (1.0f32, 0x3F21_D2A7u32),
            (5.0, 0x3E39_9EA4),
            (20.0, 0x3D47_C3A0),
            (50.0, 0x3CA2_3660),
            (125.0, 0x3C02_8C80),
        ] {
            let mut settings = defaults();
            settings.rate_ema_tau_bursts = tau;
            let area = leak_homeostat(&settings, 0.1).unwrap();
            let mut neuron = new_leak_state::<Legacy>(&area);
            step_leak_homeostat(&area, &homeostat_burst(&area, 1), &mut neuron, true);
            let average = neuron.average.deref();
            assert_eq!(average.to_bits(), share, "time constant {tau}: {:#X}", average.to_bits());
        }
        // The power only counts for an area that measures the rate of each neuron first
        let mut settings = defaults();
        settings.set_point = LeakSetPoint::PerNeuron;
        settings.rate_ema_tau_bursts = 20.0;
        settings.arm_bursts = 37.0;
        settings.gain = 0.01;
        let area = leak_homeostat(&settings, 0.1).unwrap();
        let mut neuron = new_leak_state::<Legacy>(&area);
        for n in 0..60 {
            step_leak_homeostat(&area, &homeostat_burst(&area, n + 1), &mut neuron, n % 3 == 0);
        }
        let drive = neuron.drive.deref();
        assert_eq!(drive.to_bits(), 0x3DAC_FACB, "leak: {:#X}", drive.to_bits());
    }

    /// The same area and firing on 1, 2 and 8 threads: every bit of every neuron is the same
    #[test]
    fn threads_do_not_change_a_single_bit() {
        const NEURONS: usize = 10_000;
        const BURSTS: usize = 150;
        let mut settings = defaults();
        settings.set_point = LeakSetPoint::PerNeuron;
        settings.arm_bursts = 40.0;
        settings.update_every_n_bursts = 3.0;
        let area = leak_homeostat(&settings, 0.1).unwrap();
        // A cheap fixed pseudo-random firing record that differs per neuron and burst
        let fires = |neuron: usize, burst: usize| -> bool {
            let mut x = (neuron as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (burst as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
            x ^= x >> 29;
            x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x ^= x >> 32;
            (x % 100) < 5 + (neuron % 40) as u64
        };
        let run_threads = |threads: usize| -> Vec<[u32; 2]> {
            let mut state = vec![new_leak_state::<Legacy>(&area); NEURONS];
            for burst in 0..BURSTS {
                let now = homeostat_burst(&area, burst as u64 + 1);
                let chunk = NEURONS.div_ceil(threads);
                std::thread::scope(|scope| {
                    for (part, slice) in state.chunks_mut(chunk).enumerate() {
                        scope.spawn(move || {
                            for (i, neuron) in slice.iter_mut().enumerate() {
                                let id = part * chunk + i;
                                step_leak_homeostat(&area, &now, neuron, fires(id, burst));
                            }
                        });
                    }
                });
            }
            state.iter().map(|n| [n.drive.deref().to_bits(), n.average.deref().to_bits()]).collect()
        };
        let one = run_threads(1);
        assert_eq!(one, run_threads(2));
        assert_eq!(one, run_threads(8));
        // And the leaks did move, so the comparison says something
        let moved = one.iter().filter(|b| f32::from_bits(b[0]) != 0.1).count();
        assert!(moved > NEURONS / 2, "only {moved} neurons moved their leak");
    }

    #[test]
    fn leak_charge_is_exact_for_the_simple_cases() {
        assert_eq!(leak_charge(1.0, 0.0, 0.0, 5), 1.0);
        assert_eq!(leak_charge(1.0, 0.5, 0.0, 1), 0.5);
        assert_eq!(leak_charge(1.0, 0.5, 0.0, 0), 1.0);
        // A constant leak never takes a charge below 0, and does not touch a negative charge
        assert_eq!(leak_charge(1.0, 0.0, 0.4, 5), 0.0);
        assert_eq!(leak_charge(-1.0, 0.0, 0.4, 1), -1.0);
        assert_eq!(leak_charge(1.0, 0.0, 0.25, 2), 0.5);
    }

    /// The kept count says of every burst what a count that never stops would say, also where it is brought down
    #[test]
    fn a_kept_burst_count_means_what_the_full_count_means() {
        for (every, arm_bursts) in [(1.0, 1.0), (7.0, 1.0), (7.0, 500.0), (1_000.0, 3.0)] {
            let mut settings = defaults();
            settings.set_point = LeakSetPoint::PerNeuron;
            settings.update_every_n_bursts = every;
            settings.arm_bursts = arm_bursts;
            let area = leak_homeostat(&settings, 0.1).unwrap();
            for start in [0, u32::MAX - 10] {
                let (mut kept, mut full) = (start, u64::from(start));
                for _ in 0..3_000 {
                    kept = count_leak_burst(&area, kept);
                    full += 1;
                    assert!(kept > 0);
                    let (of_kept, of_full) = (homeostat_burst(&area, u64::from(kept)), homeostat_burst(&area, full));
                    assert_eq!(
                        (of_kept.step_due, of_kept.arming, of_kept.freezing),
                        (of_full.step_due, of_full.arming, of_full.freezing),
                        "every {every}, arming {arm_bursts}, burst {full}"
                    );
                }
            }
        }
    }
}
//endregion
