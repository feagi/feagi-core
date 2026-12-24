//! Metric pack axis: pure metrics and optional confusion matrix from aligned predictions and targets.

use std::collections::BTreeMap;

use crate::contracts::common::PluginRef;
use crate::contracts::{TypedPrediction, TypedTarget};
use crate::error::TrainerError;

/// Per-class precision/recall/F1, keyed by class id.
#[derive(Debug, Clone, PartialEq)]
pub struct ClassMetrics {
    /// Precision (`tp / (tp + fp)`), or `0.0` when undefined (no predicted positives).
    pub precision: f64,
    /// Recall (`tp / (tp + fn)`), or `0.0` when undefined (no actual positives).
    pub recall: f64,
    /// F1 (harmonic mean of precision and recall), or `0.0` when both are zero.
    pub f1: f64,
}

/// A confusion matrix over the union of observed class ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfusionMatrix {
    /// Sorted class ids; row/column indices map to this ordering.
    pub class_ids: Vec<u32>,
    /// `counts[true_index][pred_index]` occurrences.
    pub counts: Vec<Vec<u64>>,
    /// `no_answer[true_index]`: samples of that true class whose readout had no class channel
    /// above 0 (or no motor frame at all). They are wrong, and no class's false positive.
    pub no_answer: Vec<u64>,
    /// `tied[true_index]`: samples of that true class whose top score was shared by two or more
    /// classes. They are wrong, and no class's false positive.
    pub tied: Vec<u64>,
}

/// The result of evaluating a metric pack.
#[derive(Debug, Clone, PartialEq)]
pub struct MetricResult {
    /// Named aggregate metric values (deterministically ordered).
    pub metrics: BTreeMap<String, f64>,
    /// Optional confusion matrix (classification packs).
    pub confusion: Option<ConfusionMatrix>,
}

impl MetricResult {
    /// Merges metric values into a scorecard map; a key collision is an error. The confusion matrix is not merged.
    pub fn merge_into(&self, target: &mut BTreeMap<String, f64>) -> Result<(), TrainerError> {
        for (key, value) in &self.metrics {
            if target.contains_key(key) {
                return Err(TrainerError::Evaluation(format!(
                    "metric key '{key}' already present; refusing to overwrite on merge"
                )));
            }
            target.insert(key.clone(), *value);
        }
        Ok(())
    }
}

/// Scores predictions against targets for a task family.
pub trait MetricPackPlugin {
    /// Identifies this metric pack (axis provenance).
    fn plugin_ref(&self) -> PluginRef;

    /// Metrics from aligned pairs; length mismatch, empty input or a wrong variant is an error.
    fn evaluate(&self, predictions: &[TypedPrediction], targets: &[TypedTarget]) -> Result<MetricResult, TrainerError>;
}
