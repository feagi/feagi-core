//! Run configuration bundle + plugin resolution for the CLI (plan Phase 1e).
//!
//! A [`RunSpec`] alone cannot drive a run: it is immutable provenance and intentionally omits
//! the dataset bytes, the encoder/decoder *binding profiles* (cortical-area ids, bins), the
//! transport endpoints (kept out of provenance — see [`ExecutionMode::Remote`]), and the
//! locally-unknowable scorecard fields (backend descriptor, `feagi-core` version). [`RunConfig`]
//! is the operator-supplied bundle that closes those gaps so `main.rs` can load one file and
//! produce a [`Scorecard`].
//!
//! Plugin resolution is by *exact id match* against this crate's built-in plugin set
//! ([`validate_supported`](RunConfig::validate_supported)); an unknown selector is an explicit
//! error, never a silent fallback. The offline half of the pipeline (ingest + plan + provenance
//! derivation) is runtime-independent and unit-tested here; the closed-loop execution is
//! feature-gated behind `remote-runtime` because the only concrete runtime drives a live FEAGI.

use serde::{Deserialize, Serialize};

use crate::adapters::{
    HillenbrandVowelsAdapter, HillenbrandVowelsConfig, ImageFolderClassificationAdapter,
    ImageFolderClassificationConfig, ImageFolderSegmentationAdapter, ImageFolderSegmentationConfig,
    TabularCsvAdapter, TabularCsvConfig, TimeSeriesPackageAdapter, TimeSeriesPackageConfig,
};
use crate::binding::profile::{DecoderBindingProfile, EncoderBindingProfile};
use crate::contracts::{
    BackendFingerprint, DatasetManifest, IRSample, RunSpec, ScorecardId, ScorecardStatus,
    ScorecardVisibility,
};
use crate::error::TrainerError;
use crate::executor::{ExecutorConfig, ScorecardProvenance};
use crate::metrics::{ClassificationMetricPack, SegmentationMetricPack};
use crate::planned_samples::PlannedSamples;
use crate::plugins::{AdapterPlugin, DatasetSource, SamplerPlugin};
use crate::samplers::{SequentialSampler, ShuffledSampler};

/// Reward-policy plugin id the CLI resolves to [`PainPleasureReward`](crate::binding::PainPleasureReward).
pub const SUPPORTED_REWARD_ID: &str = "reward.pain_pleasure";
/// Reward-policy plugin id for labeled dataset runs that do not inject affect.
pub const SUPPORTED_NONE_REWARD_ID: &str = crate::binding::reward::NoAffectReward::PLUGIN_ID;
/// Encoder coder id the CLI resolves to [`PopulationEncoder`](crate::binding::PopulationEncoder).
pub const SUPPORTED_ENCODER_CODER_ID: &str = "percentage_encoder";
/// Encoder coder id the CLI resolves to [`MiscStreamEncoder`](crate::binding::MiscStreamEncoder).
pub const SUPPORTED_MISC_STREAM_ENCODER_CODER_ID: &str = "misc_data_encoder";
/// Encoder coder id the CLI resolves to [`ImageFrameEncoder`](crate::binding::ImageFrameEncoder).
pub const SUPPORTED_IMAGE_ENCODER_CODER_ID: &str = "image_encoder";
/// Decoder coder id the CLI resolves to [`ClassDecoder`](crate::binding::ClassDecoder).
pub const SUPPORTED_DECODER_CODER_ID: &str = "percentage_decoder";
/// Decoder coder id the CLI resolves to [`MiscClassDecoder`](crate::binding::MiscClassDecoder).
pub const SUPPORTED_MISC_CLASS_DECODER_CODER_ID: &str = "misc_data_class_decoder";
/// Decoder coder id the CLI resolves to [`SegmentationMaskDecoder`](crate::binding::SegmentationMaskDecoder).
pub const SUPPORTED_SEGMENTATION_DECODER_CODER_ID: &str = "misc_data_decoder";

/// Adapter-specific dataset configuration (untagged for backward-compatible tabular JSON).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DatasetAdapterConfig {
    /// Tabular CSV layout (`has_header` + `feature_columns` discriminates this variant).
    Tabular(TabularCsvConfig),
    /// Image-folder semantic segmentation layout (`layout` discriminates this variant).
    ImageFolder(ImageFolderSegmentationConfig),
    /// Image-folder classification layout (`image_schema` discriminates this variant).
    ImageClassification(ImageFolderClassificationConfig),
    /// Annotated analog time series (`source_kind` discriminates this variant).
    TimeSeries(TimeSeriesPackageConfig),
    /// Hillenbrand vowel tokens (`speaker_groups` discriminates this variant).
    Hillenbrand(HillenbrandVowelsConfig),
}

/// Where the dataset bytes come from and how the adapter parses them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DatasetInput {
    /// Filesystem path the dataset bytes are read from (platform-agnostic; resolved by the CLI).
    pub path: String,
    /// Adapter-specific configuration.
    pub adapter: DatasetAdapterConfig,
}

/// Scorecard provenance the executor cannot derive locally and the operator must supply.
///
/// Dataset asset id/version/content-hash are *not* here — they are derived from the resolved
/// [`DatasetManifest`]. These fields describe the execution environment, which only the operator
/// knows for a remote brain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScorecardInput {
    /// Identity to assign the produced scorecard.
    pub scorecard_id: ScorecardId,
    /// Human-readable backend descriptor (e.g. `aarch64-cpu`).
    pub backend_descriptor: String,
    /// `feagi-core` version of the runtime under test.
    pub feagi_core_version: String,
}

/// The complete operator-supplied bundle needed to execute a run and emit a [`Scorecard`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunConfig {
    /// Immutable run specification (provenance + selector ids).
    pub run_spec: RunSpec,
    /// Dataset source + adapter configuration.
    pub dataset: DatasetInput,
    /// Resolved sensory-side binding profile (target IPU area, channels, scheme).
    pub encoder_profile: EncoderBindingProfile,
    /// Resolved motor-side binding profile (source OPU area, class count, bins).
    pub decoder_profile: DecoderBindingProfile,
    /// Per-run executor tuning (ticks per sample and silence bursts between samples).
    pub executor: ExecutorConfig,
    /// Trainer-injected affect magnitude in `[0.0, 1.0]`. Absent on labeled dataset runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reward_magnitude: Option<f64>,
    /// `synaptic.reward` modulator instance ids that receive trainer reward. The sign of each
    /// modulator's magnitude decides its channel: Pleasure stimulates the drivers of positive
    /// ones, Pain the drivers of negative ones (resolved with
    /// [`RewardTargets::resolve`](crate::binding::RewardTargets::resolve) at run start). Empty
    /// keeps the core Pain/Pleasure areas. Labeled dataset runs must leave it empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reward_modulator_ids: Vec<String>,
    /// Mean-IoU threshold for segmentation overlap reward in `[0.0, 1.0]`.
    #[serde(default)]
    pub segmentation_iou_threshold: Option<f64>,
    /// Locally-unknowable scorecard provenance fields.
    pub scorecard: ScorecardInput,
    /// Audio-imitation phase, reward, and spectral score. Required for the Hillenbrand
    /// adapter and rejected for every other adapter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_imitation: Option<crate::audio_imitation_session::AudioImitationSession>,
    /// Optional pass bar for the unassisted test phase: `{behavior_id, bar}`. Absent: balance
    /// tasks use their own settings, other tasks emit no verdict.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<crate::contracts::VerdictRequest>,
}

impl RunConfig {
    /// Parses a [`RunConfig`] from JSON, mapping serde errors to [`TrainerError::Config`].
    pub fn from_json(json: &str) -> Result<Self, TrainerError> {
        serde_json::from_str(json)
            .map_err(|e| TrainerError::Config(format!("invalid run config json: {e}")))
    }

    /// Labeled runs teach with the label; the trainer injects no reward there.
    fn reject_trainer_reward(&self) -> Result<(), TrainerError> {
        if self.reward_magnitude.is_some() {
            return Err(TrainerError::Config(
                "labeled runs must not set reward_magnitude; trainer does not inject Pain/Pleasure"
                    .to_string(),
            ));
        }
        if !self.reward_modulator_ids.is_empty() {
            return Err(TrainerError::Config(
                "labeled runs must not set reward_modulator_ids; trainer does not inject reward"
                    .to_string(),
            ));
        }
        Ok(())
    }

    /// Verifies every selector named by the run spec is supported by the CLI's built-in plugin
    /// set, returning an explicit [`TrainerError::Config`] on the first unsupported selector.
    ///
    /// This intentionally does not check the execution mode — planning is runtime-independent;
    /// the execution path validates the mode separately.
    pub fn validate_supported(&self) -> Result<(), TrainerError> {
        let spec = &self.run_spec;
        let check = |label: &str, actual: &str, expected: &str| -> Result<(), TrainerError> {
            if actual != expected {
                return Err(TrainerError::Config(format!(
                    "unsupported {label} '{actual}' (the CLI supports only '{expected}')"
                )));
            }
            Ok(())
        };

        self.sampler_order_check()?;
        if self.audio_imitation.is_some()
            && spec.adapter.id.0 != HillenbrandVowelsAdapter::PLUGIN_ID
        {
            return Err(TrainerError::Config(
                "audio_imitation is only valid when the adapter is hillenbrand_vowels".to_string(),
            ));
        }

        match spec.adapter.id.0.as_str() {
            TabularCsvAdapter::PLUGIN_ID => {
                check(
                    "metric pack",
                    &spec.metric_pack.id.0,
                    ClassificationMetricPack::PLUGIN_ID,
                )?;
                check(
                    "reward policy",
                    &spec.reward_policy.plugin.id.0,
                    SUPPORTED_NONE_REWARD_ID,
                )?;
                self.reject_trainer_reward()?;
                check(
                    "encoder coder",
                    &spec.binding.encoder.coder_id,
                    SUPPORTED_ENCODER_CODER_ID,
                )?;
                check(
                    "decoder coder",
                    &spec.binding.decoder.coder_id,
                    SUPPORTED_DECODER_CODER_ID,
                )?;
            }
            ImageFolderClassificationAdapter::PLUGIN_ID => {
                check(
                    "metric pack",
                    &spec.metric_pack.id.0,
                    ClassificationMetricPack::PLUGIN_ID,
                )?;
                check(
                    "reward policy",
                    &spec.reward_policy.plugin.id.0,
                    SUPPORTED_NONE_REWARD_ID,
                )?;
                self.reject_trainer_reward()?;
                check(
                    "encoder coder",
                    &spec.binding.encoder.coder_id,
                    SUPPORTED_IMAGE_ENCODER_CODER_ID,
                )?;
                check(
                    "decoder coder",
                    &spec.binding.decoder.coder_id,
                    SUPPORTED_MISC_CLASS_DECODER_CODER_ID,
                )?;
                let teacher = self.encoder_profile.teacher.as_ref().ok_or_else(|| {
                    TrainerError::Config(
                        "image classification requires encoder_profile.teacher".to_string(),
                    )
                })?;
                teacher.validate()?;
                if teacher.class_count != self.decoder_profile.class_count {
                    return Err(TrainerError::Config(format!(
                        "image classification teacher class_count {} does not match decoder class_count {}",
                        teacher.class_count, self.decoder_profile.class_count
                    )));
                }
                if self.segmentation_iou_threshold.is_some() {
                    return Err(TrainerError::Config(
                        "image classification must not set segmentation_iou_threshold".to_string(),
                    ));
                }
            }
            ImageFolderSegmentationAdapter::PLUGIN_ID => {
                check(
                    "metric pack",
                    &spec.metric_pack.id.0,
                    SegmentationMetricPack::PLUGIN_ID,
                )?;
                check(
                    "reward policy",
                    &spec.reward_policy.plugin.id.0,
                    SUPPORTED_NONE_REWARD_ID,
                )?;
                self.reject_trainer_reward()?;
                check(
                    "encoder coder",
                    &spec.binding.encoder.coder_id,
                    SUPPORTED_IMAGE_ENCODER_CODER_ID,
                )?;
                check(
                    "decoder coder",
                    &spec.binding.decoder.coder_id,
                    SUPPORTED_SEGMENTATION_DECODER_CODER_ID,
                )?;
                if self.segmentation_iou_threshold.is_none() {
                    return Err(TrainerError::Config(
                        "segmentation runs require segmentation_iou_threshold".to_string(),
                    ));
                }
                if let Some(threshold) = self.segmentation_iou_threshold {
                    if !(0.0..=1.0).contains(&threshold) {
                        return Err(TrainerError::Config(format!(
                            "segmentation_iou_threshold must be in [0.0, 1.0], got {threshold}"
                        )));
                    }
                }
            }
            TimeSeriesPackageAdapter::PLUGIN_ID => {
                check(
                    "metric pack",
                    &spec.metric_pack.id.0,
                    ClassificationMetricPack::PLUGIN_ID,
                )?;
                check(
                    "reward policy",
                    &spec.reward_policy.plugin.id.0,
                    SUPPORTED_NONE_REWARD_ID,
                )?;
                self.reject_trainer_reward()?;
                if self.encoder_profile.stream.is_some() {
                    check(
                        "encoder coder",
                        &spec.binding.encoder.coder_id,
                        SUPPORTED_MISC_STREAM_ENCODER_CODER_ID,
                    )?;
                    check(
                        "decoder coder",
                        &spec.binding.decoder.coder_id,
                        SUPPORTED_MISC_CLASS_DECODER_CODER_ID,
                    )?;
                    if let Some(stream) = &self.encoder_profile.stream {
                        stream.validate()?;
                    }
                    match &self.encoder_profile.scheme {
                        crate::binding::EncodingScheme::Value => {}
                        crate::binding::EncodingScheme::PopulationSingleSpike { .. } => {
                            let DatasetAdapterConfig::TimeSeries(series) = &self.dataset.adapter
                            else {
                                return Err(TrainerError::Config(
                                    "stream presentation requires a time-series dataset"
                                        .to_string(),
                                ));
                            };
                            if series.normalize
                                != crate::adapters::TimeSeriesNormalize::MinMaxDataset
                            {
                                return Err(TrainerError::Config(
                                    "population code on a sequential time series requires normalize min_max_dataset"
                                        .to_string(),
                                ));
                            }
                        }
                        other => {
                            return Err(TrainerError::Config(format!(
                                "stream presentation does not support encoding scheme '{}'",
                                other.name()
                            )));
                        }
                    }
                } else {
                    check(
                        "encoder coder",
                        &spec.binding.encoder.coder_id,
                        SUPPORTED_ENCODER_CODER_ID,
                    )?;
                    let decoder_id = spec.binding.decoder.coder_id.as_str();
                    if decoder_id != SUPPORTED_DECODER_CODER_ID
                        && decoder_id != SUPPORTED_MISC_CLASS_DECODER_CODER_ID
                    {
                        return Err(TrainerError::Config(format!(
                            "unsupported decoder coder '{decoder_id}' for snapshot presentation (the CLI supports only '{SUPPORTED_DECODER_CODER_ID}' or '{SUPPORTED_MISC_CLASS_DECODER_CODER_ID}')"
                        )));
                    }
                    let teacher = self.encoder_profile.teacher.as_ref().ok_or_else(|| {
                        TrainerError::Config(
                            "ECG snapshot requires encoder_profile.teacher so the class IPU is created and written"
                                .to_string(),
                        )
                    })?;
                    teacher.validate()?;
                    if teacher.class_count != self.decoder_profile.class_count {
                        return Err(TrainerError::Config(format!(
                            "snapshot teacher class_count {} does not match decoder class_count {}",
                            teacher.class_count, self.decoder_profile.class_count
                        )));
                    }
                    if let DatasetAdapterConfig::TimeSeries(ts) = &self.dataset.adapter {
                        if ts.normalize == crate::adapters::TimeSeriesNormalize::None
                            && !matches!(
                                self.encoder_profile.scheme,
                                crate::binding::EncodingScheme::Value
                            )
                        {
                            return Err(TrainerError::Config(
                                "time-series normalize=none requires encoding scheme 'value'"
                                    .to_string(),
                            ));
                        }
                    }
                }
            }
            HillenbrandVowelsAdapter::PLUGIN_ID => {
                let DatasetAdapterConfig::Hillenbrand(vowels) = &self.dataset.adapter else {
                    return Err(TrainerError::Config(
                        "hillenbrand_vowels requires a Hillenbrand dataset adapter".to_string(),
                    ));
                };
                vowels.validate().map_err(TrainerError::Config)?;
                let task = self.audio_imitation.as_ref().ok_or_else(|| {
                    TrainerError::Config(
                        "hillenbrand_vowels requires audio_imitation (schedule, reward, score, body_source_id)"
                            .to_string(),
                    )
                })?;
                task.reward.validate()?;
                if task.body_source_id.trim().is_empty() {
                    return Err(TrainerError::Config(
                        "audio_imitation.body_source_id must be non-empty".to_string(),
                    ));
                }
                for (label, seconds) in [
                    ("target_s", task.schedule.target_s),
                    ("gap_s", task.schedule.gap_s),
                    ("attempt_s", task.schedule.attempt_s),
                    ("rest_s", task.schedule.rest_s),
                ] {
                    if !seconds.is_finite() || seconds <= 0.0 {
                        return Err(TrainerError::Config(format!(
                            "audio_imitation.schedule.{label} must be a finite value > 0"
                        )));
                    }
                }
                check(
                    "metric pack",
                    &spec.metric_pack.id.0,
                    crate::audio_imitation_session::AUDIO_IMITATION_METRIC_PACK_ID,
                )?;
                check(
                    "reward policy",
                    &spec.reward_policy.plugin.id.0,
                    SUPPORTED_NONE_REWARD_ID,
                )?;
                self.reject_trainer_reward()?;
                check(
                    "encoder coder",
                    &spec.binding.encoder.coder_id,
                    SUPPORTED_MISC_STREAM_ENCODER_CODER_ID,
                )?;
                check(
                    "decoder coder",
                    &spec.binding.decoder.coder_id,
                    SUPPORTED_MISC_CLASS_DECODER_CODER_ID,
                )?;
                if self.segmentation_iou_threshold.is_some() {
                    return Err(TrainerError::Config(
                        "audio imitation must not set segmentation_iou_threshold".to_string(),
                    ));
                }
            }
            other => {
                return Err(TrainerError::Config(format!(
                    "unsupported adapter '{other}'"
                )));
            }
        }
        Ok(())
    }

    /// Indexes the dataset and plans the deterministic visit order.
    ///
    /// Image-folder plans keep paths only; pixels are decoded on each visit. Tables and ECG
    /// still materialize the split because those samples are small analog/tabular rows.
    pub fn plan(
        &self,
        source: &DatasetSource,
    ) -> Result<(DatasetManifest, PlannedSamples), TrainerError> {
        self.plan_with_progress(source, |_, _, _| {})
    }

    /// Same as [`Self::plan`], reporting index stages to `on_progress`.
    pub fn plan_with_progress<F>(
        &self,
        source: &DatasetSource,
        on_progress: F,
    ) -> Result<(DatasetManifest, PlannedSamples), TrainerError>
    where
        F: Fn(&str, Option<u64>, Option<u64>) + Send + Sync + 'static,
    {
        let progress = std::sync::Arc::new(on_progress);
        match &self.dataset.adapter {
            DatasetAdapterConfig::Tabular(config) => {
                progress("Loading table rows", None, None);
                let adapter = TabularCsvAdapter::new(config.clone());
                let (manifest, samples) =
                    Self::plan_with_adapter(&adapter, source, &self.run_spec.split_id)?;
                progress("Ordering samples", None, None);
                Ok((manifest, self.order_memory_samples(samples)))
            }
            DatasetAdapterConfig::ImageClassification(config) => {
                progress("Scanning classified images", None, None);
                let adapter = ImageFolderClassificationAdapter::new(config.clone());
                let (manifest, images) = adapter.index(source)?;
                let report = adapter.validate(&manifest)?;
                if !report.passed {
                    return Err(TrainerError::Validation(format!(
                        "dataset failed validation: {}",
                        report.issues.join("; ")
                    )));
                }
                progress("Ordering samples", None, None);
                let order = self.sampler_plan(images.len());
                let version_id = manifest.dataset_version_id.clone();
                Ok((
                    manifest,
                    PlannedSamples::from_image_classification(adapter, images, version_id, order)?,
                ))
            }
            DatasetAdapterConfig::ImageFolder(config) => {
                progress("Scanning image/mask pairs", None, None);
                let adapter = ImageFolderSegmentationAdapter::new(config.clone());
                let (manifest, pairs) = adapter.index(source)?;
                let report = adapter.validate(&manifest)?;
                if !report.passed {
                    return Err(TrainerError::Validation(format!(
                        "dataset failed validation: {}",
                        report.issues.join("; ")
                    )));
                }
                let pair_count = pairs.len() as u64;
                progress(
                    "Scanning image/mask pairs",
                    Some(pair_count),
                    Some(pair_count),
                );
                progress("Ordering samples", None, None);
                let order = self.sampler_plan(pairs.len());
                let version_id = manifest.dataset_version_id.clone();
                Ok((
                    manifest,
                    PlannedSamples::from_image_folder(adapter, pairs, version_id, order)?,
                ))
            }
            DatasetAdapterConfig::TimeSeries(config) => {
                progress("Loading time-series records", None, None);
                let adapter = TimeSeriesPackageAdapter::new(config.clone());
                let (manifest, samples) =
                    Self::plan_with_adapter(&adapter, source, &self.run_spec.split_id)?;
                progress("Ordering samples", None, None);
                Ok((manifest, self.order_memory_samples(samples)))
            }
            DatasetAdapterConfig::Hillenbrand(config) => {
                progress("Loading vowel tokens", None, None);
                let adapter = HillenbrandVowelsAdapter::new(config.clone());
                let (manifest, samples) =
                    Self::plan_with_adapter(&adapter, source, &self.run_spec.split_id)?;
                progress("Ordering samples", None, None);
                Ok((manifest, self.order_memory_samples(samples)))
            }
        }
    }

    /// Rejects a sampler id the CLI does not ship.
    fn sampler_order_check(&self) -> Result<(), TrainerError> {
        match self.run_spec.sampler.plugin.id.0.as_str() {
            SequentialSampler::PLUGIN_ID | ShuffledSampler::PLUGIN_ID => Ok(()),
            other => Err(TrainerError::Config(format!(
                "unsupported sampler '{other}' (the CLI supports '{}' and '{}')",
                SequentialSampler::PLUGIN_ID,
                ShuffledSampler::PLUGIN_ID
            ))),
        }
    }

    /// Visiting order for `count` samples, from the run spec's sampler plugin and seed.
    /// `validate_supported` has already rejected unknown ids; an unknown id falls back to file
    /// order so planning never panics.
    fn sampler_plan(&self, count: usize) -> Vec<usize> {
        let seed = self.run_spec.sampler.seed;
        match self.run_spec.sampler.plugin.id.0.as_str() {
            ShuffledSampler::PLUGIN_ID => ShuffledSampler::new().plan(count, seed),
            _ => SequentialSampler::new().plan(count, seed),
        }
    }

    fn order_memory_samples(&self, samples: Vec<IRSample>) -> PlannedSamples {
        let order = self.sampler_plan(samples.len());
        let ordered = order.iter().map(|&i| samples[i].clone()).collect();
        PlannedSamples::from_ordered(ordered)
    }

    fn plan_with_adapter<A: AdapterPlugin>(
        adapter: &A,
        source: &DatasetSource,
        split_id: &crate::contracts::SplitId,
    ) -> Result<(DatasetManifest, Vec<IRSample>), TrainerError> {
        let manifest = adapter.discover(source)?;
        let report = adapter.validate(&manifest)?;
        if !report.passed {
            return Err(TrainerError::Validation(format!(
                "dataset failed validation: {}",
                report.issues.join("; ")
            )));
        }
        let samples = adapter.stream(source, split_id)?;
        Ok((manifest, samples))
    }

    /// Derives the scorecard provenance from the resolved manifest + operator-supplied fields.
    ///
    /// Dataset identity/version/content-hash come from `manifest`; the backend fingerprint blends
    /// the run spec's backend/quantization, this crate's version, and the operator-supplied
    /// descriptor + `feagi-core` version. Trainer-produced scorecards are always `SelfReported` +
    /// `Local` (ADR-012).
    pub fn scorecard_provenance(&self, manifest: &DatasetManifest) -> ScorecardProvenance {
        ScorecardProvenance {
            scorecard_id: self.scorecard.scorecard_id.clone(),
            dataset_asset_id: manifest.dataset_asset_id.clone(),
            dataset_version: manifest.dataset_version.clone(),
            dataset_content_hash: manifest.content_hash.clone(),
            backend_fingerprint: BackendFingerprint {
                backend: self.run_spec.backend,
                descriptor: self.scorecard.backend_descriptor.clone(),
                quantization: self.run_spec.quantization.clone(),
                trainer_version: env!("CARGO_PKG_VERSION").to_string(),
                feagi_core_version: self.scorecard.feagi_core_version.clone(),
            },
            status: ScorecardStatus::SelfReported,
            visibility: ScorecardVisibility::Local,
            sample_draw_seed: self.sample_draw_seed(),
        }
    }

    /// Seed of the capped split's random subset. `None` when the split is uncapped, or keeps its
    /// first samples.
    pub fn sample_draw_seed(&self) -> Option<u64> {
        let (max_samples, seed) = match &self.dataset.adapter {
            DatasetAdapterConfig::Tabular(config) => (config.max_samples, config.sample_draw_seed),
            DatasetAdapterConfig::ImageClassification(config) => {
                (config.max_samples, config.sample_draw_seed)
            }
            DatasetAdapterConfig::TimeSeries(config) => {
                (config.max_samples, config.sample_draw_seed)
            }
            DatasetAdapterConfig::ImageFolder(config) => {
                (config.max_samples, config.sample_draw_seed)
            }
            DatasetAdapterConfig::Hillenbrand(_) => (None, None),
        };
        max_samples.and(seed)
    }
}

/// Transport connection parameters for a remote run, resolved at execution time (never stored in
/// provenance — see [`ExecutionMode::Remote`](crate::contracts::ExecutionMode::Remote)).
#[cfg(feature = "remote-runtime")]
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteConnection {
    /// Where FEAGI's WebSocket server listens: `ws://` and an IP address with a port, e.g.
    /// `ws://127.0.0.1:30001`. Host names are not looked up.
    pub registration_endpoint: String,
    /// FEAGI burst frequency in Hz, used to size waits and timeouts.
    pub burst_frequency_hz: f64,
}

/// Agent registration identity presented to FEAGI by the remote runtime.
///
/// Supplied by the host (the agent embedding the library) rather than hardcoded, so each host
/// registers under its own name/token. Not part of run provenance — purely transport identity,
/// resolved at execution time alongside [`RemoteConnection`].
#[cfg(feature = "remote-runtime")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentIdentity {
    /// Who made the agent. FEAGI doesn't take it.
    pub manufacturer: String,
    /// Name FEAGI registers this agent under: 1 to 16 characters, without `/`, `*`, `$`, `?` or
    /// `#`. A second agent with the same name replaces the first.
    pub agent_name: String,
    /// Version of the agent. FEAGI doesn't take it.
    pub agent_version: u32,
    /// FEAGI has no token check, so nothing reads it.
    pub auth_token: [u8; 32],
}

#[cfg(feature = "remote-runtime")]
impl RemoteConnection {
    /// The address in [`registration_endpoint`](Self::registration_endpoint).
    ///
    /// # Errors
    /// Returns [`TrainerError::Config`] when it isn't `ws://` with an IP address and a port.
    pub fn server(&self) -> Result<std::net::SocketAddr, TrainerError> {
        let endpoint = self.registration_endpoint.trim();
        endpoint
            .strip_prefix("ws://")
            .and_then(|address| address.trim_end_matches('/').parse().ok())
            .ok_or_else(|| {
                TrainerError::Config(format!(
                    "FEAGI endpoint '{endpoint}' must be ws:// with an IP address and a port, \
                     e.g. ws://127.0.0.1:30001"
                ))
            })
    }
}

#[cfg(feature = "remote-runtime")]
impl RunConfig {
    /// Every FEAGI unit the encoder and decoder of this run use.
    ///
    /// # Errors
    /// Returns [`TrainerError::Config`] when a profile can't be turned into units, and
    /// [`TrainerError::Unsupported`] for an adapter without a remote path.
    pub fn units(&self) -> Result<Vec<feagi_io_units::CorticalUnitSpawnRequest>, TrainerError> {
        use crate::adapters::{ImageFolderSegmentationAdapter, TimeSeriesPackageAdapter};
        use crate::binding::run_units::{
            count_output_units, image_encoder_units, join_units, misc_class_decoder_units,
            population_encoder_units, segmentation_decoder_units, stream_encoder_units,
        };

        let encoder = &self.encoder_profile;
        let decoder = &self.decoder_profile;
        let reads_misc_output =
            self.run_spec.binding.decoder.coder_id == SUPPORTED_MISC_CLASS_DECODER_CODER_ID;
        let parts = match self.run_spec.adapter.id.0.as_str() {
            TimeSeriesPackageAdapter::PLUGIN_ID => match &encoder.stream {
                Some(stream) => [
                    stream_encoder_units(encoder, decoder.class_count)?,
                    misc_class_decoder_units(decoder, stream.parallel_width)?,
                ],
                None if reads_misc_output => [
                    population_encoder_units(encoder)?,
                    misc_class_decoder_units(decoder, 1)?,
                ],
                None => [
                    population_encoder_units(encoder)?,
                    count_output_units(decoder.class_count, decoder.bins)?,
                ],
            },
            TabularCsvAdapter::PLUGIN_ID => [
                population_encoder_units(encoder)?,
                count_output_units(decoder.class_count, decoder.bins)?,
            ],
            ImageFolderSegmentationAdapter::PLUGIN_ID => [
                image_encoder_units(encoder)?,
                segmentation_decoder_units(decoder)?,
            ],
            ImageFolderClassificationAdapter::PLUGIN_ID => [
                image_encoder_units(encoder)?,
                misc_class_decoder_units(decoder, 1)?,
            ],
            other => {
                return Err(TrainerError::Unsupported(format!(
                    "unsupported adapter '{other}' for remote execution"
                )));
            }
        };
        join_units(parts)
    }

    /// Executes the closed-loop rollout against a live FEAGI and assembles the [`Scorecard`].
    ///
    /// Resolves the supported selectors to their concrete implementations (population encoder,
    /// class decoder, pain/pleasure reward, classification metric pack), connects the remote
    /// runtime, runs the rollout, and (regardless of rollout outcome) deregisters before
    /// returning. On success the returned summary carries the produced `scorecard_id`.
    ///
    /// # Errors
    /// Returns [`TrainerError::Unsupported`] if the run spec is not `Remote`, and propagates any
    /// connection, transport, or pipeline error otherwise.
    pub fn execute_remote(
        &self,
        manifest: &DatasetManifest,
        samples: &PlannedSamples,
        connection: &RemoteConnection,
    ) -> Result<(crate::contracts::RunSummary, crate::contracts::Scorecard), TrainerError> {
        // CLI convenience: the same assembly as the observed path, but events are dropped and the
        // run is never cancelled. Keeps a single assembly path (DRY) so the CLI and the desktop
        // host (ADR-011) cannot diverge.
        let identity = AgentIdentity {
            manufacturer: "feagi-trainer".to_string(),
            agent_name: "trainer-cli".to_string(),
            agent_version: 1,
            auth_token: [0u8; 32],
        };
        let mut sink = crate::control::NoopEventSink;
        self.execute_remote_with_events(
            manifest,
            samples,
            connection,
            &identity,
            &mut sink,
            &crate::control::CancelToken::new(),
        )
    }

    /// Executes the closed-loop rollout against a live FEAGI, streaming each [`RunEvent`] through
    /// `events` and honouring cooperative cancellation via `cancel` (ADR-011 Control API).
    ///
    /// Identical assembly to [`execute_remote`] but built on
    /// [`run_rollout_with_events`](crate::executor::run_rollout_with_events): the host supplies the
    /// event sink (e.g. a Tauri re-emitter), the cancel token (wired to a UI stop), and the
    /// [`AgentIdentity`] (so registration is not hardcoded). On success the returned summary
    /// carries the produced `scorecard_id` and the `Scorecard` is returned to the caller; this
    /// function performs **no persistence** — where the scorecard is stored is a host policy
    /// (ADR-012).
    ///
    /// The runtime is always deregistered before returning, even if the rollout failed or was
    /// cancelled; the rollout error is surfaced first.
    ///
    /// # Errors
    /// Returns [`TrainerError::Unsupported`] if the run spec is not `Remote`,
    /// [`TrainerError::Config`] for a non-positive/non-finite burst frequency, and propagates any
    /// connection, transport, pipeline, or [`TrainerError::Cancelled`] error otherwise.
    pub fn execute_remote_with_events(
        &self,
        manifest: &DatasetManifest,
        samples: &PlannedSamples,
        connection: &RemoteConnection,
        identity: &AgentIdentity,
        events: &mut dyn crate::control::RunEventSink,
        cancel: &crate::control::CancelToken,
    ) -> Result<(crate::contracts::RunSummary, crate::contracts::Scorecard), TrainerError> {
        self.execute_remote_with_data(
            manifest, samples, connection, identity, events, cancel, None, 0,
        )
    }

    /// Same as [`Self::execute_remote_with_events`], and also writes the run's tables and
    /// events to `data` when one is given. `repeat` is the zero-based index of this pass over
    /// the samples; it fills the `repeat` column of the `samples` table.
    ///
    /// # Errors
    /// Same as [`Self::execute_remote_with_events`].
    #[allow(clippy::too_many_arguments)]
    pub fn execute_remote_with_data(
        &self,
        manifest: &DatasetManifest,
        samples: &PlannedSamples,
        connection: &RemoteConnection,
        identity: &AgentIdentity,
        events: &mut dyn crate::control::RunEventSink,
        cancel: &crate::control::CancelToken,
        data: Option<&mut dyn crate::run_data::RunDataSink>,
        repeat: u64,
    ) -> Result<(crate::contracts::RunSummary, crate::contracts::Scorecard), TrainerError> {
        self.execute_remote_with_data_from(
            manifest,
            samples,
            connection,
            identity,
            events,
            cancel,
            data,
            repeat,
            &crate::resume::ResumeFrom::default(),
        )
        .map(|(summary, scorecard, _)| (summary, scorecard))
    }

    /// [`Self::execute_remote_with_data`] continuing from `resume` ("pause and save, resume
    /// later"). Also returns where the segment ended: `partial` when a skip stopped it before
    /// every sample (or batch / hold) ran. The summary, metrics and scorecard cover the earlier
    /// segments' predictions too, so a split run scores like an unsplit one.
    ///
    /// # Errors
    /// Same as [`Self::execute_remote_with_events`], plus a resume point past the last unit.
    #[allow(clippy::too_many_arguments)]
    pub fn execute_remote_with_data_from(
        &self,
        manifest: &DatasetManifest,
        samples: &PlannedSamples,
        connection: &RemoteConnection,
        identity: &AgentIdentity,
        events: &mut dyn crate::control::RunEventSink,
        cancel: &crate::control::CancelToken,
        data: Option<&mut dyn crate::run_data::RunDataSink>,
        repeat: u64,
        resume: &crate::resume::ResumeFrom,
    ) -> Result<
        (
            crate::contracts::RunSummary,
            crate::contracts::Scorecard,
            crate::resume::ResumeExport,
        ),
        TrainerError,
    > {
        use crate::adapters::{ImageFolderSegmentationAdapter, TimeSeriesPackageAdapter};
        use crate::binding::{
            ClassDecoder, ImageFrameEncoder, MiscClassDecoder, MiscStreamEncoder, NoAffectReward,
            PopulationEncoder, RemoteFeagiRuntime, RemoteRuntimeConfig, SegmentationMaskDecoder,
        };
        use crate::contracts::ExecutionMode;
        use crate::executor::{
            assemble_scorecard_with_skip, run_rollout_with_events_from, scorecard_skip_from_summary,
        };
        use crate::executor_stream::run_stream_rollout_with_events_from;
        use std::time::Duration;

        if self.run_spec.execution_mode != ExecutionMode::Remote {
            return Err(TrainerError::Unsupported(format!(
                "remote execution requires a Remote run spec, got {:?}",
                self.run_spec.execution_mode
            )));
        }
        if !connection.burst_frequency_hz.is_finite() || connection.burst_frequency_hz <= 0.0 {
            return Err(TrainerError::Config(format!(
                "burst frequency must be a positive, finite value, got {}",
                connection.burst_frequency_hz
            )));
        }

        // All transport timing is sized as multiples of the operator-provided burst period, so no
        // absolute timeout is hardcoded; they scale with the brain's actual burst rate.
        let burst_period = Duration::from_secs_f64(1.0 / connection.burst_frequency_hz);
        let runtime_config = RemoteRuntimeConfig {
            server: connection.server()?,
            agent_name: identity.agent_name.clone(),
            units: self.units()?,
            burst_period,
            registration_timeout: burst_period * 200,
            motor_poll_interval: burst_period / 2,
            motor_collect_timeout: burst_period * 60,
        };

        let mut runtime = RemoteFeagiRuntime::connect_and_register(runtime_config)?;

        let rollout = match self.run_spec.adapter.id.0.as_str() {
            TabularCsvAdapter::PLUGIN_ID => {
                let mut encoder = PopulationEncoder::new();
                let mut decoder = ClassDecoder::new();
                let reward = NoAffectReward;
                let metric = ClassificationMetricPack::new();
                run_rollout_with_events_from(
                    &self.run_spec.run_id,
                    samples,
                    &mut runtime,
                    &mut encoder,
                    &self.encoder_profile,
                    &mut decoder,
                    &self.decoder_profile,
                    &reward,
                    &metric,
                    &self.executor,
                    events,
                    cancel,
                    data,
                    repeat,
                    resume,
                )
            }
            TimeSeriesPackageAdapter::PLUGIN_ID => {
                let reward = NoAffectReward;
                let metric = ClassificationMetricPack::new();
                if self.encoder_profile.stream.is_some() {
                    let mut encoder = MiscStreamEncoder::new();
                    let mut decoder = MiscClassDecoder::new();
                    run_stream_rollout_with_events_from(
                        &self.run_spec.run_id,
                        samples.as_ordered_slice()?,
                        &mut runtime,
                        &mut encoder,
                        &self.encoder_profile,
                        &mut decoder,
                        &self.decoder_profile,
                        &reward,
                        &metric,
                        &self.executor,
                        events,
                        cancel,
                        data,
                        resume,
                    )
                } else if self.run_spec.binding.decoder.coder_id
                    == SUPPORTED_MISC_CLASS_DECODER_CODER_ID
                {
                    let mut encoder = PopulationEncoder::new();
                    let mut decoder = MiscClassDecoder::new();
                    run_rollout_with_events_from(
                        &self.run_spec.run_id,
                        samples,
                        &mut runtime,
                        &mut encoder,
                        &self.encoder_profile,
                        &mut decoder,
                        &self.decoder_profile,
                        &reward,
                        &metric,
                        &self.executor,
                        events,
                        cancel,
                        data,
                        repeat,
                        resume,
                    )
                } else {
                    let mut encoder = PopulationEncoder::new();
                    let mut decoder = ClassDecoder::new();
                    run_rollout_with_events_from(
                        &self.run_spec.run_id,
                        samples,
                        &mut runtime,
                        &mut encoder,
                        &self.encoder_profile,
                        &mut decoder,
                        &self.decoder_profile,
                        &reward,
                        &metric,
                        &self.executor,
                        events,
                        cancel,
                        data,
                        repeat,
                        resume,
                    )
                }
            }
            ImageFolderClassificationAdapter::PLUGIN_ID => {
                let mut encoder = ImageFrameEncoder::new();
                let mut decoder = MiscClassDecoder::new();
                let reward = NoAffectReward;
                let metric = ClassificationMetricPack::new();
                run_rollout_with_events_from(
                    &self.run_spec.run_id,
                    samples,
                    &mut runtime,
                    &mut encoder,
                    &self.encoder_profile,
                    &mut decoder,
                    &self.decoder_profile,
                    &reward,
                    &metric,
                    &self.executor,
                    events,
                    cancel,
                    data,
                    repeat,
                    resume,
                )
            }
            ImageFolderSegmentationAdapter::PLUGIN_ID => {
                let mut encoder = ImageFrameEncoder::new();
                let mut decoder = SegmentationMaskDecoder::new();
                let _iou_threshold = self.segmentation_iou_threshold.ok_or_else(|| {
                    TrainerError::Config(
                        "segmentation runs require segmentation_iou_threshold".to_string(),
                    )
                })?;
                let reward = NoAffectReward;
                let metric = SegmentationMetricPack::new();
                run_rollout_with_events_from(
                    &self.run_spec.run_id,
                    samples,
                    &mut runtime,
                    &mut encoder,
                    &self.encoder_profile,
                    &mut decoder,
                    &self.decoder_profile,
                    &reward,
                    &metric,
                    &self.executor,
                    events,
                    cancel,
                    data,
                    repeat,
                    resume,
                )
            }
            other => {
                return Err(TrainerError::Config(format!(
                    "unsupported adapter '{other}' for remote execution"
                )));
            }
        };

        // Always deregister, even if the rollout failed; surface the rollout error first.
        let shutdown = runtime.shutdown();
        let outcome = rollout?;
        shutdown?;

        let provenance = self.scorecard_provenance(manifest);
        let scorecard_id = provenance.scorecard_id.clone();
        let scored_targets: Vec<_> = outcome
            .predictions
            .iter()
            .filter_map(|record| record.target.clone())
            .collect();
        let class_breakdown =
            crate::executor::class_breakdown_event(&outcome.metric_result, &scored_targets);
        let confusion = crate::executor::confusion_event(&outcome.metric_result, &scored_targets);
        let scorecard = assemble_scorecard_with_skip(
            &self.run_spec,
            &outcome.summary.metrics,
            scorecard_skip_from_summary(&outcome.summary),
            provenance,
            class_breakdown,
            confusion,
        );

        let mut summary = outcome.summary;
        summary.scorecard_id = Some(scorecard_id);

        Ok((summary, scorecard, outcome.resume))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binding::encoding_scheme::{BinSpacing, EncodingScheme};
    use crate::contracts::common::{
        BackendKind, ConnectomeHash, EvaluationProtocolVersion, PluginId, Split,
    };
    use crate::contracts::run_spec::{
        CoderBinding, ExecutionMode, PinnedBinding, RewardPolicyBinding, SamplerBinding,
    };
    use crate::contracts::{DatasetVersionId, PluginRef, RunId, SplitId};
    use serde_json::json;

    const CSV: &str = "f0,f1,f2,species\n\
1,0,0,setosa\n\
0,1,0,versicolor\n\
0,0,1,virginica\n";

    fn adapter_config() -> TabularCsvConfig {
        TabularCsvConfig {
            dataset_name: "one_hot".to_string(),
            has_header: true,
            feature_columns: vec![0, 1, 2],
            label_column: 3,
            class_labels: vec![
                "setosa".to_string(),
                "versicolor".to_string(),
                "virginica".to_string(),
            ],
            split: Split::Test,
            split_id: SplitId("test".to_string()),
            class_keep_percents: std::collections::BTreeMap::new(),
            max_samples: None,
            sample_draw_seed: None,
        }
    }

    fn run_config() -> RunConfig {
        RunConfig {
            run_spec: RunSpec {
                schema_version: crate::contracts::run_spec::SCHEMA_VERSION,
                run_id: RunId("run-cfg-0001".to_string()),
                dataset_version_id: DatasetVersionId("one_hot@1".to_string()),
                split_id: SplitId("test".to_string()),
                adapter: PluginRef {
                    id: PluginId(TabularCsvAdapter::PLUGIN_ID.to_string()),
                    version: "1.0.0".to_string(),
                },
                sampler: SamplerBinding {
                    plugin: PluginRef {
                        id: PluginId(SequentialSampler::PLUGIN_ID.to_string()),
                        version: "1.0.0".to_string(),
                    },
                    seed: 42,
                },
                transform_graph_version: None,
                binding: PinnedBinding {
                    encoder: CoderBinding {
                        io_type: "Percentage".to_string(),
                        coder_id: SUPPORTED_ENCODER_CODER_ID.to_string(),
                        cortical_area_id: "iv00_C".to_string(),
                        properties: json!({}),
                    },
                    decoder: CoderBinding {
                        io_type: "Percentage".to_string(),
                        coder_id: SUPPORTED_DECODER_CODER_ID.to_string(),
                        cortical_area_id: "o____C".to_string(),
                        properties: json!({}),
                    },
                },
                reward_policy: RewardPolicyBinding {
                    plugin: PluginRef {
                        id: PluginId(SUPPORTED_NONE_REWARD_ID.to_string()),
                        version: "1.0.0".to_string(),
                    },
                    config: json!({}),
                },
                metric_pack: PluginRef {
                    id: PluginId(ClassificationMetricPack::PLUGIN_ID.to_string()),
                    version: "1.0.0".to_string(),
                },
                evaluation_protocol_version: EvaluationProtocolVersion("clf-v1".to_string()),
                connectome_hash: ConnectomeHash("sha256:connectome".to_string()),
                genome_version_id: None,
                genome_schema_version: Some(3),
                execution_mode: ExecutionMode::Remote,
                backend: BackendKind::Cpu,
                quantization: None,
            },
            dataset: DatasetInput {
                path: "/tmp/one_hot.csv".to_string(),
                adapter: DatasetAdapterConfig::Tabular(adapter_config()),
            },
            encoder_profile: EncoderBindingProfile {
                cortical_area_id: "iv00_C".to_string(),
                channels: 3,
                scheme: EncodingScheme::PopulationSingleSpike {
                    bins: 1,
                    spacing: BinSpacing::Linear,
                },
                image_width: None,
                image_height: None,
                vision_layout: crate::binding::profile::VisionLayout::Simple,
                stream: None,
                teacher: None,
                segmentation_teacher: None,
                segmented_vision: None,
                cortical_name: None,
            },
            decoder_profile: DecoderBindingProfile {
                cortical_area_id: "o____C".to_string(),
                class_count: 3,
                bins: 1,
                mask_width: None,
                mask_height: None,
                cortical_name: None,
            },
            executor: ExecutorConfig {
                ticks_per_sample: 3,
                silence_bursts: 0,
            },
            reward_magnitude: None,
            reward_modulator_ids: Vec::new(),
            segmentation_iou_threshold: None,
            scorecard: ScorecardInput {
                scorecard_id: ScorecardId("sc-cfg-0001".to_string()),
                backend_descriptor: "stub-cpu".to_string(),
                feagi_core_version: "0.0.12".to_string(),
            },
            audio_imitation: None,
            verdict: None,
        }
    }

    #[test]
    fn run_config_json_round_trip() {
        let config = run_config();
        let serialized = serde_json::to_string(&config).expect("serialize");
        let restored = RunConfig::from_json(&serialized).expect("deserialize");
        assert_eq!(config, restored);
    }

    #[test]
    fn validate_supported_accepts_known_selectors() {
        assert!(run_config().validate_supported().is_ok());
    }

    #[test]
    fn labeled_run_rejects_trainer_injected_affect() {
        let mut config = run_config();
        config.run_spec.reward_policy.plugin.id = PluginId(SUPPORTED_REWARD_ID.to_string());
        assert!(matches!(
            config.validate_supported(),
            Err(TrainerError::Config(_))
        ));
        config = run_config();
        config.reward_magnitude = Some(0.8);
        let err = config.validate_supported().unwrap_err();
        assert!(err.to_string().contains("reward_magnitude"));
        config = run_config();
        config.reward_modulator_ids = vec!["reward_a".to_string()];
        let err = config.validate_supported().unwrap_err();
        assert!(err.to_string().contains("reward_modulator_ids"));
    }

    #[test]
    fn reward_modulator_ids_default_to_empty_and_stay_out_of_json() {
        let config = run_config();
        let serialized = serde_json::to_string(&config).expect("serialize");
        assert!(!serialized.contains("reward_modulator_ids"));
        assert!(RunConfig::from_json(&serialized)
            .expect("deserialize")
            .reward_modulator_ids
            .is_empty());
    }

    #[test]
    fn validate_supported_rejects_unknown_adapter() {
        let mut config = run_config();
        config.run_spec.adapter.id = PluginId("parquet".to_string());
        let err = config.validate_supported().unwrap_err();
        assert!(matches!(err, TrainerError::Config(_)));
    }

    fn sequential_time_series_config(
        scheme: EncodingScheme,
        normalize: crate::adapters::TimeSeriesNormalize,
    ) -> RunConfig {
        use crate::adapters::{
            IncompleteWindowPolicy, TimeSeriesPackageConfig, TimeSeriesPresentation,
            TimeSeriesSourceKind, TimeSeriesWindowConfig, UnknownLabelPolicy,
        };
        use crate::binding::{StreamBinding, StreamMode};

        let mut config = run_config();
        config.run_spec.adapter.id = PluginId(TimeSeriesPackageAdapter::PLUGIN_ID.to_string());
        config.run_spec.binding.encoder.coder_id =
            SUPPORTED_MISC_STREAM_ENCODER_CODER_ID.to_string();
        config.run_spec.binding.encoder.io_type = "MiscData".to_string();
        config.run_spec.binding.decoder.coder_id =
            SUPPORTED_MISC_CLASS_DECODER_CODER_ID.to_string();
        config.run_spec.binding.decoder.io_type = "MiscData".to_string();
        config.dataset.adapter = DatasetAdapterConfig::TimeSeries(TimeSeriesPackageConfig {
            dataset_name: "ecg".to_string(),
            source_kind: TimeSeriesSourceKind::Package,
            window: TimeSeriesWindowConfig {
                pre_samples: 1,
                post_samples: 1,
                stream_ids: vec!["lead_0".to_string()],
                feature_count: 3,
            },
            class_labels: vec!["N".to_string()],
            split: Split::Train,
            split_id: SplitId("train".to_string()),
            normalize,
            incomplete_window_policy: IncompleteWindowPolicy::Exclude,
            unknown_label_policy: UnknownLabelPolicy::Exclude,
            annotation_suffix: None,
            channel_map: None,
            presentation: TimeSeriesPresentation::StreamTrain,
            amplitude_offset: 0.0,
            class_keep_percents: std::collections::BTreeMap::new(),
            max_samples: None,
            sample_draw_seed: None,
            dataset_unit_range: None,
        });
        config.encoder_profile.channels = 1;
        config.encoder_profile.scheme = scheme;
        config.encoder_profile.stream = Some(StreamBinding {
            parallel_width: 1,
            amplitude_unit: 0,
            teacher_unit: 1,
            teacher_cortical_area_id: "misc_input_teacher".to_string(),
            teacher_cortical_name: Some("Class teacher".to_string()),
            mode: StreamMode::Train,
        });
        config.decoder_profile.class_count = 1;
        config
    }

    #[test]
    fn sequential_population_code_is_a_supported_scheme() {
        let config = sequential_time_series_config(
            EncodingScheme::PopulationSingleSpike {
                bins: 8,
                spacing: BinSpacing::Linear,
            },
            crate::adapters::TimeSeriesNormalize::MinMaxDataset,
        );
        assert!(config.validate_supported().is_ok());
    }

    #[test]
    fn sequential_population_code_requires_the_recording_range() {
        let config = sequential_time_series_config(
            EncodingScheme::PopulationSingleSpike {
                bins: 8,
                spacing: BinSpacing::Linear,
            },
            crate::adapters::TimeSeriesNormalize::None,
        );
        let err = config.validate_supported().unwrap_err();
        assert!(err.to_string().contains("min_max_dataset"));
    }

    fn snapshot_time_series_config(decoder_coder_id: &str) -> RunConfig {
        use crate::adapters::{
            IncompleteWindowPolicy, TimeSeriesPackageConfig, TimeSeriesPresentation,
            TimeSeriesSourceKind, TimeSeriesWindowConfig, UnknownLabelPolicy,
        };
        use crate::binding::ClassTeacherBinding;

        let mut config = run_config();
        config.run_spec.adapter.id = PluginId(TimeSeriesPackageAdapter::PLUGIN_ID.to_string());
        config.run_spec.binding.decoder.coder_id = decoder_coder_id.to_string();
        config.dataset.adapter = DatasetAdapterConfig::TimeSeries(TimeSeriesPackageConfig {
            dataset_name: "series".to_string(),
            source_kind: TimeSeriesSourceKind::Package,
            window: TimeSeriesWindowConfig {
                pre_samples: 1,
                post_samples: 1,
                stream_ids: vec!["lead_0".to_string()],
                feature_count: 3,
            },
            class_labels: vec!["N".to_string()],
            split: Split::Train,
            split_id: SplitId("train".to_string()),
            normalize: crate::adapters::TimeSeriesNormalize::MinMaxDataset,
            incomplete_window_policy: IncompleteWindowPolicy::Exclude,
            unknown_label_policy: UnknownLabelPolicy::Exclude,
            annotation_suffix: None,
            channel_map: None,
            presentation: TimeSeriesPresentation::Snapshot,
            amplitude_offset: 0.0,
            class_keep_percents: std::collections::BTreeMap::new(),
            max_samples: None,
            sample_draw_seed: None,
            dataset_unit_range: None,
        });
        config.encoder_profile.stream = None;
        config.encoder_profile.teacher = Some(ClassTeacherBinding {
            unit: 1,
            cortical_area_id: "misc_input_teacher".to_string(),
            cortical_name: None,
            class_count: 1,
        });
        config.decoder_profile.class_count = 1;
        config
    }

    #[test]
    fn snapshot_time_series_accepts_percentage_decoder() {
        let config = snapshot_time_series_config(SUPPORTED_DECODER_CODER_ID);
        config
            .validate_supported()
            .expect("snapshot config validates");
    }

    #[test]
    fn snapshot_time_series_accepts_misc_class_decoder() {
        let config = snapshot_time_series_config(SUPPORTED_MISC_CLASS_DECODER_CODER_ID);
        config
            .validate_supported()
            .expect("snapshot config validates");
    }

    #[test]
    fn snapshot_time_series_rejects_other_decoder() {
        let config = snapshot_time_series_config("regression_decoder");
        let err = config.validate_supported().unwrap_err().to_string();
        assert!(err.contains(SUPPORTED_DECODER_CODER_ID));
        assert!(err.contains(SUPPORTED_MISC_CLASS_DECODER_CODER_ID));
    }

    #[test]
    fn validate_supported_rejects_unknown_coder() {
        let mut config = run_config();
        config.run_spec.binding.decoder.coder_id = "regression_decoder".to_string();
        assert!(matches!(
            config.validate_supported(),
            Err(TrainerError::Config(_))
        ));
    }

    #[test]
    fn sampler_defaults_to_file_order_and_shuffled_is_selectable() {
        let mut config = run_config();
        assert_eq!(config.sampler_plan(6), vec![0, 1, 2, 3, 4, 5]);
        config.run_spec.sampler.plugin.id = PluginId(ShuffledSampler::PLUGIN_ID.to_string());
        assert!(config.validate_supported().is_ok());
        let order = config.sampler_plan(6);
        assert_ne!(order, vec![0, 1, 2, 3, 4, 5]);
        let mut sorted = order.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, vec![0, 1, 2, 3, 4, 5]);
        assert_eq!(order, ShuffledSampler::new().plan(6, 42));
    }

    #[test]
    fn unknown_sampler_plugin_is_a_clear_error() {
        let mut config = run_config();
        config.run_spec.sampler.plugin.id = PluginId("bogus".to_string());
        let err = config.validate_supported().unwrap_err().to_string();
        assert!(err.contains("unsupported sampler 'bogus'"), "{err}");
    }

    #[test]
    fn sequential_sampler_json_parses_unchanged() {
        let json = serde_json::to_string(&run_config()).expect("serialize");
        assert!(json.contains("\"sequential\""));
        let restored = RunConfig::from_json(&json).expect("parse");
        assert_eq!(restored.sampler_plan(3), vec![0, 1, 2]);
    }

    #[test]
    fn plan_ingests_and_orders_samples() {
        let config = run_config();
        let source = DatasetSource {
            uri: "mem://one_hot.csv".to_string(),
            bytes: CSV.as_bytes().to_vec(),
        };
        let (manifest, samples) = config.plan(&source).expect("plan");
        assert_eq!(samples.len(), 3);
        assert_eq!(samples.as_ordered_slice().expect("csv").len(), 3);
        assert_eq!(manifest.output_type, crate::contracts::OutputType::Class);
    }

    #[test]
    fn plan_indexes_image_folder_and_loads_one_visit() {
        use crate::planned_samples::SampleVisit;
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let images = root.join("images");
        let labels = root.join("labels");
        std::fs::create_dir_all(&images).expect("mkdir images");
        std::fs::create_dir_all(&labels).expect("mkdir labels");
        image::RgbImage::from_pixel(2, 2, image::Rgb([10, 20, 30]))
            .save(images.join("a.png"))
            .expect("write image");
        image::GrayImage::from_pixel(2, 2, image::Luma([1]))
            .save(labels.join("a.png"))
            .expect("write mask");

        let mut config = run_config();
        config.run_spec.split_id = SplitId("train".to_string());
        config.dataset = DatasetInput {
            path: root.to_string_lossy().into_owned(),
            adapter: DatasetAdapterConfig::ImageFolder(ImageFolderSegmentationConfig {
                dataset_name: "mini_seg".to_string(),
                layout: crate::adapters::SegmentationDatasetLayout::PairedFolders,
                split: Split::Train,
                split_id: SplitId("train".to_string()),
                class_count: 4,
                ignore_label: 255,
                feed_width: 2,
                feed_height: 2,
                cityscapes_split: None,
                images_subdir: Some("images".to_string()),
                labels_subdir: Some("labels".to_string()),
                train_id_remap: None,
                max_samples: None,
                sample_draw_seed: None,
            }),
        };
        let source = DatasetSource {
            uri: root.to_string_lossy().into_owned(),
            bytes: Vec::new(),
        };
        let (manifest, samples) = config.plan(&source).expect("plan");
        assert_eq!(
            manifest.output_type,
            crate::contracts::OutputType::SegmentationMask
        );
        assert_eq!(samples.len(), 1);
        assert!(samples.as_ordered_slice().is_err());
        let sample = samples.load_visit(0).expect("visit");
        assert_eq!(
            sample.output_type,
            crate::contracts::OutputType::SegmentationMask
        );
    }

    #[test]
    fn scorecard_provenance_pulls_dataset_identity_from_manifest() {
        let config = run_config();
        let source = DatasetSource {
            uri: "mem://one_hot.csv".to_string(),
            bytes: CSV.as_bytes().to_vec(),
        };
        let (manifest, _) = config.plan(&source).expect("plan");
        let provenance = config.scorecard_provenance(&manifest);

        assert_eq!(provenance.dataset_asset_id, manifest.dataset_asset_id);
        assert_eq!(provenance.dataset_content_hash, manifest.content_hash);
        assert_eq!(provenance.backend_fingerprint.descriptor, "stub-cpu");
        assert_eq!(provenance.status, ScorecardStatus::SelfReported);
        assert_eq!(provenance.visibility, ScorecardVisibility::Local);
        assert_eq!(provenance.sample_draw_seed, None);
    }

    #[test]
    fn sample_draw_seed_is_recorded_only_for_a_capped_split() {
        let mut config = run_config();
        let DatasetAdapterConfig::Tabular(tabular) = &mut config.dataset.adapter else {
            panic!("fixture is tabular");
        };
        tabular.sample_draw_seed = Some(9);
        assert_eq!(config.sample_draw_seed(), None, "uncapped split ran whole");

        let DatasetAdapterConfig::Tabular(tabular) = &mut config.dataset.adapter else {
            panic!("fixture is tabular");
        };
        tabular.max_samples = Some(2);
        assert_eq!(config.sample_draw_seed(), Some(9));
        let source = DatasetSource {
            uri: "mem://one_hot.csv".to_string(),
            bytes: CSV.as_bytes().to_vec(),
        };
        let (manifest, _) = config.plan(&source).expect("plan");
        assert_eq!(
            config.scorecard_provenance(&manifest).sample_draw_seed,
            Some(9)
        );
    }

    // The full streaming path needs a live FEAGI (covered by tests/remote_runtime_live.rs). These
    // exercise the pre-connection validation gates, which return before any transport is opened.
    #[cfg(feature = "remote-runtime")]
    fn agent_identity() -> AgentIdentity {
        AgentIdentity {
            manufacturer: "feagi-trainer".to_string(),
            agent_name: "feagi-trainer-test".to_string(),
            agent_version: 1,
            auth_token: [0u8; 32],
        }
    }

    #[cfg(feature = "remote-runtime")]
    fn planned() -> (RunConfig, DatasetManifest, PlannedSamples) {
        let config = run_config();
        let source = DatasetSource {
            uri: "mem://one_hot.csv".to_string(),
            bytes: CSV.as_bytes().to_vec(),
        };
        let (manifest, samples) = config.plan(&source).expect("plan");
        (config, manifest, samples)
    }

    #[cfg(feature = "remote-runtime")]
    #[test]
    fn execute_remote_with_events_rejects_non_remote_spec() {
        let (mut config, manifest, samples) = planned();
        config.run_spec.execution_mode = ExecutionMode::Embedded;
        let connection = RemoteConnection {
            registration_endpoint: "ws://192.0.2.1:30001".to_string(),
            burst_frequency_hz: 10.0,
        };
        let mut sink = crate::control::NoopEventSink;
        let err = config
            .execute_remote_with_events(
                &manifest,
                &samples,
                &connection,
                &agent_identity(),
                &mut sink,
                &crate::control::CancelToken::new(),
            )
            .unwrap_err();
        assert!(matches!(err, TrainerError::Unsupported(_)));
    }

    #[cfg(feature = "remote-runtime")]
    #[test]
    fn execute_remote_with_events_rejects_nonpositive_burst() {
        let (config, manifest, samples) = planned();
        let connection = RemoteConnection {
            registration_endpoint: "ws://192.0.2.1:30001".to_string(),
            burst_frequency_hz: 0.0,
        };
        let mut sink = crate::control::NoopEventSink;
        let err = config
            .execute_remote_with_events(
                &manifest,
                &samples,
                &connection,
                &agent_identity(),
                &mut sink,
                &crate::control::CancelToken::new(),
            )
            .unwrap_err();
        assert!(matches!(err, TrainerError::Config(_)));
    }
}
