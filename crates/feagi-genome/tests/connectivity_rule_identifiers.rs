//! Which connectivity rules are built in, and how the identifiers of all of them are saved
#![cfg(feature = "std")]

use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::function::ConnectivityFunction;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::projector::ProjectorAxes;
use feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{ConnectivityRuleIdentifier, UserDefinedConnectivityRuleID};
use feagi_genome::data::genomes::genome_builder::GenomeBuilder;

const BUILT_IN: [(ConnectivityRuleIdentifier, &[u8], &str); 10] = [
    (ConnectivityRuleIdentifier::AllToAll, &[0], "All to All"),
    (ConnectivityRuleIdentifier::Projector(ProjectorAxes::Straight), &[7, 0], "Projector"),
    (ConnectivityRuleIdentifier::Projector(ProjectorAxes::SwappedXY), &[7, 1], "Transpose XY"),
    (ConnectivityRuleIdentifier::Projector(ProjectorAxes::SwappedYZ), &[7, 2], "Transpose YZ"),
    (ConnectivityRuleIdentifier::Projector(ProjectorAxes::SwappedXZ), &[7, 3], "Transpose XZ"),
    (ConnectivityRuleIdentifier::Function(ConnectivityFunction::LastToFirst), &[8, 0], "Last to First"),
    (ConnectivityRuleIdentifier::Function(ConnectivityFunction::FirstToLast), &[8, 1], "First to Last"),
    (ConnectivityRuleIdentifier::Function(ConnectivityFunction::Sweeper), &[8, 2], "Sweeper"),
    (ConnectivityRuleIdentifier::Function(ConnectivityFunction::Tile), &[8, 3], "Tile"),
    (ConnectivityRuleIdentifier::Function(ConnectivityFunction::RotatorZ), &[8, 4], "Rotator Z"),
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
        (9, ConnectivityRuleIdentifier::Randomizer(id)),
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
