//! Hillenbrand vowel adapter on the committed fixture trees.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use feagi_trainer::adapters::{
    GroupHeldOut, HillenbrandVowelsAdapter, HillenbrandVowelsConfig, SpeakerGroup,
};
use feagi_trainer::audio_imitation::{
    run_audio_imitation, AudioArm, AudioImitationReward, AudioPhase, AudioPhaseHost,
    AudioPhaseSchedule, AudioPhaseStep,
};
use feagi_trainer::binding::reward::RewardSignal;
use feagi_trainer::contracts::{MetadataValue, Payload, Split, SplitId, TypedTarget};
use feagi_trainer::error::TrainerError;
use feagi_trainer::plasticity_freeze::{FeagiLearningApi, LearningFreeze, LearningFreezeState};
use feagi_trainer::plugins::{AdapterPlugin, DatasetSource};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn ensure_folders(root: &std::path::Path) {
    for folder in ["men", "women", "kids"] {
        fs::create_dir_all(root.join(folder)).expect("folder");
    }
}

fn config(
    groups: Vec<SpeakerGroup>,
    vowels: &[&str],
    fractions: Vec<GroupHeldOut>,
) -> HillenbrandVowelsConfig {
    HillenbrandVowelsConfig {
        dataset_name: "vowels".to_string(),
        speaker_groups: groups,
        vowel_codes: vowels.iter().map(|code| (*code).to_string()).collect(),
        split_seed: 7,
        held_out_by_group: fractions,
        train_split: Split::Train,
        train_split_id: SplitId("train".to_string()),
        held_out_split: Split::Test,
        held_out_split_id: SplitId("held_out".to_string()),
        include_misidentified: false,
    }
}

fn all_groups() -> HillenbrandVowelsConfig {
    config(
        vec![
            SpeakerGroup::AdultMen,
            SpeakerGroup::AdultWomen,
            SpeakerGroup::Children,
        ],
        &["ae", "iy"],
        vec![
            GroupHeldOut {
                group: SpeakerGroup::AdultMen,
                held_out_fraction: 0.5,
            },
            GroupHeldOut {
                group: SpeakerGroup::AdultWomen,
                held_out_fraction: 0.0,
            },
            GroupHeldOut {
                group: SpeakerGroup::Children,
                held_out_fraction: 0.5,
            },
        ],
    )
}

fn source(root: &std::path::Path) -> DatasetSource {
    DatasetSource {
        uri: root.to_string_lossy().to_string(),
        bytes: Vec::new(),
    }
}

fn speaker_of(sample: &feagi_trainer::contracts::IRSample) -> String {
    match sample.metadata.get("speaker_id") {
        Some(MetadataValue::Text(id)) => id.clone(),
        other => panic!("speaker_id missing: {other:?}"),
    }
}

#[test]
fn fixture_splits_by_speaker_and_keeps_the_labelled_nucleus() {
    let root = fixture("hillenbrand_vowels");
    ensure_folders(&root);
    let adapter = HillenbrandVowelsAdapter::new(all_groups());
    let source = source(&root);
    let manifest = adapter.discover(&source).expect("discover");
    let report = adapter.validate(&manifest).expect("validate");
    assert!(report.passed, "{:?}", report.issues);
    assert_eq!(
        manifest.metadata.get("excluded_by_vowel"),
        Some(&MetadataValue::Int(2))
    );
    assert_eq!(
        manifest.metadata.get("time_unit"),
        Some(&MetadataValue::Text("milliseconds".to_string()))
    );

    let train = adapter
        .stream(&source, &SplitId("train".to_string()))
        .expect("train");
    let held = adapter
        .stream(&source, &SplitId("held_out".to_string()))
        .expect("held out");
    let train_speakers: BTreeSet<_> = train.iter().map(speaker_of).collect();
    let held_speakers: BTreeSet<_> = held.iter().map(speaker_of).collect();
    assert!(train_speakers.is_disjoint(&held_speakers));
    assert_eq!(held_speakers.len(), 2, "one man and one child");
    assert!(train_speakers.contains("w01") && train_speakers.contains("w03"));
    assert!(!train_speakers.contains("w02") && !held_speakers.contains("w02"));
    let vowels: BTreeSet<_> = train
        .iter()
        .chain(&held)
        .map(|sample| match &sample.target {
            Some(TypedTarget::Class { label, class_id }) => {
                (label.clone().expect("label"), *class_id)
            }
            other => panic!("{other:?}"),
        })
        .collect();
    assert!(vowels.contains(&("ae".to_string(), 0)));
    assert!(vowels.contains(&("iy".to_string(), 1)));
    assert!(train
        .iter()
        .chain(&held)
        .all(|sample| match &sample.payload {
            Payload::TimeSeries {
                samples,
                sample_rate_hz,
                ..
            } => {
                samples.len() == 481 && *sample_rate_hz == 16_000.0
            }
            _ => false,
        }));
    assert!(train.iter().chain(&held).all(|sample| {
        sample.metadata.get("steady_state_judge_1") == Some(&MetadataValue::Float(20.0))
            && sample.metadata.get("steady_state_judge_2") == Some(&MetadataValue::Float(25.0))
    }));
}

#[test]
fn unplaceable_files_are_reported_and_not_streamed() {
    let root = fixture("hillenbrand_vowels_unplaceable");
    ensure_folders(&root);
    let adapter = HillenbrandVowelsAdapter::new(config(
        vec![SpeakerGroup::AdultMen],
        &["ae"],
        vec![GroupHeldOut {
            group: SpeakerGroup::AdultMen,
            held_out_fraction: 0.0,
        }],
    ));
    let source = source(&root);
    let manifest = adapter.discover(&source).expect("discover");
    let report = adapter.validate(&manifest).expect("validate");
    assert!(!report.passed);
    let joined = report.issues.join("\n");
    for needle in ["bad.wav", "notes.txt", "w01ae.wav", "m02ae.wav", "m09ae"] {
        assert!(joined.contains(needle), "missing {needle} in {joined}");
    }
    let error = adapter
        .stream(&source, &SplitId("train".to_string()))
        .unwrap_err()
        .to_string();
    assert!(error.contains("unplaceable"), "{error}");
}

#[test]
fn a_published_header_without_vowdata_is_refused() {
    let root = fixture("hillenbrand_vowels_published_header");
    ensure_folders(&root);
    let adapter = HillenbrandVowelsAdapter::new(config(
        vec![SpeakerGroup::AdultMen],
        &["ae"],
        vec![GroupHeldOut {
            group: SpeakerGroup::AdultMen,
            held_out_fraction: 0.0,
        }],
    ));
    let error = adapter.discover(&source(&root)).unwrap_err().to_string();
    assert!(error.contains("vowdata.dat"), "{error}");
}

#[test]
fn timedata_dat_txt_is_accepted_when_it_is_the_only_timedata_file() {
    let root = fixture("hillenbrand_vowels");
    let temp = tempfile::tempdir().expect("temp");
    for folder in ["men", "women", "kids"] {
        let from = root.join(folder);
        let to = temp.path().join(folder);
        fs::create_dir_all(&to).expect("dir");
        for entry in fs::read_dir(&from).expect("read") {
            let entry = entry.expect("entry");
            fs::copy(entry.path(), to.join(entry.file_name())).expect("copy");
        }
    }
    fs::copy(
        root.join("timedata.dat"),
        temp.path().join("timedata.dat.txt"),
    )
    .expect("copy timedata");
    fs::copy(root.join("vowdata.dat"), temp.path().join("vowdata.dat")).expect("copy vowdata");
    let adapter = HillenbrandVowelsAdapter::new(all_groups());
    let manifest = adapter.discover(&source(temp.path())).expect("discover");
    assert!(adapter.validate(&manifest).expect("validate").passed);
}

#[test]
fn held_out_speakers_run_on_both_arms() {
    let root = fixture("hillenbrand_vowels");
    ensure_folders(&root);
    let adapter = HillenbrandVowelsAdapter::new(all_groups());
    let source = source(&root);
    let held = adapter
        .stream(&source, &SplitId("held_out".to_string()))
        .expect("held out");
    let mut speakers: Vec<String> = held.iter().map(speaker_of).collect();
    speakers.sort();
    speakers.dedup();
    let mut control = LearningFreeze::new(PhaseStub::new());
    let report = run_audio_imitation(
        &mut control,
        &AudioPhaseSchedule {
            target_s: 0.1,
            gap_s: 0.1,
            attempt_s: 0.1,
            rest_s: 0.1,
        },
        &speakers,
        &AudioImitationReward::off(),
    )
    .expect("run");
    assert_eq!(report.dropped_phases, 0);
    assert_eq!(report.attempts as usize, speakers.len());
    let seen = |arm| {
        report
            .steps
            .iter()
            .filter(|step| step.arm == arm && step.phase == AudioPhase::Target)
            .map(|step| step.speaker_id.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(seen(AudioArm::Trained), speakers);
    assert_eq!(seen(AudioArm::FrozenMappingsOnly), speakers);
}

#[test]
fn a_flat_root_groups_tokens_from_the_filename() {
    let root = fixture("hillenbrand_vowels");
    let temp = tempfile::tempdir().expect("temp");
    for folder in ["men", "women", "kids"] {
        for entry in fs::read_dir(root.join(folder)).expect("read") {
            let entry = entry.expect("entry");
            fs::copy(entry.path(), temp.path().join(entry.file_name())).expect("copy");
        }
    }
    fs::copy(root.join("timedata.dat"), temp.path().join("timedata.dat")).expect("timedata");
    fs::copy(root.join("vowdata.dat"), temp.path().join("vowdata.dat")).expect("vowdata");
    let adapter = HillenbrandVowelsAdapter::new(all_groups());
    let manifest = adapter.discover(&source(temp.path())).expect("discover");
    assert!(adapter.validate(&manifest).expect("validate").passed);
    assert_eq!(
        manifest.metadata.get("tokens_children"),
        Some(&MetadataValue::Int(3))
    );
}

#[test]
fn misidentified_tokens_are_excluded_unless_the_flag_is_set() {
    let root = fixture("hillenbrand_vowels");
    let temp = tempfile::tempdir().expect("temp");
    for folder in ["men", "women", "kids"] {
        let to = temp.path().join(folder);
        fs::create_dir_all(&to).expect("dir");
        for entry in fs::read_dir(root.join(folder)).expect("read") {
            let entry = entry.expect("entry");
            fs::copy(entry.path(), to.join(entry.file_name())).expect("copy");
        }
    }
    fs::copy(root.join("timedata.dat"), temp.path().join("timedata.dat")).expect("timedata");
    fs::copy(root.join("vowdata.dat"), temp.path().join("vowdata.dat")).expect("vowdata");
    fs::write(temp.path().join("misid.dat"), "m01ae.w  30.0  eh *\n").expect("misid");
    let mut excluded = all_groups();
    let manifest = HillenbrandVowelsAdapter::new(excluded.clone())
        .discover(&source(temp.path()))
        .expect("discover");
    assert_eq!(
        manifest.metadata.get("excluded_misidentified"),
        Some(&MetadataValue::Int(1))
    );
    let train = HillenbrandVowelsAdapter::new(excluded.clone())
        .stream(&source(temp.path()), &SplitId("train".to_string()))
        .expect("train");
    let held = HillenbrandVowelsAdapter::new(excluded.clone())
        .stream(&source(temp.path()), &SplitId("held_out".to_string()))
        .expect("held");
    assert!(train
        .iter()
        .chain(&held)
        .all(|sample| { sample.sample_id.0 != "vowels-m01-ae" }));
    excluded.include_misidentified = true;
    let kept = HillenbrandVowelsAdapter::new(excluded)
        .stream(&source(temp.path()), &SplitId("train".to_string()))
        .expect("included")
        .into_iter()
        .chain(
            HillenbrandVowelsAdapter::new({
                let mut config = all_groups();
                config.include_misidentified = true;
                config
            })
            .stream(&source(temp.path()), &SplitId("held_out".to_string()))
            .expect("held included"),
        )
        .find(|sample| sample.sample_id.0 == "vowels-m01-ae")
        .expect("m01ae kept");
    assert_eq!(
        kept.metadata.get("misidentified"),
        Some(&MetadataValue::Bool(true))
    );
}

#[test]
fn a_duration_that_disagrees_with_vowdata_refuses_the_load() {
    let root = fixture("hillenbrand_vowels_published_header");
    let temp = tempfile::tempdir().expect("temp");
    fs::copy(root.join("timedata.dat"), temp.path().join("timedata.dat")).expect("timedata");
    fs::write(
        temp.path().join("vowdata.dat"),
        "characters 4-5: vowel (ae=\"had\")\ncol2: duration in msec\nm01ae 100\n",
    )
    .expect("vowdata");
    let error = HillenbrandVowelsAdapter::new(config(
        vec![SpeakerGroup::AdultMen],
        &["ae"],
        vec![GroupHeldOut {
            group: SpeakerGroup::AdultMen,
            held_out_fraction: 0.0,
        }],
    ))
    .discover(&source(temp.path()))
    .unwrap_err()
    .to_string();
    assert!(error.contains("disagrees"), "{error}");
    assert!(error.contains("m01ae"), "{error}");
}

#[test]
fn the_real_hillenbrand_tree_parses_and_speakers_do_not_leak() {
    let root =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../datasets/hillenbrand_1995/raw");
    if !root.join("vowdata.dat").is_file() {
        eprintln!("hillenbrand raw folder is not present; skipping");
        return;
    }
    let vowels = [
        "ae", "ah", "aw", "eh", "ei", "er", "ih", "iy", "oa", "oo", "uh", "uw",
    ];
    let groups = vec![
        SpeakerGroup::AdultMen,
        SpeakerGroup::AdultWomen,
        SpeakerGroup::Children,
    ];
    let fractions: Vec<GroupHeldOut> = groups
        .iter()
        .copied()
        .map(|group| GroupHeldOut {
            group,
            held_out_fraction: 0.2,
        })
        .collect();
    let mut base = config(groups, &vowels, fractions);
    let adapter = HillenbrandVowelsAdapter::new(base.clone());
    let source = source(&root);
    let manifest = adapter.discover(&source).expect("discover");
    let report = adapter.validate(&manifest).expect("validate");
    let wavs: Vec<String> = fs::read_dir(&root)
        .expect("read")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .to_string()
        })
        .filter(|name| name.ends_with(".wav"))
        .collect();
    let account = report.issues.join("\n");
    let placed = manifest
        .splits
        .iter()
        .map(|split| split.sample_count)
        .sum::<u64>()
        + match manifest.metadata.get("excluded_by_vowel") {
            Some(MetadataValue::Int(count)) => *count as u64,
            _ => 0,
        }
        + match manifest.metadata.get("excluded_by_group") {
            Some(MetadataValue::Int(count)) => *count as u64,
            _ => 0,
        }
        + match manifest.metadata.get("excluded_misidentified") {
            Some(MetadataValue::Int(count)) => *count as u64,
            _ => 0,
        };
    assert!(manifest.metadata.contains_key("vowel_codes"));
    let unlisted = wavs
        .iter()
        .filter(|name| !account.contains(name.trim_end_matches(".wav")))
        .count();
    assert_eq!(
        unlisted as u64, placed,
        "a wav was neither placed nor reported"
    );
    for seed in [1u64, 2, 3] {
        base.split_seed = seed;
        let adapter = HillenbrandVowelsAdapter::new(base.clone());
        let train = adapter
            .stream(&source, &SplitId("train".to_string()))
            .expect("train");
        let held = adapter
            .stream(&source, &SplitId("held_out".to_string()))
            .expect("held");
        let train_speakers: BTreeSet<_> = train.iter().map(speaker_of).collect();
        let held_speakers: BTreeSet<_> = held.iter().map(speaker_of).collect();
        assert!(
            train_speakers.is_disjoint(&held_speakers),
            "seed {seed} leaks"
        );
        assert!(!train_speakers.is_empty() && !held_speakers.is_empty());
    }
    eprintln!(
        "hillenbrand counts men={:?} women={:?} children={:?} misid={:?} unplaceable={}",
        manifest.metadata.get("tokens_adult_men"),
        manifest.metadata.get("tokens_adult_women"),
        manifest.metadata.get("tokens_children"),
        manifest.metadata.get("excluded_misidentified"),
        report.issues.len()
    );
}

struct PhaseStub {
    state: LearningFreezeState,
    frequency_hz: f64,
}

impl PhaseStub {
    fn new() -> Self {
        Self {
            state: LearningFreezeState::default(),
            frequency_hz: 10.0,
        }
    }
}

impl FeagiLearningApi for PhaseStub {
    fn frozen_state(&mut self) -> Result<LearningFreezeState, TrainerError> {
        Ok(self.state.clone())
    }
    fn plastic_mappings(&mut self) -> Result<Vec<(String, String)>, TrainerError> {
        Ok(vec![("src".to_string(), "dst".to_string())])
    }
    fn memory_areas(&mut self) -> Result<Vec<String>, TrainerError> {
        Ok(vec!["memory".to_string()])
    }
    fn set_mapping_frozen(
        &mut self,
        src: &str,
        dst: &str,
        frozen: bool,
    ) -> Result<(), TrainerError> {
        let key = (src.to_string(), dst.to_string());
        if frozen {
            self.state.mappings.insert(key);
        } else {
            self.state.mappings.remove(&key);
        }
        Ok(())
    }
    fn set_memory_area_frozen(&mut self, area: &str, frozen: bool) -> Result<(), TrainerError> {
        if frozen {
            self.state.memory_areas.insert(area.to_string());
        } else {
            self.state.memory_areas.remove(area);
        }
        Ok(())
    }
}

impl AudioPhaseHost for PhaseStub {
    fn burst_frequency_hz(&mut self) -> Result<f64, TrainerError> {
        Ok(self.frequency_hz)
    }
    fn run_phase(&mut self, _step: &AudioPhaseStep) -> Result<(), TrainerError> {
        Ok(())
    }
    fn attempt_score(&mut self) -> Result<f64, TrainerError> {
        Ok(0.0)
    }
    fn deliver_reward(
        &mut self,
        _ids: &[String],
        _signal: &RewardSignal,
    ) -> Result<(), TrainerError> {
        Ok(())
    }
}
