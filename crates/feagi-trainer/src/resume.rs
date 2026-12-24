//! Pause and resume contract: [`ResumeExport`] is passed back as [`ResumeFrom`] to continue at the same unit.
//! `engine_state` is opaque JSON, `Null` if unused.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::TrainerError;

/// Where a resumed run starts.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ResumeFrom {
    /// Zero-based index of the first unit to run (units before it were done by earlier segments).
    pub first_index: u64,
    /// State exported by the engine at the pause (`Null` when none).
    #[serde(default)]
    pub engine_state: Value,
    /// Pause-save mode: a skip request is honoured only at the unit boundary (the batch or the
    /// hold), never in the middle of a unit. Engines that already stop at a boundary ignore it.
    #[serde(default)]
    pub boundary_stop: bool,
}

impl ResumeFrom {
    /// Resume from the export of an earlier segment.
    pub fn from_export(export: &ResumeExport) -> Self {
        Self {
            first_index: export.units_done,
            engine_state: export.engine_state.clone(),
            boundary_stop: false,
        }
    }

    /// True for the default (start at 0, no state).
    pub fn is_fresh(&self) -> bool {
        self.first_index == 0 && self.engine_state.is_null() && !self.boundary_stop
    }

    /// Checks `first_index` against the number of units planned.
    pub fn check_within(&self, total_units: u64, what: &str) -> Result<(), TrainerError> {
        if self.first_index >= total_units && total_units > 0 {
            return Err(TrainerError::Config(format!(
                "resume index {} is past the last {what} ({total_units} planned)",
                self.first_index
            )));
        }
        Ok(())
    }

    /// Resume with a stop that is honoured only at the unit boundary (see [`Self::boundary_stop`]).
    pub fn at_boundary(mut self) -> Self {
        self.boundary_stop = true;
        self
    }

    /// Decodes `engine_state` into the engine's own state type (`None` when empty).
    pub fn decode_state<T: serde::de::DeserializeOwned>(&self) -> Result<Option<T>, TrainerError> {
        if self.engine_state.is_null() {
            return Ok(None);
        }
        serde_json::from_value(self.engine_state.clone())
            .map(Some)
            .map_err(|e| TrainerError::Config(format!("resume engine_state is not usable: {e}")))
    }
}

/// What an engine hands back when a segment ends (paused, or finished).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ResumeExport {
    /// Units done in total, counting earlier segments (the next segment's `first_index`).
    pub units_done: u64,
    /// Engine state to pass back (`Null` when the engine has none).
    #[serde(default)]
    pub engine_state: Value,
    /// True when the segment ended early; hosts keep its scorecard out of history until the rest is merged.
    #[serde(default)]
    pub partial: bool,
}

impl ResumeExport {
    /// Export with no engine state.
    pub fn at(units_done: u64) -> Self {
        Self {
            units_done,
            engine_state: Value::Null,
            partial: false,
        }
    }
}

/// Earlier segments' predictions (dataset and stream engines), so split runs score like unsplit; grows with samples.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PredictionState {
    /// Prediction records of the segments already run, in visit order.
    pub predictions: Vec<crate::contracts::PredictionRecord>,
}

impl PredictionState {
    /// Restores the earlier segments' records (empty for a fresh run).
    pub fn restore(resume: &ResumeFrom) -> Result<Vec<crate::contracts::PredictionRecord>, TrainerError> {
        Ok(resume
            .decode_state::<PredictionState>()?
            .map(|state| state.predictions)
            .unwrap_or_default())
    }

    /// Scored pairs (those with a target) of `records`, in order.
    pub fn scored(records: &[crate::contracts::PredictionRecord]) -> (Vec<crate::contracts::TypedPrediction>, Vec<crate::contracts::TypedTarget>) {
        records.iter().filter_map(|r| r.target.clone().map(|t| (r.prediction.clone(), t))).unzip()
    }

    /// Export for the next segment.
    pub fn export(units_done: u64, total_units: u64, records: &[crate::contracts::PredictionRecord]) -> ResumeExport {
        ResumeExport {
            units_done,
            engine_state: serde_json::to_value(PredictionState {
                predictions: records.to_vec(),
            })
            .unwrap_or(Value::Null),
            partial: units_done < total_units,
        }
    }
}
