// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

//! Genome features this library build understands, and the typed error for one it does not.
//!
//! A genome written by a newer build can name a feature (today: a modulator type) that an
//! older reader has never heard of. That is not a corrupt genome: upgrading the reader is the
//! remedy. [`UnknownFeature`] carries the kind and the unknown value so callers can tell it
//! apart from an invalid genome, and [`supported_features`] lists what this build reads. The
//! list is derived from the library's own enums, never kept by hand.

use super::modulator::ModulatorKind;
use std::error::Error;
use std::fmt;

/// A category of genome feature whose set of values grows between FEAGI releases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FeatureKind {
    /// The `type` of a modulator instance (for example `neuro.leak`).
    ModulatorType,
}

impl FeatureKind {
    /// Every feature kind, in stable order.
    pub fn all() -> &'static [Self] {
        &[Self::ModulatorType]
    }

    /// Stable machine name used in APIs and error bodies.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ModulatorType => "modulator_type",
        }
    }

    /// Parse a machine name produced by [`FeatureKind::as_str`].
    pub fn parse(value: &str) -> Option<Self> {
        Self::all()
            .iter()
            .copied()
            .find(|kind| kind.as_str() == value)
    }

    /// Human wording used inside messages.
    fn label(self) -> &'static str {
        match self {
            Self::ModulatorType => "modulator type",
        }
    }

    /// Every value of this kind that this build reads, in stable order.
    pub fn supported_values(self) -> Vec<&'static str> {
        match self {
            Self::ModulatorType => ModulatorKind::all().iter().map(|k| k.as_str()).collect(),
        }
    }
}

impl fmt::Display for FeatureKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A genome names a feature value this build does not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownFeature {
    /// Which kind of feature it is.
    pub kind: FeatureKind,
    /// The value the genome used.
    pub value: String,
}

impl UnknownFeature {
    /// An unknown `value` of `kind`.
    pub fn new(kind: FeatureKind, value: impl Into<String>) -> Self {
        Self {
            kind,
            value: value.into(),
        }
    }
}

impl fmt::Display for UnknownFeature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown {} '{}'", self.kind.label(), self.value)
    }
}

impl Error for UnknownFeature {}

/// Every feature this build reads, as `(kind, values)` in stable order.
pub fn supported_features() -> Vec<(FeatureKind, Vec<&'static str>)> {
    FeatureKind::all()
        .iter()
        .map(|kind| (*kind, kind.supported_values()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_feature_message_names_kind_and_value() {
        let err = UnknownFeature::new(FeatureKind::ModulatorType, "neuro.future");
        assert_eq!(err.to_string(), "unknown modulator type 'neuro.future'");
    }

    #[test]
    fn supported_modulator_types_come_from_the_enum() {
        let all = supported_features();
        let (kind, values) = &all[0];
        assert_eq!(*kind, FeatureKind::ModulatorType);
        assert_eq!(values.len(), ModulatorKind::all().len());
        assert!(values.contains(&"neuro.constant_leak"));
        for modulator in ModulatorKind::all() {
            assert!(values.contains(&modulator.as_str()));
        }
    }

    #[test]
    fn kind_names_round_trip() {
        for kind in FeatureKind::all() {
            assert_eq!(FeatureKind::parse(kind.as_str()), Some(*kind));
        }
        assert_eq!(FeatureKind::parse("nope"), None);
    }

    #[test]
    fn modulator_parse_returns_the_typed_error() {
        let err = ModulatorKind::parse("neuro.future").unwrap_err();
        assert_eq!(err.kind, FeatureKind::ModulatorType);
        assert_eq!(err.value, "neuro.future");
    }
}
