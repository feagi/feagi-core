//! Hillenbrand token filenames.
//!
//! A token stem is five characters: group letter, two-digit talker number, two-letter vowel.
//! Gaps in the talker numbers are not an error. The stem is the name without `.wav`.

use super::config::SpeakerGroup;

/// One filename that matches the Hillenbrand token pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedTokenName {
    /// Five-character stem, such as `m01ae`.
    pub stem: String,
    /// Group letter plus the two-digit talker number, such as `m01`.
    pub speaker_id: String,
    /// `m`, `w`, `b`, or `g`.
    pub group_letter: char,
    /// Speaker group the letter belongs to.
    pub group: SpeakerGroup,
    /// Vowel code, characters 4-5.
    pub vowel: String,
}

/// Parses a token stem. `vowel_codes` is the dataset header's list. Returns the reason
/// the name cannot be placed.
pub fn parse_token_stem(stem: &str, vowel_codes: &[String]) -> Result<ParsedTokenName, String> {
    let bytes = stem.as_bytes();
    if bytes.len() != 5 || !stem.is_ascii() {
        return Err(format!(
            "token name '{stem}' is not a 5-character Hillenbrand stem"
        ));
    }
    let letter = bytes[0] as char;
    let group = match letter {
        'm' => SpeakerGroup::AdultMen,
        'w' => SpeakerGroup::AdultWomen,
        'b' | 'g' => SpeakerGroup::Children,
        _ => {
            return Err(format!(
                "token name '{stem}' group letter '{letter}' is not m, w, b, or g"
            ));
        }
    };
    if !bytes[1].is_ascii_digit() || !bytes[2].is_ascii_digit() {
        return Err(format!(
            "token name '{stem}' talker number is not two digits"
        ));
    }
    let vowel = stem[3..5].to_string();
    if !vowel_codes.iter().any(|code| code == &vowel) {
        return Err(format!(
            "token name '{stem}' vowel '{vowel}' is not in the dataset header ({})",
            vowel_codes.join(", ")
        ));
    }
    Ok(ParsedTokenName {
        speaker_id: format!("{letter}{}", &stem[1..3]),
        group_letter: letter,
        group,
        vowel,
        stem: stem.to_string(),
    })
}

/// Which unpacked folder a token file was found in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenFolder {
    /// `men/`
    Men,
    /// `women/`
    Women,
    /// `kids/`
    Kids,
}

impl TokenFolder {
    /// Folder name as it appears on disk.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Men => "men",
            Self::Women => "women",
            Self::Kids => "kids",
        }
    }

    /// True when `letter` is the group that folder holds.
    pub fn accepts(self, letter: char) -> bool {
        matches!(
            (self, letter),
            (Self::Men, 'm') | (Self::Women, 'w') | (Self::Kids, 'b' | 'g')
        )
    }
}
