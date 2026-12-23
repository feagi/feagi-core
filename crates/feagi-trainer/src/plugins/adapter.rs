//! Adapter axis: parses a dataset into manifests and `IRSample`s from an in-memory [`DatasetSource`], with no file or URI I/O.

use crate::contracts::common::PluginRef;
use crate::contracts::{DatasetManifest, IRSample, SplitId};
use crate::error::TrainerError;

/// In-memory adapter source: the `uri` (recorded in provenance) and the raw `bytes`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatasetSource {
    /// Logical source location, recorded in the manifest for provenance.
    pub uri: String,
    /// Raw source bytes.
    pub bytes: Vec<u8>,
}

/// Outcome of validating a discovered manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationReport {
    /// `true` when no blocking issues were found.
    pub passed: bool,
    /// Human-readable descriptions of any issues found.
    pub issues: Vec<String>,
}

/// Converts a source format into the canonical FEAGI Trainer intermediate representation.
pub trait AdapterPlugin {
    /// Identifies this adapter (axis provenance).
    fn plugin_ref(&self) -> PluginRef;

    /// Inspects a source and produces a candidate dataset manifest.
    fn discover(&self, source: &DatasetSource) -> Result<DatasetManifest, TrainerError>;

    /// Validates a manifest, returning a structured report (never panics on bad data).
    fn validate(&self, manifest: &DatasetManifest) -> Result<ValidationReport, TrainerError>;

    /// Samples of `split` as `IRSample`s; unknown splits and malformed rows are errors.
    fn stream(&self, source: &DatasetSource, split: &SplitId) -> Result<Vec<IRSample>, TrainerError>;
}
