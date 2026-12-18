// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

//! @cursor:critical-path — per-cortical, opt-in homeostatic `leak_coefficient` (see `neural/docs/rate_modulated_leak.md`).

use ahash::AHashMap;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const MEMORY_NEURON_ID_START: u32 = 50_000_000;

/// @cursor:critical-path — not invoked in hot LIF; runs only when registered areas are non-empty.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct RateModulatedLeakConfig {
    #[serde(default)]
    pub enabled: bool,
    /// Target in [0,1]: expected fraction of bursts in which a neuron fires.
    #[serde(default = "default_target")]
    pub target_firing_per_burst: f32,
    #[serde(default = "default_tau_r")]
    pub rate_ema_tau_bursts: f32,
    #[serde(default = "default_gain")]
    pub gain: f32,
    #[serde(default = "default_leak_min")]
    pub leak_min: f32,
    #[serde(default = "default_leak_max")]
    pub leak_max: f32,
    /// If 0, treated as 1.
    #[serde(default = "one_u32")]
    pub update_every_n_bursts: u32,
    /// Where each neuron's set-point comes from (default: one `target_firing_per_burst` per area).
    #[serde(default)]
    pub target_mode: TargetMode,
    /// `per_neuron` only: bursts spent measuring each neuron's own rate before the targets freeze.
    #[serde(default = "default_arm_bursts")]
    pub arm_bursts: u32,
    /// `per_neuron` only: time constant (bursts) of the arming-phase rate EMA. `None` means
    /// `arm_bursts / 4`.
    #[serde(default)]
    pub arm_tau_bursts: Option<f32>,
    /// `per_neuron` only: neurons whose armed target is below this are not regulated.
    #[serde(default = "default_min_target")]
    pub min_target_firing_per_burst: f32,
    /// `per_neuron` only: changing this value restarts arming (re-arm trigger).
    #[serde(default)]
    pub arm_epoch: u32,
    /// `per_neuron` only: how neurons armed below `min_target_firing_per_burst` are handled.
    #[serde(default)]
    pub silent_neurons: SilentNeurons,
    /// How the leak follows the firing record (default `proportional`: unchanged behaviour).
    #[serde(default)]
    pub update_rule: UpdateRule,
    /// `counter` only (required): number of leak codes on the grid between `leak_min` and
    /// `leak_max` (>= 2).
    #[serde(default)]
    pub leak_levels: Option<u32>,
    /// `counter` only (required): silent bursts that cost one down-step (>= 1).
    #[serde(default)]
    pub counter_timeout_bursts: Option<u32>,
    /// What the homeostat drives: the leak coefficient (default, unchanged) or a leak current
    /// added to the area's constant leak.
    #[serde(default)]
    pub leak_target: LeakTarget,
    /// `leak_target: "current"` only (required): lowest leak current (charge per burst, >= 0).
    #[serde(default)]
    pub leak_current_min: Option<f32>,
    /// `leak_target: "current"` only (required): highest leak current (charge per burst, >= 0,
    /// no upper bound).
    #[serde(default)]
    pub leak_current_max: Option<f32>,
}

/// Which leak quantity the homeostat drives.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LeakTarget {
    /// The per-neuron leak coefficient `g` (`leak_min`..`leak_max`), as before.
    #[default]
    Coefficient,
    /// A per-neuron leak current `h` (`leak_current_min`..`leak_current_max`) that adds to the
    /// area's constant leak `c`; `g` and `c` are left alone.
    Current,
}

/// Leak update rule.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateRule {
    /// Leak moves by `gain * (rate_ema - target)` (every `update_every_n_bursts`).
    #[default]
    Proportional,
    /// Integer leak code on a grid of `leak_levels`: a spike steps it up, a window of
    /// `counter_timeout_bursts` silent bursts steps it down (every burst; `update_every_n_bursts`,
    /// `gain` and the targets are ignored).
    Counter,
}

/// Handling of neurons whose armed target is below `min_target_firing_per_burst`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SilentNeurons {
    /// Target 0; the leak may rise above base when the neuron fires and relaxes back to base
    /// (never below) when it is silent.
    #[default]
    OneSided,
    /// Not regulated: the leak stays at the area's base leak (legacy behavior).
    Unregulated,
}

/// Source of the firing-rate set-point.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetMode {
    /// One `target_firing_per_burst` for every neuron of the area.
    #[default]
    Area,
    /// Each neuron's target is its own firing rate measured during the arming phase.
    PerNeuron,
}

impl RateModulatedLeakConfig {
    /// Arming-phase EMA time constant in bursts (`arm_tau_bursts`, else `arm_bursts / 4`).
    pub fn effective_arm_tau(&self) -> f32 {
        self.arm_tau_bursts
            .unwrap_or_else(|| (self.arm_bursts.max(1) as f32) / 4.0)
            .max(1e-3)
    }
}

/// Per-neuron homeostat readout (see the neuron state endpoint).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NeuronHomeostatState {
    pub rate_ema: f32,
    /// Set-point in use (per-neuron mode while arming: the running estimate of the armed target).
    pub rate_target: f32,
    /// Whether the leak of this neuron is being adjusted now (true for two-sided and one-sided).
    pub regulated: bool,
    /// Regulated one-sided (silent-armed neuron): target 0, leak floor at the base leak.
    pub one_sided: bool,
}

fn default_target() -> f32 {
    0.1
}
fn default_tau_r() -> f32 {
    50.0
}
fn default_gain() -> f32 {
    0.2
}
fn default_leak_min() -> f32 {
    0.02
}
fn default_leak_max() -> f32 {
    0.5
}
fn one_u32() -> u32 {
    1
}
fn default_arm_bursts() -> u32 {
    500
}
fn default_min_target() -> f32 {
    0.001
}

#[derive(Debug)]
struct AreaState {
    config: RateModulatedLeakConfig,
    neuron_idx: Vec<usize>,
    r_ema: Vec<f32>,
    g_leak: Vec<f32>,
    /// Area's static leak; inactive per-neuron neurons stay here.
    base_leak: f32,
    // --- per_neuron mode ---
    /// Bursts of arming left; 0 means targets are frozen.
    arm_remaining: u32,
    /// Bursts accumulated in the current arming phase (for EMA bias correction).
    arm_n: u32,
    arm_ema: Vec<f32>,
    /// Frozen per-neuron targets (valid once `arm_remaining == 0`).
    target: Vec<f32>,
    regulated: Vec<bool>,
    /// Regulated neurons armed below the minimum target (one-sided: target 0, leak floor = base).
    one_sided: Vec<bool>,
    /// Next `apply_burstal` writes `base_leak` into every neuron's leak slot (fresh arming).
    reset_leaks_pending: bool,
    // --- counter rule ---
    /// Leak-grid index per neuron (counter rule only; empty otherwise).
    level: Vec<u32>,
    /// Bursts since the neuron's last spike or down-step (counter rule only).
    since_spike: Vec<u32>,
    // --- leak_target: current ---
    /// Last `h` handed to the caller per neuron (NaN: nothing handed yet), to detect changes.
    h_written: Vec<f32>,
}

/// Leak value of grid level `i` of `levels` between `lo` and `hi`.
fn grid_leak(lo: f32, hi: f32, levels: u32, i: u32) -> f32 {
    grid_value(lo, hi, levels, i).clamp(0.0, 1.0)
}

/// Unclamped value of grid level `i` (leak-current mode; `lo >= 0` keeps it non-negative).
fn grid_value(lo: f32, hi: f32, levels: u32, i: u32) -> f32 {
    let steps = levels.saturating_sub(1).max(1) as f32;
    lo + (i as f32) * (hi - lo) / steps
}

/// Grid level nearest to `leak`.
fn nearest_level(lo: f32, hi: f32, levels: u32, leak: f32) -> u32 {
    let top = levels.saturating_sub(1);
    if hi <= lo || top == 0 {
        return 0;
    }
    let i = ((leak - lo) / (hi - lo) * top as f32).round();
    if i.is_finite() {
        (i.max(0.0) as u32).min(top)
    } else {
        0
    }
}

impl AreaState {
    fn is_counter(&self) -> bool {
        self.config.update_rule == UpdateRule::Counter
    }

    fn is_current(&self) -> bool {
        self.config.leak_target == LeakTarget::Current
    }

    /// Bounds of the driven quantity: `leak_min..leak_max` (coefficient) or
    /// `leak_current_min..leak_current_max` (current).
    fn bounds(&self) -> (f32, f32) {
        if self.is_current() {
            (
                self.config.leak_current_min.unwrap_or(0.0).max(0.0),
                self.config.leak_current_max.unwrap_or(0.0).max(0.0),
            )
        } else {
            (
                self.config.leak_min.clamp(0.0, 1.0),
                self.config.leak_max.clamp(0.0, 1.0),
            )
        }
    }

    /// Counter rule: grid level nearest the area's base leak.
    fn base_level(&self) -> u32 {
        let l = self.config.leak_levels.unwrap_or(2);
        let (lo, hi) = self.bounds();
        nearest_level(lo, hi, l, self.base_leak)
    }

    /// Counter rule: every neuron back to the base-leak level with a zero counter.
    fn reset_counter_state(&mut self) {
        if self.is_counter() {
            let b = self.base_level();
            self.level = vec![b; self.neuron_idx.len()];
            self.since_spike = vec![0; self.neuron_idx.len()];
        } else {
            self.level = Vec::new();
            self.since_spike = Vec::new();
        }
    }

    /// Decide, from the frozen targets, which neurons are regulated two-sided, one-sided or not.
    fn classify_targets(&mut self) {
        let min_t = self.config.min_target_firing_per_burst;
        let one_sided_mode = self.config.silent_neurons == SilentNeurons::OneSided;
        for j in 0..self.neuron_idx.len() {
            let active = self.target[j] >= min_t;
            self.regulated[j] = active || one_sided_mode;
            self.one_sided[j] = !active && one_sided_mode;
        }
    }
}

/// Registry of areas that receive the homeostatic post-pass. Empty: zero overhead in [`crate::npu::RustNPU`].
#[derive(Debug, Default)]
pub struct RateModulatedLeakRegistry {
    areas: AHashMap<u32, AreaState>,
    /// `(neuron storage index, previous leak)` for neurons whose leak changed in the last pass.
    /// The caller catches their membrane charge up with the previous leak (see
    /// [`Self::drain_leak_changes`]) so the lazy per-burst leak stays exact.
    leak_changes: Vec<(usize, f32)>,
    /// `(neuron storage index, new h)` for neurons of `leak_target: "current"` areas whose leak
    /// current differs from the last value handed out (see [`Self::drain_leak_current_changes`]).
    h_changes: Vec<(usize, f32)>,
}

impl RateModulatedLeakConfig {
    /// Validate an enabled config. `Ok(None)` when disabled; `Err` names the offending field.
    pub fn validate(value: &Value) -> Result<Option<Self>, String> {
        let obj = value
            .as_object()
            .ok_or_else(|| "rate_modulated_leak must be a JSON object".to_string())?;
        match obj.get("enabled") {
            None => return Ok(None),
            Some(Value::Bool(false)) => return Ok(None),
            Some(Value::Bool(true)) => {}
            Some(_) => return Err("rate_modulated_leak.enabled must be a boolean".to_string()),
        }
        if let Some(sn) = obj.get("silent_neurons") {
            match sn.as_str() {
                Some("one_sided") | Some("unregulated") => {}
                _ => {
                    return Err(format!(
                        "rate_modulated_leak.silent_neurons must be \"one_sided\" or \"unregulated\" (got {sn})"
                    ))
                }
            }
        }
        if let Some(mode) = obj.get("target_mode") {
            match mode.as_str() {
                Some("area") | Some("per_neuron") => {}
                _ => {
                    return Err(format!(
                        "rate_modulated_leak.target_mode must be \"area\" or \"per_neuron\" (got {mode})"
                    ))
                }
            }
        }
        if let Some(rule) = obj.get("update_rule") {
            match rule.as_str() {
                Some("proportional") | Some("counter") => {}
                _ => {
                    return Err(format!(
                        "rate_modulated_leak.update_rule must be \"proportional\" or \"counter\" (got {rule})"
                    ))
                }
            }
        }
        if let Some(t) = obj.get("leak_target") {
            match t.as_str() {
                Some("coefficient") | Some("current") => {}
                _ => {
                    return Err(format!(
                        "rate_modulated_leak.leak_target must be \"coefficient\" or \"current\" (got {t})"
                    ))
                }
            }
        }
        let cfg: Self = serde_json::from_value(value.clone())
            .map_err(|e| format!("rate_modulated_leak has invalid field types: {e}"))?;
        if let Some(l) = cfg.leak_levels {
            if l < 2 {
                return Err(format!(
                    "rate_modulated_leak.leak_levels must be >= 2 (got {l})"
                ));
            }
        }
        if let Some(c) = cfg.counter_timeout_bursts {
            if c < 1 {
                return Err(format!(
                    "rate_modulated_leak.counter_timeout_bursts must be >= 1 (got {c})"
                ));
            }
        }
        if cfg.update_rule == UpdateRule::Counter {
            if cfg.leak_levels.is_none() {
                return Err(
                    "rate_modulated_leak.leak_levels is required when update_rule is \"counter\""
                        .to_string(),
                );
            }
            if cfg.counter_timeout_bursts.is_none() {
                return Err(
                    "rate_modulated_leak.counter_timeout_bursts is required when update_rule is \"counter\""
                        .to_string(),
                );
            }
        }
        if !cfg.rate_ema_tau_bursts.is_finite() || cfg.rate_ema_tau_bursts <= 0.0 {
            return Err(format!(
                "rate_modulated_leak.rate_ema_tau_bursts must be finite and > 0 (got {})",
                cfg.rate_ema_tau_bursts
            ));
        }
        if !cfg.gain.is_finite() || cfg.gain < 0.0 {
            return Err(format!(
                "rate_modulated_leak.gain must be finite and >= 0 (got {})",
                cfg.gain
            ));
        }
        if !(0.0..=1.0).contains(&cfg.target_firing_per_burst) {
            return Err(format!(
                "rate_modulated_leak.target_firing_per_burst must be in [0, 1] (got {})",
                cfg.target_firing_per_burst
            ));
        }
        if cfg.leak_target == LeakTarget::Current {
            let (Some(lo), Some(hi)) = (cfg.leak_current_min, cfg.leak_current_max) else {
                return Err(
                    "rate_modulated_leak.leak_current_min and leak_current_max are required when leak_target is \"current\""
                        .to_string(),
                );
            };
            if !lo.is_finite() || lo < 0.0 {
                return Err(format!(
                    "rate_modulated_leak.leak_current_min must be finite and >= 0 (got {lo})"
                ));
            }
            if !hi.is_finite() || hi < 0.0 {
                return Err(format!(
                    "rate_modulated_leak.leak_current_max must be finite and >= 0 (got {hi})"
                ));
            }
            if lo > hi {
                return Err(format!(
                    "rate_modulated_leak.leak_current_min ({lo}) must be <= leak_current_max ({hi})"
                ));
            }
            // leak_min / leak_max (coefficient bounds) are not used in current mode.
        } else {
            if !(0.0..=1.0).contains(&cfg.leak_min) {
                return Err(format!(
                    "rate_modulated_leak.leak_min must be finite and in [0, 1] (got {})",
                    cfg.leak_min
                ));
            }
            if !(0.0..=1.0).contains(&cfg.leak_max) {
                return Err(format!(
                    "rate_modulated_leak.leak_max must be finite and in [0, 1] (got {})",
                    cfg.leak_max
                ));
            }
            if cfg.leak_min > cfg.leak_max {
                return Err(format!(
                    "rate_modulated_leak.leak_min ({}) must be <= leak_max ({})",
                    cfg.leak_min, cfg.leak_max
                ));
            }
        }
        if cfg.arm_bursts == 0 {
            return Err("rate_modulated_leak.arm_bursts must be >= 1".to_string());
        }
        if let Some(tau) = cfg.arm_tau_bursts {
            if !tau.is_finite() || tau <= 0.0 {
                return Err(format!(
                    "rate_modulated_leak.arm_tau_bursts must be finite and > 0 (got {tau})"
                ));
            }
        }
        if !(0.0..=1.0).contains(&cfg.min_target_firing_per_burst) {
            return Err(format!(
                "rate_modulated_leak.min_target_firing_per_burst must be in [0, 1] (got {})",
                cfg.min_target_firing_per_burst
            ));
        }
        Ok(Some(cfg))
    }

    /// Parse or return `None` for invalid or disabled configs.
    pub fn parse_from_cortical_property(value: &Value) -> Option<Self> {
        Self::validate(value).ok().flatten()
    }
}

impl RateModulatedLeakRegistry {
    pub fn is_empty(&self) -> bool {
        self.areas.is_empty()
    }

    pub fn contains(&self, cortical_idx: u32) -> bool {
        self.areas.contains_key(&cortical_idx)
    }

    pub fn remove(&mut self, cortical_idx: u32) {
        self.areas.remove(&cortical_idx);
    }

    /// Firing-rate EMA per global neuron index for one area, or `None` when not registered.
    pub fn rate_ema_by_neuron(&self, cortical_idx: u32) -> Option<AHashMap<usize, f32>> {
        self.areas.get(&cortical_idx).map(|st| {
            st.neuron_idx
                .iter()
                .copied()
                .zip(st.r_ema.iter().copied())
                .collect()
        })
    }

    /// Per-neuron readout (rate EMA, set-point, regulated flag) keyed by global neuron index for
    /// one area, or `None` when not registered.
    pub fn neuron_state_by_neuron(
        &self,
        cortical_idx: u32,
    ) -> Option<AHashMap<usize, NeuronHomeostatState>> {
        let st = self.areas.get(&cortical_idx)?;
        let per_neuron = st.config.target_mode == TargetMode::PerNeuron;
        let arming = per_neuron && st.arm_remaining > 0;
        let bias = Self::arm_bias(&st.config, st.arm_n);
        Some(
            st.neuron_idx
                .iter()
                .enumerate()
                .map(|(j, &idx)| {
                    let (rate_target, regulated, one_sided) = if !per_neuron {
                        (st.config.target_firing_per_burst, true, false)
                    } else if arming {
                        let t = if bias > 0.0 {
                            st.arm_ema[j] / bias
                        } else {
                            0.0
                        };
                        (t, false, false)
                    } else {
                        let os = st.one_sided[j];
                        (if os { 0.0 } else { st.target[j] }, st.regulated[j], os)
                    };
                    (
                        idx,
                        NeuronHomeostatState {
                            rate_ema: st.r_ema[j],
                            rate_target,
                            regulated,
                            one_sided,
                        },
                    )
                })
                .collect(),
        )
    }

    /// `1 - (1 - alpha_arm)^n`: bias of an EMA started at 0 after `n` samples.
    fn arm_bias(cfg: &RateModulatedLeakConfig, n: u32) -> f32 {
        let alpha: f32 = 1.0 - (-1.0_f32 / cfg.effective_arm_tau()).exp();
        1.0 - (1.0 - alpha).powi(n as i32)
    }

    /// Hand each `(neuron index, previous leak)` pair recorded by the last pass to `f` and clear
    /// the list. Call right after [`Self::apply_burstal`], before the next burst, and catch the
    /// neuron's charge up with the previous leak there.
    pub fn drain_leak_changes(&mut self, mut f: impl FnMut(usize, f32)) {
        for (idx, old) in self.leak_changes.drain(..) {
            f(idx, old);
        }
    }

    /// Hand each `(neuron index, new h)` recorded by the last pass to `f` and clear the list
    /// (`leak_target: "current"` areas). The caller stores `h` in its own slot after catching the
    /// neuron's charge up with the old `(g, c + h)`.
    pub fn drain_leak_current_changes(&mut self, mut f: impl FnMut(usize, f32)) {
        for (idx, h) in self.h_changes.drain(..) {
            f(idx, h);
        }
    }

    /// What the area's homeostat drives, or `None` when the area is not registered.
    pub fn leak_target(&self, cortical_idx: u32) -> Option<LeakTarget> {
        self.areas
            .get(&cortical_idx)
            .map(|st| st.config.leak_target)
    }

    /// Drop every registration.
    pub fn clear(&mut self) {
        self.areas.clear();
        self.leak_changes.clear();
        self.h_changes.clear();
    }

    /// The area's stored `base_leak` (the area's `leak_coefficient` at last sync or reseed),
    /// or `None` when the area is not registered. Used by callers that need to reset per-neuron
    /// leaks in storage before de-registering the area.
    pub fn base_leak(&self, cortical_idx: u32) -> Option<f32> {
        self.areas.get(&cortical_idx).map(|st| st.base_leak)
    }

    /// Restart the homeostat for an area from `leak` after an explicit leak edit.
    /// Keeps the rate EMA; the next update step moves from this value.
    pub fn reseed_leak(&mut self, cortical_idx: u32, leak: f32) {
        if !leak.is_finite() {
            return;
        }
        if let Some(st) = self.areas.get_mut(&cortical_idx) {
            // Current mode leaves the leak coefficient alone: an edit of it is not the homeostat's
            // starting point.
            if st.is_current() {
                return;
            }
            let g = leak.clamp(0.0, 1.0);
            st.g_leak.iter_mut().for_each(|x| *x = g);
            st.base_leak = g;
            st.reset_counter_state();
        }
    }

    /// Replace registration for a cortical area, or remove if `value` is not an enabled, valid object.
    pub fn sync_cortical(
        &mut self,
        cortical_idx: u32,
        value: &Value,
        base_leak: f32,
        neuron_global_indices: Vec<usize>,
    ) {
        let Some(cfg) = RateModulatedLeakConfig::parse_from_cortical_property(value) else {
            self.areas.remove(&cortical_idx);
            return;
        };
        if neuron_global_indices.is_empty() {
            self.areas.remove(&cortical_idx);
            return;
        }
        let n = neuron_global_indices.len();
        let per_neuron = cfg.target_mode == TargetMode::PerNeuron;
        // Start level. Coefficient mode: the area's leak coefficient. Current mode: the midpoint
        // of [leak_current_min, leak_current_max] (the area's coefficient has no meaning for h);
        // one-sided neurons relax back to it. The counter grid starts at the level nearest it.
        let g0 = if cfg.leak_target == LeakTarget::Current {
            let lo = cfg.leak_current_min.unwrap_or(0.0).max(0.0);
            let hi = cfg.leak_current_max.unwrap_or(0.0).max(0.0);
            0.5 * (lo + hi)
        } else {
            base_leak.clamp(0.0, 1.0)
        };
        // A re-sync that keeps the same neurons, mode and `arm_epoch` keeps the armed targets
        // and their state; only parameters change. A new `arm_epoch` (or any other change of
        // mode or neuron set) restarts arming.
        if let Some(prev) = self.areas.get_mut(&cortical_idx) {
            if per_neuron
                && prev.config.target_mode == TargetMode::PerNeuron
                && prev.config.arm_epoch == cfg.arm_epoch
                && prev.config.arm_bursts == cfg.arm_bursts
                && prev.config.leak_target == cfg.leak_target
                && prev.neuron_idx == neuron_global_indices
            {
                let counter_changed = prev.config.update_rule != cfg.update_rule
                    || prev.config.leak_levels != cfg.leak_levels
                    || prev.config.leak_min != cfg.leak_min
                    || prev.config.leak_max != cfg.leak_max
                    || prev.config.leak_current_min != cfg.leak_current_min
                    || prev.config.leak_current_max != cfg.leak_current_max;
                prev.config = cfg;
                prev.base_leak = g0;
                if counter_changed {
                    prev.reset_counter_state();
                }
                if prev.arm_remaining == 0 {
                    prev.classify_targets();
                }
                return;
            }
        }
        let arm_remaining = if per_neuron { cfg.arm_bursts } else { 0 };
        let mut state = AreaState {
            config: cfg,
            neuron_idx: neuron_global_indices,
            r_ema: vec![0.0; n],
            g_leak: vec![g0; n],
            base_leak: g0,
            arm_remaining,
            arm_n: 0,
            arm_ema: vec![0.0; n],
            target: vec![0.0; n],
            regulated: vec![false; n],
            one_sided: vec![false; n],
            reset_leaks_pending: per_neuron,
            level: Vec::new(),
            since_spike: Vec::new(),
            h_written: vec![f32::NAN; n],
        };
        state.reset_counter_state();
        self.areas.insert(cortical_idx, state);
    }

    /// @cursor:critical-path — call after the fire ledger is archived for `burst_count`.
    ///
    /// Neurons whose leak changed in `per_neuron` mode are recorded for [`Self::drain_leak_changes`].
    pub fn apply_burstal(
        &mut self,
        burst_count: u64,
        main_fire_ledger: &crate::fire_ledger::FireLedger,
        storage_leaks: &mut [f32],
    ) {
        if self.areas.is_empty() {
            return;
        }
        let leak_changes = &mut self.leak_changes;
        let h_changes = &mut self.h_changes;
        for (cortical_idx, st) in self.areas.iter_mut() {
            // Current mode drives `h` (reported through `h_changes`); storage_leaks (g) is left alone.
            let current = st.is_current();
            let per_neuron = st.config.target_mode == TargetMode::PerNeuron;
            if per_neuron && st.reset_leaks_pending {
                // Fresh arming: measure natural rates at the area's static leak.
                st.reset_leaks_pending = false;
                let base = st.base_leak;
                for (j, &idx) in st.neuron_idx.iter().enumerate() {
                    st.g_leak[j] = base;
                    if current {
                        continue;
                    }
                    if let Some(slot) = storage_leaks.get_mut(idx) {
                        if *slot != base {
                            leak_changes.push((idx, *slot));
                            *slot = base;
                        }
                    }
                }
            }
            let n_period = st.config.update_every_n_bursts.max(1) as u64;
            // EMA samples every burst; only the leak step is gated by the cadence.
            let leak_step_due = (burst_count % n_period) == 0;
            let tau_r = st.config.rate_ema_tau_bursts;
            if !tau_r.is_finite() || tau_r <= 0.0 {
                continue;
            }
            let alpha_r: f32 = 1.0 - (-1.0_f32 / tau_r).exp();
            let alpha_a: f32 = 1.0 - (-1.0_f32 / st.config.effective_arm_tau()).exp();
            let t = st.config.target_firing_per_burst.clamp(0.0, 1.0);
            let (g_min, g_max) = st.bounds();
            if g_max < g_min {
                continue;
            }
            let gain = st.config.gain;
            if !gain.is_finite() {
                continue;
            }
            // Current mode: the error step is a fraction of the current range, so `gain` keeps
            // its meaning (fraction of the range per unit rate error). Coefficient mode: x1.
            let gain_step = if current {
                gain * (g_max - g_min)
            } else {
                gain
            };
            let window =
                match main_fire_ledger.get_dense_window_bitmaps(*cortical_idx, burst_count, 1) {
                    Ok(w) => w,
                    Err(_) => continue,
                };
            let first_bm = match window.into_iter().next() {
                Some((_, b)) => b,
                None => continue,
            };
            let arming = per_neuron && st.arm_remaining > 0;
            let counter = st.is_counter();
            let levels = st.config.leak_levels.unwrap_or(2).max(2);
            let timeout = st.config.counter_timeout_bursts.unwrap_or(1).max(1);
            let base_level = st.base_level();
            if counter && st.level.len() != st.neuron_idx.len() {
                st.reset_counter_state();
            }
            for (j, &idx) in st.neuron_idx.iter().enumerate() {
                if idx >= storage_leaks.len() {
                    continue;
                }
                let nid: u32 = idx as u32;
                if nid >= MEMORY_NEURON_ID_START {
                    continue;
                }
                let fired: f32 = if first_bm.contains(nid) { 1.0 } else { 0.0 };
                st.r_ema[j] = (1.0 - alpha_r) * st.r_ema[j] + alpha_r * fired;
                let mut one_sided = false;
                let target = if per_neuron {
                    if arming {
                        st.arm_ema[j] = (1.0 - alpha_a) * st.arm_ema[j] + alpha_a * fired;
                        continue;
                    }
                    if !st.regulated[j] {
                        continue;
                    }
                    one_sided = st.one_sided[j];
                    if one_sided {
                        0.0
                    } else {
                        st.target[j]
                    }
                } else {
                    t
                };
                if counter {
                    // Counter rule: every burst, independent of the cadence. A spike steps the
                    // leak code up; a full silent window steps it down once. Floor: base level
                    // for one-sided (silent-armed) neurons, else level 0 (area mode: always 0).
                    let floor = if one_sided { base_level } else { 0 };
                    let top = levels - 1;
                    let mut lv = st.level[j].min(top);
                    if fired > 0.5 {
                        lv = (lv + 1).min(top);
                        st.since_spike[j] = 0;
                    } else {
                        st.since_spike[j] += 1;
                        if st.since_spike[j] >= timeout {
                            lv = lv.saturating_sub(1).max(floor.min(top));
                            st.since_spike[j] = 0;
                        }
                    }
                    st.level[j] = lv;
                    if current {
                        st.g_leak[j] = grid_value(g_min, g_max, levels, lv);
                        continue;
                    }
                    let g = grid_leak(g_min, g_max, levels, lv);
                    st.g_leak[j] = g;
                    if let Some(slot) = storage_leaks.get_mut(idx) {
                        if *slot != g {
                            leak_changes.push((idx, *slot));
                        }
                        *slot = g;
                    }
                    continue;
                }
                if !leak_step_due {
                    continue;
                }
                let e: f32 = st.r_ema[j] - target;
                if one_sided {
                    // One-sided: e >= 0 raises the leak; a silent neuron relaxes toward base at
                    // the same gain; the floor is the base leak (kept inside [g_min, g_max]).
                    let floor = st.base_leak.clamp(g_min, g_max);
                    let next = if st.r_ema[j] >= st.config.min_target_firing_per_burst {
                        st.g_leak[j] + gain_step * e
                    } else {
                        st.g_leak[j] - gain * (st.g_leak[j] - st.base_leak)
                    };
                    st.g_leak[j] = next.clamp(floor, g_max);
                } else {
                    st.g_leak[j] = (st.g_leak[j] + gain_step * e).clamp(g_min, g_max);
                }
                if current {
                    continue;
                }
                let g: f32 = st.g_leak[j].clamp(0.0, 1.0);
                if let Some(slot) = storage_leaks.get_mut(idx) {
                    if per_neuron && *slot != g {
                        leak_changes.push((idx, *slot));
                    }
                    *slot = g;
                }
            }
            if arming {
                st.arm_n += 1;
                st.arm_remaining -= 1;
                if st.arm_remaining == 0 {
                    // Freeze: bias-corrected EMA is each neuron's own rate.
                    let bias = 1.0 - (1.0 - alpha_a).powi(st.arm_n as i32);
                    for j in 0..st.neuron_idx.len() {
                        let tj = if bias > 0.0 {
                            st.arm_ema[j] / bias
                        } else {
                            0.0
                        };
                        st.target[j] = tj.clamp(0.0, 1.0);
                    }
                    st.classify_targets();
                }
            }
            if current {
                // Report every neuron whose h differs from the last value handed out.
                for (j, &idx) in st.neuron_idx.iter().enumerate() {
                    if idx as u32 >= MEMORY_NEURON_ID_START || idx >= storage_leaks.len() {
                        continue;
                    }
                    let h = st.g_leak[j];
                    if st.h_written[j] != h {
                        st.h_written[j] = h;
                        h_changes.push((idx, h));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fire_ledger::FireLedger;
    use crate::fire_structures::{FireQueue, FiringNeuron, FIRE_KIND_STDP_ELIGIBLE};
    use feagi_npu_neural::types::NeuronId;
    use serde_json::json;

    /// Archive one burst: neuron ids in the bitmap are global storage indices (matches `apply_burstal`).
    fn archive_burst_fires(
        ledger: &mut FireLedger,
        timestep: u64,
        cortical_idx: u32,
        fired_storage_indices: &[u32],
    ) {
        let mut fq = FireQueue::new();
        for &nid in fired_storage_indices {
            fq.add_neuron(FiringNeuron {
                neuron_id: NeuronId(nid),
                membrane_potential: 1.0,
                cortical_idx,
                x: 0,
                y: 0,
                z: 0,
                fire_kind: FIRE_KIND_STDP_ELIGIBLE,
            });
        }
        ledger.archive_burst(timestep, &fq).unwrap();
    }

    fn archive_burst_silent(ledger: &mut FireLedger, timestep: u64) {
        let fq = FireQueue::new();
        ledger.archive_burst(timestep, &fq).unwrap();
    }

    #[test]
    fn parse_from_property_disabled_is_none() {
        let v = json!({ "enabled": false, "target_firing_per_burst": 0.1 });
        assert!(RateModulatedLeakConfig::parse_from_cortical_property(&v).is_none());
    }

    #[test]
    fn parse_from_property_enabled_ok() {
        let v = json!({
            "enabled": true,
            "target_firing_per_burst": 0.2,
            "rate_ema_tau_bursts": 10.0,
            "gain": 0.1,
        });
        let c = RateModulatedLeakConfig::parse_from_cortical_property(&v);
        assert!(c.is_some());
        let c = c.unwrap();
        assert!((c.target_firing_per_burst - 0.2).abs() < 1e-4);
    }

    #[test]
    fn parse_rejects_non_positive_tau() {
        for tau in [0.0_f32, -1.0_f32] {
            let v = json!({
                "enabled": true,
                "rate_ema_tau_bursts": tau,
                "gain": 0.1,
            });
            assert!(
                RateModulatedLeakConfig::parse_from_cortical_property(&v).is_none(),
                "tau={tau} should be rejected"
            );
        }
    }

    #[test]
    fn parse_accepts_defaults_when_enabled() {
        let v = json!({ "enabled": true });
        let c = RateModulatedLeakConfig::parse_from_cortical_property(&v).unwrap();
        assert!(c.enabled);
        assert!((c.target_firing_per_burst - 0.1).abs() < 1e-5);
        assert!((c.rate_ema_tau_bursts - 50.0).abs() < 1e-5);
        assert!((c.gain - 0.2).abs() < 1e-5);
        assert_eq!(c.update_every_n_bursts, 1);
    }

    #[test]
    fn sync_disabled_removes_area_and_registry_empty() {
        let mut reg = RateModulatedLeakRegistry::default();
        reg.sync_cortical(
            1,
            &json!({ "enabled": true, "rate_ema_tau_bursts": 1.0, "gain": 0.1 }),
            0.1,
            vec![0usize],
        );
        assert!(!reg.is_empty());
        reg.sync_cortical(1, &json!({ "enabled": false }), 0.1, vec![0usize]);
        assert!(reg.is_empty());
    }

    #[test]
    fn sync_empty_neuron_indices_removes_area() {
        let mut reg = RateModulatedLeakRegistry::default();
        reg.sync_cortical(
            2,
            &json!({ "enabled": true, "rate_ema_tau_bursts": 1.0, "gain": 0.1 }),
            0.1,
            vec![0usize],
        );
        assert!(!reg.is_empty());
        reg.sync_cortical(
            2,
            &json!({ "enabled": true, "rate_ema_tau_bursts": 1.0, "gain": 0.1 }),
            0.1,
            vec![],
        );
        assert!(reg.is_empty());
    }

    #[test]
    fn remove_clears_area() {
        let mut reg = RateModulatedLeakRegistry::default();
        reg.sync_cortical(
            3,
            &json!({ "enabled": true, "rate_ema_tau_bursts": 1.0, "gain": 0.1 }),
            0.2,
            vec![5usize],
        );
        reg.remove(3);
        assert!(reg.is_empty());
    }

    #[test]
    fn apply_burstal_noop_when_registry_empty() {
        let mut reg = RateModulatedLeakRegistry::default();
        let mut ledger = FireLedger::new(8);
        ledger.track_area(1, 4).unwrap();
        archive_burst_silent(&mut ledger, 1);
        let mut leaks = vec![0.99_f32; 16];
        reg.apply_burstal(1, &ledger, &mut leaks);
        assert!((leaks[0] - 0.99).abs() < 1e-6);
    }

    #[test]
    fn apply_burstal_firing_above_target_increases_leak() {
        let neuron_idx: usize = 7;
        let cortical = 10u32;
        let mut reg = RateModulatedLeakRegistry::default();
        reg.sync_cortical(
            cortical,
            &json!({
                "enabled": true,
                "target_firing_per_burst": 0.0,
                "rate_ema_tau_bursts": 1.0,
                "gain": 1.0,
                "leak_min": 0.0,
                "leak_max": 1.0,
            }),
            0.1,
            vec![neuron_idx],
        );

        let mut ledger = FireLedger::new(8);
        ledger.track_area(cortical, 8).unwrap();
        archive_burst_fires(&mut ledger, 1, cortical, &[neuron_idx as u32]);

        let mut leaks = vec![0.0_f32; 32];
        leaks[neuron_idx] = 0.1;
        reg.apply_burstal(1, &ledger, &mut leaks);

        let tau_r = 1.0_f32;
        let alpha_r = 1.0 - (-1.0_f32 / tau_r).exp();
        let expected_r = alpha_r;
        let expected_g = (0.1_f32 + 1.0 * (expected_r - 0.0)).clamp(0.0, 1.0);
        assert!(
            (leaks[neuron_idx] - expected_g).abs() < 1e-5,
            "leak={} expected {}",
            leaks[neuron_idx],
            expected_g
        );
    }

    #[test]
    fn apply_burstal_silence_below_target_pushes_leak_toward_leak_min() {
        let neuron_idx: usize = 4;
        let cortical = 11u32;
        let mut reg = RateModulatedLeakRegistry::default();
        reg.sync_cortical(
            cortical,
            &json!({
                "enabled": true,
                "target_firing_per_burst": 0.9,
                "rate_ema_tau_bursts": 50.0,
                "gain": 0.5,
                "leak_min": 0.05,
                "leak_max": 0.9,
            }),
            0.7,
            vec![neuron_idx],
        );

        let mut ledger = FireLedger::new(16);
        ledger.track_area(cortical, 32).unwrap();
        for t in 1..=40u64 {
            archive_burst_silent(&mut ledger, t);
        }

        let mut leaks = vec![0.0_f32; 24];
        leaks[neuron_idx] = 0.7;
        for t in 1..=40u64 {
            reg.apply_burstal(t, &ledger, &mut leaks);
        }
        assert!(
            leaks[neuron_idx] <= 0.7 + 1e-4,
            "silence should not increase leak: {}",
            leaks[neuron_idx]
        );
        assert!(
            (leaks[neuron_idx] - 0.05).abs() < 0.06,
            "expected near leak_min 0.05, got {}",
            leaks[neuron_idx]
        );
    }

    /// Cadence aliasing: a neuron that fires on bursts 1,2,4,5 (never on update bursts 3,6)
    /// has true rate ~0.67 > target 0.1 (tau 3 keeps the EMA from decaying to ~0 by each silent update burst), so a correct homeostat raises leak.
    #[test]
    fn apply_burstal_cadence_aliasing_does_not_hide_firing() {
        let neuron_idx: usize = 2;
        let cortical = 13u32;
        let mut reg = RateModulatedLeakRegistry::default();
        reg.sync_cortical(
            cortical,
            &json!({
                "enabled": true,
                "target_firing_per_burst": 0.1,
                "rate_ema_tau_bursts": 3.0,
                "gain": 0.05,
                "leak_min": 0.0,
                "leak_max": 1.0,
                "update_every_n_bursts": 3,
            }),
            0.2,
            vec![neuron_idx],
        );
        let mut ledger = FireLedger::new(16);
        ledger.track_area(cortical, 16).unwrap();
        let mut leaks = vec![0.0_f32; 8];
        leaks[neuron_idx] = 0.2;
        for t in 1..=6u64 {
            if t % 3 == 0 {
                archive_burst_silent(&mut ledger, t);
            } else {
                archive_burst_fires(&mut ledger, t, cortical, &[neuron_idx as u32]);
            }
            reg.apply_burstal(t, &ledger, &mut leaks);
        }
        println!("aliasing leak after 6 bursts: {}", leaks[neuron_idx]);
        assert!(
            leaks[neuron_idx] > 0.2,
            "firing rate 0.67 > target 0.1 should raise leak above 0.2; got {}",
            leaks[neuron_idx]
        );
    }

    #[test]
    fn apply_burstal_update_every_n_bursts_cadence() {
        let neuron_idx: usize = 2;
        let cortical = 12u32;
        let mut reg = RateModulatedLeakRegistry::default();
        reg.sync_cortical(
            cortical,
            &json!({
                "enabled": true,
                "target_firing_per_burst": 0.0,
                "rate_ema_tau_bursts": 1.0,
                "gain": 0.05,
                "leak_min": 0.0,
                "leak_max": 1.0,
                "update_every_n_bursts": 3,
            }),
            0.2,
            vec![neuron_idx],
        );

        let mut ledger = FireLedger::new(16);
        ledger.track_area(cortical, 16).unwrap();

        let mut leaks = vec![0.0_f32; 8];
        leaks[neuron_idx] = 0.2;

        for t in 1..=6u64 {
            archive_burst_fires(&mut ledger, t, cortical, &[neuron_idx as u32]);
            reg.apply_burstal(t, &ledger, &mut leaks);
        }

        assert!(
            (leaks[neuron_idx] - 0.2).abs() > 1e-4,
            "leak should move after bursts with cadence-3 updates; got {}",
            leaks[neuron_idx]
        );
        // The EMA is sampled every burst; the leak step applies only on bursts 3 and 6 (t % 3 == 0).
        // Assert a non-trivial rise vs 0.2.
        assert!(leaks[neuron_idx] > 0.2, "{}", leaks[neuron_idx]);
    }

    #[test]
    fn apply_burstal_update_every_n_bursts_zero_treated_as_one() {
        let neuron_idx: usize = 1;
        let cortical = 13u32;
        let mut reg = RateModulatedLeakRegistry::default();
        reg.sync_cortical(
            cortical,
            &json!({
                "enabled": true,
                "target_firing_per_burst": 0.0,
                "rate_ema_tau_bursts": 1.0,
                "gain": 0.1,
                "leak_min": 0.0,
                "leak_max": 1.0,
                "update_every_n_bursts": 0,
            }),
            0.15,
            vec![neuron_idx],
        );

        let mut ledger = FireLedger::new(8);
        ledger.track_area(cortical, 8).unwrap();
        archive_burst_fires(&mut ledger, 1, cortical, &[neuron_idx as u32]);

        let mut leaks = vec![0.0_f32; 8];
        leaks[neuron_idx] = 0.15;
        reg.apply_burstal(1, &ledger, &mut leaks);
        assert!(
            leaks[neuron_idx] > 0.15,
            "zero n should mean update every burst"
        );
    }

    #[test]
    fn apply_burstal_two_neurons_independent() {
        let cortical = 14u32;
        let a: usize = 20;
        let b: usize = 21;
        let mut reg = RateModulatedLeakRegistry::default();
        reg.sync_cortical(
            cortical,
            &json!({
                "enabled": true,
                "target_firing_per_burst": 0.0,
                "rate_ema_tau_bursts": 1.0,
                "gain": 0.5,
                "leak_min": 0.0,
                "leak_max": 1.0,
            }),
            0.1,
            vec![a, b],
        );

        let mut ledger = FireLedger::new(16);
        ledger.track_area(cortical, 16).unwrap();
        let mut fq = FireQueue::new();
        fq.add_neuron(FiringNeuron {
            neuron_id: NeuronId(a as u32),
            membrane_potential: 1.0,
            cortical_idx: cortical,
            x: 0,
            y: 0,
            z: 0,
            fire_kind: FIRE_KIND_STDP_ELIGIBLE,
        });
        ledger.archive_burst(1, &fq).unwrap();

        let mut leaks = vec![0.0_f32; 64];
        leaks[a] = 0.1;
        leaks[b] = 0.1;
        reg.apply_burstal(1, &ledger, &mut leaks);

        let alpha = 1.0 - (-1.0_f32).exp();
        let r_a = alpha;
        let r_b = 0.0;
        let g_a = (0.1_f32 + 0.5 * (r_a - 0.0)).clamp(0.0_f32, 1.0_f32);
        let g_b = (0.1_f32 + 0.5 * (r_b - 0.0)).clamp(0.0_f32, 1.0_f32);
        assert!((leaks[a] - g_a).abs() < 1e-4);
        assert!((leaks[b] - g_b).abs() < 1e-4);
        assert!(leaks[a] > leaks[b]);
    }

    #[test]
    fn apply_burstal_index_out_of_storage_skips_without_panic() {
        let mut reg = RateModulatedLeakRegistry::default();
        reg.sync_cortical(
            15,
            &json!({
                "enabled": true,
                "target_firing_per_burst": 0.0,
                "rate_ema_tau_bursts": 1.0,
                "gain": 1.0,
            }),
            0.2,
            vec![100usize],
        );
        let mut ledger = FireLedger::new(8);
        ledger.track_area(15, 8).unwrap();
        archive_burst_fires(&mut ledger, 1, 15, &[100]);
        let mut leaks = vec![0.33_f32; 8];
        reg.apply_burstal(1, &ledger, &mut leaks);
        assert!((leaks[0] - 0.33).abs() < 1e-5);
    }

    #[test]
    fn apply_burstal_untracked_area_skips_without_panic() {
        let mut reg = RateModulatedLeakRegistry::default();
        reg.sync_cortical(
            99,
            &json!({
                "enabled": true,
                "target_firing_per_burst": 0.0,
                "rate_ema_tau_bursts": 1.0,
                "gain": 1.0,
            }),
            0.5,
            vec![3usize],
        );
        let mut ledger = FireLedger::new(8);
        ledger.track_area(1, 8).unwrap();
        archive_burst_fires(&mut ledger, 1, 1, &[3]);
        let mut leaks = vec![0.0_f32; 8];
        leaks[3] = 0.5;
        reg.apply_burstal(1, &ledger, &mut leaks);
        assert!((leaks[3] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn apply_burstal_g_max_less_than_g_min_skips_area() {
        let neuron_idx: usize = 6;
        let cortical = 16u32;
        let mut reg = RateModulatedLeakRegistry::default();
        reg.sync_cortical(
            cortical,
            &json!({
                "enabled": true,
                "target_firing_per_burst": 0.0,
                "rate_ema_tau_bursts": 1.0,
                "gain": 1.0,
                "leak_min": 0.8,
                "leak_max": 0.1,
            }),
            0.3,
            vec![neuron_idx],
        );

        let mut ledger = FireLedger::new(8);
        ledger.track_area(cortical, 8).unwrap();
        archive_burst_fires(&mut ledger, 1, cortical, &[neuron_idx as u32]);

        let mut leaks = vec![0.0_f32; 16];
        leaks[neuron_idx] = 0.3;
        reg.apply_burstal(1, &ledger, &mut leaks);
        assert!((leaks[neuron_idx] - 0.3).abs() < 1e-6);
    }

    #[test]
    fn apply_burstal_clamps_to_leak_max() {
        let neuron_idx: usize = 8;
        let cortical = 17u32;
        let mut reg = RateModulatedLeakRegistry::default();
        reg.sync_cortical(
            cortical,
            &json!({
                "enabled": true,
                "target_firing_per_burst": 0.0,
                "rate_ema_tau_bursts": 1.0,
                "gain": 10.0,
                "leak_min": 0.0,
                "leak_max": 0.25,
            }),
            0.2,
            vec![neuron_idx],
        );

        let mut ledger = FireLedger::new(8);
        ledger.track_area(cortical, 8).unwrap();
        archive_burst_fires(&mut ledger, 1, cortical, &[neuron_idx as u32]);

        let mut leaks = vec![0.0_f32; 16];
        leaks[neuron_idx] = 0.2;
        reg.apply_burstal(1, &ledger, &mut leaks);
        assert!((leaks[neuron_idx] - 0.25).abs() < 1e-4);
    }

    #[test]
    fn apply_burstal_seeds_from_base_leak_on_sync() {
        let neuron_idx: usize = 9;
        let cortical = 18u32;
        let mut reg = RateModulatedLeakRegistry::default();
        reg.sync_cortical(
            cortical,
            &json!({
                "enabled": true,
                "target_firing_per_burst": 0.5,
                "rate_ema_tau_bursts": 1.0,
                "gain": 0.0,
                "leak_min": 0.0,
                "leak_max": 1.0,
            }),
            0.42,
            vec![neuron_idx],
        );

        let mut ledger = FireLedger::new(8);
        ledger.track_area(cortical, 8).unwrap();
        archive_burst_silent(&mut ledger, 1);

        let mut leaks = vec![0.0_f32; 16];
        leaks[neuron_idx] = 0.99;
        reg.apply_burstal(1, &ledger, &mut leaks);
        // gain=0 -> g stays at seeded 0.42 regardless of EMA
        assert!((leaks[neuron_idx] - 0.42).abs() < 1e-5);
    }

    #[test]
    fn apply_burstal_base_leak_above_one_clamps_seed() {
        let neuron_idx: usize = 5;
        let cortical = 19u32;
        let mut reg = RateModulatedLeakRegistry::default();
        reg.sync_cortical(
            cortical,
            &json!({
                "enabled": true,
                "target_firing_per_burst": 0.5,
                "rate_ema_tau_bursts": 1.0,
                "gain": 0.0,
                "leak_min": 0.0,
                "leak_max": 1.0,
            }),
            1.7,
            vec![neuron_idx],
        );

        let mut ledger = FireLedger::new(8);
        ledger.track_area(cortical, 8).unwrap();
        archive_burst_silent(&mut ledger, 1);

        let mut leaks = vec![0.0_f32; 16];
        reg.apply_burstal(1, &ledger, &mut leaks);
        assert!((leaks[neuron_idx] - 1.0).abs() < 1e-5);
    }

    fn enabled_with(field: &str, v: Value) -> Value {
        let mut o = json!({ "enabled": true });
        o[field] = v;
        o
    }

    #[test]
    fn validate_disabled_is_ok_none() {
        assert!(matches!(
            RateModulatedLeakConfig::validate(&json!({ "enabled": false, "gain": -5.0 })),
            Ok(None)
        ));
        assert!(matches!(
            RateModulatedLeakConfig::validate(&json!({})),
            Ok(None)
        ));
    }

    #[test]
    fn validate_enabled_defaults_ok() {
        let c = RateModulatedLeakConfig::validate(&json!({ "enabled": true })).unwrap();
        assert!(c.is_some());
    }

    #[test]
    fn validate_rejects_each_bad_field() {
        let cases = [
            ("rate_ema_tau_bursts", json!(0.0), "rate_ema_tau_bursts"),
            ("rate_ema_tau_bursts", json!(-1.0), "rate_ema_tau_bursts"),
            ("gain", json!(-0.1), "gain"),
            (
                "target_firing_per_burst",
                json!(1.5),
                "target_firing_per_burst",
            ),
            (
                "target_firing_per_burst",
                json!(-0.1),
                "target_firing_per_burst",
            ),
            ("leak_min", json!(-0.1), "leak_min"),
            ("leak_min", json!(1.2), "leak_min"),
            ("leak_max", json!(1.2), "leak_max"),
            ("leak_max", json!(-0.2), "leak_max"),
            ("gain", json!("high"), "invalid field types"),
        ];
        for (field, val, needle) in cases {
            let err = RateModulatedLeakConfig::validate(&enabled_with(field, val.clone()))
                .expect_err(&format!("{field}={val} should be rejected"));
            assert!(err.contains(needle), "{field}={val}: {err}");
        }
    }

    #[test]
    fn validate_rejects_min_above_max_and_non_object() {
        let v = json!({ "enabled": true, "leak_min": 0.6, "leak_max": 0.3 });
        let err = RateModulatedLeakConfig::validate(&v).unwrap_err();
        assert!(
            err.contains("leak_min") && err.contains("leak_max"),
            "{err}"
        );
        assert!(RateModulatedLeakConfig::validate(&json!("on")).is_err());
        assert!(RateModulatedLeakConfig::validate(&json!(true)).is_err());
        assert!(RateModulatedLeakConfig::validate(&json!({ "enabled": "yes" })).is_err());
    }

    #[test]
    fn parse_from_property_invalid_is_none() {
        let v = json!({ "enabled": true, "gain": -1.0 });
        assert!(RateModulatedLeakConfig::parse_from_cortical_property(&v).is_none());
    }

    #[test]
    fn reseed_leak_sets_all_g_leak_and_keeps_r_ema() {
        let mut reg = RateModulatedLeakRegistry::default();
        reg.sync_cortical(7, &json!({ "enabled": true }), 0.1, vec![0, 1]);
        reg.areas.get_mut(&7).unwrap().r_ema = vec![0.4, 0.6];
        reg.reseed_leak(7, 1.7);
        let st = &reg.areas[&7];
        assert_eq!(st.g_leak, vec![1.0, 1.0]);
        assert_eq!(st.r_ema, vec![0.4, 0.6]);
        reg.reseed_leak(7, 0.25);
        assert_eq!(reg.areas[&7].g_leak, vec![0.25, 0.25]);
        reg.reseed_leak(99, 0.5); // unknown area: no-op
        reg.clear();
        assert!(reg.is_empty());
    }

    #[test]
    fn rate_ema_by_neuron_maps_registered_area_only() {
        let mut reg = RateModulatedLeakRegistry::default();
        assert!(reg.rate_ema_by_neuron(7).is_none());
        reg.sync_cortical(
            7,
            &json!({ "enabled": true, "target_firing_per_burst": 0.2 }),
            0.3,
            vec![4, 5],
        );
        let m = reg.rate_ema_by_neuron(7).expect("registered area");
        assert_eq!(m.len(), 2);
        assert_eq!(m.get(&4), Some(&0.0));
        reg.remove(7);
        assert!(reg.rate_ema_by_neuron(7).is_none());
    }

    #[test]
    fn per_neuron_defaults_and_area_default_mode() {
        let c = RateModulatedLeakConfig::validate(&json!({ "enabled": true }))
            .unwrap()
            .unwrap();
        assert_eq!(c.target_mode, TargetMode::Area);
        assert_eq!(c.arm_bursts, 500);
        assert_eq!(c.arm_tau_bursts, None);
        assert!((c.effective_arm_tau() - 125.0).abs() < 1e-4);
        assert!((c.min_target_firing_per_burst - 0.001).abs() < 1e-9);
        assert_eq!(c.arm_epoch, 0);
        let p = RateModulatedLeakConfig::validate(
            &json!({ "enabled": true, "target_mode": "per_neuron", "arm_epoch": 3 }),
        )
        .unwrap()
        .unwrap();
        assert_eq!(p.target_mode, TargetMode::PerNeuron);
        assert_eq!(p.arm_epoch, 3);
    }

    #[test]
    fn validate_rejects_bad_per_neuron_fields() {
        let cases = [
            ("target_mode", json!("mean"), "target_mode"),
            ("target_mode", json!(3), "target_mode"),
            ("arm_bursts", json!(0), "arm_bursts"),
            ("arm_tau_bursts", json!(0.0), "arm_tau_bursts"),
            ("arm_tau_bursts", json!(-5.0), "arm_tau_bursts"),
            (
                "min_target_firing_per_burst",
                json!(1.5),
                "min_target_firing_per_burst",
            ),
            ("arm_epoch", json!(-1), "invalid field types"),
        ];
        for (field, val, needle) in cases {
            let err = RateModulatedLeakConfig::validate(&enabled_with(field, val.clone()))
                .expect_err(&format!("{field}={val} should be rejected"));
            assert!(err.contains(needle), "{field}={val}: {err}");
        }
    }

    #[test]
    fn config_serde_round_trip_keeps_per_neuron_fields() {
        let v = json!({
            "enabled": true, "target_mode": "per_neuron", "arm_bursts": 120,
            "arm_tau_bursts": 40.0, "min_target_firing_per_burst": 0.01, "arm_epoch": 2
        });
        let c = RateModulatedLeakConfig::validate(&v).unwrap().unwrap();
        let back = serde_json::to_value(&c).unwrap();
        let c2 = RateModulatedLeakConfig::validate(&back).unwrap().unwrap();
        assert_eq!(c2.target_mode, TargetMode::PerNeuron);
        assert_eq!(c2.arm_bursts, 120);
        assert_eq!(c2.arm_tau_bursts, Some(40.0));
        assert_eq!(c2.arm_epoch, 2);
        assert_eq!(back["target_mode"], "per_neuron");
        assert_eq!(c2.silent_neurons, SilentNeurons::OneSided, "default");
        assert_eq!(back["silent_neurons"], "one_sided");
        let v = json!({ "enabled": true, "target_mode": "per_neuron",
                        "silent_neurons": "unregulated" });
        let c = RateModulatedLeakConfig::validate(&v).unwrap().unwrap();
        let back = serde_json::to_value(&c).unwrap();
        assert_eq!(back["silent_neurons"], "unregulated");
        let c2 = RateModulatedLeakConfig::validate(&back).unwrap().unwrap();
        assert_eq!(c2.silent_neurons, SilentNeurons::Unregulated);
        let bad = json!({ "enabled": true, "silent_neurons": "both" });
        let err = RateModulatedLeakConfig::validate(&bad).unwrap_err();
        assert!(err.contains("silent_neurons"), "{err}");
    }

    /// Neuron 0 fires every 4th burst (two-sided), neuron 1 is silent while arming (one-sided).
    /// Afterwards neuron 1 is driven, then released.
    #[test]
    fn per_neuron_silent_armed_is_one_sided() {
        let cortical = 33u32;
        let mut reg = RateModulatedLeakRegistry::default();
        reg.sync_cortical(
            cortical,
            &json!({
                "enabled": true, "target_mode": "per_neuron", "arm_bursts": 80,
                "arm_tau_bursts": 20.0, "min_target_firing_per_burst": 0.01,
                "rate_ema_tau_bursts": 5.0, "gain": 0.1, "leak_min": 0.0, "leak_max": 0.6,
            }),
            0.2,
            vec![0, 1],
        );
        let mut ledger = FireLedger::new(16);
        ledger.track_area(cortical, 16).unwrap();
        let mut leaks = vec![0.2_f32; 4];
        for t in 1..=80u64 {
            if t % 4 == 0 {
                archive_burst_fires(&mut ledger, t, cortical, &[0]);
            } else {
                archive_burst_silent(&mut ledger, t);
            }
            reg.apply_burstal(t, &ledger, &mut leaks);
        }
        let s = reg.neuron_state_by_neuron(cortical).unwrap();
        assert!(s[&0].regulated && !s[&0].one_sided, "{:?}", s[&0]);
        assert!(s[&1].regulated && s[&1].one_sided, "{:?}", s[&1]);
        assert_eq!(s[&1].rate_target, 0.0);
        // Silence keeps the one-sided neuron exactly at base (never below).
        for t in 81..=100u64 {
            archive_burst_silent(&mut ledger, t);
            reg.apply_burstal(t, &ledger, &mut leaks);
            assert!(leaks[1] >= 0.2 - 1e-7, "below base at {t}: {}", leaks[1]);
        }
        assert!((leaks[1] - 0.2).abs() < 1e-6);
        // Added input: neuron 1 fires every other burst; its leak rises above base.
        let mut rate_early = 0.0;
        for t in 101..=200u64 {
            if t % 2 == 0 {
                archive_burst_fires(&mut ledger, t, cortical, &[1]);
            } else {
                archive_burst_silent(&mut ledger, t);
            }
            reg.apply_burstal(t, &ledger, &mut leaks);
            if t == 110 {
                rate_early = reg.neuron_state_by_neuron(cortical).unwrap()[&1].rate_ema;
            }
        }
        assert!(leaks[1] > 0.2 + 0.05, "leak raised: {}", leaks[1]);
        assert!(leaks[1] <= 0.6 + 1e-7);
        assert!(rate_early > 0.0);
        let raised = leaks[1];
        // Input stops: leak relaxes back toward base, never below.
        let mut prev = raised;
        for t in 201..=500u64 {
            archive_burst_silent(&mut ledger, t);
            reg.apply_burstal(t, &ledger, &mut leaks);
            assert!(leaks[1] >= 0.2 - 1e-7, "below base at {t}: {}", leaks[1]);
            assert!(leaks[1] <= prev + 1e-7 || t < 230, "not monotone at {t}");
            prev = leaks[1];
        }
        assert!(
            (leaks[1] - 0.2).abs() < 1e-3,
            "relaxed to base: {}",
            leaks[1]
        );
        // Two-sided neuron 0 was driven by the same rule as before (still regulated two-sided).
        let s = reg.neuron_state_by_neuron(cortical).unwrap();
        assert!(!s[&0].one_sided);
    }

    /// One-sided regulation reduces the rate of a driven silent-armed neuron versus unregulated.
    #[test]
    fn per_neuron_one_sided_reduces_rate_vs_unregulated() {
        // Deterministic stand-in for a LIF neuron: fires when drive * (1 - leak) accumulates >= 1.
        fn run(silent: &str) -> (f32, f32) {
            let cortical = 34u32;
            let mut reg = RateModulatedLeakRegistry::default();
            reg.sync_cortical(
                cortical,
                &json!({
                    "enabled": true, "target_mode": "per_neuron", "arm_bursts": 20,
                    "arm_tau_bursts": 5.0, "rate_ema_tau_bursts": 10.0, "gain": 0.2,
                    "leak_min": 0.0, "leak_max": 0.9, "silent_neurons": silent,
                }),
                0.1,
                vec![0],
            );
            let mut ledger = FireLedger::new(16);
            ledger.track_area(cortical, 16).unwrap();
            let mut leaks = vec![0.1_f32];
            let mut v = 0.0_f32;
            let mut fires_late = 0;
            for t in 1..=600u64 {
                let drive = if t > 20 { 0.5 } else { 0.0 };
                v = v * (1.0 - leaks[0]) + drive;
                if v >= 1.0 {
                    v = 0.0;
                    archive_burst_fires(&mut ledger, t, cortical, &[0]);
                    if t > 400 {
                        fires_late += 1;
                    }
                } else {
                    archive_burst_silent(&mut ledger, t);
                }
                reg.apply_burstal(t, &ledger, &mut leaks);
            }
            (fires_late as f32 / 200.0, leaks[0])
        }
        let (r_one, g_one) = run("one_sided");
        let (r_off, g_off) = run("unregulated");
        assert!(g_one > 0.1 + 0.05, "leak raised {g_one}");
        assert_eq!(g_off, 0.1);
        assert!(r_one < r_off, "rate {r_one} vs unregulated {r_off}");
    }

    #[test]
    fn per_neuron_unregulated_flag_keeps_legacy_and_resync_reclassifies() {
        let cortical = 35u32;
        let cfg = |silent: &str| {
            json!({ "enabled": true, "target_mode": "per_neuron", "arm_bursts": 5,
                    "silent_neurons": silent })
        };
        let mut reg = RateModulatedLeakRegistry::default();
        reg.sync_cortical(cortical, &cfg("unregulated"), 0.1, vec![0]);
        let mut ledger = FireLedger::new(16);
        ledger.track_area(cortical, 16).unwrap();
        let mut leaks = vec![0.1_f32; 2];
        for t in 1..=5u64 {
            archive_burst_silent(&mut ledger, t);
            reg.apply_burstal(t, &ledger, &mut leaks);
        }
        let s = reg.neuron_state_by_neuron(cortical).unwrap()[&0];
        assert!(!s.regulated && !s.one_sided);
        reg.sync_cortical(cortical, &cfg("one_sided"), 0.1, vec![0]);
        let s = reg.neuron_state_by_neuron(cortical).unwrap()[&0];
        assert!(s.regulated && s.one_sided);
    }

    /// Neuron 0 fires every 4th burst, neuron 1 never. Arming freezes 0 at ~its rate, leaves 1 out,
    /// changes no leak while arming, and records leak changes only after the freeze.
    #[test]
    fn per_neuron_arming_freezes_own_rate_and_skips_silent() {
        let cortical = 30u32;
        let mut reg = RateModulatedLeakRegistry::default();
        reg.sync_cortical(
            cortical,
            &json!({
                "enabled": true, "target_mode": "per_neuron", "arm_bursts": 80,
                "arm_tau_bursts": 20.0, "min_target_firing_per_burst": 0.01,
                "silent_neurons": "unregulated",
                "rate_ema_tau_bursts": 5.0, "gain": 0.1, "leak_min": 0.0, "leak_max": 1.0,
            }),
            0.2,
            vec![0, 1],
        );
        let mut ledger = FireLedger::new(16);
        ledger.track_area(cortical, 16).unwrap();
        let mut leaks = vec![0.2_f32; 4];
        let mut changes = 0;
        for t in 1..=80u64 {
            if t % 4 == 0 {
                archive_burst_fires(&mut ledger, t, cortical, &[0]);
            } else {
                archive_burst_silent(&mut ledger, t);
            }
            reg.apply_burstal(t, &ledger, &mut leaks);
            reg.drain_leak_changes(|_, _| changes += 1);
            if t < 80 {
                let s = reg.neuron_state_by_neuron(cortical).unwrap();
                assert!(!s[&0].regulated, "arming at burst {t}");
            }
        }
        assert_eq!(changes, 0, "no leak adjustment while arming");
        assert_eq!(leaks[0], 0.2);
        let s = reg.neuron_state_by_neuron(cortical).unwrap();
        assert!((s[&0].rate_target - 0.25).abs() < 0.04, "{:?}", s[&0]);
        assert!(s[&0].regulated);
        assert_eq!(s[&1].rate_target, 0.0);
        assert!(!s[&1].regulated);
        // After the freeze a burst of silence (rate below target) lowers neuron 0 only.
        for t in 81..=90u64 {
            archive_burst_silent(&mut ledger, t);
            reg.apply_burstal(t, &ledger, &mut leaks);
        }
        let mut seen = Vec::new();
        reg.drain_leak_changes(|i, old| seen.push((i, old)));
        assert!(!seen.is_empty() && seen.iter().all(|(i, _)| *i == 0));
        assert!(leaks[0] < 0.2, "{}", leaks[0]);
        assert_eq!(leaks[1], 0.2, "inactive neuron stays at base leak");
    }

    #[test]
    fn per_neuron_resync_same_epoch_keeps_state_new_epoch_rearms() {
        let cortical = 31u32;
        let cfg = |epoch: u32| {
            json!({ "enabled": true, "target_mode": "per_neuron", "arm_bursts": 5,
                    "arm_epoch": epoch })
        };
        let mut reg = RateModulatedLeakRegistry::default();
        reg.sync_cortical(cortical, &cfg(0), 0.1, vec![0]);
        let mut ledger = FireLedger::new(16);
        ledger.track_area(cortical, 16).unwrap();
        let mut leaks = vec![0.1_f32; 2];
        for t in 1..=5u64 {
            archive_burst_fires(&mut ledger, t, cortical, &[0]);
            reg.apply_burstal(t, &ledger, &mut leaks);
        }
        assert!(reg.neuron_state_by_neuron(cortical).unwrap()[&0].regulated);
        reg.sync_cortical(cortical, &cfg(0), 0.1, vec![0]);
        assert!(reg.neuron_state_by_neuron(cortical).unwrap()[&0].regulated);
        reg.sync_cortical(cortical, &cfg(1), 0.1, vec![0]);
        assert!(!reg.neuron_state_by_neuron(cortical).unwrap()[&0].regulated);
    }

    #[test]
    fn area_mode_state_reports_area_target() {
        let mut reg = RateModulatedLeakRegistry::default();
        reg.sync_cortical(
            32,
            &json!({ "enabled": true, "target_firing_per_burst": 0.3 }),
            0.1,
            vec![2, 3],
        );
        let s = reg.neuron_state_by_neuron(32).unwrap();
        assert_eq!(s[&2].rate_target, 0.3);
        assert!(s[&3].regulated);
    }

    // ---- counter rule ----

    fn counter_cfg(extra: Value) -> Value {
        let mut o = json!({
            "enabled": true, "update_rule": "counter", "leak_min": 0.0, "leak_max": 0.6,
            "leak_levels": 7, "counter_timeout_bursts": 3, "rate_ema_tau_bursts": 5.0,
        });
        for (k, v) in extra.as_object().unwrap() {
            o[k] = v.clone();
        }
        o
    }

    /// One burst: archive fires (or silence), run the pass, return the neuron's leak.
    fn counter_burst(
        reg: &mut RateModulatedLeakRegistry,
        ledger: &mut FireLedger,
        cortical: u32,
        t: u64,
        fire: &[u32],
        leaks: &mut [f32],
    ) {
        if fire.is_empty() {
            archive_burst_silent(ledger, t);
        } else {
            archive_burst_fires(ledger, t, cortical, fire);
        }
        reg.apply_burstal(t, ledger, leaks);
    }

    fn counter_setup(
        cfg: Value,
        base: f32,
        n: usize,
    ) -> (RateModulatedLeakRegistry, FireLedger, Vec<f32>) {
        let mut reg = RateModulatedLeakRegistry::default();
        reg.sync_cortical(40, &cfg, base, (0..n).collect());
        let mut ledger = FireLedger::new(16);
        ledger.track_area(40, 16).unwrap();
        (reg, ledger, vec![base; 8])
    }

    #[test]
    fn counter_grid_mapping_and_init_at_nearest_level() {
        assert!((grid_leak(0.0, 0.6, 7, 0) - 0.0).abs() < 1e-7);
        assert!((grid_leak(0.0, 0.6, 7, 3) - 0.3).abs() < 1e-6);
        assert!((grid_leak(0.0, 0.6, 7, 6) - 0.6).abs() < 1e-6);
        assert_eq!(nearest_level(0.0, 0.6, 7, 0.31), 3);
        assert_eq!(nearest_level(0.0, 0.6, 7, 9.0), 6);
        assert_eq!(nearest_level(0.0, 0.6, 7, -1.0), 0);
        // Base 0.24 sits nearest level 2 (0.2): the first pass writes the grid value.
        let (mut reg, mut ledger, mut leaks) = counter_setup(counter_cfg(json!({})), 0.24, 1);
        counter_burst(&mut reg, &mut ledger, 40, 1, &[], &mut leaks);
        assert!((leaks[0] - 0.2).abs() < 1e-6, "{}", leaks[0]);
    }

    #[test]
    fn counter_spike_steps_up_and_clamps_at_top() {
        let (mut reg, mut ledger, mut leaks) = counter_setup(counter_cfg(json!({})), 0.3, 1);
        // Level 3 (0.3). Each spike is one up-step, even though update_every_n_bursts = 4.
        let mut reg2 = RateModulatedLeakRegistry::default();
        reg2.sync_cortical(
            40,
            &counter_cfg(json!({"update_every_n_bursts": 4})),
            0.3,
            vec![0],
        );
        let mut ledger2 = FireLedger::new(16);
        ledger2.track_area(40, 16).unwrap();
        let mut leaks2 = vec![0.3_f32; 8];
        for (i, expect) in [0.4_f32, 0.5, 0.6, 0.6, 0.6].iter().enumerate() {
            counter_burst(&mut reg, &mut ledger, 40, i as u64 + 1, &[0], &mut leaks);
            counter_burst(&mut reg2, &mut ledger2, 40, i as u64 + 1, &[0], &mut leaks2);
            assert!(
                (leaks[0] - expect).abs() < 1e-6,
                "burst {}: {}",
                i + 1,
                leaks[0]
            );
            assert_eq!(leaks[0], leaks2[0], "cadence must be ignored");
        }
    }

    #[test]
    fn counter_timeout_steps_down_once_per_window_and_spike_resets_counter() {
        let (mut reg, mut ledger, mut leaks) = counter_setup(counter_cfg(json!({})), 0.3, 1);
        let mut t = 0u64;
        let mut step = |reg: &mut RateModulatedLeakRegistry, fire: &[u32], leaks: &mut Vec<f32>| {
            t += 1;
            counter_burst(reg, &mut ledger, 40, t, fire, leaks);
            leaks[0]
        };
        // timeout 3: two silent bursts do nothing, the third steps down one level (0.3 -> 0.2).
        assert!((step(&mut reg, &[], &mut leaks) - 0.3).abs() < 1e-6);
        assert!((step(&mut reg, &[], &mut leaks) - 0.3).abs() < 1e-6);
        assert!((step(&mut reg, &[], &mut leaks) - 0.2).abs() < 1e-6);
        // Counter restarted: another full window is needed for the next step.
        assert!((step(&mut reg, &[], &mut leaks) - 0.2).abs() < 1e-6);
        assert!((step(&mut reg, &[], &mut leaks) - 0.2).abs() < 1e-6);
        // A spike resets the counter and steps up (0.2 -> 0.3).
        assert!((step(&mut reg, &[0], &mut leaks) - 0.3).abs() < 1e-6);
        assert!((step(&mut reg, &[], &mut leaks) - 0.3).abs() < 1e-6);
        assert!((step(&mut reg, &[], &mut leaks) - 0.3).abs() < 1e-6);
        assert!((step(&mut reg, &[], &mut leaks) - 0.2).abs() < 1e-6);
    }

    #[test]
    fn counter_area_mode_floors_at_level_zero_and_pushes_leak_changes() {
        let (mut reg, mut ledger, mut leaks) =
            counter_setup(counter_cfg(json!({"counter_timeout_bursts": 1})), 0.3, 1);
        let mut seen = Vec::new();
        for t in 1..=6u64 {
            counter_burst(&mut reg, &mut ledger, 40, t, &[], &mut leaks);
            reg.drain_leak_changes(|idx, old| seen.push((idx, old)));
        }
        assert_eq!(leaks[0], 0.0, "area mode has no base floor");
        // Area mode (not per_neuron) still reports every slot change for the lazy leak decay.
        assert_eq!(seen.len(), 3, "{seen:?}");
        assert!((seen[0].1 - 0.3).abs() < 1e-6);
    }

    #[test]
    fn counter_one_sided_floors_at_base_active_floors_at_zero() {
        let cfg = counter_cfg(json!({
            "target_mode": "per_neuron", "arm_bursts": 40, "arm_tau_bursts": 10.0,
            "min_target_firing_per_burst": 0.05, "counter_timeout_bursts": 1,
        }));
        let (mut reg, mut ledger, mut leaks) = counter_setup(cfg.clone(), 0.3, 2);
        for t in 1..=40u64 {
            // Neuron 0 fires every other burst (active), neuron 1 never (silent-armed).
            let fire: &[u32] = if t % 2 == 0 { &[0] } else { &[] };
            counter_burst(&mut reg, &mut ledger, 40, t, fire, &mut leaks);
        }
        let s = reg.neuron_state_by_neuron(40).unwrap();
        assert!(!s[&0].one_sided && s[&1].one_sided);
        for t in 41..=60u64 {
            counter_burst(&mut reg, &mut ledger, 40, t, &[], &mut leaks);
        }
        assert!(
            (leaks[1] - 0.3).abs() < 1e-6,
            "one-sided floor = base: {}",
            leaks[1]
        );
        assert_eq!(leaks[0], 0.0, "active floor = 0");
        // Same area, silent_neurons "unregulated": the silent neuron is left alone.
        let mut cfg2 = cfg;
        cfg2["silent_neurons"] = json!("unregulated");
        let (mut reg, mut ledger, mut leaks) = counter_setup(cfg2, 0.3, 2);
        for t in 1..=60u64 {
            let fire: &[u32] = if t <= 40 && t % 2 == 0 { &[0] } else { &[] };
            counter_burst(&mut reg, &mut ledger, 40, t, fire, &mut leaks);
        }
        assert!((leaks[1] - 0.3).abs() < 1e-6);
        assert_eq!(leaks[0], 0.0);
    }

    #[test]
    fn counter_arm_epoch_change_reinitialises_levels() {
        let cfg = counter_cfg(
            json!({"target_mode": "per_neuron", "arm_bursts": 5, "counter_timeout_bursts": 1}),
        );
        let (mut reg, mut ledger, mut leaks) = counter_setup(cfg.clone(), 0.3, 1);
        for t in 1..=12u64 {
            counter_burst(&mut reg, &mut ledger, 40, t, &[0], &mut leaks);
        }
        assert!((leaks[0] - 0.6).abs() < 1e-6, "{}", leaks[0]);
        let mut cfg2 = cfg;
        cfg2["arm_epoch"] = json!(1);
        reg.sync_cortical(40, &cfg2, 0.3, vec![0]);
        // Fresh arming: the base leak is restored on the next pass, then the counter restarts
        // at the base level.
        counter_burst(&mut reg, &mut ledger, 40, 13, &[], &mut leaks);
        assert!((leaks[0] - 0.3).abs() < 1e-6, "{}", leaks[0]);
    }

    #[test]
    fn counter_keeps_computing_rate_ema() {
        let (mut reg, mut ledger, mut leaks) = counter_setup(counter_cfg(json!({})), 0.3, 1);
        for t in 1..=10u64 {
            counter_burst(&mut reg, &mut ledger, 40, t, &[0], &mut leaks);
        }
        assert!(reg.neuron_state_by_neuron(40).unwrap()[&0].rate_ema > 0.5);
    }

    #[test]
    fn counter_validation_errors_name_the_field() {
        let cases = [
            (json!({"update_rule": "bogus"}), "update_rule"),
            (json!({"update_rule": 3}), "update_rule"),
            (counter_cfg(json!({"leak_levels": 1})), "leak_levels"),
            (
                counter_cfg(json!({"counter_timeout_bursts": 0})),
                "counter_timeout_bursts",
            ),
            (
                json!({"enabled": true, "update_rule": "counter", "counter_timeout_bursts": 3}),
                "leak_levels",
            ),
            (
                json!({"enabled": true, "update_rule": "counter", "leak_levels": 4}),
                "counter_timeout_bursts",
            ),
        ];
        for (extra, field) in cases {
            let mut v = json!({"enabled": true});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            let err = RateModulatedLeakConfig::validate(&v).unwrap_err();
            assert!(err.contains(field), "{err}");
        }
        let ok = RateModulatedLeakConfig::validate(&counter_cfg(json!({})))
            .unwrap()
            .unwrap();
        assert_eq!(ok.update_rule, UpdateRule::Counter);
        // Default rule is proportional and needs no counter fields.
        let d = RateModulatedLeakConfig::validate(&json!({"enabled": true}))
            .unwrap()
            .unwrap();
        assert_eq!(d.update_rule, UpdateRule::Proportional);
    }

    fn current_cfg(extra: Value) -> Value {
        let mut v = json!({
            "enabled": true,
            "leak_target": "current",
            "leak_current_min": 0.0,
            "leak_current_max": 4.0,
            "target_firing_per_burst": 0.0,
            "rate_ema_tau_bursts": 1.0,
            "gain": 0.5,
        });
        for (k, x) in extra.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    }

    #[test]
    fn current_mode_validation() {
        let ok = current_cfg(json!({}));
        assert!(RateModulatedLeakConfig::validate(&ok).unwrap().is_some());
        // Required fields, bounds, ordering, unbounded above, coefficient bounds unused.
        let mut v = ok.clone();
        v.as_object_mut().unwrap().remove("leak_current_max");
        assert!(RateModulatedLeakConfig::validate(&v).is_err());
        assert!(
            RateModulatedLeakConfig::validate(&current_cfg(json!({"leak_current_min": -0.1})))
                .is_err()
        );
        assert!(
            RateModulatedLeakConfig::validate(&current_cfg(json!({"leak_current_min": 5.0})))
                .is_err()
        );
        assert!(
            RateModulatedLeakConfig::validate(&current_cfg(json!({"leak_current_max": 1e6})))
                .is_ok()
        );
        assert!(RateModulatedLeakConfig::validate(&current_cfg(json!({"leak_min": 7.0}))).is_ok());
        assert!(
            RateModulatedLeakConfig::validate(&current_cfg(json!({"leak_target": "bogus"})))
                .is_err()
        );
        // Default target is the coefficient: no new field needed.
        let d = RateModulatedLeakConfig::validate(&json!({"enabled": true}))
            .unwrap()
            .unwrap();
        assert_eq!(d.leak_target, LeakTarget::Coefficient);
    }

    /// Current mode starts at the midpoint, never writes storage leaks, reports h changes once,
    /// moves h by gain x span x error, and ignores `reseed_leak`.
    #[test]
    fn current_mode_leaves_g_alone_and_reports_h() {
        let mut ledger = FireLedger::new(16);
        ledger.track_area(7, 4).unwrap();
        let mut reg = RateModulatedLeakRegistry::default();
        reg.sync_cortical(7, &current_cfg(json!({})), 0.3, vec![0, 1]);
        assert_eq!(reg.leak_target(7), Some(LeakTarget::Current));
        let mut leaks = vec![0.3_f32; 2];
        archive_burst_fires(&mut ledger, 1, 7, &[0]);
        reg.apply_burstal(1, &ledger, &mut leaks);
        assert_eq!(leaks, vec![0.3, 0.3], "g untouched");
        let mut got = Vec::new();
        reg.drain_leak_current_changes(|i, h| got.push((i, h)));
        // Neuron 0 fired (error +1 at tau 1 -> r = 0.632): h = 2 + 0.5 * 4 * 0.632; neuron 1 stays at the midpoint.
        let r = 1.0 - (-1.0_f32).exp();
        assert_eq!(got.len(), 2);
        assert!((got[0].1 - (2.0 + 2.0 * r)).abs() < 1e-5, "{got:?}");
        assert_eq!(got[1], (1, 2.0));
        // Unchanged h is not reported again.
        archive_burst_silent(&mut ledger, 2);
        reg.apply_burstal(2, &ledger, &mut leaks);
        got.clear();
        reg.drain_leak_current_changes(|i, h| got.push((i, h)));
        assert!(got.iter().all(|&(i, _)| i == 0), "{got:?}");
        reg.reseed_leak(7, 0.9);
        assert_eq!(
            reg.base_leak(7),
            Some(2.0),
            "start level is the midpoint, not g"
        );
    }

    #[test]
    fn current_mode_counter_starts_at_midpoint_level() {
        let mut reg = RateModulatedLeakRegistry::default();
        let cfg = current_cfg(json!({"update_rule": "counter", "leak_levels": 5,
            "counter_timeout_bursts": 3}));
        reg.sync_cortical(7, &cfg, 0.1, vec![0]);
        let st = reg.areas.get(&7).unwrap();
        assert_eq!(st.level, vec![2], "level nearest the midpoint of 5 levels");
        assert_eq!(grid_value(0.0, 4.0, 5, 2), 2.0);
    }
}
