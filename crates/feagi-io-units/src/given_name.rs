//! The name an agent gives one of its units

use core::fmt;
use serde::{Deserialize, Serialize};

/// The most bytes of a name that an agent gives
pub const MAX_GIVEN_NAME_BYTES: usize = 96;

/// A name an agent gave a unit. Only made through [`GivenName::new`], so it always has something to show
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GivenName(heapless::String<MAX_GIVEN_NAME_BYTES>);

impl GivenName {
    pub fn new(name: &str) -> Result<Self, GivenNameError> {
        check_given_name(name)?;
        name.try_into().map(Self).map_err(|_| GivenNameError::TooLong)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// If a text could be a [`GivenName`]
pub fn check_given_name(name: &str) -> Result<(), GivenNameError> {
    if name.chars().all(shows_nothing) {
        return Err(GivenNameError::Empty);
    }
    if name.len() > MAX_GIVEN_NAME_BYTES {
        return Err(GivenNameError::TooLong);
    }
    if name.contains(|sign: char| sign.is_control() || matches!(sign, '\u{2028}' | '\u{2029}')) {
        return Err(GivenNameError::NotShown);
    }
    Ok(())
}

/// The signs without a width are no spaces for `is_whitespace`
fn shows_nothing(sign: char) -> bool {
    sign.is_whitespace() || matches!(sign, '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{FEFF}')
}

/// The texts go on after what the name is of
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GivenNameError {
    /// Or only spaces, also ones without a width
    Empty,
    /// More than [`MAX_GIVEN_NAME_BYTES`]
    TooLong,
    /// Has a line break, a tab or another control character among others
    NotShown,
}

impl fmt::Display for GivenNameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("is empty. Enter a name or leave it out"),
            Self::TooLong => write!(
                f,
                "is too long. Use at most {MAX_GIVEN_NAME_BYTES} plain letters. Accented letters and other alphabets take more room, so fewer of them fit"
            ),
            Self::NotShown => f.write_str("has a line break, a tab or another character that can't be shown. Remove it"),
        }
    }
}

impl core::error::Error for GivenNameError {}
