//! Hillenbrand vowel adapter.
//!
//! Reads an unpacked tree. Wav tokens may sit flat in the root or in `men/`, `women/`, and
//! `kids/`. The group comes from the filename. The Trainer does not download the archive.
//! Files that cannot be placed are listed on the validation report and are not emitted.
//! Held-out speakers are chosen inside each selected group, and no speaker is in both splits.
//!
//! Vowel codes and the duration unit come from `vowdata.dat`. Timedata may omit a unit.
//! `End - Start` is checked against the vowdata duration for every shared token, within 1 ms.
//! A disagreement refuses the load. Tokens listed in `misid.dat` are left out unless
//! `include_misidentified` is set.

mod catalog;
mod config;
mod filename;
mod misid;
mod split;
mod timedata;
mod vowdata;
mod wav;

pub use config::{GroupHeldOut, HillenbrandVowelsConfig, SpeakerGroup, VOWEL_CODES};

use std::collections::BTreeMap;
use std::path::Path;

use crate::contracts::common::{
    ContentHash, DatasetAssetId, DatasetVersionId, MetadataValue, Modality, OutputType, PluginId,
    PluginRef, SampleId,
};
use crate::contracts::dataset_manifest::SCHEMA_VERSION as MANIFEST_SCHEMA_VERSION;
use crate::contracts::ir_sample::SCHEMA_VERSION as IR_SCHEMA_VERSION;
use crate::contracts::{DatasetManifest, IRSample, Payload, SplitDescriptor, SplitId, TypedTarget};
use crate::error::TrainerError;
use crate::plugins::{AdapterPlugin, DatasetSource, ValidationReport};

use catalog::{load, PlacedToken};

const UNPLACEABLE_KEY: &str = "hillenbrand_unplaceable";

/// One kept token and the split its speaker was assigned to.
struct KeptToken {
    token: PlacedToken,
    held_out: bool,
}

/// A read of the tree after the caller's filters and the speaker split.
struct Indexed {
    kept: Vec<KeptToken>,
    unplaceable: Vec<String>,
    excluded_by_group: u64,
    excluded_by_vowel: u64,
    unit: String,
    fingerprint: String,
    excluded_misidentified: u64,
    tokens_adult_men: u64,
    tokens_adult_women: u64,
    tokens_children: u64,
    vowel_codes: Vec<String>,
}

/// Adapter that maps an unpacked Hillenbrand vowel tree into class-labeled `IRSample`s.
#[derive(Debug, Clone)]
pub struct HillenbrandVowelsAdapter {
    config: HillenbrandVowelsConfig,
}

impl HillenbrandVowelsAdapter {
    /// Stable plugin id.
    pub const PLUGIN_ID: &'static str = "hillenbrand_vowels";

    /// Creates an adapter. The config is checked when the dataset is read.
    pub fn new(config: HillenbrandVowelsConfig) -> Self {
        Self { config }
    }

    /// The configuration.
    pub fn config(&self) -> &HillenbrandVowelsConfig {
        &self.config
    }

    fn index(&self, source: &DatasetSource) -> Result<Indexed, TrainerError> {
        self.config.validate().map_err(TrainerError::Config)?;
        if source.uri.is_empty() {
            return Err(TrainerError::Config(
                "hillenbrand source uri must be the unpacked dataset directory".to_string(),
            ));
        }
        let loaded = load(Path::new(&source.uri), self.config.include_misidentified)?;
        for code in &self.config.vowel_codes {
            if !loaded.vowel_codes.iter().any(|declared| declared == code) {
                return Err(TrainerError::Config(format!(
                    "vowel code '{code}' is not in the dataset header ({})",
                    loaded.vowel_codes.join(", ")
                )));
            }
        }
        let mut excluded_by_group = 0u64;
        let mut excluded_by_vowel = 0u64;
        let mut candidates = Vec::new();
        for token in loaded.tokens {
            if !self.config.speaker_groups.contains(&token.name.group) {
                excluded_by_group += 1;
                continue;
            }
            if !self
                .config
                .vowel_codes
                .iter()
                .any(|code| code == &token.name.vowel)
            {
                excluded_by_vowel += 1;
                continue;
            }
            candidates.push(token);
        }
        for group in &self.config.speaker_groups {
            if !candidates.iter().any(|token| token.name.group == *group) {
                return Err(TrainerError::Parse(format!(
                    "speaker group {} has no speakers for the chosen vowels",
                    group.as_str()
                )));
            }
        }
        let speakers = unique_speakers(&candidates);
        let assignments = split::assign_speakers(
            &speakers,
            &self.config.held_out_by_group,
            self.config.split_seed,
        )?;
        let kept = candidates
            .into_iter()
            .map(|token| {
                let held_out = assignments
                    .iter()
                    .find(|row| row.speaker_id == token.name.speaker_id)
                    .map(|row| row.held_out)
                    .ok_or_else(|| {
                        TrainerError::Parse(format!(
                            "speaker {} was not assigned a split",
                            token.name.speaker_id
                        ))
                    })?;
                Ok(KeptToken { token, held_out })
            })
            .collect::<Result<Vec<_>, TrainerError>>()?;
        Ok(Indexed {
            kept,
            unplaceable: loaded.unplaceable,
            excluded_by_group,
            excluded_by_vowel,
            unit: loaded.unit.as_str().to_string(),
            fingerprint: loaded.content_fingerprint,
            excluded_misidentified: loaded.excluded_misidentified,
            tokens_adult_men: loaded.tokens_by_group[0],
            tokens_adult_women: loaded.tokens_by_group[1],
            tokens_children: loaded.tokens_by_group[2],
            vowel_codes: loaded.vowel_codes,
        })
    }
}

fn unique_speakers(tokens: &[PlacedToken]) -> Vec<(String, crate::adapters::SpeakerGroup)> {
    let mut speakers = Vec::new();
    for token in tokens {
        if speakers.iter().any(|(id, _)| id == &token.name.speaker_id) {
            continue;
        }
        speakers.push((token.name.speaker_id.clone(), token.name.group));
    }
    speakers
}

impl AdapterPlugin for HillenbrandVowelsAdapter {
    fn plugin_ref(&self) -> PluginRef {
        PluginRef {
            id: PluginId(Self::PLUGIN_ID.to_string()),
            version: env!("CARGO_PKG_VERSION").to_string(),
        }
    }

    fn discover(&self, source: &DatasetSource) -> Result<DatasetManifest, TrainerError> {
        let indexed = self.index(source)?;
        manifest_from(&self.config, source, &indexed)
    }

    fn validate(&self, manifest: &DatasetManifest) -> Result<ValidationReport, TrainerError> {
        let mut issues = Vec::new();
        if manifest.modality != Modality::TimeSeries {
            issues.push(format!(
                "modality {:?} is not TimeSeries",
                manifest.modality
            ));
        }
        if manifest.output_type != OutputType::Class {
            issues.push(format!(
                "output_type {:?} is not Class",
                manifest.output_type
            ));
        }
        match manifest.metadata.get(UNPLACEABLE_KEY) {
            Some(MetadataValue::List(items)) => {
                for item in items {
                    match item {
                        MetadataValue::Text(text) => issues.push(text.clone()),
                        _ => issues.push("unplaceable entry is not text".to_string()),
                    }
                }
            }
            _ => issues.push("manifest has no hillenbrand unplaceable list".to_string()),
        }
        if manifest.splits.iter().all(|split| split.sample_count == 0) {
            issues.push("manifest declares no samples".to_string());
        }
        Ok(ValidationReport {
            passed: issues.is_empty(),
            issues,
        })
    }

    fn stream(
        &self,
        source: &DatasetSource,
        split: &SplitId,
    ) -> Result<Vec<IRSample>, TrainerError> {
        if split.0 != self.config.train_split_id.0 && split.0 != self.config.held_out_split_id.0 {
            return Err(TrainerError::Parse(format!(
                "unknown split '{}' (adapter configured for '{}' and '{}')",
                split.0, self.config.train_split_id.0, self.config.held_out_split_id.0
            )));
        }
        let indexed = self.index(source)?;
        if !indexed.unplaceable.is_empty() {
            return Err(TrainerError::Validation(format!(
                "dataset has {} unplaceable file(s); first: {}",
                indexed.unplaceable.len(),
                indexed.unplaceable[0]
            )));
        }
        let version = version_id(&self.config.dataset_name, &indexed.fingerprint)?;
        let held_out = split.0 == self.config.held_out_split_id.0;
        let mut samples = Vec::new();
        for kept in indexed
            .kept
            .iter()
            .filter(|token| token.held_out == held_out)
        {
            samples.push(to_sample(&self.config, kept, &indexed.unit, &version)?);
        }
        Ok(samples)
    }
}

fn manifest_from(
    config: &HillenbrandVowelsConfig,
    source: &DatasetSource,
    indexed: &Indexed,
) -> Result<DatasetManifest, TrainerError> {
    let train_count = indexed.kept.iter().filter(|token| !token.held_out).count() as u64;
    let held_count = indexed.kept.iter().filter(|token| token.held_out).count() as u64;
    let mut metadata = BTreeMap::new();
    metadata.insert(
        "time_unit".to_string(),
        MetadataValue::Text(indexed.unit.clone()),
    );
    metadata.insert(
        "excluded_by_group".to_string(),
        MetadataValue::Int(metadata_count(indexed.excluded_by_group)?),
    );
    metadata.insert(
        "excluded_by_vowel".to_string(),
        MetadataValue::Int(metadata_count(indexed.excluded_by_vowel)?),
    );
    metadata.insert(
        "excluded_misidentified".to_string(),
        MetadataValue::Int(metadata_count(indexed.excluded_misidentified)?),
    );
    metadata.insert(
        "tokens_adult_men".to_string(),
        MetadataValue::Int(metadata_count(indexed.tokens_adult_men)?),
    );
    metadata.insert(
        "tokens_adult_women".to_string(),
        MetadataValue::Int(metadata_count(indexed.tokens_adult_women)?),
    );
    metadata.insert(
        "tokens_children".to_string(),
        MetadataValue::Int(metadata_count(indexed.tokens_children)?),
    );
    metadata.insert(
        "vowel_codes".to_string(),
        MetadataValue::List(
            indexed
                .vowel_codes
                .iter()
                .cloned()
                .map(MetadataValue::Text)
                .collect(),
        ),
    );
    metadata.insert(
        UNPLACEABLE_KEY.to_string(),
        MetadataValue::List(
            indexed
                .unplaceable
                .iter()
                .cloned()
                .map(MetadataValue::Text)
                .collect(),
        ),
    );
    Ok(DatasetManifest {
        schema_version: MANIFEST_SCHEMA_VERSION,
        dataset_version_id: version_id(&config.dataset_name, &indexed.fingerprint)?,
        dataset_asset_id: DatasetAssetId(format!("local:{}", config.dataset_name)),
        dataset_version: "1.0.0".to_string(),
        source_uri: source.uri.clone(),
        content_hash: ContentHash(indexed.fingerprint.clone()),
        schema_fingerprint: ContentHash(format!(
            "hillenbrand-vowels:{}",
            config.vowel_codes.join(",")
        )),
        modality: Modality::TimeSeries,
        output_type: OutputType::Class,
        splits: vec![
            SplitDescriptor {
                id: config.train_split_id.clone(),
                split: config.train_split.clone(),
                sample_count: train_count,
            },
            SplitDescriptor {
                id: config.held_out_split_id.clone(),
                split: config.held_out_split.clone(),
                sample_count: held_count,
            },
        ],
        metadata,
    })
}

fn version_id(dataset_name: &str, fingerprint: &str) -> Result<DatasetVersionId, TrainerError> {
    let mut parts = fingerprint.rsplit(':');
    let short = parts
        .next()
        .filter(|part| !part.is_empty())
        .ok_or_else(|| TrainerError::Parse("content fingerprint is empty".to_string()))?;
    if parts.next().is_none() {
        return Err(TrainerError::Parse(
            "content fingerprint has no algorithm prefix".to_string(),
        ));
    }
    Ok(DatasetVersionId(format!("{dataset_name}@{short}")))
}

fn metadata_count(count: u64) -> Result<i64, TrainerError> {
    i64::try_from(count)
        .map_err(|_| TrainerError::Parse(format!("count {count} does not fit a metadata integer")))
}

fn to_sample(
    config: &HillenbrandVowelsConfig,
    kept: &KeptToken,
    unit: &str,
    dataset_version_id: &DatasetVersionId,
) -> Result<IRSample, TrainerError> {
    let class_id = config
        .vowel_codes
        .iter()
        .position(|code| code == &kept.token.name.vowel)
        .ok_or_else(|| {
            TrainerError::Parse(format!(
                "vowel {} is not in the configured subset",
                kept.token.name.vowel
            ))
        })? as u32;
    let mut metadata = BTreeMap::new();
    metadata.insert(
        "speaker_id".to_string(),
        MetadataValue::Text(kept.token.name.speaker_id.clone()),
    );
    metadata.insert(
        "speaker_group".to_string(),
        MetadataValue::Text(kept.token.name.group.as_str().to_string()),
    );
    metadata.insert(
        "vowel_code".to_string(),
        MetadataValue::Text(kept.token.name.vowel.clone()),
    );
    metadata.insert(
        "time_unit".to_string(),
        MetadataValue::Text(unit.to_string()),
    );
    metadata.insert(
        "steady_state_judge_1".to_string(),
        MetadataValue::Float(kept.token.steady_judge_1),
    );
    metadata.insert(
        "steady_state_judge_2".to_string(),
        MetadataValue::Float(kept.token.steady_judge_2),
    );
    metadata.insert(
        "source_file".to_string(),
        MetadataValue::Text(kept.token.relative_path.clone()),
    );
    metadata.insert(
        "misidentified".to_string(),
        MetadataValue::Bool(kept.token.misidentified),
    );
    let split = if kept.held_out {
        config.held_out_split.clone()
    } else {
        config.train_split.clone()
    };
    Ok(IRSample {
        schema_version: IR_SCHEMA_VERSION,
        sample_id: SampleId(format!(
            "{}-{}-{}",
            config.dataset_name, kept.token.name.speaker_id, kept.token.name.vowel
        )),
        dataset_version_id: dataset_version_id.clone(),
        split,
        modality: Modality::TimeSeries,
        payload: Payload::TimeSeries {
            sample_rate_hz: f64::from(kept.token.sample_rate_hz),
            channel_ids: vec!["pcm".to_string()],
            samples: kept
                .token
                .samples
                .iter()
                .map(|sample| f64::from(*sample))
                .collect(),
            hold_ends: None,
        },
        target: Some(TypedTarget::Class {
            class_id,
            label: Some(kept.token.name.vowel.clone()),
        }),
        output_type: OutputType::Class,
        coordinate_frame: None,
        timestamp: None,
        metadata,
    })
}
