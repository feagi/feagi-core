//! Parser for `timedata.dat` (or `timedata.dat.txt`).
//!
//! Column roles are read from the header lines (`Name = meaning`). The column order is
//! read from the title line. A missing header or a missing role is an error. A time column
//! may omit its unit: the loader then takes the unit from `vowdata.dat` and checks every
//! token. A header that states a unit for only some columns is an error. The numbers are
//! never assumed.

use std::collections::BTreeMap;

/// Unit stated by a time column's meaning line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimedataUnit {
    /// Milliseconds.
    Milliseconds,
    /// Seconds.
    Seconds,
    /// Sample index in the WAV.
    Samples,
}

impl TimedataUnit {
    /// Config and metadata name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Milliseconds => "milliseconds",
            Self::Seconds => "seconds",
            Self::Samples => "samples",
        }
    }
}

/// One role a time column can fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum TimeRole {
    Start,
    End,
    SteadyJudge1,
    SteadyJudge2,
}

/// One token's nucleus times, in [`TimedataFile::unit`].
#[derive(Debug, Clone, PartialEq)]
pub struct TimedataRow {
    /// Filename stem, such as `m01ae`.
    pub token: String,
    /// Start of the vowel nucleus.
    pub start: f64,
    /// End of the vowel nucleus.
    pub end: f64,
    /// Steady-state time from judge 1.
    pub steady_judge_1: f64,
    /// Steady-state time from judge 2.
    pub steady_judge_2: f64,
}

/// A timedata file whose header named every role.
#[derive(Debug, Clone, PartialEq)]
pub struct TimedataFile {
    /// Unit stated for every time column. `None` when the header states none.
    pub unit: Option<TimedataUnit>,
    /// Rows that parsed. Duplicate tokens are omitted and listed in `row_issues`.
    pub rows: Vec<TimedataRow>,
    /// Rows that could not be used, one message each. Never dropped quietly.
    pub row_issues: Vec<String>,
}

/// Parses timedata text. Header failures are errors. Bad data rows are `row_issues`.
pub fn parse_timedata(text: &str) -> Result<TimedataFile, String> {
    let lines: Vec<&str> = text
        .lines()
        .map(|line| line.trim_end_matches('\r'))
        .collect();
    let mut definitions: Vec<(String, String)> = Vec::new();
    let mut index = 0usize;
    while index < lines.len() {
        let line = lines[index];
        if line.trim().is_empty() {
            if definitions.is_empty() {
                index += 1;
                continue;
            }
            break;
        }
        match definition(line) {
            Some(pair) => definitions.push(pair),
            None => break,
        }
        index += 1;
    }
    if definitions.is_empty() {
        return Err(
            "timedata header is absent: expected 'Name = meaning' lines before the column titles"
                .to_string(),
        );
    }
    while index < lines.len() && lines[index].trim().is_empty() {
        index += 1;
    }
    if index >= lines.len() {
        return Err("timedata header has meanings but no column-title line".to_string());
    }
    let titles: Vec<&str> = lines[index].split_whitespace().collect();
    index += 1;
    let keys: Vec<&str> = definitions.iter().map(|(key, _)| key.as_str()).collect();
    for key in &keys {
        if !titles.contains(key) {
            return Err(format!(
                "timedata column '{key}' is defined but missing from the title line"
            ));
        }
    }
    let token_titles: Vec<&str> = titles
        .iter()
        .copied()
        .filter(|title| !keys.contains(title))
        .collect();
    if token_titles.len() != 1 {
        return Err(format!(
            "timedata title line must have exactly one token column beside the defined times, found {}",
            token_titles.len()
        ));
    }
    let mut roles: BTreeMap<TimeRole, (usize, Option<TimedataUnit>, String)> = BTreeMap::new();
    for (key, meaning) in &definitions {
        let role = role_of(meaning)?;
        if roles.contains_key(&role) {
            return Err(format!(
                "timedata header defines {} more than once",
                role_name(role)
            ));
        }
        let column = titles
            .iter()
            .position(|title| title == key)
            .ok_or_else(|| format!("timedata column '{key}' is missing from the title line"))?;
        roles.insert(role, (column, unit_from_text(meaning)?, key.clone()));
    }
    let stated: Vec<TimedataUnit> = roles.values().filter_map(|(_, unit, _)| *unit).collect();
    let unit = if stated.is_empty() {
        None
    } else if stated.len() != roles.len() {
        let missing: Vec<&str> = roles
            .values()
            .filter(|(_, unit, _)| unit.is_none())
            .map(|(_, _, key)| key.as_str())
            .collect();
        return Err(format!(
            "timedata header states a unit for only some columns; missing {}",
            missing.join(", ")
        ));
    } else {
        Some(shared_unit(&roles)?)
    };
    for role in [
        TimeRole::Start,
        TimeRole::End,
        TimeRole::SteadyJudge1,
        TimeRole::SteadyJudge2,
    ] {
        if !roles.contains_key(&role) {
            return Err(format!(
                "timedata header does not define {}",
                role_name(role)
            ));
        }
    }
    let token_column = titles
        .iter()
        .position(|title| *title == token_titles[0])
        .ok_or_else(|| "timedata token column is missing from the title line".to_string())?;
    let mut rows = Vec::new();
    let mut row_issues = Vec::new();
    let mut seen = Vec::new();
    for (line_number, line) in lines.iter().enumerate().skip(index) {
        if line.trim().is_empty() {
            continue;
        }
        let cells: Vec<&str> = line.split_whitespace().collect();
        let display = line_number + 1;
        if cells.len() != titles.len() {
            row_issues.push(format!(
                "timedata line {display} has {} columns, the header has {}",
                cells.len(),
                titles.len()
            ));
            continue;
        }
        let token = cells[token_column].to_string();
        let start = match parse_time(cells[roles[&TimeRole::Start].0], display) {
            Ok(value) => value,
            Err(issue) => {
                row_issues.push(issue);
                continue;
            }
        };
        let end = match parse_time(cells[roles[&TimeRole::End].0], display) {
            Ok(value) => value,
            Err(issue) => {
                row_issues.push(issue);
                continue;
            }
        };
        let steady_judge_1 = match parse_time(cells[roles[&TimeRole::SteadyJudge1].0], display) {
            Ok(value) => value,
            Err(issue) => {
                row_issues.push(issue);
                continue;
            }
        };
        let steady_judge_2 = match parse_time(cells[roles[&TimeRole::SteadyJudge2].0], display) {
            Ok(value) => value,
            Err(issue) => {
                row_issues.push(issue);
                continue;
            }
        };
        if seen.contains(&token) {
            row_issues.push(format!("timedata lists {token} more than once"));
            rows.retain(|row: &TimedataRow| row.token != token);
            continue;
        }
        seen.push(token.clone());
        rows.push(TimedataRow {
            token,
            start,
            end,
            steady_judge_1,
            steady_judge_2,
        });
    }
    Ok(TimedataFile {
        unit,
        rows,
        row_issues,
    })
}

/// Converts a header time into a sample index.
///
/// Milliseconds and seconds land on the nearest sample (`round`, half away from zero).
/// A sample-unit value must already be a whole sample.
pub fn time_to_sample_index(
    value: f64,
    unit: TimedataUnit,
    sample_rate_hz: u32,
) -> Result<u64, String> {
    if !value.is_finite() || value < 0.0 {
        return Err(format!("timedata value {value} is not a finite value >= 0"));
    }
    if sample_rate_hz == 0 {
        return Err("wav sample rate is 0".to_string());
    }
    let samples = match unit {
        TimedataUnit::Milliseconds => value / 1000.0 * f64::from(sample_rate_hz),
        TimedataUnit::Seconds => value * f64::from(sample_rate_hz),
        TimedataUnit::Samples => {
            if (value - value.round()).abs() > 1e-6 {
                return Err(format!(
                    "timedata sample index {value} is not a whole sample"
                ));
            }
            value
        }
    };
    if !samples.is_finite() || samples < 0.0 {
        return Err(format!("timedata value {value} is outside the recording"));
    }
    let rounded = samples.round();
    if rounded > u64::MAX as f64 {
        return Err(format!("timedata value {value} exceeds a sample index"));
    }
    Ok(rounded as u64)
}

fn definition(line: &str) -> Option<(String, String)> {
    let (key, meaning) = line.split_once('=')?;
    let key = key.trim();
    if key.is_empty() || key.split_whitespace().nth(1).is_some() {
        return None;
    }
    let meaning = meaning.trim();
    if meaning.is_empty() {
        return None;
    }
    Some((key.to_string(), meaning.to_string()))
}

fn words(text: &str) -> Vec<String> {
    text.split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| word.to_ascii_lowercase())
        .collect()
}

fn role_of(meaning: &str) -> Result<TimeRole, String> {
    let words = words(meaning);
    let has = |word: &str| words.iter().any(|item| item == word);
    let judge = |digit: &str| {
        words
            .windows(2)
            .any(|pair| pair[0] == "judge" && pair[1] == digit)
    };
    if has("steady") && has("state") {
        if judge("1") {
            return Ok(TimeRole::SteadyJudge1);
        }
        if judge("2") {
            return Ok(TimeRole::SteadyJudge2);
        }
        return Err(format!(
            "steady-state column does not name judge 1 or judge 2: {meaning}"
        ));
    }
    if has("start") && has("vowel") {
        return Ok(TimeRole::Start);
    }
    if has("end") && has("vowel") {
        return Ok(TimeRole::End);
    }
    Err(format!("unrecognized timedata column meaning: {meaning}"))
}

fn role_name(role: TimeRole) -> &'static str {
    match role {
        TimeRole::Start => "vowel start",
        TimeRole::End => "vowel end",
        TimeRole::SteadyJudge1 => "steady-state time from judge 1",
        TimeRole::SteadyJudge2 => "steady-state time from judge 2",
    }
}

/// Unit words in `text`, or `None` when it states none. Two different units are an error.
pub(super) fn unit_from_text(text: &str) -> Result<Option<TimedataUnit>, String> {
    let mut found: Option<TimedataUnit> = None;
    for word in words(text) {
        let unit = match word.as_str() {
            "ms" | "msec" | "millisecond" | "milliseconds" => Some(TimedataUnit::Milliseconds),
            "sec" | "second" | "seconds" => Some(TimedataUnit::Seconds),
            "sample" | "samples" => Some(TimedataUnit::Samples),
            _ => None,
        };
        if let Some(unit) = unit {
            if let Some(previous) = found {
                if previous != unit {
                    return Err(format!(
                        "timedata meaning states both {} and {}: {text}",
                        previous.as_str(),
                        unit.as_str()
                    ));
                }
            }
            found = Some(unit);
        }
    }
    Ok(found)
}

fn shared_unit(
    roles: &BTreeMap<TimeRole, (usize, Option<TimedataUnit>, String)>,
) -> Result<TimedataUnit, String> {
    let mut unit = None;
    for (role, (_, column_unit, _)) in roles {
        let Some(column_unit) = column_unit else {
            continue;
        };
        match unit {
            None => unit = Some(*column_unit),
            Some(previous) if previous != *column_unit => {
                return Err(format!(
                    "timedata {} is in {}, other columns are in {}",
                    role_name(*role),
                    column_unit.as_str(),
                    previous.as_str()
                ));
            }
            Some(_) => {}
        }
    }
    unit.ok_or_else(|| "timedata header states no unit".to_string())
}

fn parse_time(cell: &str, line_number: usize) -> Result<f64, String> {
    let value: f64 = cell
        .parse()
        .map_err(|_| format!("timedata line {line_number} value '{cell}' is not a number"))?;
    if !value.is_finite() {
        return Err(format!(
            "timedata line {line_number} value '{cell}' is not finite"
        ));
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WITH_UNIT: &str = "\
  Start = Start of vowel nucleus in milliseconds\n\
    End = End of vowel nucleus in milliseconds\n\
Center1 = Steady-state time from judge 1 in milliseconds\n\
Center2 = Steady-state time from judge 2 in milliseconds\n\
\n\
File   Start    End   Center1  Center2\n\
m01ae  10.0   40.0   20.0    25.0\n";

    const PUBLISHED: &str = "\
  Start = Start of vowel nucleus\n\
    End = End of vowel nucleus\n\
Center1 = Steady-state time from judge 1\n\
Center2 = Steady-state time from judge 2\n\
\n\
File   Start    End   Center1  Center2\n\
m01ae  177.3   500.4   304.0    297.0\n";

    #[test]
    fn reads_roles_from_the_header_and_not_from_column_order() {
        let swapped = WITH_UNIT.replacen(
            "File   Start    End   Center1  Center2",
            "End File Center2 Start Center1",
            1,
        );
        let swapped = swapped.replacen(
            "m01ae  10.0   40.0   20.0    25.0",
            "40.0 m01ae 25.0 10.0 20.0",
            1,
        );
        let parsed = parse_timedata(&swapped).expect("parse");
        assert_eq!(parsed.unit, Some(TimedataUnit::Milliseconds));
        assert_eq!(parsed.rows[0].token, "m01ae");
        assert_eq!(parsed.rows[0].start, 10.0);
        assert_eq!(parsed.rows[0].end, 40.0);
        assert_eq!(parsed.rows[0].steady_judge_1, 20.0);
        assert_eq!(parsed.rows[0].steady_judge_2, 25.0);
    }

    #[test]
    fn the_published_header_parses_with_no_stated_unit() {
        let parsed = parse_timedata(PUBLISHED).expect("parse");
        assert_eq!(parsed.unit, None);
        assert_eq!(parsed.rows[0].token, "m01ae");
        assert_eq!(parsed.rows[0].start, 177.3);
        assert_eq!(parsed.rows[0].end, 500.4);
    }

    #[test]
    fn a_file_with_no_header_is_refused() {
        let error = parse_timedata("m01ae  10.0  40.0  20.0  25.0\n").unwrap_err();
        assert!(error.contains("header is absent"), "{error}");
    }
}
