//! `Scorecard` v1 — a portable, verifiable benchmark result bound to a connectome.
//!
//! A `Scorecard` is the Trainer's terminal evaluation artifact (ADR-012): a separate,
//! versioned record that *references* the brain under test (it never mutates a genome), so
//! one connectome can carry many scorecards — one per dataset/protocol — plus a history.
//!
//! It is generated **entirely locally and offline** by the open `feagi-trainer` crate from
//! the run inputs (the pinned connectome, the resolved `DatasetManifest`, the `RunSpec`
//! protocol) and the computed metrics; it performs no Composer/cloud I/O (ADR-006). The
//! `status`/`visibility` lifecycle fields live here so feagi-desktop + Composer can drive
//! publishing, Brain-Hub binding, and competitions/leaderboards *without changing the
//! Trainer* (ADR-012). Scorecards default to `status: self_reported`, `visibility: local`.
//!
//! Verification is by re-run: given the pinned `connectome_hash` + dataset version +
//! `evaluation_protocol_version`, any party can re-execute and confirm the metrics within
//! tolerance, at which point `status` becomes `verified` (ADR-003, ADR-012).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::common::{
    BackendKind, ConnectomeHash, ContentHash, DatasetAssetId, EvaluationProtocolVersion,
    GenomeVersionId, MetadataMap, PluginRef, QuantizationFingerprint, ScorecardId, SplitId,
};
use super::metric_stats::MetricStat;
use super::run_event::{ClassBreakdown, ConfusionSummary};
use super::verdict::Verdict;

/// Wire/format version of the `Scorecard` contract.
pub const SCHEMA_VERSION: u32 = 1;

/// Verification state of a scorecard's metrics (ADR-012).
///
/// A scorecard is `SelfReported` when produced by its author and becomes `Verified` only
/// when an independent re-run reproduces the metrics within tolerance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScorecardStatus {
    /// Produced locally by the run's author; not independently re-run.
    SelfReported,
    /// Reproduced by an independent re-run within tolerance.
    Verified,
}

/// How much of the planned split was actually run when the operator skipped the rest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScorecardSkip {
    /// Samples (or holds) the split planned to run.
    pub samples_planned: u64,
    /// Samples (or holds) submitted to FEAGI before the skip.
    pub samples_done: u64,
    /// Labeled detections that entered the metric pack.
    pub evaluated_samples: u64,
}

/// Publication state of a scorecard (ADR-012).
///
/// Scorecards are generated and stored locally by default. Publishing is a distinct,
/// user-triggered action owned by feagi-desktop + Composer (with a public-genome
/// prerequisite); the Trainer never publishes and never sets this beyond `Local`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScorecardVisibility {
    /// Private to the local artifact store (default).
    Local,
    /// Published (set by desktop/Composer, bound to a public genome identity).
    Published,
}

/// Fingerprint of the execution environment that produced the metrics (ADR-003).
///
/// CPU is the deterministic verification baseline; GPU is recorded as a fingerprint only and
/// is not verification-grade for published scorecards. Crate/version fields anchor the
/// software identity used for the run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackendFingerprint {
    /// Execution backend used for the run.
    pub backend: BackendKind,
    /// Human-readable backend descriptor (e.g. `x86_64-cpu`).
    pub descriptor: String,
    /// Quantization configuration fingerprint, if the brain under test is quantized.
    pub quantization: Option<QuantizationFingerprint>,
    /// `feagi-trainer` crate version that produced the scorecard.
    pub trainer_version: String,
    /// `feagi-core` version of the runtime under test.
    pub feagi_core_version: String,
}

/// A portable, verifiable benchmark result bound to a connectome (ADR-012).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Scorecard {
    /// Wire/format version; must equal [`SCHEMA_VERSION`].
    pub schema_version: u32,
    /// Identity of this scorecard record.
    pub scorecard_id: ScorecardId,
    /// Pinned, re-runnable connectome under test — the verification anchor (ADR-003).
    pub connectome_hash: ConnectomeHash,
    /// Optional lineage reference to the source genome version.
    pub genome_version_id: Option<GenomeVersionId>,
    /// Genome schema version the pinned `connectome_hash` / `genome_version_id` were authored
    /// under. Lifted verbatim from [`RunSpec::genome_schema_version`]; see that field for the
    /// as-authored vs as-executed policy. A hash is only unambiguous when paired with the
    /// schema version it was computed under, since the genome's serialized form (and thus its
    /// signature hashes) evolves with the schema. Optional + additive (ADR-006).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genome_schema_version: Option<u32>,
    /// Stable asset id of the dataset scored against (resolves locally now — ADR-012).
    pub dataset_asset_id: DatasetAssetId,
    /// Human-facing dataset version string the score is bound to.
    pub dataset_version: String,
    /// Content hash binding the score to exact dataset bytes/labels.
    pub dataset_content_hash: ContentHash,
    /// Evaluation protocol semantics version (episode/aggregation/threshold policy).
    pub evaluation_protocol_version: EvaluationProtocolVersion,
    /// Metric pack that computed the metrics.
    pub metric_pack: PluginRef,
    /// Split the score was computed over.
    pub split_id: SplitId,
    /// Execution-environment fingerprint that produced the metrics.
    pub backend_fingerprint: BackendFingerprint,
    /// Computed metric values (deterministically ordered). For a multi-seed run these are the
    /// per-metric means (the point estimates); for a single run they are that run's values.
    pub metrics: BTreeMap<String, f64>,
    /// Per-class correct counts for a single-label classification score.
    ///
    /// Empty for every other task. Older scorecards omit the field and load as empty
    /// (additive, ADR-006). The results table reads this; it is not part of the
    /// verification identity.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub class_breakdown: Vec<ClassBreakdown>,
    /// Sparse confusion matrix of a single-label classification score. Older scorecards omit
    /// it and load without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confusion: Option<ConfusionSummary>,
    /// Per-metric distribution across N-seed repeats (mean/stddev/confidence interval).
    ///
    /// Present only for multi-seed runs; omitted (and absent from the wire form) for single
    /// runs so the contract stays backward-compatible (additive evolution, ADR-006). The `n`
    /// and `confidence_level` inside each [`MetricStat`] record the repeat provenance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric_stats: Option<BTreeMap<String, MetricStat>>,
    /// Verification state of the metrics.
    pub status: ScorecardStatus,
    /// Publication state (Trainer emits `Local`; desktop/Composer may publish).
    pub visibility: ScorecardVisibility,
    /// Present when the operator ended the split before every planned sample ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip: Option<ScorecardSkip>,
    /// Wall-clock duration of this phase, in milliseconds.
    ///
    /// Stamped by the host after the rollout returns. It is a measurement of one execution,
    /// not part of the verification identity: a re-run can match the metrics with a different
    /// duration. Absent on scorecards produced before this field existed (ADR-006).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<u64>,
    /// Seed of the random subset a capped split was scored on.
    ///
    /// Absent when the split ran whole or kept its first samples. Re-running with this seed and
    /// the same cap scores the same samples (ADR-003).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_draw_seed: Option<u64>,
    /// Pass verdict of the unassisted test phase against a stated bar. Absent when no bar was
    /// given, the phase is not a test phase, or too few attempts ran (unmeasured). Older
    /// scorecards omit it (ADR-006).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<Verdict>,
    /// Free-form, deterministically ordered metadata.
    pub metadata: MetadataMap,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn iris_scorecard() -> Scorecard {
        let mut metrics = BTreeMap::new();
        metrics.insert("accuracy".to_string(), 0.9667);
        metrics.insert("macro_f1".to_string(), 0.9655);
        Scorecard {
            schema_version: SCHEMA_VERSION,
            scorecard_id: ScorecardId("sc-0001".to_string()),
            connectome_hash: ConnectomeHash("sha256:connectome".to_string()),
            genome_version_id: None,
            genome_schema_version: Some(3),
            dataset_asset_id: DatasetAssetId("local:iris".to_string()),
            dataset_version: "1.0.0".to_string(),
            dataset_content_hash: ContentHash("sha256:abc".to_string()),
            evaluation_protocol_version: EvaluationProtocolVersion("clf-v1".to_string()),
            metric_pack: PluginRef {
                id: super::super::common::PluginId("classification".to_string()),
                version: "1.0.0".to_string(),
            },
            split_id: SplitId("test".to_string()),
            backend_fingerprint: BackendFingerprint {
                backend: BackendKind::Cpu,
                descriptor: "x86_64-cpu".to_string(),
                quantization: None,
                trainer_version: env!("CARGO_PKG_VERSION").to_string(),
                feagi_core_version: "0.0.12".to_string(),
            },
            metrics,
            class_breakdown: Vec::new(),
            confusion: None,
            metric_stats: None,
            status: ScorecardStatus::SelfReported,
            visibility: ScorecardVisibility::Local,
            skip: None,
            elapsed_ms: None,
            sample_draw_seed: None,
            verdict: None,
            metadata: BTreeMap::new(),
        }
    }

    #[test]
    fn scorecard_json_without_verdict_deserializes() {
        let card = iris_scorecard();
        let json = serde_json::to_string(&card).expect("serialize");
        assert!(!json.contains("verdict"));
        let restored: Scorecard = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(restored.verdict, None);
    }

    #[test]
    fn schema_version_is_pinned() {
        assert_eq!(iris_scorecard().schema_version, SCHEMA_VERSION);
    }

    #[test]
    fn defaults_are_local_and_self_reported() {
        let card = iris_scorecard();
        assert_eq!(card.status, ScorecardStatus::SelfReported);
        assert_eq!(card.visibility, ScorecardVisibility::Local);
    }

    #[test]
    fn json_round_trip_preserves_scorecard() {
        let card = iris_scorecard();
        let json = serde_json::to_string(&card).expect("serialize");
        let restored: Scorecard = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(card, restored);
    }

    #[test]
    fn genome_schema_version_is_omitted_and_tolerated_when_absent() {
        // Additive evolution (ADR-006): a scorecard whose genome schema version is unknown must
        // not emit the field, and an older wire form lacking it must still deserialize.
        let mut card = iris_scorecard();
        assert_eq!(card.genome_schema_version, Some(3));
        card.genome_schema_version = None;
        let json = serde_json::to_string(&card).expect("serialize");
        assert!(!json.contains("genome_schema_version"));
        let restored: Scorecard = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(restored.genome_schema_version, None);
    }

    #[test]
    fn metric_stats_is_omitted_when_absent() {
        // Backward compatibility: a single-run scorecard must not emit the new field, and an old
        // wire form lacking it must still deserialize (additive evolution, ADR-006).
        let card = iris_scorecard();
        let json = serde_json::to_string(&card).expect("serialize");
        assert!(!json.contains("metric_stats"));
        let restored: Scorecard = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(restored.metric_stats, None);
    }

    #[test]
    fn metric_stats_round_trips_when_present() {
        let mut card = iris_scorecard();
        let mut stats = BTreeMap::new();
        stats.insert(
            "accuracy".to_string(),
            MetricStat {
                n: 5,
                mean: 0.9,
                stddev: 0.05,
                ci_low: 0.84,
                ci_high: 0.96,
                confidence_level: 0.95,
            },
        );
        card.metric_stats = Some(stats);
        let json = serde_json::to_string(&card).expect("serialize");
        assert!(json.contains("metric_stats"));
        let restored: Scorecard = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(card, restored);
    }

    #[test]
    fn sample_draw_seed_is_omitted_when_absent_and_round_trips_when_present() {
        let card = iris_scorecard();
        assert!(!serde_json::to_string(&card)
            .expect("serialize")
            .contains("sample_draw_seed"));
        let mut drawn = card;
        drawn.sample_draw_seed = Some(4_000_000_007);
        let json = serde_json::to_string(&drawn).expect("serialize");
        assert!(json.contains("\"sample_draw_seed\":4000000007"));
        let restored: Scorecard = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(restored.sample_draw_seed, Some(4_000_000_007));
    }

    #[test]
    fn class_breakdown_is_omitted_when_empty_and_round_trips_when_present() {
        let card = iris_scorecard();
        let json = serde_json::to_string(&card).expect("serialize");
        assert!(!json.contains("class_breakdown"));
        let restored: Scorecard = serde_json::from_str(&json).expect("deserialize");
        assert!(restored.class_breakdown.is_empty());

        let mut counted = card;
        counted.class_breakdown = vec![ClassBreakdown {
            class_id: 3,
            label: "3".to_string(),
            correct: 8,
            total: 10,
            no_answer: 2,
            tied: 1,
        }];
        let counted_json = serde_json::to_string(&counted).expect("serialize");
        assert!(counted_json.contains("\"class_breakdown\""));
        let restored: Scorecard = serde_json::from_str(&counted_json).expect("deserialize");
        assert_eq!(restored.class_breakdown, counted.class_breakdown);

        // A scorecard written before the confusion matrix existed loads without one.
        assert!(!json.contains("confusion"));
        assert!(restored.confusion.is_none());
        let mut with_matrix = counted.clone();
        with_matrix.confusion = Some(ConfusionSummary {
            class_ids: vec![3],
            labels: vec!["3".to_string()],
            cells: vec![[0, 0, 8]],
            no_answer: vec![1],
            tied: vec![1],
        });
        let matrix_json = serde_json::to_string(&with_matrix).expect("serialize");
        let back: Scorecard = serde_json::from_str(&matrix_json).expect("deserialize");
        assert_eq!(back.confusion, with_matrix.confusion);

        // A breakdown row written before `no_answer` existed still loads, with zero.
        let old: ClassBreakdown =
            serde_json::from_str(r#"{"class_id":1,"label":"1","correct":3,"total":4}"#)
                .expect("deserialize old row");
        assert_eq!(old.no_answer, 0);
    }

    #[test]
    fn elapsed_ms_is_omitted_when_absent_and_round_trips_when_present() {
        let card = iris_scorecard();
        let json = serde_json::to_string(&card).expect("serialize");
        assert!(!json.contains("elapsed_ms"));
        let restored: Scorecard = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(restored.elapsed_ms, None);

        let mut timed = card;
        timed.elapsed_ms = Some(12_500);
        let timed_json = serde_json::to_string(&timed).expect("serialize");
        assert!(timed_json.contains("\"elapsed_ms\":12500"));
        let restored: Scorecard = serde_json::from_str(&timed_json).expect("deserialize");
        assert_eq!(restored.elapsed_ms, Some(12_500));
    }

    #[test]
    fn skip_is_omitted_when_absent() {
        let card = iris_scorecard();
        let json = serde_json::to_string(&card).expect("serialize");
        assert!(!json.contains("\"skip\""));
        let restored: Scorecard = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(restored.skip, None);
    }

    #[test]
    fn skip_round_trips_when_present() {
        let mut card = iris_scorecard();
        card.skip = Some(ScorecardSkip {
            samples_planned: 100,
            samples_done: 12,
            evaluated_samples: 12,
        });
        let json = serde_json::to_string(&card).expect("serialize");
        assert!(json.contains("\"skip\""));
        let restored: Scorecard = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(card, restored);
    }
}
