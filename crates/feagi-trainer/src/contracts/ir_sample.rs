//! `IRSample` v1: the canonical form adapters produce and encoders turn into FEAGI sensory payloads.

use serde::{Deserialize, Serialize};

use super::common::{DatasetVersionId, MetadataMap, Modality, OutputType, SampleId, Split};

/// Wire/format version of the `IRSample` contract.
pub const SCHEMA_VERSION: u32 = 1;

/// Optional spatial frame for structured targets; the coder's properties hold the real transform, this is for evaluation alignment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoordinateFrame {
    /// Identifier of the coordinate frame (e.g. image pixel frame, world frame).
    pub frame_id: String,
    /// Opaque frame properties mirrored from the coder configuration.
    pub properties: serde_json::Value,
}

/// The typed payload of a sample; new kinds are added additively.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Payload {
    /// One tabular row as an ordered vector of numeric features (e.g. IRIS).
    Tabular(Vec<f64>),
    /// A text document/sequence.
    Text(String),
    /// Raw bytes (e.g. an encoded image), interpreted per modality + adapter.
    Bytes(Vec<u8>),
    /// A window of analog samples, interleaved, length `channel_ids.len() * time_points`; physical units or `[0, 1]` for min-max.
    TimeSeries {
        /// Sampling rate of the window in Hz (provenance; encoding uses `samples` only).
        sample_rate_hz: f64,
        /// Stream ids in interleave order.
        channel_ids: Vec<String>,
        /// Analog samples, interleaved by time then channel.
        samples: Vec<f64>,
        /// Inclusive sample indices at which to collect the Misc OPU (stream infer).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hold_ends: Option<Vec<HoldEnd>>,
    },
}

/// One stream-infer score point (end of the 90+1+180 hold for an annotation).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoldEnd {
    /// Inclusive index into `TimeSeries.samples` (single-stream, one value per tick).
    pub sample_index: u64,
    /// Ground-truth class at this hold.
    pub class_id: u32,
}

/// Typed ground truth, selected by `OutputType`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TypedTarget {
    /// Single-label class target.
    Class {
        /// Zero-based class index.
        class_id: u32,
        /// Optional human-readable class label.
        label: Option<String>,
    },
    /// Multi-label class target (set of class indices).
    ClassSet(Vec<u32>),
    /// Dense per-pixel class-id mask (row-major, length = width * height).
    SegmentationMask {
        /// Mask width in pixels.
        width: u32,
        /// Mask height in pixels.
        height: u32,
        /// Per-pixel class ids aligned to `(x, y)` row-major order.
        labels: Vec<u8>,
        /// Optional ignore label (e.g. Cityscapes `255`); excluded from metrics/reward.
        ignore_label: Option<u8>,
    },
    /// Scalar regression target.
    Scalar(f64),
    /// Vector regression target.
    Vector(Vec<f64>),
}

/// Canonical intermediate representation of a single dataset sample (design Section 5.3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IRSample {
    /// Wire/format version; must equal [`SCHEMA_VERSION`].
    pub schema_version: u32,
    /// Stable id of this sample within its dataset version.
    pub sample_id: SampleId,
    /// Dataset version this sample belongs to.
    pub dataset_version_id: DatasetVersionId,
    /// Split assignment.
    pub split: Split,
    /// Sample modality.
    pub modality: Modality,
    /// Typed payload.
    pub payload: Payload,
    /// Typed target, or `None` for unlabeled samples.
    pub target: Option<TypedTarget>,
    /// Structured-output task type for this sample.
    pub output_type: OutputType,
    /// Optional spatial frame for structured targets, for evaluation alignment only.
    pub coordinate_frame: Option<CoordinateFrame>,
    /// Optional acquisition timestamp, Unix epoch milliseconds.
    pub timestamp: Option<i64>,
    /// Free-form, deterministically ordered metadata.
    pub metadata: MetadataMap,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn iris_sample() -> IRSample {
        IRSample {
            schema_version: SCHEMA_VERSION,
            sample_id: SampleId("iris-0001".to_string()),
            dataset_version_id: DatasetVersionId("iris@1".to_string()),
            split: Split::Train,
            modality: Modality::Tabular,
            payload: Payload::Tabular(vec![5.1, 3.5, 1.4, 0.2]),
            target: Some(TypedTarget::Class {
                class_id: 0,
                label: Some("setosa".to_string()),
            }),
            output_type: OutputType::Class,
            coordinate_frame: None,
            timestamp: None,
            metadata: BTreeMap::new(),
        }
    }

    #[test]
    fn schema_version_is_pinned() {
        assert_eq!(iris_sample().schema_version, SCHEMA_VERSION);
    }

    #[test]
    fn json_round_trip_preserves_sample() {
        let sample = iris_sample();
        let json = serde_json::to_string(&sample).expect("serialize");
        let restored: IRSample = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(sample, restored);
    }

    #[test]
    fn unlabeled_sample_has_no_target() {
        let mut sample = iris_sample();
        sample.target = None;
        let json = serde_json::to_string(&sample).expect("serialize");
        let restored: IRSample = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(restored.target, None);
    }
}
