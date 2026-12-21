//! Bridge from the plasticity numbers of the previous core to the properties of a plastic axon bundle.
//!
//! Callers read their own input format (an old genome file, a REST request) into [`LegacyPlasticNumbers`]
//! and call [`plastic_properties_from_legacy_numbers`]. This module reads no JSON and no mode text, and
//! holds no defaults: the caller gives every value.

use feagi_connectome::connectome_basis::synapse_models::plasticity::{OneSidedFiring, PlasticityRuleSettings, PlasticityWindow};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    PlasticityMode, SMV2VPlasticDataAxonBundleProperties,
};

/// What the previous core held about a connection that learns, as typed numbers
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LegacyPlasticNumbers {
    pub mode: PlasticityMode,
    /// The multiplier of the connection. Its size is the weight synapses start with, and below 0 they inhibit
    pub multiplier: f32,
    /// In bursts. Wider than the new core's window, so that values it cannot hold can be named
    pub window: u32,
    pub constant: i64,
    pub ltp_multiplier: i8,
    pub ltd_multiplier: i8,
    pub eligibility_decay_bursts: u32,
    /// The learning rate
    pub eta: f32,
    /// None if the connection had no limit
    pub max_weight: Option<f32>,
    pub one_sided_firing: OneSidedFiring,
}

/// Why old plasticity numbers cannot make the properties of an axon bundle
#[derive(Debug, thiserror::Error, Clone, Copy, PartialEq)]
pub enum LegacyPlasticNumbersError {
    #[error("A multiplier of {0} is not possible, it must be a number!")]
    InvalidMultiplier(f32),
    #[error("A plasticity window of {0} bursts is not possible, it must be from 1 to {max}!", max = PlasticityWindow::MAX_BURSTS)]
    InvalidWindow(u32),
    #[error("A learning rate (eta) of {0} is not possible, it must be above 0!")]
    InvalidEta(f32),
    #[error("A maximum weight of {0} is not possible, it must be above 0!")]
    InvalidMaxWeight(f32),
}

/// The properties of a plastic axon bundle that hold the old numbers. The weights start at the size of the
/// multiplier, and the synapses inhibit if it is below 0. The axon bundle is not associative, as the old
/// connections it comes from were not memory connections
pub fn plastic_properties_from_legacy_numbers(
    numbers: &LegacyPlasticNumbers,
) -> Result<SMV2VPlasticDataAxonBundleProperties, LegacyPlasticNumbersError> {
    if !numbers.multiplier.is_finite() {
        return Err(LegacyPlasticNumbersError::InvalidMultiplier(numbers.multiplier));
    }
    let window = u16::try_from(numbers.window)
        .ok()
        .and_then(|bursts| PlasticityWindow::new(bursts).ok())
        .ok_or(LegacyPlasticNumbersError::InvalidWindow(numbers.window))?;
    if !(numbers.eta.is_finite() && numbers.eta > 0.0) {
        return Err(LegacyPlasticNumbersError::InvalidEta(numbers.eta));
    }
    if let Some(max_weight) = numbers.max_weight {
        if !(max_weight.is_finite() && max_weight > 0.0) {
            return Err(LegacyPlasticNumbersError::InvalidMaxWeight(max_weight));
        }
    }
    Ok(SMV2VPlasticDataAxonBundleProperties {
        start_weight: numbers.multiplier.abs(),
        is_inhibitory: numbers.multiplier < 0.0,
        mode: numbers.mode,
        rule: PlasticityRuleSettings {
            window,
            constant: numbers.constant,
            ltp_multiplier: numbers.ltp_multiplier,
            ltd_multiplier: numbers.ltd_multiplier,
            learning_rate: numbers.eta,
            trace_decay_bursts: numbers.eligibility_decay_bursts,
            max_weight: numbers.max_weight,
            one_sided_firing: numbers.one_sided_firing,
            is_associative: false,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A different number in every field, so that swapped fields show
    fn numbers() -> LegacyPlasticNumbers {
        LegacyPlasticNumbers {
            mode: PlasticityMode::RewardGated,
            multiplier: -2.5,
            window: 17,
            constant: 5,
            ltp_multiplier: 3,
            ltd_multiplier: 2,
            eligibility_decay_bursts: 41,
            eta: 0.25,
            max_weight: Some(12.5),
            one_sided_firing: OneSidedFiring::IsIgnored,
        }
    }

    #[test]
    fn every_old_number_reaches_its_own_field() {
        let properties = plastic_properties_from_legacy_numbers(&numbers()).unwrap();
        assert_eq!(properties.start_weight, 2.5);
        assert!(properties.is_inhibitory);
        assert_eq!(properties.mode, PlasticityMode::RewardGated);
        let rule = properties.rule;
        assert_eq!(rule.window.bursts(), 17);
        assert_eq!((rule.constant, rule.ltp_multiplier, rule.ltd_multiplier), (5, 3, 2));
        assert_eq!(rule.trace_decay_bursts, 41);
        assert_eq!(rule.learning_rate, 0.25);
        assert_eq!(rule.max_weight, Some(12.5));
        assert_eq!(rule.one_sided_firing, OneSidedFiring::IsIgnored);
        assert!(!rule.is_associative);
    }

    #[test]
    fn a_positive_multiplier_excites() {
        let properties = plastic_properties_from_legacy_numbers(&LegacyPlasticNumbers {
            multiplier: 4.0,
            ..numbers()
        })
        .unwrap();
        assert_eq!((properties.start_weight, properties.is_inhibitory), (4.0, false));
    }

    #[test]
    fn a_connection_without_a_limit_keeps_none() {
        let properties = plastic_properties_from_legacy_numbers(&LegacyPlasticNumbers {
            max_weight: None,
            ..numbers()
        })
        .unwrap();
        assert_eq!(properties.rule.max_weight, None);
    }

    #[test]
    fn numbers_the_rule_cannot_use_are_refused() {
        let refused = |numbers: LegacyPlasticNumbers| plastic_properties_from_legacy_numbers(&numbers).unwrap_err();
        assert_eq!(
            refused(LegacyPlasticNumbers { window: 0, ..numbers() }),
            LegacyPlasticNumbersError::InvalidWindow(0)
        );
        assert_eq!(
            refused(LegacyPlasticNumbers { window: 32_768, ..numbers() }),
            LegacyPlasticNumbersError::InvalidWindow(32_768)
        );
        assert_eq!(
            refused(LegacyPlasticNumbers { window: 70_000, ..numbers() }),
            LegacyPlasticNumbersError::InvalidWindow(70_000)
        );
        assert!(plastic_properties_from_legacy_numbers(&LegacyPlasticNumbers { window: 32_767, ..numbers() }).is_ok());
        for eta in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert!(
                matches!(
                    refused(LegacyPlasticNumbers { eta, ..numbers() }),
                    LegacyPlasticNumbersError::InvalidEta(_)
                ),
                "{eta}"
            );
        }
        for max_weight in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert!(
                matches!(
                    refused(LegacyPlasticNumbers {
                        max_weight: Some(max_weight),
                        ..numbers()
                    }),
                    LegacyPlasticNumbersError::InvalidMaxWeight(_)
                ),
                "{max_weight}"
            );
        }
        for multiplier in [f32::NAN, f32::INFINITY] {
            assert!(
                matches!(
                    refused(LegacyPlasticNumbers { multiplier, ..numbers() }),
                    LegacyPlasticNumbersError::InvalidMultiplier(_)
                ),
                "{multiplier}"
            );
        }
    }
}
