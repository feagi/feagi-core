//! Optional pass `Verdict` on a [`Scorecard`](super::Scorecard).
//!
//! A verdict answers one question: did the brain pass the task's own success rule on the
//! unassisted test phase, against a stated bar? The task decides each attempt (its own
//! `Success` outcome); this module only tallies attempts against the bar. Bar values arrive
//! from run config or the task's own settings, never from a vocabulary file.
//!
//! Additive (ADR-006): every field is optional or defaulted, so older scorecards load.

use serde::{Deserialize, Serialize};

/// Where the bar values came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerdictBarSource {
    /// The task's own settings (for example its graduation rate and block size).
    #[default]
    TrainerSettings,
    /// A bar supplied in the run config.
    RunConfig,
}

/// The pass bar a verdict was judged against.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VerdictBar {
    /// Origin of the numbers.
    #[serde(default)]
    pub source: VerdictBarSource,
    /// Minimum successes / attempts. `None` when the bar is a count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_min: Option<f64>,
    /// Minimum number of successes. `None` when the bar is a rate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub successes_min: Option<u32>,
    /// Attempts the test phase must have run; fewer means no verdict (unmeasured).
    #[serde(default)]
    pub attempts_required: u32,
    /// The bar is a default value, not a choice made for this run.
    #[serde(default)]
    pub is_default: bool,
}

/// Run-config input: which behavior is judged and against which bar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VerdictRequest {
    /// Behavior identifier the consumer uses; opaque to the Trainer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behavior_id: Option<String>,
    /// Pass bar.
    pub bar: VerdictBar,
}

/// Pass or fail of the unassisted test phase against a bar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Verdict {
    /// Behavior identifier from the request, when one was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behavior_id: Option<String>,
    /// The bar was met.
    pub passed: bool,
    /// Test attempts counted.
    pub attempts: u32,
    /// Of those, attempts the task's own rule scored as success.
    pub successes: u32,
    /// The bar applied.
    pub bar: VerdictBar,
    /// Human-readable statement of the rule applied.
    pub rule: String,
}

impl Verdict {
    /// Tally `successes` of `attempts` against the request's bar.
    ///
    /// `None` when the phase is not a test phase, when fewer than `attempts_required`
    /// attempts ran (unmeasured), or when the bar sets neither `rate_min` nor `successes_min`.
    /// When both are set, both must hold.
    pub fn evaluate(
        request: &VerdictRequest,
        is_test_phase: bool,
        attempts: u32,
        successes: u32,
        rule_label: &str,
    ) -> Option<Self> {
        Self::evaluate_units(
            request,
            is_test_phase,
            attempts,
            successes,
            rule_label,
            "attempts",
        )
    }

    /// [`Self::evaluate`] for a task whose scored unit is not the attempt (for example a turn):
    /// `unit` names it in the rule text, and `attempts` and `successes` count that unit.
    pub fn evaluate_units(
        request: &VerdictRequest,
        is_test_phase: bool,
        attempts: u32,
        successes: u32,
        rule_label: &str,
        unit: &str,
    ) -> Option<Self> {
        let bar = &request.bar;
        if !is_test_phase || attempts == 0 || attempts < bar.attempts_required {
            return None;
        }
        if bar.rate_min.is_none() && bar.successes_min.is_none() {
            return None;
        }
        let rate = f64::from(successes) / f64::from(attempts);
        // Tolerance so 2 of 3 meets a 0.66 bar written as a rounded fraction.
        let rate_ok = bar.rate_min.is_none_or(|min| rate + 1.0e-9 >= min);
        let count_ok = bar.successes_min.is_none_or(|min| successes >= min);
        let mut parts = Vec::new();
        if let Some(min) = bar.rate_min {
            parts.push(format!("success rate >= {min}"));
        }
        if let Some(min) = bar.successes_min {
            parts.push(format!("successes >= {min}"));
        }
        Some(Self {
            behavior_id: request.behavior_id.clone(),
            passed: rate_ok && count_ok,
            attempts,
            successes,
            bar: bar.clone(),
            rule: format!(
                "{rule_label}: {} over {attempts} unassisted test {unit}",
                parts.join(" and ")
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rate_request(rate: f64, required: u32) -> VerdictRequest {
        VerdictRequest {
            behavior_id: Some("b".to_string()),
            bar: VerdictBar {
                source: VerdictBarSource::RunConfig,
                rate_min: Some(rate),
                successes_min: None,
                attempts_required: required,
                is_default: false,
            },
        }
    }

    #[test]
    fn verdict_two_of_three_passes_rate_bar() {
        let v = Verdict::evaluate(&rate_request(0.66, 3), true, 3, 2, "rule").unwrap();
        assert!(v.passed);
        assert_eq!((v.attempts, v.successes), (3, 2));
    }

    #[test]
    fn verdict_one_of_three_fails_rate_bar() {
        let v = Verdict::evaluate(&rate_request(0.66, 3), true, 3, 1, "rule").unwrap();
        assert!(!v.passed);
    }

    #[test]
    fn verdict_absent_when_fewer_attempts_than_required() {
        assert!(Verdict::evaluate(&rate_request(0.66, 3), true, 2, 2, "rule").is_none());
    }

    #[test]
    fn verdict_absent_without_test_phase() {
        assert!(Verdict::evaluate(&rate_request(0.66, 3), false, 3, 3, "rule").is_none());
    }

    #[test]
    fn verdict_count_bar_ignores_upright_share() {
        let request = VerdictRequest {
            behavior_id: None,
            bar: VerdictBar {
                source: VerdictBarSource::RunConfig,
                rate_min: None,
                successes_min: Some(2),
                attempts_required: 3,
                is_default: false,
            },
        };
        assert!(Verdict::evaluate(&request, true, 3, 2, "r").unwrap().passed);
        assert!(!Verdict::evaluate(&request, true, 3, 0, "r").unwrap().passed);
    }
}
