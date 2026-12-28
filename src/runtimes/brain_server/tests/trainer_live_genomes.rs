//! Builds the genome files that the Trainer's live test loads, as that test can't name the types to build them.
//! `cargo test -p feagi --features runtime_feagi_design_server,old-formats --lib write_the_trainer_live_genomes -- --ignored` writes them again

use std::num::NonZeroU16;
use std::path::PathBuf;

use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::DimensionalCorticalAreaDimensions;
use crate::basis::target_frequency::TargetFrequency;
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::first_to_last::ConnectivityRuleMapperFirstToLast;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::projector::ConnectivityRuleMapperProjector;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use crate::feagi_genome::basis::brain_region::{BrainRegionAncestryID, BrainRegionID};
use crate::feagi_genome::basis::cortical_area::foundation::signal::{CSTFoundationSignal, CoreSignal};
use crate::feagi_genome::basis::cortical_area::CorticalSubType;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::ConnectivityRuleIdentifier;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::MappingEntryID;
use crate::feagi_genome::data::containers::{GenomeObjectCoordinate3D, GenomeObjectMetadata, GenomeObjectPositioning};
use crate::feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};
use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::feagi_io_units::{CorticalUnitSpawnRequest, Frames, MotorUnit, SensorUnit, Unit};

use super::brain_by_area_names;

type Fiq = FeagiIndexQuantizationLegacy;

// The same as in the live test
const BURSTS_PER_SECOND: f64 = 60.0;
const CLASSES: u16 = 3;
const BINS: u32 = 100;
const LEVELS: u32 = 10;

/// Fixed, so that two builds differ only in the IDs of areas
fn region_ids(number: u8) -> BrainRegionIDBuilder {
    let id = BrainRegionID::new_from_unix_millis(1_700_000_000_000, &[number; 10]);
    BrainRegionIDBuilder::Specific(id, BrainRegionAncestryID::from(id))
}

fn count_unit(unit: Unit) -> CorticalUnitSpawnRequest {
    CorticalUnitSpawnRequest::new(unit)
        .with_channels(NonZeroU16::new(CLASSES).unwrap())
        .with_channel_size(0, [1, 1, BINS])
        .unwrap()
}

fn count_input() -> CorticalUnitSpawnRequest {
    count_unit(Unit::Sensor(SensorUnit::CountInput)).with_hold_last_frame(true)
}

fn count_output() -> CorticalUnitSpawnRequest {
    count_unit(Unit::Motor(MotorUnit::CountOutput))
}

/// What `count_output_units(1, LEVELS)` of the Trainer asks for
fn count_output_of_one_value() -> CorticalUnitSpawnRequest {
    CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::CountOutput))
        .with_channels(NonZeroU16::new(1).unwrap())
        .with_channel_size(0, [1, 1, LEVELS])
        .unwrap()
}

/// In the genome, but FEAGI doesn't take changes since the last frame from an agent yet.
fn misc_changes_input() -> CorticalUnitSpawnRequest {
    CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::MiscInput))
        .with_frames(Frames::Incremental)
        .with_channel_size(0, [4, 1, 10])
        .unwrap()
}

fn misc(unit: Unit, group: u16) -> CorticalUnitSpawnRequest {
    CorticalUnitSpawnRequest::new(unit)
        .with_group(group)
        .with_channel_size(0, [1, 1, LEVELS])
        .unwrap()
}

fn count_in_count_out() -> GenomeStorageLiteOrFull<Fiq> {
    let metadata = |name: &str| GenomeObjectMetadata::new(name.to_string(), String::new());
    let mut builder = GenomeBuilder::<Fiq>::init_void(
        metadata("Count in, count out"),
        TargetFrequency::new_from_frequency(BURSTS_PER_SECOND).unwrap(),
        region_ids(1),
    );
    let root = *builder.get_root_region_id();
    let region = builder
        .add_brain_region(metadata("Region"), GenomeObjectPositioning::default(), root, region_ids(2))
        .unwrap();
    let mut add = |unit| {
        let origin = GenomeObjectCoordinate3D::new_from_array([0, 0, 0]);
        let added = builder.add_cortical_unit(unit, origin, region).unwrap();
        added.generated_cortical_identifiers()[0]
    };
    let (sensor, motor) = (add(count_input()), add(count_output()));
    add(misc_changes_input());
    // Fires what the other fired, one burst later, for a second program that watches what fires: no program can read another's areas
    let watched = add(count_output().with_group(1));

    let layout = || {
        let size = [usize::from(CLASSES), 1, BINS as usize, 1];
        NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked(size))
    };
    let sensor_to_motor = ConnectivityRuleMapperProjector::init_generator(layout(), layout(), ())
        .unwrap()
        .into_enum();
    let onwards = ConnectivityRuleMapperProjector::init_generator(layout(), layout(), ())
        .unwrap()
        .into_enum();
    let pleasure = CSTFoundationSignal::new_default_spawning_request_for::<Fiq, NMFeagiLegacyQuantStandard32Bit>(CoreSignal::Pleasure);
    let pleasure = builder
        .add_cortical_area_with_spawning_request(metadata("Pleasure"), Default::default(), root, pleasure)
        .unwrap();
    let one_neuron =
        NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([1; 4]));
    let pleasure_to_motor = ConnectivityRuleMapperFirstToLast::init_generator(one_neuron, layout(), ())
        .unwrap()
        .into_enum();
    for (entry, from, to, rule, mapper) in [
        (1, sensor, motor, ConnectivityRuleIdentifier::Projector, sensor_to_motor),
        (2, pleasure, motor, ConnectivityRuleIdentifier::FirstToLast, pleasure_to_motor),
        (3, motor, watched, ConnectivityRuleIdentifier::Projector, onwards),
    ] {
        let synapses = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper).into_storage_or_generator_enum();
        builder
            .add_cortical_mapping_entry_voxel_to_voxel(
                from,
                to,
                rule,
                SMV2VMultiplierQuantEnum::Float32(synapses).into(),
                Some(MappingEntryID::from_id_bytes([entry; 8])),
                SynapticDelay::SHORTEST,
            )
            .unwrap();
    }
    GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite())
}

/// One value in, along z. The same voxel of the motor answers.
fn one_value_genome(motor: CorticalUnitSpawnRequest) -> GenomeStorageLiteOrFull<Fiq> {
    let metadata = |name: &str| GenomeObjectMetadata::new(name.to_string(), String::new());
    let mut builder = GenomeBuilder::<Fiq>::init_void(
        metadata("One value"),
        TargetFrequency::new_from_frequency(BURSTS_PER_SECOND).unwrap(),
        region_ids(1),
    );
    let root = *builder.get_root_region_id();
    let region = builder
        .add_brain_region(metadata("Region"), GenomeObjectPositioning::default(), root, region_ids(2))
        .unwrap();
    let mut add = |unit| {
        let origin = GenomeObjectCoordinate3D::new_from_array([0, 0, 0]);
        let added = builder.add_cortical_unit(unit, origin, region).unwrap();
        added.generated_cortical_identifiers()[0]
    };
    let sensor = add(misc(Unit::Sensor(SensorUnit::MiscInput), 0));
    // The class teacher of a time series
    add(misc(Unit::Sensor(SensorUnit::MiscInput), 1));
    let motor = add(motor);
    for signal in [CoreSignal::Pleasure, CoreSignal::Pain] {
        let area = CSTFoundationSignal::new_default_spawning_request_for::<Fiq, NMFeagiLegacyQuantStandard32Bit>(signal);
        builder
            .add_cortical_area_with_spawning_request(metadata(&format!("{signal:?}")), Default::default(), root, area)
            .unwrap();
    }
    let layout = || {
        let size = [1, 1, LEVELS as usize, 1];
        NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked(size))
    };
    let mapper = ConnectivityRuleMapperProjector::init_generator(layout(), layout(), ())
        .unwrap()
        .into_enum();
    let synapses = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper).into_storage_or_generator_enum();
    builder
        .add_cortical_mapping_entry_voxel_to_voxel(
            sensor,
            motor,
            ConnectivityRuleIdentifier::Projector,
            SMV2VMultiplierQuantEnum::Float32(synapses).into(),
            Some(MappingEntryID::from_id_bytes([1; 8])),
            SynapticDelay::SHORTEST,
        )
        .unwrap();
    GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite())
}

fn files() -> [(&'static str, Vec<u8>); 3] {
    [
        ("count_in_count_out", count_in_count_out()),
        ("one_value_misc_output", one_value_genome(misc(Unit::Motor(MotorUnit::MiscOutput), 0))),
        ("one_value_count_output", one_value_genome(count_output_of_one_value())),
    ]
    .map(|(name, genome)| (name, genome.to_file_bytes().unwrap()))
}

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("crates/feagi-trainer/tests/remote_runtime_live/{name}.genome"))
}

#[test]
fn the_saved_trainer_live_genomes_are_what_the_builder_makes() {
    for (name, built) in files() {
        let saved = std::fs::read(path(name)).unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(brain_by_area_names(&saved), brain_by_area_names(&built), "{name}");
    }
}

#[test]
#[ignore = "writes the genome files of the Trainer's live test"]
fn write_the_trainer_live_genomes() {
    std::fs::create_dir_all(path("x").parent().unwrap()).unwrap();
    for (name, built) in files() {
        std::fs::write(path(name), built).unwrap();
    }
}
