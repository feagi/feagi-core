//! Parser for `vowdata.dat`.
//!
//! Vowel codes come from this file's own header list (`ei="haid"`, not a mirror readme).
//! The duration column's declared unit is the unit timedata is checked against.

use super::timedata::{unit_from_text, TimedataUnit};

/// One token's duration, in [`VowdataFile::unit`].
#[derive(Debug, Clone, PartialEq)]
pub struct VowdataDuration {
    /// Filename stem, such as `m01ae`.
    pub token: String,
    /// Duration in [`VowdataFile::unit`].
    pub duration: f64,
}

/// Header inventory plus one duration per token.
#[derive(Debug, Clone, PartialEq)]
pub struct VowdataFile {
    /// Vowel codes in the order the header lists them.
    pub vowel_codes: Vec<String>,
    /// Unit of the duration column.
    pub unit: TimedataUnit,
    /// Rows that parsed. A repeated token is omitted and listed in `row_issues`.
    pub rows: Vec<VowdataDuration>,
    /// Rows that could not be used. Never dropped quietly.
    pub row_issues: Vec<String>,
}

/// Parses vowdata text. A missing vowel list, a missing duration column, or a missing unit
/// is an error. A bad data row is a `row_issue`.
pub fn parse_vowdata(text: &str) -> Result<VowdataFile, String> {
    let lines: Vec<&str> = text
        .lines()
        .map(|line| line.trim_end_matches('\r'))
        .collect();
    let header_end = lines
        .iter()
        .position(|line| is_data_row(line))
        .unwrap_or(lines.len());
    let header = lines[..header_end].join("\n");
    let vowel_codes = vowel_codes_in(&header)?;
    let unit = duration_unit(&header)?;
    let mut rows = Vec::new();
    let mut row_issues = Vec::new();
    let mut seen = Vec::new();
    for (offset, line) in lines.iter().enumerate().skip(header_end) {
        if line.trim().is_empty() {
            continue;
        }
        let display = offset + 1;
        let mut cells = line.split_whitespace();
        let Some(token) = cells.next() else {
            continue;
        };
        let Some(duration_cell) = cells.next() else {
            row_issues.push(format!(
                "vowdata line {display} has a token and no duration"
            ));
            continue;
        };
        if !is_token(token) {
            row_issues.push(format!(
                "vowdata line {display} token '{token}' is not a Hillenbrand stem"
            ));
            continue;
        }
        let duration: f64 = match duration_cell.parse::<f64>() {
            Ok(value) if value.is_finite() && value >= 0.0 => value,
            _ => {
                row_issues.push(format!(
                    "vowdata line {display} duration '{duration_cell}' is not a finite value >= 0"
                ));
                continue;
            }
        };
        if seen.iter().any(|earlier| earlier == token) {
            row_issues.push(format!("vowdata lists {token} more than once"));
            rows.retain(|row: &VowdataDuration| row.token != token);
            continue;
        }
        seen.push(token.to_string());
        rows.push(VowdataDuration {
            token: token.to_string(),
            duration,
        });
    }
    Ok(VowdataFile {
        vowel_codes,
        unit,
        rows,
        row_issues,
    })
}

/// `|End - Start|` against `duration`, both converted to milliseconds.
///
/// Returns the absolute difference in milliseconds. Samples cannot be checked at 1 ms.
pub fn duration_delta_ms(
    end_minus_start: f64,
    duration: f64,
    unit: TimedataUnit,
) -> Result<f64, String> {
    let to_ms = |value: f64| -> Result<f64, String> {
        match unit {
            TimedataUnit::Milliseconds => Ok(value),
            TimedataUnit::Seconds => Ok(value * 1000.0),
            TimedataUnit::Samples => Err(
                "vowdata duration unit is samples; the 1 ms check needs milliseconds or seconds"
                    .to_string(),
            ),
        }
    };
    Ok((to_ms(end_minus_start)? - to_ms(duration)?).abs())
}

/// True when every overlapping token agrees within 1 ms.
///
/// `mismatches` is empty on success. A token present on only one side is not a mismatch.
pub fn duration_mismatches(
    timedata: &[(String, f64, f64)],
    vowdata: &[VowdataDuration],
    unit: TimedataUnit,
) -> Result<Vec<String>, String> {
    let mut mismatches = Vec::new();
    for (token, start, end) in timedata {
        let Some(row) = vowdata.iter().find(|row| row.token == *token) else {
            continue;
        };
        let delta = duration_delta_ms(end - start, row.duration, unit)?;
        if delta > 1.0 + 1e-6 {
            mismatches.push(format!(
                "{token} End-Start is {} ms and vowdata duration is {} ms (difference {delta} ms)",
                ms(end - start, unit)?,
                ms(row.duration, unit)?
            ));
        }
    }
    Ok(mismatches)
}

fn ms(value: f64, unit: TimedataUnit) -> Result<f64, String> {
    duration_delta_ms(value, 0.0, unit)
}

fn duration_unit(header: &str) -> Result<TimedataUnit, String> {
    let line = header
        .lines()
        .map(str::trim)
        .find(|line| {
            let lower = line.to_ascii_lowercase();
            lower.starts_with("col2") && lower.contains("duration")
        })
        .ok_or_else(|| {
            "vowdata header has no 'col2' duration line (expected 'col2: duration in <unit>')"
                .to_string()
        })?;
    unit_from_text(line)?
        .ok_or_else(|| format!("vowdata duration column does not state a unit: {line}"))
}

fn vowel_codes_in(header: &str) -> Result<Vec<String>, String> {
    let bytes = header.as_bytes();
    let mut codes = Vec::new();
    let mut index = 0usize;
    while index + 2 < bytes.len() {
        let code_bytes = [bytes[index], bytes[index + 1]];
        let followed_by_equals = bytes[index + 2] == b'=';
        let letters = code_bytes.iter().all(|byte| byte.is_ascii_lowercase());
        let boundary = index == 0 || !bytes[index - 1].is_ascii_alphanumeric();
        if letters && followed_by_equals && boundary {
            let code = header[index..index + 2].to_string();
            if !codes.contains(&code) {
                codes.push(code);
            }
            index += 3;
            continue;
        }
        index += 1;
    }
    if codes.is_empty() {
        return Err(
            "vowdata header does not list vowel codes (expected entries such as ei=\"haid\")"
                .to_string(),
        );
    }
    Ok(codes)
}

fn is_token(token: &str) -> bool {
    let bytes = token.as_bytes();
    bytes.len() == 5
        && matches!(bytes[0], b'm' | b'w' | b'b' | b'g')
        && bytes[1].is_ascii_digit()
        && bytes[2].is_ascii_digit()
        && bytes[3].is_ascii_lowercase()
        && bytes[4].is_ascii_lowercase()
}

fn is_data_row(line: &str) -> bool {
    line.split_whitespace().next().is_some_and(is_token)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "\
characters 4-5:  vowel (ae=\"had\", ei=\"haid\", iy=\"heed\")\n\
col2:  duration in msec\n\
\n\
m01ae 323 174\n";

    #[test]
    fn codes_come_from_the_header_and_duration_is_msec() {
        let parsed = parse_vowdata(HEADER).expect("parse");
        assert_eq!(parsed.vowel_codes, vec!["ae", "ei", "iy"]);
        assert_eq!(parsed.unit, TimedataUnit::Milliseconds);
        assert_eq!(parsed.rows[0].token, "m01ae");
        assert_eq!(parsed.rows[0].duration, 323.0);
    }

    #[test]
    fn end_minus_start_within_one_millisecond_agrees() {
        let vowdata = parse_vowdata(HEADER).expect("parse");
        let mismatches = duration_mismatches(
            &[("m01ae".to_string(), 177.3, 500.4)],
            &vowdata.rows,
            TimedataUnit::Milliseconds,
        )
        .expect("check");
        assert!(mismatches.is_empty(), "{mismatches:?}");
    }

    #[test]
    fn a_duration_that_disagrees_is_named() {
        let vowdata = parse_vowdata(HEADER).expect("parse");
        let mismatches = duration_mismatches(
            &[("m01ae".to_string(), 0.0, 100.0)],
            &vowdata.rows,
            TimedataUnit::Milliseconds,
        )
        .expect("check");
        assert_eq!(mismatches.len(), 1);
        assert!(mismatches[0].contains("m01ae"), "{}", mismatches[0]);
    }
}
