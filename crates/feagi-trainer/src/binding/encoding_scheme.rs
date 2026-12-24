//! Registry of encoding schemes (value to spikes); an unavailable scheme is an error, never a fallback.

use serde::{Deserialize, Serialize};

use crate::error::TrainerError;

/// Bin spacing along the column for population coding (`PercentageNeuronPositioning`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BinSpacing {
    /// Uniformly spaced bins.
    Linear,
    /// Exponentially spaced bins (denser near zero).
    Fractional,
}

/// A neural encoding scheme selectable per run, tagged by `scheme` on the wire.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "scheme", rename_all = "snake_case")]
pub enum EncodingScheme {
    /// Single spike at the bin matching the value (population/positional coding). Available.
    PopulationSingleSpike {
        /// Number of bins along the cortical column (the `NeuronDepth`).
        bins: u32,
        /// Bin spacing.
        spacing: BinSpacing,
    },
    /// Value -> firing rate over a tick window. Registered; not yet available (Appendix E).
    Rate {
        /// Number of ticks the rate is integrated over.
        window_ticks: u32,
        /// Maximum spike count mapped to the value's upper bound.
        max_rate: u32,
    },
    /// Value -> spike latency within a tick window. Registered; not yet available.
    Temporal {
        /// Number of ticks the latency is measured within.
        window_ticks: u32,
    },
    /// Value encoded as graded potential (MiscData P). Snapshot and stream.
    Value,
}

/// A resolved, available population-coding configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedEncodingScheme {
    /// Number of bins (the cortical column `NeuronDepth`).
    pub bins: u32,
    /// Bin spacing.
    pub spacing: BinSpacing,
}

impl EncodingScheme {
    /// Stable wire name of the scheme variant.
    pub fn name(&self) -> &'static str {
        match self {
            EncodingScheme::PopulationSingleSpike { .. } => "population_single_spike",
            EncodingScheme::Rate { .. } => "rate",
            EncodingScheme::Temporal { .. } => "temporal",
            EncodingScheme::Value => "value",
        }
    }

    /// Whether this scheme is backed by a FEAGI coder today.
    pub fn is_available(&self) -> bool {
        matches!(self, EncodingScheme::PopulationSingleSpike { .. } | EncodingScheme::Value)
    }

    /// Resolves the scheme to a configuration.
    /// [`TrainerError::Config`] for a scheme without a FEAGI coder or bad parameters (e.g. zero bins).
    pub fn resolve(&self) -> Result<ResolvedEncodingScheme, TrainerError> {
        match self {
            EncodingScheme::PopulationSingleSpike { bins, spacing } => {
                if *bins == 0 {
                    return Err(TrainerError::Config("population_single_spike requires bins > 0".to_string()));
                }
                Ok(ResolvedEncodingScheme {
                    bins: *bins,
                    spacing: *spacing,
                })
            }
            EncodingScheme::Value => Ok(ResolvedEncodingScheme {
                bins: 1,
                spacing: BinSpacing::Linear,
            }),
            other => Err(TrainerError::Config(format!(
                "encoding scheme '{}' is registered but not yet available in FEAGI's coders \
                 (see design Appendix E); select 'population_single_spike' or 'value'",
                other.name()
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn population_resolves() {
        let scheme = EncodingScheme::PopulationSingleSpike {
            bins: 8,
            spacing: BinSpacing::Linear,
        };
        assert!(scheme.is_available());
        let resolved = scheme.resolve().expect("resolve");
        assert_eq!(resolved.bins, 8);
        assert_eq!(resolved.spacing, BinSpacing::Linear);
    }

    #[test]
    fn zero_bins_is_error() {
        let scheme = EncodingScheme::PopulationSingleSpike {
            bins: 0,
            spacing: BinSpacing::Linear,
        };
        assert!(scheme.resolve().is_err());
    }

    #[test]
    fn unavailable_schemes_error_explicitly() {
        for scheme in [
            EncodingScheme::Rate {
                window_ticks: 10,
                max_rate: 5,
            },
            EncodingScheme::Temporal { window_ticks: 10 },
        ] {
            assert!(!scheme.is_available());
            assert!(matches!(scheme.resolve(), Err(TrainerError::Config(_))));
        }
    }

    #[test]
    fn value_resolves_as_depth_one() {
        assert!(EncodingScheme::Value.is_available());
        let resolved = EncodingScheme::Value.resolve().expect("resolve");
        assert_eq!(resolved.bins, 1);
        assert_eq!(resolved.spacing, BinSpacing::Linear);
    }

    #[test]
    fn scheme_is_self_describing_on_wire() {
        let scheme = EncodingScheme::PopulationSingleSpike {
            bins: 8,
            spacing: BinSpacing::Fractional,
        };
        let json = serde_json::to_value(&scheme).expect("serialize");
        assert_eq!(json["scheme"], serde_json::json!("population_single_spike"));
        let restored: EncodingScheme = serde_json::from_value(json).expect("deserialize");
        assert_eq!(restored, scheme);
    }
}
