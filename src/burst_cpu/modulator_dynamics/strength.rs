//! How strongly something may act

/// Whether something may act this burst, and how strongly
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ModulatedStrength {
    /// As if nothing modulated it
    Open,
    /// Not at all
    Closed,
    /// Multiplied by this. Always above 0 and never exactly 1
    Scaled(f32),
}

impl ModulatedStrength {
    /// 1 is open, 0 or less (or not a number) is closed, anything else scales
    pub fn from_factor(factor: f32) -> Self {
        if factor == 1.0 {
            Self::Open
        } else if factor > 0.0 {
            Self::Scaled(factor)
        } else {
            Self::Closed
        }
    }

    /// 1, 0 or the factor
    pub const fn factor(self) -> f32 {
        match self {
            Self::Open => 1.0,
            Self::Closed => 0.0,
            Self::Scaled(factor) => factor,
        }
    }

    pub fn apply(self, value: f32) -> f32 {
        match self {
            Self::Open => value,
            Self::Closed => 0.0,
            Self::Scaled(factor) => value * factor,
        }
    }

    pub const fn is_closed(self) -> bool {
        matches!(self, Self::Closed)
    }
}
