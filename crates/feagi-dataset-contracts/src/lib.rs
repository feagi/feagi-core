//! Serde-only primitives shared by the dataset, experience and trainer contracts; keep it free of engine, I/O and runtime.
//! No implicit fallbacks, and maps use `BTreeMap` for stable serialization.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Generates a `String` newtype identifier that serializes as a plain string (`#[serde(transparent)]`).
macro_rules! string_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            /// Borrows the underlying string slice.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{}", self.0)
            }
        }
    };
}

string_id!(
    /// Identifies an immutable, versioned dataset registry record.
    DatasetVersionId
);
string_id!(
    /// Stable asset identifier reserved for future hosted dataset assets; today resolves to a local manifest or content hash.
    DatasetAssetId
);
string_id!(
    /// Identifies a single sample within a dataset version.
    SampleId
);
string_id!(
    /// Identifies a single train/evaluate/benchmark run.
    RunId
);
string_id!(
    /// Identifies a generated `Scorecard` record.
    ScorecardId
);
string_id!(
    /// Optional lineage reference to the source genome version.
    GenomeVersionId
);
string_id!(
    /// Identifies a dataset split (e.g. `train`, `val`, `test`, custom).
    SplitId
);
string_id!(
    /// Identifies a registered plugin (adapter, sampler, encoder, decoder, metric pack,
    /// reward policy).
    PluginId
);
string_id!(
    /// Content-addressable hash of dataset content or a serialized artifact.
    ContentHash
);
string_id!(
    /// Hash of the pinned, serialized connectome under test.
    ConnectomeHash
);
string_id!(
    /// Versions the evaluation protocol *semantics* (episode definitions, aggregation
    /// windows, threshold/tie-break policies), not just metric names (Appendix C.3/D.3).
    EvaluationProtocolVersion
);

/// Versioned reference to a plugin. `version` is part of run provenance and, for evaluation and reward, of the comparability key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginRef {
    /// Registered plugin identifier.
    pub id: PluginId,
    /// Plugin implementation version (semantic version string).
    pub version: String,
}

/// Execution backend of a run. CPU is the deterministic baseline; GPU is not benchmark grade for published scorecards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendKind {
    /// CPU execution path (deterministic baseline).
    Cpu,
    /// GPU execution path (fingerprinted, not verification-grade).
    Gpu,
}

/// Data modality declared by a dataset and carried on each sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Modality {
    /// Still imagery.
    Image,
    /// Video / frame sequences.
    Video,
    /// Natural-language text.
    Text,
    /// Tabular rows (e.g. CSV/TSV).
    Tabular,
    /// Annotated multi-channel analog / biosignal time series (e.g. ECG).
    TimeSeries,
    /// Combination of multiple modalities.
    Multimodal,
}

/// Dataset split assignment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Split {
    /// Training split.
    Train,
    /// Validation split.
    Val,
    /// Test/evaluation split.
    Test,
    /// Named custom split.
    Custom(String),
}

/// Trainer-side output types for `IRSample.target` and `PredictionRecord.output`, not `WrappedIOType`.
/// Each resolves to exactly one concrete binding per run, pinned in `RunSpec` at validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputType {
    /// Single-label classification. Status: exists.
    Class,
    /// Multi-label classification. Status: exists.
    ClassSet,
    /// Scalar regression. Status: exists.
    Scalar,
    /// Vector regression. Status: exists.
    Vector,
    /// Dense semantic segmentation mask. Status: exists (`SegmentedImageFrame`).
    SegmentationMask,
    /// 6DOF pose estimation. Status: exists (`PoseEstimationData` decoder present).
    Pose6Dof,
    /// Keypoint sets. Status: partial.
    Keypoints,
    /// Object-detection bounding-box set. Status: gap (new coder required, Appendix B.6).
    BboxSet,
}

/// Numeric quantization of the brain under test, part of its identity for comparability.
/// The authoritative configuration is the pinned `connectome_hash`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuantizationFingerprint {
    /// Coarse quantization level descriptor (e.g. `bit8`, `bit16`, `bit32`, `bit64`, `mixed`).
    pub level: String,
    /// Opaque, structured detail of the quantization configuration.
    pub details: serde_json::Value,
}

/// A scalar or list metadata value, serialized untagged as natural JSON.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MetadataValue {
    /// Boolean scalar.
    Bool(bool),
    /// Integer scalar.
    Int(i64),
    /// Floating-point scalar.
    Float(f64),
    /// String scalar.
    Text(String),
    /// Homogeneous or heterogeneous list of values.
    List(Vec<MetadataValue>),
}

/// Provenance and metadata map; `BTreeMap` keeps serialized key order deterministic.
pub type MetadataMap = BTreeMap<String, MetadataValue>;
