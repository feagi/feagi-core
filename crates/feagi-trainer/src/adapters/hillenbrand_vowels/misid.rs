//! Parser for `misid.dat`.
//!
//! The file lists tokens whose majority listener vote was not the vowel the talker intended.
//! The first field is the stem plus a short suffix (`m04eh.w`). Those stems are excluded
//! unless the caller sets `include_misidentified`.

/// Stems listed as misidentified, plus rows that could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MisidFile {
    /// Filename stems, such as `m04eh`.
    pub tokens: Vec<String>,
    /// Rows that are not a token. Never dropped quietly.
    pub row_issues: Vec<String>,
}

/// Parses misid text. An empty file lists nothing.
pub fn parse_misid(text: &str) -> MisidFile {
    let mut tokens = Vec::new();
    let mut row_issues = Vec::new();
    for (offset, line) in text.lines().enumerate() {
        let line = line.trim_end_matches('\r').trim();
        if line.is_empty() {
            continue;
        }
        let display = offset + 1;
        let Some(field) = line.split_whitespace().next() else {
            continue;
        };
        let stem = field
            .strip_suffix(".wav")
            .or_else(|| field.strip_suffix(".w"))
            .unwrap_or(field);
        if !is_stem(stem) {
            row_issues.push(format!(
                "misid line {display} token '{field}' is not a Hillenbrand stem"
            ));
            continue;
        }
        if tokens.iter().any(|earlier| earlier == stem) {
            row_issues.push(format!("misid lists {stem} more than once"));
            continue;
        }
        tokens.push(stem.to_string());
    }
    MisidFile { tokens, row_issues }
}

fn is_stem(token: &str) -> bool {
    let bytes = token.as_bytes();
    bytes.len() == 5
        && matches!(bytes[0], b'm' | b'w' | b'b' | b'g')
        && bytes[1].is_ascii_digit()
        && bytes[2].is_ascii_digit()
        && bytes[3].is_ascii_lowercase()
        && bytes[4].is_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_short_suffix_is_stripped() {
        let parsed = parse_misid("m04eh.w     30.0   ae *\nb01aw.wav  10.0\n");
        assert_eq!(parsed.tokens, vec!["m04eh", "b01aw"]);
        assert!(parsed.row_issues.is_empty());
    }
}
