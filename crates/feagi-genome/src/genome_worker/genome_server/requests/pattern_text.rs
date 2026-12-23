//! How pattern connectivity rules are written outside of the core: in the JSON of the REST API, and in genomes
//! of the old core. Each axis is either a number or a text, like `"?+1"` or `"1..98"`. [`PatternElementValue`]
//! lists the texts and what they mean. Inside the core, a pattern is always a [`ConnectivityRulePatternParameters`].
//!
//! An exception: the migrator reads the same texts and uses these types too, so that they are not written twice.
//! Other structs of the migrator belong into the migrator.
//!
//! Only for JSON, as a format like postcard cannot tell a number from a text

use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::pattern::{
    ConnectivityRulePatternPair, ConnectivityRulePatternParameters, PatternElementValue,
};
use serde::{Deserialize, Serialize};
use crate::basis::cortical_mapping::MappingEnd;
use crate::genome_worker::genome_server::requests::unread::Unread;

/// The pairs of patterns of a rule: `[[source x, y, z], [destination x, y, z]]` each
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PatternTexts(pub Vec<[[PatternTextElement; 3]; 2]>);

/// One axis of a pattern, as written. Not checked yet: any JSON value can be read into this
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PatternTextElement {
    Number(i64),
    Text(String),
    /// Never valid, only kept so that the error can say where it was found
    Unreadable(Unread),
}

/// Why an axis of a pattern could not be read
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
pub enum PatternTextElementError {
    #[error("is not a pattern value. Use a whole number, or one of the texts *, ?, !, ?+, ?-, ?+=, ?-=, ?+N, ?-N, ?-N:?+M, N..M")]
    Unreadable,
    #[error("is negative, which is not a position")]
    Negative,
    #[error("is too large for a position")]
    TooLarge,
}

/// Which axis of a rule could not be read, and why. Says where the value is instead of repeating it, as errors
/// have to be of a fixed size
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[error("The {side} {axis} of pattern pair {pair} {reason}")]
pub struct PatternTextError {
    /// Counted from 1
    pub pair: usize,
    pub side: MappingEnd,
    pub axis: PatternAxis,
    pub reason: PatternTextElementError,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PatternAxis {
    X,
    Y,
    Z,
}

impl core::fmt::Display for PatternAxis {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            PatternAxis::X => "X",
            PatternAxis::Y => "Y",
            PatternAxis::Z => "Z",
        })
    }
}

//region Reading

impl TryFrom<&PatternTextElement> for PatternElementValue {
    type Error = PatternTextElementError;

    fn try_from(element: &PatternTextElement) -> Result<Self, Self::Error> {
        match element {
            PatternTextElement::Number(number) if *number < 0 => Err(PatternTextElementError::Negative),
            PatternTextElement::Number(number) => {
                i32::try_from(*number).map(PatternElementValue::Number).map_err(|_| PatternTextElementError::TooLarge)
            }
            PatternTextElement::Text(text) => read_text(text).ok_or(PatternTextElementError::Unreadable),
            PatternTextElement::Unreadable(_) => Err(PatternTextElementError::Unreadable),
        }
    }
}

impl TryFrom<&PatternTexts> for ConnectivityRulePatternParameters {
    type Error = PatternTextError;

    fn try_from(patterns: &PatternTexts) -> Result<Self, Self::Error> {
        patterns.0.iter().enumerate()
            .map(|(index, [source, destination])| Ok(ConnectivityRulePatternPair {
                source: read_pattern(index + 1, MappingEnd::Source, source)?,
                destination: read_pattern(index + 1, MappingEnd::Destination, destination)?,
            }))
            .collect::<Result<Vec<_>, _>>()
            .map(ConnectivityRulePatternParameters)
    }
}

fn read_pattern(pair: usize, side: MappingEnd, [x, y, z]: &[PatternTextElement; 3]) -> Result<[PatternElementValue; 3], PatternTextError> {
    let read = |axis: PatternAxis, element: &PatternTextElement| {
        PatternElementValue::try_from(element).map_err(|reason| PatternTextError { pair, side, axis, reason })
    };
    Ok([read(PatternAxis::X, x)?, read(PatternAxis::Y, y)?, read(PatternAxis::Z, z)?])
}

/// The texts that the old core accepted in a genome. None for any other, including a number in a text
fn read_text(text: &str) -> Option<PatternElementValue> {
    match text {
        "*" => return Some(PatternElementValue::Wildcard),
        "?" => return Some(PatternElementValue::SameAsSource),
        "!" => return Some(PatternElementValue::ExceptSource),
        "?+" => return Some(PatternElementValue::AboveSource),
        "?-" => return Some(PatternElementValue::BelowSource),
        "?+=" => return Some(PatternElementValue::AtOrAboveSource),
        "?-=" => return Some(PatternElementValue::AtOrBelowSource),
        _ => {}
    }
    if let Some((first, last)) = text.split_once(':') {
        return Some(PatternElementValue::SourceOffsetRange(read_offset(first)?, read_offset(last)?));
    }
    if let Some((first, last)) = text.split_once("..") {
        return Some(PatternElementValue::NumberRange(first.parse().ok()?, last.parse().ok()?));
    }
    read_offset(text).map(PatternElementValue::SourceOffset)
}

/// `?+N` or `?-N`. The old core also took `?N` as `?+N`
fn read_offset(text: &str) -> Option<i32> {
    text.strip_prefix('?')?.parse().ok()
}

//endregion

//region Writing

impl From<&PatternElementValue> for PatternTextElement {
    fn from(value: &PatternElementValue) -> Self {
        let text = match *value {
            PatternElementValue::Number(number) => return PatternTextElement::Number(number.into()),
            PatternElementValue::Wildcard => "*".to_string(),
            PatternElementValue::SameAsSource => "?".to_string(),
            PatternElementValue::NumberRange(first, last) => format!("{first}..{last}"),
            PatternElementValue::ExceptSource => "!".to_string(),
            PatternElementValue::AboveSource => "?+".to_string(),
            PatternElementValue::BelowSource => "?-".to_string(),
            PatternElementValue::AtOrAboveSource => "?+=".to_string(),
            PatternElementValue::AtOrBelowSource => "?-=".to_string(),
            PatternElementValue::SourceOffset(offset) => format!("?{offset:+}"),
            PatternElementValue::SourceOffsetRange(first, last) => format!("?{first:+}:?{last:+}"),
        };
        PatternTextElement::Text(text)
    }
}

impl From<&ConnectivityRulePatternParameters> for PatternTexts {
    fn from(parameters: &ConnectivityRulePatternParameters) -> Self {
        PatternTexts(parameters.0.iter().map(|pair| [
            pair.source.each_ref().map(PatternTextElement::from),
            pair.destination.each_ref().map(PatternTextElement::from),
        ]).collect())
    }
}

//endregion
