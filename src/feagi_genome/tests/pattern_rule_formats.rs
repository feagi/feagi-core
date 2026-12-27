//! How pattern connectivity rules are saved, and how they are written for REST clients and genomes of
//! the old core
#![cfg(feature = "std")]

use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::pattern::PatternElementValue::{self, *};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::pattern::{ConnectivityRulePatternPair, ConnectivityRulePatternParameters};
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{ConnectivityRuleMappingContainerEnum, ConnectivityRuleMappingUserContainer};
use crate::feagi_genome::genome_worker::genome_server::requests::pattern_text::{PatternTextElement, PatternTextElementError, PatternTexts};
use crate::feagi_genome::data::containers::GenomeObjectMetadata;

/// Every kind of element, how postcard writes it, and how clients and old genomes write it
fn every_element() -> Vec<(PatternElementValue, Vec<u8>, serde_json::Value)> {
    vec![
        (Number(5), vec![0, 10], 5.into()),
        (Wildcard, vec![1], "*".into()),
        (SameAsSource, vec![2], "?".into()),
        (NumberRange(1, 98), vec![3, 2, 196, 1], "1..98".into()),
        (ExceptSource, vec![4], "!".into()),
        (AboveSource, vec![5], "?+".into()),
        (BelowSource, vec![6], "?-".into()),
        (AtOrAboveSource, vec![7], "?+=".into()),
        (AtOrBelowSource, vec![8], "?-=".into()),
        (SourceOffset(-2), vec![9, 3], "?-2".into()),
        (SourceOffsetRange(-1, 3), vec![10, 1, 6], "?-1:?+3".into()),
    ]
}

/// A rule with every kind of element on both sides of every axis
fn every_element_everywhere() -> ConnectivityRulePatternParameters {
    ConnectivityRulePatternParameters(every_element().into_iter().map(|(element, ..)| ConnectivityRulePatternPair { source: [element; 3], destination: [element; 3] }).collect())
}

/// Genomes hold these bytes. If this fails, saved genomes would be read as different rules
#[test]
fn saved_bytes_of_an_element_never_change() {
    for (element, bytes, _) in every_element() {
        assert_eq!(postcard::to_allocvec(&element).unwrap(), bytes, "{element:?}");
        assert_eq!(postcard::from_bytes::<PatternElementValue>(&bytes).unwrap(), element);
    }
}

#[test]
fn rules_survive_saving_and_loading() {
    let parameters = every_element_everywhere();
    let bytes = postcard::to_allocvec(&parameters).unwrap();
    assert_eq!(postcard::from_bytes::<ConnectivityRulePatternParameters>(&bytes).unwrap(), parameters);
    let json = serde_json::to_string(&parameters).unwrap();
    assert_eq!(serde_json::from_str::<ConnectivityRulePatternParameters>(&json).unwrap(), parameters);

    // And as a genome holds them
    type Container = ConnectivityRuleMappingContainerEnum<FeagiIndexQuantizationLegacy>;
    let container = Container::Pattern(ConnectivityRuleMappingUserContainer::new(
        parameters.clone(),
        GenomeObjectMetadata { name: "a rule".to_string(), description: "of patterns".to_string() },
    ));
    let bytes = postcard::to_allocvec(&container).unwrap();
    let Container::Pattern(loaded) = postcard::from_bytes(&bytes).unwrap() else { panic!("loaded as another kind of rule") };
    assert_eq!(loaded.get_parameters(), &parameters);
    assert_eq!(loaded.get_metadata().name, "a rule");
}

#[test]
fn legacy_json_is_read_and_written_the_same() {
    for (element, _, json) in every_element() {
        let written = PatternTextElement::from(&element);
        assert_eq!(serde_json::to_value(&written).unwrap(), json);
        let read: PatternTextElement = serde_json::from_value(json).unwrap();
        assert_eq!(PatternElementValue::try_from(&read), Ok(element));
    }
    let parameters = every_element_everywhere();
    assert_eq!(ConnectivityRulePatternParameters::try_from(&PatternTexts::from(&parameters)), Ok(parameters));
}

/// Other ways to write the same, all of which the old core could load
#[test]
fn unusual_texts_of_the_old_core_are_read() {
    let read = |text: &str| PatternElementValue::try_from(&PatternTextElement::Text(text.to_string()));
    for (text, element, written) in [
        ("?+0", SourceOffset(0), "?+0"),
        ("?5", SourceOffset(5), "?+5"),
        ("?+3:?-3", SourceOffsetRange(3, -3), "?+3:?-3"),
        ("?1:?2", SourceOffsetRange(1, 2), "?+1:?+2"),
        ("3..1", NumberRange(3, 1), "3..1"),
        ("-1..2", NumberRange(-1, 2), "-1..2"),
        ("+1..+3", NumberRange(1, 3), "1..3"),
    ] {
        assert_eq!(read(text), Ok(element), "{text}");
        assert_eq!(PatternTextElement::from(&element), PatternTextElement::Text(written.to_string()));
    }
}

#[test]
fn unreadable_values_are_refused() {
    use PatternTextElementError::{Negative, TooLarge, Unreadable};
    for (json, reason) in [
        ("\"1-98\"", Unreadable), ("\"1:98\"", Unreadable), ("\"5\"", Unreadable), ("\"\"", Unreadable), ("\" ?\"", Unreadable), ("\"**\"", Unreadable),
        ("\"?x\"", Unreadable), ("\"?+=1\"", Unreadable), ("\"?+-1\"", Unreadable), ("\"1..\"", Unreadable), ("\"..2\"", Unreadable), ("\"1..2..3\"", Unreadable),
        ("\"1...3\"", Unreadable), ("\"?-2:?\"", Unreadable), ("\"?-1:?+1:?+2\"", Unreadable), ("\"?99999999999\"", Unreadable), ("\"0..2147483648\"", Unreadable),
        ("1.5", Unreadable), ("5.0", Unreadable), ("null", Unreadable), ("true", Unreadable), ("[1]", Unreadable), ("99999999999999999999", Unreadable),
        ("-3", Negative), ("2147483648", TooLarge),
    ] {
        let element: PatternTextElement = serde_json::from_str(json).unwrap();
        assert_eq!(PatternElementValue::try_from(&element), Err(reason), "{json}");
    }
}

#[test]
fn the_error_names_where_it_could_not_be_read() {
    let patterns: PatternTexts = serde_json::from_str(r#"[[["*", "*", "*"], ["?", "?", "?"]], [["*", "*", 0], ["?", "1-98", "?"]]]"#).unwrap();
    let error = ConnectivityRulePatternParameters::try_from(&patterns).unwrap_err();
    assert!(error.to_string().starts_with("The destination Y of pattern pair 2 is not a pattern value. Use "), "{error}");
}
