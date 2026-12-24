//! The name an agent gives one of its units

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

fn check_given_name(name: &str) -> Result<(), GivenNameError> {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GivenNameError {
    /// Or only spaces, also ones without a width
    Empty,
    /// More than [`MAX_GIVEN_NAME_BYTES`]
    TooLong,
    /// Has a line break, a tab or another control character among others
    NotShown,
}
