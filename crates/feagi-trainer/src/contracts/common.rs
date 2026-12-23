//! Shared primitives from [`feagi_dataset_contracts`], re-exported so `contracts::common::*` paths are unchanged.

pub use feagi_dataset_contracts::{
    BackendKind, ConnectomeHash, ContentHash, DatasetAssetId, DatasetVersionId, EvaluationProtocolVersion, GenomeVersionId, MetadataMap,
    MetadataValue, Modality, OutputType, PluginId, PluginRef, QuantizationFingerprint, RunId, SampleId, ScorecardId, Split, SplitId,
};
