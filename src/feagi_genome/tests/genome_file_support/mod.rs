//! Compares two genomes field by field, through the public getters, for the genome file tests.
//! Used by this crate's tests and by the migrator's round trip test.
#![allow(dead_code)] // Not every test uses every helper

use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapper, ConnectivityRuleMapperEnum};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticQuantEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisGeneratorTag;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::feagi_genome::data::genomes::storage::{GenomeStorageLite, GenomeStorageLiteOrFull};
use std::collections::BTreeSet;
use std::fmt::Debug;

/// Number of pairs and a hash of every pair in order, so that the pairs themselves are compared
fn pairs_fingerprint<FIQ: FeagiIndexQuantization>(mapper: &ConnectivityRuleMapperEnum<FIQ>) -> (usize, u64) {
    fn each<FIQ: FeagiIndexQuantization, M: ConnectivityRuleMapper<FIQ>>(mapper: &M) -> (usize, u64) {
        let (mut count, mut hash) = (0usize, 0xcbf29ce484222325u64);
        for pair in mapper.iter() {
            for part in [
                pair.synapse_index.quant_to_usize(),
                pair.source_neuron_index.quant_to_usize(),
                pair.destination_neuron_index.quant_to_usize(),
            ] {
                hash = (hash ^ part as u64).wrapping_mul(0x100000001b3);
            }
            count += 1;
        }
        (count, hash)
    }
    match mapper {
        ConnectivityRuleMapperEnum::KnownList(m) => each::<FIQ, _>(m),
        ConnectivityRuleMapperEnum::AllToAll(m) => each::<FIQ, _>(m),
        ConnectivityRuleMapperEnum::AllToVoxel(m) => each::<FIQ, _>(m),
        ConnectivityRuleMapperEnum::Pattern(m) => each::<FIQ, _>(m),
        ConnectivityRuleMapperEnum::SingleVoxelMap(m) => each::<FIQ, _>(m),
        ConnectivityRuleMapperEnum::VoxelToAll(m) => each::<FIQ, _>(m),
        ConnectivityRuleMapperEnum::Vector(m) => each::<FIQ, _>(m),
        ConnectivityRuleMapperEnum::Projector(m) => each::<FIQ, _>(m),
        ConnectivityRuleMapperEnum::TransposeXY(m) => each::<FIQ, _>(m),
        ConnectivityRuleMapperEnum::TransposeYZ(m) => each::<FIQ, _>(m),
        ConnectivityRuleMapperEnum::TransposeXZ(m) => each::<FIQ, _>(m),
        ConnectivityRuleMapperEnum::LastToFirst(m) => each::<FIQ, _>(m),
        ConnectivityRuleMapperEnum::FirstToLast(m) => each::<FIQ, _>(m),
        ConnectivityRuleMapperEnum::Sweeper(m) => each::<FIQ, _>(m),
        ConnectivityRuleMapperEnum::Tile(m) => each::<FIQ, _>(m),
        ConnectivityRuleMapperEnum::RotatorZ(m) => each::<FIQ, _>(m),
        ConnectivityRuleMapperEnum::Randomizer(m) => each::<FIQ, _>(m),
    }
}

fn same_keys<K: Debug + Ord>(what: &str, left: impl Iterator<Item = K>, right: impl Iterator<Item = K>) {
    let (left, right): (BTreeSet<K>, BTreeSet<K>) = (left.collect(), right.collect());
    assert_eq!(left, right, "the {what} differ");
}

/// Panics, naming the object, at the first difference between the two genomes
pub fn assert_same_genome<FIQ: FeagiIndexQuantization>(original: &GenomeStorageLiteOrFull<FIQ>, loaded: &GenomeStorageLiteOrFull<FIQ>) {
    let (GenomeStorageLiteOrFull::Lite(original), GenomeStorageLiteOrFull::Lite(loaded)) = (original, loaded) else {
        panic!("only lite genomes are compared");
    };
    assert_same_lite(original, loaded);
}

pub fn assert_same_lite<FIQ: FeagiIndexQuantization>(original: &GenomeStorageLite<FIQ>, loaded: &GenomeStorageLite<FIQ>) {
    assert_eq!(original.get_target_frequency(), loaded.get_target_frequency(), "refresh rate");
    assert_eq!(
        format!("{:?}", original.get_root_brain_region()),
        format!("{:?}", loaded.get_root_brain_region()),
        "root region"
    );

    let key = |id: &dyn Debug| format!("{id:?}");
    same_keys(
        "inner regions",
        original.get_inner_brain_regions().keys().map(|k| key(k)),
        loaded.get_inner_brain_regions().keys().map(|k| key(k)),
    );
    for (id, region) in original.get_inner_brain_regions() {
        assert_eq!(
            format!("{region:?}"),
            format!("{:?}", loaded.get_inner_brain_regions()[id]),
            "region {id}"
        );
    }

    same_keys(
        "areas",
        original.get_cortical_areas().keys().map(|k| key(k)),
        loaded.get_cortical_areas().keys().map(|k| key(k)),
    );
    for (id, area) in original.get_cortical_areas() {
        assert_eq!(format!("{area:?}"), format!("{:?}", loaded.get_cortical_areas()[id]), "area {id}");
        // By name, as the debug text is written by hand and could leave a field out
        assert_eq!(area.get_leak(), loaded.get_cortical_areas()[id].get_leak(), "leak of area {id}");
        assert_eq!(area.is_visible(), loaded.get_cortical_areas()[id].is_visible(), "visibility of area {id}");
        assert_eq!(
            area.get_sub_group(),
            loaded.get_cortical_areas()[id].get_sub_group(),
            "sub group of area {id}"
        );
        assert_eq!(
            area.get_modulators(),
            loaded.get_cortical_areas()[id].get_modulators(),
            "modulators of area {id}"
        );
    }

    same_keys(
        "rules",
        original.get_connectivity_rules().keys().map(|k| key(k)),
        loaded.get_connectivity_rules().keys().map(|k| key(k)),
    );
    for (id, rule) in original.get_connectivity_rules() {
        assert_eq!(format!("{rule:?}"), format!("{:?}", loaded.get_connectivity_rules()[id]), "rule {id}");
    }

    same_keys(
        "memory inputs",
        original.get_memory_inputs().keys().map(|k| key(k)),
        loaded.get_memory_inputs().keys().map(|k| key(k)),
    );
    for (id, input) in original.get_memory_inputs() {
        assert_eq!(input.twin, loaded.get_memory_inputs()[id].twin, "twin of memory input {id:?}");
    }

    same_keys(
        "learned mappings",
        original.get_learned_mappings().keys().map(|k| key(k)),
        loaded.get_learned_mappings().keys().map(|k| key(k)),
    );
    for (id, learned) in original.get_learned_mappings() {
        assert_eq!(learned, &loaded.get_learned_mappings()[id], "learned mapping {id:?}");
    }

    same_keys(
        "modulators",
        original.get_modulators().keys().map(|k| key(k)),
        loaded.get_modulators().keys().map(|k| key(k)),
    );
    for (id, modulator) in original.get_modulators() {
        assert_eq!(modulator, &loaded.get_modulators()[id], "modulator {id}");
    }

    same_keys(
        "mapped area pairs",
        original.get_mappings_voxel_to_voxel().keys().map(|k| key(k)),
        loaded.get_mappings_voxel_to_voxel().keys().map(|k| key(k)),
    );
    for (pair, container) in original.get_mappings_voxel_to_voxel() {
        let other = &loaded.get_mappings_voxel_to_voxel()[pair];
        same_keys(
            "mapping entries",
            container.get_mappings().keys().map(|k| key(k)),
            other.get_mappings().keys().map(|k| key(k)),
        );
        for (entry_id, entry) in container.get_mappings() {
            let other_entry = &other.get_mappings()[entry_id];
            assert_eq!(
                entry.connectivity_rule_id(),
                other_entry.connectivity_rule_id(),
                "rule of entry {entry_id}"
            );
            assert_eq!(entry.delay(), other_entry.delay(), "delay of entry {entry_id}");
            assert_eq!(entry.modulators(), other_entry.modulators(), "modulators of entry {entry_id}");
            assert_eq!(
                format!("{:?}", entry.synapse_model_parameters()),
                format!("{:?}", other_entry.synapse_model_parameters()),
                "synapse data of entry {entry_id}"
            );
            let (left, right) = (
                mapper_of(entry.synapse_model_parameters()),
                mapper_of(other_entry.synapse_model_parameters()),
            );
            assert_eq!(pairs_fingerprint(left), pairs_fingerprint(right), "connected pairs of entry {entry_id}");
        }
    }
}

/// The mapper of a synapse model of either kind
fn mapper_of<FIQ: FeagiIndexQuantization>(synapse: &SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>) -> &ConnectivityRuleMapperEnum<FIQ> {
    match synapse {
        SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator)) => generator.connectivity_rule(),
        SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)) => generator.connectivity_rule(),
    }
}
