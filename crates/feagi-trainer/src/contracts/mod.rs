//! Public versioned contracts: additive where possible; breaking format changes bump `SCHEMA_VERSION` and the crate major.

pub mod common;
pub mod dataset_manifest;
pub mod evaluation_spec;
pub mod ir_sample;
pub mod metric_stats;
pub mod prediction_record;
pub mod run_event;
pub mod run_spec;
pub mod run_summary;
pub mod scorecard;
pub mod verdict;

pub use common::{
    BackendKind, ConnectomeHash, ContentHash, DatasetAssetId, DatasetVersionId, EvaluationProtocolVersion, GenomeVersionId, MetadataMap,
    MetadataValue, Modality, OutputType, PluginId, PluginRef, QuantizationFingerprint, RunId, SampleId, ScorecardId, Split, SplitId,
};
pub use dataset_manifest::{DatasetManifest, SplitDescriptor};
pub use evaluation_spec::EvaluationSpec;
pub use ir_sample::{CoordinateFrame, HoldEnd, IRSample, Payload, TypedTarget};
pub use metric_stats::MetricStat;
pub use prediction_record::{ClassReadout, PredictionRecord, TypedPrediction, UNPREDICTED_PIXEL};
pub use run_event::{AttemptStand, ClassBreakdown, ConfusionSummary, MetricScope, RunEvent, RunEventKind};
pub use run_spec::{CoderBinding, ExecutionMode, PinnedBinding, RewardPolicyBinding, RunSpec, SamplerBinding};
pub use run_summary::{RunStatus, RunSummary};
pub use scorecard::{BackendFingerprint, Scorecard, ScorecardSkip, ScorecardStatus, ScorecardVisibility};
pub use verdict::{Verdict, VerdictBar, VerdictBarSource, VerdictRequest};
