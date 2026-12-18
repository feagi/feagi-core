// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

//! Built-in modulator kinds and the burst signal model.
//!
//! Modulator *types* are fixed by FEAGI. Users create instances of these types.
//! The signal formulas here are the single definition used by the genome
//! validator and the burst engine.

use super::feature::{FeatureKind, UnknownFeature};
use serde::{Deserialize, Serialize};
use std::fmt;

/// Built-in modulator type. The set is not user-editable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ModulatorKind {
    /// Neuron firing threshold. `threshold * (1 + signal)`.
    FiringThreshold,
    /// Neuron leak coefficient, clamped to `[0, 1]`.
    Leak,
    /// Neuron constant leak: charge removed per burst, independent of the membrane level.
    /// `constant_leak * (1 + signal)`, never below 0, no upper clamp.
    ConstantLeak,
    /// Probabilistic firing excitability, clamped to `[0, 1]`.
    FiringProbability,
    /// PSP of the subscribed mapping's synapses. `psp * (1 + signal)`.
    TransmissionGain,
    /// Adds `signal` into the mapping's R-STDP reward `R(t)`.
    Reward,
    /// STDP / R-STDP eta of the mapping. `eta * (1 + signal)`.
    LearningRate,
    /// Open/closed switch on the subscribed mapping. Transmission is 0 unless a
    /// gate instance in the group has an active driver; then the factor is the signal.
    Gate,
    /// Memory formation switch on a subscribed memory area. Factor is
    /// `clamp(1 + signal, 0, 1)`; at 0 the area forms no new memory neurons.
    MemoryFormation,
    /// Memory freeze switch on a subscribed memory area. While the combined signal is
    /// above 0 the area is a full snapshot: no creation, ageing, lifespan growth,
    /// long-term conversion or reward consolidation. Existing memory neurons still fire.
    /// Magnitude must be above 0.
    MemoryFreeze,
    /// Memory capture switch on a subscribed memory area. While the combined signal is
    /// above 0 the area is recording. Magnitude must be 1..=100.
    MemoryCapture,
    /// Memory forget on a subscribed memory area. While the summed signal `s` is above 0,
    /// unused short-term memory loses lifespan in proportion to `s`, and long-term memory
    /// recalled inside the instance recency window is demoted. Magnitude must be 1..=100.
    MemoryForget,
}

impl ModulatorKind {
    /// Stable genome and API identifier.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FiringThreshold => "neuro.firing_threshold",
            Self::Leak => "neuro.leak",
            Self::ConstantLeak => "neuro.constant_leak",
            Self::FiringProbability => "neuro.firing_probability",
            Self::TransmissionGain => "synaptic.transmission_gain",
            Self::Reward => "synaptic.reward",
            Self::LearningRate => "synaptic.learning_rate",
            Self::Gate => "synaptic.gate",
            Self::MemoryFormation => "memory.formation",
            Self::MemoryFreeze => "memory.freeze",
            Self::MemoryCapture => "memory.capture",
            Self::MemoryForget => "memory.forget",
        }
    }

    /// Parse a genome or API type string.
    pub fn parse(value: &str) -> Result<Self, UnknownFeature> {
        match value {
            "neuro.firing_threshold" => Ok(Self::FiringThreshold),
            "neuro.leak" => Ok(Self::Leak),
            "neuro.constant_leak" => Ok(Self::ConstantLeak),
            "neuro.firing_probability" => Ok(Self::FiringProbability),
            "synaptic.transmission_gain" => Ok(Self::TransmissionGain),
            "synaptic.reward" => Ok(Self::Reward),
            "synaptic.learning_rate" => Ok(Self::LearningRate),
            "synaptic.gate" => Ok(Self::Gate),
            "memory.formation" => Ok(Self::MemoryFormation),
            "memory.freeze" => Ok(Self::MemoryFreeze),
            "memory.capture" => Ok(Self::MemoryCapture),
            "memory.forget" => Ok(Self::MemoryForget),
            other => Err(UnknownFeature::new(FeatureKind::ModulatorType, other)),
        }
    }

    /// Every built-in type, in stable order.
    pub fn all() -> &'static [Self] {
        &[
            Self::FiringThreshold,
            Self::Leak,
            Self::ConstantLeak,
            Self::FiringProbability,
            Self::TransmissionGain,
            Self::Reward,
            Self::LearningRate,
            Self::Gate,
            Self::MemoryFormation,
            Self::MemoryFreeze,
            Self::MemoryCapture,
            Self::MemoryForget,
        ]
    }

    /// Neuromodulators subscribe on cortical areas.
    pub fn is_neuromodulator(self) -> bool {
        matches!(
            self,
            Self::FiringThreshold | Self::Leak | Self::ConstantLeak | Self::FiringProbability
        )
    }

    /// Kinds that subscribe on cortical areas: `neuro.*`, `memory.formation`, `memory.freeze`,
    /// `memory.capture`, `memory.forget`.
    pub fn is_area_level(self) -> bool {
        self.is_neuromodulator()
            || matches!(
                self,
                Self::MemoryFormation
                    | Self::MemoryFreeze
                    | Self::MemoryCapture
                    | Self::MemoryForget
            )
    }

    /// Synaptic modulators subscribe on mapping rules.
    pub fn is_synaptic(self) -> bool {
        !self.is_area_level()
    }

    /// Reward combines by addition. Every other kind combines by multiplication.
    pub fn combines_by_addition(self) -> bool {
        matches!(self, Self::Reward)
    }
}

impl fmt::Display for ModulatorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Why an instance definition was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModulatorValidationError(pub String);

impl fmt::Display for ModulatorValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Check instance fields that do not depend on the rest of the genome.
///
/// `magnitude_percent` must be finite and `>= -100` so every multiplicative
/// factor stays non-negative. `effect_duration_bursts` must be at least 1.
/// Graded instances require `full_scale_potential > 0`.
pub fn validate_instance_fields(
    magnitude_percent: f32,
    effect_duration_bursts: u16,
    graded: bool,
    full_scale_potential: Option<f32>,
) -> Result<(), ModulatorValidationError> {
    if !magnitude_percent.is_finite() || magnitude_percent < -100.0 {
        return Err(ModulatorValidationError(
            "magnitude_percent must be finite and >= -100".to_string(),
        ));
    }
    if effect_duration_bursts < 1 {
        return Err(ModulatorValidationError(
            "effect_duration_bursts must be >= 1".to_string(),
        ));
    }
    if graded {
        match full_scale_potential {
            Some(scale) if scale.is_finite() && scale > 0.0 => {}
            _ => {
                return Err(ModulatorValidationError(
                    "graded modulators require full_scale_potential > 0".to_string(),
                ));
            }
        }
    }
    Ok(())
}

/// `spike_train` with `consecutive_fire_limit == 0` would never end.
pub fn validate_spike_train(
    enabled: bool,
    consecutive_fire_limit: u16,
) -> Result<(), ModulatorValidationError> {
    if enabled && consecutive_fire_limit < 1 {
        return Err(ModulatorValidationError(
            "spike_train requires consecutive_fire_limit >= 1".to_string(),
        ));
    }
    Ok(())
}

/// Signal of one instance at one burst.
///
/// `fired` includes spike-train firings. When `graded` is false, a firing has
/// strength 1. When graded, strength is `min(membrane_potential / full_scale, 1)`.
/// A silent driver contributes 0.
pub fn modulator_signal(
    magnitude_percent: f32,
    fired: bool,
    graded: bool,
    membrane_potential: f32,
    full_scale_potential: f32,
) -> f32 {
    if !fired {
        return 0.0;
    }
    let strength = if graded {
        (membrane_potential / full_scale_potential).min(1.0)
    } else {
        1.0
    };
    (magnitude_percent / 100.0) * strength
}

/// Product of `(1 + signal)` across instances that share a parameter.
pub fn multiplicative_factor(signals: &[f32]) -> f32 {
    signals
        .iter()
        .fold(1.0_f32, |acc, signal| acc * (1.0 + signal))
}

/// Transmission factor of a group's gate instances: the largest signal (open if
/// any gate is open), never below 0. A silent driver has signal 0, so the gate is closed.
pub fn gate_factor(signals: &[f32]) -> f32 {
    signals.iter().copied().fold(0.0_f32, f32::max)
}

/// Memory formation factor: product of `(1 + signal)` clamped to `[0, 1]`.
/// 0 means the area forms no new memory neurons.
pub fn memory_formation_factor(signals: &[f32]) -> f32 {
    multiplicative_factor(signals).clamp(0.0, 1.0)
}

/// Memory freeze: the area is frozen while the summed signal is above 0.
pub fn memory_freeze_active(signals: &[f32]) -> bool {
    signals.iter().sum::<f32>() > 0.0
}

/// Memory capture: the area is recording while the summed signal is above 0.
pub fn memory_capture_active(signals: &[f32]) -> bool {
    signals.iter().sum::<f32>() > 0.0
}

/// Sum of reward signals. Reward does not use the multiplicative factor.
pub fn summed_reward(signals: &[f32]) -> f32 {
    signals.iter().sum()
}

/// Scale a stored baseline and clamp to the parameter's valid range.
///
/// Leak and excitability are clamped to `[0, 1]`. Threshold, constant leak, transmission
/// gain, and learning rate stay non-negative. Reward is not a scaled parameter.
pub fn scale_baseline(kind: ModulatorKind, baseline: f32, factor: f32) -> f32 {
    let value = baseline * factor;
    match kind {
        ModulatorKind::Leak | ModulatorKind::FiringProbability => value.clamp(0.0, 1.0),
        ModulatorKind::FiringThreshold
        | ModulatorKind::ConstantLeak
        | ModulatorKind::TransmissionGain
        | ModulatorKind::LearningRate
        | ModulatorKind::Gate
        | ModulatorKind::MemoryFormation
        | ModulatorKind::MemoryFreeze
        | ModulatorKind::MemoryCapture
        | ModulatorKind::MemoryForget => value.max(0.0),
        ModulatorKind::Reward => value,
    }
}

/// Short-term lifespan lost in one burst when `memory.forget` signal `s` is above 0.
///
/// `ceil(s * lifespan_current)` (f64), clamped to `1..=lifespan_current`. `s <= 0` or a
/// lifespan of 0 returns 0 so the caller keeps the ordinary −1 age.
pub fn memory_forget_loss(signal: f32, lifespan_current: u32) -> u32 {
    if !signal.is_finite() || signal <= 0.0 || lifespan_current == 0 {
        return 0;
    }
    let raw = (f64::from(signal) * f64::from(lifespan_current)).ceil();
    let loss = if raw.is_finite() && raw > 0.0 {
        raw as u32
    } else {
        1
    };
    loss.clamp(1, lifespan_current)
}

/// Lifespan of a long-term neuron just demoted by `memory.forget`.
///
/// `ceil((1 - min(s, 1)) * lifespan_initial)`, at least 1: a short-term neuron at lifespan 0
/// is never aged out. `s >= 1` is 1, so the next age expires it.
/// `lifespan_initial` is kept by the caller.
pub fn memory_forget_demoted_lifespan(signal: f32, lifespan_initial: u32) -> u32 {
    if signal >= 1.0 {
        return 1;
    }
    let kept = 1.0 - f64::from(signal.min(1.0));
    let life = (kept * f64::from(lifespan_initial)).ceil();
    if life.is_finite() && life > 1.0 {
        life as u32
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silent_driver_contributes_nothing() {
        assert_eq!(modulator_signal(30.0, false, false, 10.0, 10.0), 0.0);
    }

    #[test]
    fn ungraded_firing_uses_full_magnitude() {
        assert!((modulator_signal(30.0, true, false, 1.0, 10.0) - 0.3).abs() < 1e-6);
        assert!((modulator_signal(-80.0, true, false, 1.0, 10.0) + 0.8).abs() < 1e-6);
    }

    #[test]
    fn graded_firing_scales_with_membrane_potential_and_caps_at_one() {
        let half = modulator_signal(30.0, true, true, 5.0, 10.0);
        assert!((half - 0.15).abs() < 1e-6);
        let capped = modulator_signal(30.0, true, true, 40.0, 10.0);
        assert!((capped - 0.3).abs() < 1e-6);
    }

    #[test]
    fn factors_multiply_and_reward_adds() {
        let factor = multiplicative_factor(&[0.3, -0.5]);
        assert!((factor - (1.3 * 0.5)).abs() < 1e-6);
        assert!((summed_reward(&[0.3, -0.5]) + 0.2).abs() < 1e-6);
    }

    #[test]
    fn leak_and_excitability_clamp_to_unit_interval() {
        assert!((scale_baseline(ModulatorKind::Leak, 0.8, 2.0) - 1.0).abs() < 1e-6);
        assert!((scale_baseline(ModulatorKind::FiringProbability, 0.2, 0.0) - 0.0).abs() < 1e-6);
        assert!(scale_baseline(ModulatorKind::FiringThreshold, 2.0, 3.0) > 0.0);
    }

    #[test]
    fn constant_leak_kind_parses_and_scales_without_upper_clamp() {
        let kind = ModulatorKind::parse("neuro.constant_leak").unwrap();
        assert_eq!(kind, ModulatorKind::ConstantLeak);
        assert_eq!(kind.as_str(), "neuro.constant_leak");
        assert!(kind.is_neuromodulator() && kind.is_area_level() && !kind.is_synaptic());
        assert!(ModulatorKind::all().contains(&kind));
        assert!((scale_baseline(kind, 0.4, 5.0) - 2.0).abs() < 1e-6);
        assert_eq!(scale_baseline(kind, 0.4, 0.0), 0.0);
        assert_eq!(scale_baseline(kind, 0.4, -1.0), 0.0);
    }

    #[test]
    fn magnitude_below_minus_100_is_rejected() {
        assert!(validate_instance_fields(-100.1, 1, false, None).is_err());
        assert!(validate_instance_fields(-100.0, 1, false, None).is_ok());
    }

    #[test]
    fn graded_requires_positive_full_scale() {
        assert!(validate_instance_fields(10.0, 1, true, None).is_err());
        assert!(validate_instance_fields(10.0, 1, true, Some(0.0)).is_err());
        assert!(validate_instance_fields(10.0, 1, true, Some(4.0)).is_ok());
    }

    #[test]
    fn spike_train_rejects_unlimited_consecutive_fire() {
        assert!(validate_spike_train(true, 0).is_err());
        assert!(validate_spike_train(true, 1).is_ok());
        assert!(validate_spike_train(false, 0).is_ok());
    }

    #[test]
    fn memory_freeze_is_area_level_and_active_above_zero() {
        assert_eq!(
            ModulatorKind::parse("memory.freeze").unwrap(),
            ModulatorKind::MemoryFreeze
        );
        assert!(ModulatorKind::MemoryFreeze.is_area_level());
        assert!(!ModulatorKind::MemoryFreeze.is_synaptic());
        assert!(!memory_freeze_active(&[]));
        assert!(!memory_freeze_active(&[0.0]));
        assert!(memory_freeze_active(&[0.5]));
    }

    #[test]
    fn memory_capture_is_area_level_and_active_above_zero() {
        assert_eq!(
            ModulatorKind::parse("memory.capture").unwrap(),
            ModulatorKind::MemoryCapture
        );
        assert_eq!(ModulatorKind::MemoryCapture.as_str(), "memory.capture");
        assert!(ModulatorKind::all().contains(&ModulatorKind::MemoryCapture));
        assert!(ModulatorKind::MemoryCapture.is_area_level());
        assert!(!ModulatorKind::MemoryCapture.is_synaptic());
        assert!(!memory_capture_active(&[]));
        assert!(!memory_capture_active(&[0.0]));
        assert!(memory_capture_active(&[0.5]));
    }

    #[test]
    fn memory_forget_is_area_level_and_graded() {
        assert_eq!(
            ModulatorKind::parse("memory.forget").unwrap(),
            ModulatorKind::MemoryForget
        );
        assert_eq!(ModulatorKind::MemoryForget.as_str(), "memory.forget");
        assert!(ModulatorKind::all().contains(&ModulatorKind::MemoryForget));
        assert!(ModulatorKind::MemoryForget.is_area_level());
        assert!(!ModulatorKind::MemoryForget.is_synaptic());
    }

    #[test]
    fn memory_forget_loss_scales_and_clears_at_full_strength() {
        assert_eq!(memory_forget_loss(0.0, 20), 0);
        assert_eq!(memory_forget_loss(-0.2, 20), 0);
        assert_eq!(memory_forget_loss(1.0, 20), 20);
        assert_eq!(memory_forget_loss(2.0, 20), 20);
        assert_eq!(memory_forget_loss(0.5, 20), 10);
        assert_eq!(memory_forget_loss(0.5, 21), 11);
        assert_eq!(memory_forget_loss(0.01, 20), 1);
        assert_eq!(memory_forget_loss(1.0, 0), 0);
    }

    #[test]
    fn memory_forget_demoted_lifespan_is_one_at_full_strength() {
        assert_eq!(memory_forget_demoted_lifespan(1.0, 20), 1);
        assert_eq!(memory_forget_demoted_lifespan(1.5, 20), 1);
        assert_eq!(memory_forget_demoted_lifespan(0.5, 20), 10);
        assert_eq!(memory_forget_demoted_lifespan(0.5, 21), 11);
        assert_eq!(memory_forget_demoted_lifespan(0.5, 0), 1);
        assert_eq!(memory_forget_demoted_lifespan(0.0, 0), 1);
    }

    #[test]
    fn type_strings_round_trip() {
        for kind in ModulatorKind::all() {
            assert_eq!(ModulatorKind::parse(kind.as_str()).unwrap(), *kind);
        }
    }

    #[test]
    fn gate_kind_is_synaptic_and_parses() {
        assert_eq!(
            ModulatorKind::parse("synaptic.gate").unwrap(),
            ModulatorKind::Gate
        );
        assert_eq!(ModulatorKind::Gate.as_str(), "synaptic.gate");
        assert!(ModulatorKind::Gate.is_synaptic());
        assert!(!ModulatorKind::Gate.combines_by_addition());
    }

    #[test]
    fn gate_factor_is_closed_when_silent_and_open_if_any_open() {
        assert_eq!(gate_factor(&[0.0]), 0.0);
        assert_eq!(gate_factor(&[0.0, 1.0]), 1.0);
        assert!((gate_factor(&[0.5, 0.25]) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn memory_formation_is_area_level_and_clamped() {
        assert_eq!(
            ModulatorKind::parse("memory.formation").unwrap(),
            ModulatorKind::MemoryFormation
        );
        assert!(ModulatorKind::MemoryFormation.is_area_level());
        assert!(!ModulatorKind::MemoryFormation.is_synaptic());
        assert!(!ModulatorKind::MemoryFormation.is_neuromodulator());
        assert_eq!(memory_formation_factor(&[-1.0]), 0.0);
        assert_eq!(memory_formation_factor(&[0.0]), 1.0);
        assert_eq!(memory_formation_factor(&[0.5]), 1.0);
        assert!((memory_formation_factor(&[-0.25]) - 0.75).abs() < 1e-6);
        assert_eq!(memory_formation_factor(&[]), 1.0);
    }
}
