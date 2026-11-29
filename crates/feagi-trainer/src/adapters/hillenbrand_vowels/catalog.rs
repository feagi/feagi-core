//! Scan of an unpacked Hillenbrand root.
//!
//! Tokens may sit in one folder (`b01ae.wav` beside `timedata.dat`) or in `men/`, `women/`,
//! and `kids/`. The group is the filename letter either way. A file in a group folder whose
//! letter does not belong there cannot be placed.
//!
//! `vowdata.dat` names the vowel codes and the duration unit. Timedata's `End - Start` must
//! match that duration for every token that has both, within 1 ms. A disagreement refuses
//! the load. `misid.dat`, when present, lists tokens excluded unless the caller includes them.

use std::fs;
use std::path::{Path, PathBuf};

use super::filename::{parse_token_stem, ParsedTokenName, TokenFolder};
use super::misid::parse_misid;
use super::timedata::{time_to_sample_index, TimedataRow, TimedataUnit};
use super::vowdata::{duration_mismatches, parse_vowdata};
use super::wav::{read_pcm16_mono, PcmWav};
use crate::error::TrainerError;

/// Names that belong to the dataset and are not tokens.
const SIDECARS: &[&str] = &[
    "timedata.dat",
    "timedata.dat.txt",
    "vowdata.dat",
    "misid.dat",
    "iddata.dat",
    "bigdata.dat",
    "vowdata.ds",
    "readme.txt",
    "README.md",
    "LICENSE",
    "men.zip",
    "women.zip",
    "kids.zip",
    ".DS_Store",
    "h95-alldata.zip",
    "h95_data.RDS",
];

/// One vowel nucleus that could be placed. Group and vowel filters are applied later.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedToken {
    /// Parsed filename.
    pub name: ParsedTokenName,
    /// Sample rate from the WAV header.
    pub sample_rate_hz: u32,
    /// Nucleus samples in `[-1, 1]`, inclusive of the start and end samples.
    pub samples: Vec<f32>,
    /// Steady-state time from judge 1, in [`LoadedVowels::unit`].
    pub steady_judge_1: f64,
    /// Steady-state time from judge 2, in [`LoadedVowels::unit`].
    pub steady_judge_2: f64,
    /// Path relative to the dataset root, using `/`.
    pub relative_path: String,
    /// True when `misid.dat` lists this token and the caller kept it.
    pub misidentified: bool,
}

/// Everything a load found, including files that could not be placed.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedVowels {
    /// Every token that could be placed, after the misidentification filter.
    pub tokens: Vec<PlacedToken>,
    /// Files and rows that could not be placed. Sorted.
    pub unplaceable: Vec<String>,
    /// Unit taken from `vowdata.dat` and checked against timedata.
    pub unit: TimedataUnit,
    /// Vowel codes from the vowdata header, in header order.
    pub vowel_codes: Vec<String>,
    /// Tokens left out because `misid.dat` lists them.
    pub excluded_misidentified: u64,
    /// Placed tokens per speaker group, after the misidentification filter.
    pub tokens_by_group: [u64; 3],
    /// Fingerprint of the tables and every file that was opened.
    pub content_fingerprint: String,
}

/// Loads the root named by the caller. Does not download anything.
pub fn load(root: &Path, include_misidentified: bool) -> Result<LoadedVowels, TrainerError> {
    if !root.is_dir() {
        return Err(TrainerError::Parse(format!(
            "hillenbrand root '{}' is not a directory",
            root.display()
        )));
    }
    let (vowdata_text, vowdata_path) = read_required(root, "vowdata.dat")?;
    let vowdata = parse_vowdata(&vowdata_text).map_err(TrainerError::Parse)?;
    let (timedata_path, timedata_text) = read_timedata(root)?;
    let timedata = super::timedata::parse_timedata(&timedata_text).map_err(TrainerError::Parse)?;
    let unit = resolved_unit(timedata.unit, vowdata.unit)?;
    let pairs: Vec<(String, f64, f64)> = timedata
        .rows
        .iter()
        .map(|row| (row.token.clone(), row.start, row.end))
        .collect();
    let mismatches =
        duration_mismatches(&pairs, &vowdata.rows, unit).map_err(TrainerError::Parse)?;
    let checked = pairs
        .iter()
        .any(|(token, _, _)| vowdata.rows.iter().any(|row| row.token == *token));
    if !checked {
        return Err(TrainerError::Parse(
            "no token is in both timedata and vowdata, so the duration unit cannot be checked"
                .to_string(),
        ));
    }
    if !mismatches.is_empty() {
        let shown = mismatches.len().min(5);
        return Err(TrainerError::Parse(format!(
            "timedata End-Start disagrees with vowdata duration ({}) for {} token(s); tolerance is 1 ms. {}",
            unit.as_str(),
            mismatches.len(),
            mismatches[..shown].join("; ")
        )));
    }

    let (misid_tokens, misid_issues, misid_text) = read_misid(root)?;
    let mut unplaceable = timedata.row_issues.clone();
    unplaceable.extend(vowdata.row_issues.iter().cloned());
    unplaceable.extend(misid_issues);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    use std::hash::{Hash, Hasher};
    timedata_text.hash(&mut hasher);
    vowdata_text.hash(&mut hasher);
    misid_text.hash(&mut hasher);

    let mut wavs = Vec::new();
    collect_wavs(
        root,
        &timedata_path,
        &vowdata_path,
        &mut wavs,
        &mut unplaceable,
        &mut hasher,
    )?;

    let mut tokens = Vec::new();
    let mut used_rows = Vec::new();
    let mut excluded_misidentified = 0u64;
    for (relative, folder, stem, bytes) in wavs {
        let name = match parse_token_stem(&stem, &vowdata.vowel_codes) {
            Ok(name) => name,
            Err(reason) => {
                unplaceable.push(format!("{relative}: {reason}"));
                continue;
            }
        };
        if let Some(folder) = folder {
            if !folder.accepts(name.group_letter) {
                unplaceable.push(format!(
                    "{relative}: group letter '{}' does not belong in {}",
                    name.group_letter,
                    folder.as_str()
                ));
                used_rows.push(name.stem);
                continue;
            }
        }
        let Some(row) = timedata.rows.iter().find(|row| row.token == name.stem) else {
            unplaceable.push(format!("{relative}: no timedata row for {}", name.stem));
            continue;
        };
        if !vowdata.rows.iter().any(|item| item.token == name.stem) {
            unplaceable.push(format!("{relative}: no vowdata duration for {}", name.stem));
            used_rows.push(name.stem.clone());
            continue;
        }
        used_rows.push(name.stem.clone());
        let misidentified = misid_tokens.iter().any(|token| token == &name.stem);
        if misidentified && !include_misidentified {
            excluded_misidentified += 1;
            continue;
        }
        match place(&relative, name, row, &bytes, unit, misidentified) {
            Ok(token) => tokens.push(token),
            Err(reason) => unplaceable.push(format!("{relative}: {reason}")),
        }
    }
    for row in &timedata.rows {
        if !used_rows.iter().any(|stem| stem == &row.token)
            && !tokens.iter().any(|token| token.name.stem == row.token)
            && !(misid_tokens.iter().any(|token| token == &row.token) && !include_misidentified)
        {
            unplaceable.push(format!(
                "timedata row {} has no wav in the dataset root or in men, women, or kids",
                row.token
            ));
        }
    }
    unplaceable.sort();
    unplaceable.dedup();
    tokens.sort_by(|left, right| {
        left.name
            .speaker_id
            .cmp(&right.name.speaker_id)
            .then(left.name.vowel.cmp(&right.name.vowel))
    });
    let mut tokens_by_group = [0u64; 3];
    for token in &tokens {
        let index = match token.name.group {
            super::config::SpeakerGroup::AdultMen => 0,
            super::config::SpeakerGroup::AdultWomen => 1,
            super::config::SpeakerGroup::Children => 2,
        };
        tokens_by_group[index] += 1;
    }
    Ok(LoadedVowels {
        tokens,
        unplaceable,
        unit,
        vowel_codes: vowdata.vowel_codes,
        excluded_misidentified,
        tokens_by_group,
        content_fingerprint: format!("siphash64:{:016x}", hasher.finish()),
    })
}

fn resolved_unit(
    timedata_unit: Option<TimedataUnit>,
    vowdata_unit: TimedataUnit,
) -> Result<TimedataUnit, TrainerError> {
    match timedata_unit {
        None => Ok(vowdata_unit),
        Some(unit) if unit == vowdata_unit => Ok(unit),
        Some(unit) => Err(TrainerError::Parse(format!(
            "timedata header states {} but vowdata duration is {}",
            unit.as_str(),
            vowdata_unit.as_str()
        ))),
    }
}

fn collect_wavs(
    root: &Path,
    timedata_path: &Path,
    vowdata_path: &Path,
    wavs: &mut Vec<(String, Option<TokenFolder>, String, Vec<u8>)>,
    unplaceable: &mut Vec<String>,
    hasher: &mut impl std::hash::Hasher,
) -> Result<(), TrainerError> {
    use std::hash::Hash;
    let mut root_entries = read_names(root)?;
    root_entries.sort();
    for name in root_entries {
        if SIDECARS.contains(&name.as_str()) || name == "men" || name == "women" || name == "kids" {
            continue;
        }
        let path = root.join(&name);
        if path == *timedata_path || path == *vowdata_path {
            continue;
        }
        if path.is_dir() {
            unplaceable.push(format!("{name} is not a token folder"));
            continue;
        }
        if name.ends_with(".wav") {
            push_wav(root, None, &name, wavs, unplaceable, hasher)?;
            continue;
        }
        unplaceable.push(format!("{name} is not a token wav or a dataset table"));
    }
    for folder in [TokenFolder::Men, TokenFolder::Women, TokenFolder::Kids] {
        let dir = root.join(folder.as_str());
        if !dir.is_dir() {
            continue;
        }
        let mut names = read_names(&dir)?;
        names.sort();
        for name in names {
            let relative = format!("{}/{}", folder.as_str(), name);
            let path = dir.join(&name);
            if path.is_dir() {
                unplaceable.push(format!("{relative} is a directory inside a token folder"));
                continue;
            }
            if !name.ends_with(".wav") {
                let bytes = fs::read(&path).map_err(|error| {
                    TrainerError::Io(format!("reading {}: {error}", path.display()))
                })?;
                bytes.hash(hasher);
                relative.hash(hasher);
                unplaceable.push(format!("{relative} is not a .wav token"));
                continue;
            }
            push_wav(root, Some(folder), &relative, wavs, unplaceable, hasher)?;
        }
    }
    Ok(())
}

fn push_wav(
    root: &Path,
    folder: Option<TokenFolder>,
    relative: &str,
    wavs: &mut Vec<(String, Option<TokenFolder>, String, Vec<u8>)>,
    unplaceable: &mut Vec<String>,
    hasher: &mut impl std::hash::Hasher,
) -> Result<(), TrainerError> {
    use std::hash::Hash;
    let path = root.join(relative);
    let bytes = fs::read(&path)
        .map_err(|error| TrainerError::Io(format!("reading {}: {error}", path.display())))?;
    bytes.hash(hasher);
    relative.hash(hasher);
    let file_name = relative.rsplit('/').next().unwrap_or(relative);
    let Some(stem) = file_name.strip_suffix(".wav") else {
        unplaceable.push(format!("{relative} is not a .wav token"));
        return Ok(());
    };
    if wavs.iter().any(|(_, _, existing, _)| existing == stem) {
        unplaceable.push(format!("{relative}: token {stem} is also stored elsewhere"));
        return Ok(());
    }
    wavs.push((relative.to_string(), folder, stem.to_string(), bytes));
    Ok(())
}

fn place(
    relative: &str,
    name: ParsedTokenName,
    row: &TimedataRow,
    bytes: &[u8],
    unit: TimedataUnit,
    misidentified: bool,
) -> Result<PlacedToken, String> {
    let wav: PcmWav = read_pcm16_mono(bytes)?;
    let start = time_to_sample_index(row.start, unit, wav.sample_rate_hz)?;
    let end = time_to_sample_index(row.end, unit, wav.sample_rate_hz)?;
    if start > end {
        return Err(format!(
            "vowel nucleus start sample {start} is after end sample {end}"
        ));
    }
    let end_usize = usize::try_from(end).map_err(|_| format!("end sample {end} does not fit"))?;
    let start_usize =
        usize::try_from(start).map_err(|_| format!("start sample {start} does not fit"))?;
    if end_usize >= wav.samples.len() {
        return Err(format!(
            "vowel nucleus sample {end} is outside the recording of {} samples",
            wav.samples.len()
        ));
    }
    Ok(PlacedToken {
        name,
        sample_rate_hz: wav.sample_rate_hz,
        samples: wav.samples[start_usize..=end_usize].to_vec(),
        steady_judge_1: row.steady_judge_1,
        steady_judge_2: row.steady_judge_2,
        relative_path: relative.to_string(),
        misidentified,
    })
}

fn read_required(root: &Path, name: &str) -> Result<(String, PathBuf), TrainerError> {
    let path = root.join(name);
    if !path.is_file() {
        return Err(TrainerError::Parse(format!(
            "{name} is missing from the dataset root; the vowel codes and the duration unit are read from it"
        )));
    }
    let text = fs::read_to_string(&path)
        .map_err(|error| TrainerError::Io(format!("reading {}: {error}", path.display())))?;
    Ok((text, path))
}

fn read_misid(root: &Path) -> Result<(Vec<String>, Vec<String>, String), TrainerError> {
    let path = root.join("misid.dat");
    if !path.is_file() {
        return Ok((Vec::new(), Vec::new(), String::new()));
    }
    let text = fs::read_to_string(&path)
        .map_err(|error| TrainerError::Io(format!("reading {}: {error}", path.display())))?;
    let parsed = parse_misid(&text);
    Ok((parsed.tokens, parsed.row_issues, text))
}

fn read_timedata(root: &Path) -> Result<(PathBuf, String), TrainerError> {
    let dat = root.join("timedata.dat");
    let dat_txt = root.join("timedata.dat.txt");
    let path = match (dat.is_file(), dat_txt.is_file()) {
        (true, false) => dat,
        (false, true) => dat_txt,
        (true, true) => {
            return Err(TrainerError::Parse(
                "both timedata.dat and timedata.dat.txt are present".to_string(),
            ));
        }
        (false, false) => {
            return Err(TrainerError::Parse(
                "timedata.dat (or timedata.dat.txt) is missing from the dataset root".to_string(),
            ));
        }
    };
    let text = fs::read_to_string(&path)
        .map_err(|error| TrainerError::Io(format!("reading {}: {error}", path.display())))?;
    Ok((path, text))
}

fn read_names(dir: &Path) -> Result<Vec<String>, TrainerError> {
    let mut names = Vec::new();
    let entries = fs::read_dir(dir)
        .map_err(|error| TrainerError::Io(format!("reading {}: {error}", dir.display())))?;
    for entry in entries {
        let entry = entry
            .map_err(|error| TrainerError::Io(format!("reading {}: {error}", dir.display())))?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return Err(TrainerError::Parse(format!(
                "file name in {} is not valid Unicode",
                dir.display()
            )));
        };
        names.push(name.to_string());
    }
    Ok(names)
}
