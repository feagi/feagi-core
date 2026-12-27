#![cfg(feature = "std")]
//! The core areas that stand for a signal (Death, Fatigue, Pain, Pleasure, Fear and Hope): their IDs, where they may be, and what the
//! genome manager answers for them with a real burst engine behind it

use super::common;
#[path = "genome_file_support/mod.rs"]
mod genome_file_support;

use common::real_brain::{base_64, id, RealBrain};
use common::{stored_synaptogenesis, FIQ};
use crate::basis::parallelism::block_on_thread;
use crate::basis::target_frequency::TargetFrequency;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::feagi_genome::basis::brain_region::BrainRegionID;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::inner::CorticalIdentifierInnerParseError;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierBase64, CorticalIdentifierParseError};
use crate::feagi_genome::basis::cortical_area::foundation::power::CSTFoundationPower;
use crate::feagi_genome::basis::cortical_area::foundation::signal::{CSTFoundationSignal, CoreSignal};
use crate::feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::feagi_genome::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::feagi_genome::basis::cortical_area::{CorticalSubType, CorticalTypedSpawningRequest};
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::ConnectivityRuleIdentifier;
use crate::feagi_genome::data::containers::GenomeObjectMetadata;
use crate::feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder, GenomeBuilderError};
use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use serde_json::{json, Value};

/// The IDs the areas have in the genomes and tools of the old core
const LEGACY_IDS: [(CoreSignal, [u8; 8]); 6] = [
    (CoreSignal::Death, *b"___death"),
    (CoreSignal::Fatigue, *b"___fatig"),
    (CoreSignal::Pain, *b"___pain_"),
    (CoreSignal::Pleasure, *b"___pleas"),
    (CoreSignal::Fear, *b"___fear_"),
    (CoreSignal::Hope, *b"___hope_"),
];

fn signal_request(signal: CoreSignal) -> CorticalTypedSpawningRequest<FIQ> {
    CSTFoundationSignal::new_default_spawning_request_for::<FIQ, NMFeagiLegacyQuantStandard32Bit>(signal)
}

fn metadata(name: &str) -> GenomeObjectMetadata {
    GenomeObjectMetadata::new(name.to_string(), String::new())
}

fn builder_with_region() -> (GenomeBuilder<FIQ>, BrainRegionID, BrainRegionID) {
    let mut builder = GenomeBuilder::<FIQ>::init_void(
        metadata("Root"),
        TargetFrequency::new_from_frequency(1000.0).unwrap(),
        BrainRegionIDBuilder::default(),
    );
    let root = *builder.get_root_region_id();
    let region = builder
        .add_brain_region(metadata("Inner"), Default::default(), root, BrainRegionIDBuilder::default())
        .unwrap();
    (builder, root, region)
}

/// Power into every signal, every signal into the next, and an ordinary area without mappings
fn genome() -> (GenomeStorageLiteOrFull<FIQ>, Vec<CorticalIdentifier>, CorticalIdentifier) {
    let (mut builder, root, region) = builder_with_region();
    let power = CSTFoundationPower::new_default_spawning_request_for::<FIQ, NMExclusivePowerQuantFloat32>(());
    let power = builder
        .add_cortical_area_with_spawning_request(metadata("Power"), Default::default(), root, power)
        .unwrap();
    let ordinary = CSTProcessingInterconnect::new_default_spawning_request_for::<FIQ, NMFeagiLegacyQuantStandard32Bit>(());
    let ordinary = builder
        .add_cortical_area_with_spawning_request(metadata("Ordinary"), Default::default(), region, ordinary)
        .unwrap();
    let mut signals: Vec<CorticalIdentifier> = Vec::new();
    for signal in CoreSignal::ALL {
        let area = builder
            .add_cortical_area_with_spawning_request(metadata(&format!("{signal:?}")), Default::default(), root, signal_request(signal))
            .unwrap();
        for from in [Some(power), signals.last().copied()].into_iter().flatten() {
            builder
                .add_cortical_mapping_entry_voxel_to_voxel(
                    from,
                    area,
                    ConnectivityRuleIdentifier::AllToAll,
                    stored_synaptogenesis(),
                    None,
                    SynapticDelay::SHORTEST,
                )
                .unwrap();
        }
        signals.push(area);
    }
    (GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite()), signals, ordinary)
}

#[test]
fn every_signal_has_the_id_of_the_old_core_and_is_read_back() {
    for (signal, bytes) in LEGACY_IDS {
        let id = CorticalIdentifier::try_from_bytes(bytes).unwrap();
        assert!(
            CSTFoundationSignal::owns_cortical_identifier(&id) && !CSTFoundationPower::owns_cortical_identifier(&id),
            "{signal:?}"
        );
        assert_eq!(id.to_bytes(), bytes, "{signal:?}");
        let text = id.to_base_64();
        assert_eq!(text.as_str().parse::<CorticalIdentifierBase64>().unwrap().to_cortical_identifier(), id);
        // The builder gives the area of this signal the same ID
        let (mut builder, root, _) = builder_with_region();
        assert_eq!(
            builder
                .add_cortical_area_with_spawning_request(metadata("Signal"), Default::default(), root, signal_request(signal))
                .unwrap(),
            id
        );
    }
}

#[test]
fn power_keeps_its_id_and_other_core_ids_are_refused() {
    let power = CorticalIdentifier::try_from_bytes(*b"___power").unwrap();
    assert!(CSTFoundationPower::owns_cortical_identifier(&power) && !CSTFoundationSignal::owns_cortical_identifier(&power));
    for bytes in [*b"___other", *b"___Death", *b"___pain\0"] {
        let error = CorticalIdentifier::try_from_bytes(bytes).unwrap_err();
        assert!(
            matches!(
                error,
                CorticalIdentifierParseError::InvalidEncodingParameters(CorticalIdentifierInnerParseError::ExpectedExactMatch)
            ),
            "{error:?}"
        );
    }
    assert!(matches!(
        CorticalIdentifier::try_from_bytes(*b"_\x01_death").unwrap_err(),
        CorticalIdentifierParseError::InvalidCorticalSubtype(1)
    ));
}

#[test]
fn a_signal_is_allowed_in_the_root_region_only_and_once() {
    let (mut builder, root, region) = builder_with_region();
    for signal in CoreSignal::ALL {
        let mut add =
            |region| builder.add_cortical_area_with_spawning_request(metadata("Signal"), Default::default(), region, signal_request(signal));
        let error = add(region).unwrap_err();
        assert!(matches!(error, GenomeBuilderError::DisallowedRegionForCorticalArea(..)), "{error}");
        let id = add(root).unwrap();
        let error = add(root).unwrap_err();
        assert!(
            matches!(&error, GenomeBuilderError::CollidingCorticalID(colliding) if *colliding == id),
            "{error}"
        );
    }
}

/// As for a sensor: a memory area can read a signal, but the twin the builder makes is only of an ordinary area
#[test]
fn a_signal_feeds_a_memory_area_without_a_new_twin() {
    let (mut builder, root, region) = builder_with_region();
    let pain = builder
        .add_cortical_area_with_spawning_request(metadata("Pain"), Default::default(), root, signal_request(CoreSignal::Pain))
        .unwrap();
    let memory = CSTProcessingMemory::new_default_spawning_request_for::<FIQ, NMFeagiLegacyMemoryQuantStandard32Bit>(());
    let memory = builder
        .add_cortical_area_with_spawning_request(metadata("Memory"), Default::default(), region, memory)
        .unwrap();
    let error = builder
        .add_memory_input_with_new_twin(pain, memory, id::<CSTProcessingInterconnect>(1, 2))
        .unwrap_err();
    assert!(
        matches!(error, GenomeBuilderError::NewTwinSourceNotInterconnect(source) if source == pain),
        "{error}"
    );
    builder.add_memory_input(pain, memory, None).unwrap();
}

#[test]
fn a_genome_with_signals_survives_save_and_load() {
    let (genome, signals, _) = genome();
    let bytes = genome.to_file_bytes().unwrap();
    let loaded = GenomeStorageLiteOrFull::<FIQ>::from_file_bytes(&bytes).unwrap();
    genome_file_support::assert_same_genome(&genome, &loaded);
    // The order of the areas in the file is not fixed, their values are
    let again = GenomeStorageLiteOrFull::<FIQ>::from_file_bytes(&loaded.to_file_bytes().unwrap()).unwrap();
    genome_file_support::assert_same_genome(&genome, &again);
    let GenomeStorageLiteOrFull::Lite(loaded) = loaded else {
        unreachable!("a lite genome was saved")
    };
    assert!(signals.iter().all(|id| loaded.get_cortical_areas().contains_key(id)));
}

fn read(brain: &mut RealBrain, id: &str) -> Value {
    let request = CorticalAreaRequests::CreateCorticalAreaProperties(CreateCorticalAreaPropertiesFeagiRequestMessage {
        area: CorticalAreaIdOnly {
            cortical_id: id.parse().unwrap(),
        },
    });
    let CorticalAreaResponses::CreateCorticalAreaProperties(Ok(response)) =
        block_on_thread(brain.requesters.cortical_area.make_request(request)).unwrap()
    else {
        panic!("properties could not be read")
    };
    serde_json::to_value(&response).unwrap()
}

#[test]
fn signals_are_listed_as_core_can_be_set_and_cannot_be_deleted_or_resized() {
    let (genome, signals, ordinary) = genome();
    let mut brain = RealBrain::start(genome);
    brain.check_counts();
    assert_eq!(brain.geometry().as_object().unwrap().len(), 8);
    let ordinary = base_64(&ordinary).as_str().to_string();
    for (id, signal) in signals.iter().zip(CoreSignal::ALL) {
        let id = base_64(id).as_str().to_string();
        let area = read(&mut brain, &id);
        assert_eq!(
            (&area["area_type"], &area["cortical_group"], &area["cortical_type"]),
            (&json!("Core"), &json!("CORE"), &json!("core")),
            "{signal:?}"
        );
        assert_eq!(
            (&area["cortical_name"], &area["cortical_dimensions"]),
            (&json!(format!("{signal:?}")), &json!([1, 1, 1]))
        );

        // Its settings are those of an ordinary area, as in the old core
        brain.edit(&id, json!({"neuron_fire_threshold": 2.5})).unwrap();
        assert_eq!(read(&mut brain, &id)["neuron_fire_threshold"], 2.5);

        let before = brain.geometry();
        assert_eq!(brain.delete(&id).unwrap_err(), json!("CoreAreaNotDeletable"), "{signal:?}");
        assert_eq!(
            brain.delete_many(&[&ordinary, &id]).unwrap_err(),
            json!("CoreAreaNotDeletable"),
            "{signal:?}"
        );
        assert_eq!(
            brain.edit(&id, json!({"cortical_dimensions": [2, 2, 2]})).unwrap_err(),
            json!("CoreAreaNotResizable"),
            "{signal:?}"
        );
        assert_eq!(brain.geometry(), before, "a refused call changed the genome");
    }
    brain.check_counts();
    brain.stop();
}

/// Every setting of a new area, one by one. The old core had the same values, except for those marked with its value
#[test]
fn a_new_signal_has_these_settings() {
    let (genome, signals, _) = genome();
    let mut brain = RealBrain::start(genome);
    for (id, signal) in signals.iter().zip(CoreSignal::ALL) {
        let area = read(&mut brain, base_64(id).as_str());
        for (setting, expected) in [
            ("neuron_refractory_period", json!(0)),
            ("neuron_leak_coefficient", json!(0.0)),
            ("neuron_leak_variability", json!(0.0)),
            ("neuron_degeneracy_coefficient", json!(0.0)),
            ("neuron_fire_threshold_increment", json!([0.0, 0.0, 0.0])),
            ("neuron_firing_threshold_limit", json!(0.0)),
            ("neuron_consecutive_fire_count", json!(0)),
            ("neuron_snooze_period", json!(0)),
            ("neuron_excitability", json!(1.0)),
            ("neuron_mp_driven_psp", json!(false)),
            ("neuron_fire_threshold", json!(1.0)),              // 0.1
            ("neuron_post_synaptic_potential", json!(1.0)),     // 500
            ("neuron_post_synaptic_potential_max", json!(0.0)), // 10000
            ("neuron_psp_uniform_distribution", json!(false)),  // true
            ("neuron_mp_charge_accumulation", json!(true)),     // false
        ] {
            assert_eq!(area[setting], expected, "{setting} of {signal:?}");
        }
    }
    brain.stop();
}
