//! Which connectivity rules are built in, and how the identifiers of all of them are saved
#![cfg(feature = "std")]

use crate::basis::target_frequency::TargetFrequency;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{ConnectivityRuleIdentifier, UserDefinedConnectivityRuleID};
use crate::feagi_genome::data::genomes::genome_builder::GenomeBuilder;

const BUILT_IN: [(ConnectivityRuleIdentifier, &[u8], &str); 10] = [
    (ConnectivityRuleIdentifier::AllToAll, &[0], "All to All"),
    (ConnectivityRuleIdentifier::Projector, &[7], "Projector"),
    (ConnectivityRuleIdentifier::TransposeXY, &[8], "Transpose XY"),
    (ConnectivityRuleIdentifier::TransposeYZ, &[9], "Transpose YZ"),
    (ConnectivityRuleIdentifier::TransposeXZ, &[10], "Transpose XZ"),
    (ConnectivityRuleIdentifier::LastToFirst, &[11], "Last to First"),
    (ConnectivityRuleIdentifier::FirstToLast, &[12], "First to Last"),
    (ConnectivityRuleIdentifier::Sweeper, &[13], "Sweeper"),
    (ConnectivityRuleIdentifier::Tile, &[14], "Tile"),
    (ConnectivityRuleIdentifier::RotatorZ, &[15], "Rotator Z"),
];

/// Genomes hold these bytes. If this fails, saved genomes would be read as having different rules
#[test]
fn saved_bytes_of_identifiers_never_change() {
    for (identifier, bytes, _) in BUILT_IN {
        assert_eq!(postcard::to_allocvec(&identifier).unwrap(), bytes, "{identifier}");
        assert_eq!(postcard::from_bytes::<ConnectivityRuleIdentifier>(bytes).unwrap(), identifier);
        assert!(identifier.is_built_in_connectivity_rule());
    }
    let id = UserDefinedConnectivityRuleID::new_random();
    for (kind, identifier) in [
        (1, ConnectivityRuleIdentifier::AllToVoxel(id)),
        (2, ConnectivityRuleIdentifier::SingleVoxel(id)),
        (3, ConnectivityRuleIdentifier::VoxelToAll(id)),
        (4, ConnectivityRuleIdentifier::Vector(id)),
        (5, ConnectivityRuleIdentifier::Pattern(id)),
        (6, ConnectivityRuleIdentifier::KnownList(id)),
        (16, ConnectivityRuleIdentifier::Randomizer(id)),
    ] {
        assert_eq!(postcard::to_allocvec(&identifier).unwrap()[0], kind, "{identifier}");
        assert!(!identifier.is_built_in_connectivity_rule());
    }
}

#[test]
fn every_genome_has_the_built_in_rules() {
    let frequency = TargetFrequency::new_from_frequency(30.0).unwrap();
    let genome = GenomeBuilder::<FeagiIndexQuantizationLegacy>::init_essentials_genome(frequency).export_as_storage_genome_lite();
    for (identifier, _, name) in BUILT_IN {
        let rule = &genome.get_connectivity_rules()[&identifier];
        assert_eq!(rule.get_name(), name);
        assert!(!rule.get_description().is_empty());
        assert!(!rule.can_be_stored_in_genome(), "{name} would be saved with the genome");
    }
}
