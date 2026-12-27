//! Adding the areas of a unit to a genome: what is made, what is refused, and that the facts of
//! each area are kept through export and a file.
#![cfg(feature = "std")]

use core::num::NonZeroU16;
use crate::basis::target_frequency::TargetFrequency;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use crate::feagi_genome::basis::brain_region::BrainRegionID;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::cortical_area::motor::unit_area::CSTMotorUnitArea;
use crate::feagi_genome::basis::cortical_area::sensor::unit_area::CSTSensorUnitArea;
use crate::feagi_genome::basis::cortical_area::CorticalSubType;
use crate::feagi_genome::basis::cortical_unit::{
    AreaCoding, CorticalUnitSpawnRequest, Frames, MotorUnit, Placement, RequestError, SensorUnit, Unit, UnitArea, UnitAreaRole, ValueCount, MAX_AREAS,
};
use crate::feagi_genome::data::containers::{GenomeObjectCoordinate3D, GenomeObjectMetadata, GenomeObjectPositioning};
use crate::feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder, GenomeBuilderError};
use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;

type Fiq = FeagiIndexQuantizationLegacy;

const ANCHOR: [i64; 3] = [10, 20, 30];

fn every_unit() -> Vec<Unit> {
    SensorUnit::ALL
        .iter()
        .map(|unit| Unit::Sensor(*unit))
        .chain(MotorUnit::ALL.iter().map(|unit| Unit::Motor(*unit)))
        .collect()
}

/// A builder with a root region and one inner region, which is returned too
fn builder() -> (GenomeBuilder<Fiq>, BrainRegionID) {
    let mut builder = GenomeBuilder::<Fiq>::init_void(
        GenomeObjectMetadata::new("Root".to_string(), String::new()),
        TargetFrequency::new_from_frequency(30.0).unwrap(),
        BrainRegionIDBuilder::default(),
    );
    let root = *builder.get_root_region_id();
    let inner = builder
        .add_brain_region(
            GenomeObjectMetadata::new("Inner".to_string(), String::new()),
            GenomeObjectPositioning::default(),
            root,
            BrainRegionIDBuilder::default(),
        )
        .unwrap();
    (builder, inner)
}

fn anchor() -> GenomeObjectCoordinate3D {
    GenomeObjectCoordinate3D::new_from_array(ANCHOR)
}

fn channels(count: u16) -> NonZeroU16 {
    NonZeroU16::new(count).unwrap()
}

/// How many areas a genome holds
fn number_of_areas(builder: GenomeBuilder<Fiq>) -> usize {
    builder.export_as_storage_genome_lite().get_cortical_areas().len()
}

#[test]
fn every_unit_gives_the_areas_its_table_says() {
    for unit in every_unit() {
        for count in [1u16, 3] {
            let what = format!("{unit:?} with {count} channels");
            let (mut builder, inner) = builder();
            let request = CorticalUnitSpawnRequest::new(unit).with_channels(channels(count));
            let expected: Vec<_> = request.check().unwrap().areas(0).collect();
            let response = builder
                .add_cortical_unit(request, anchor(), inner)
                .unwrap_or_else(|error| panic!("{what}: {error}"));
            assert_eq!(response.generated_cortical_identifiers().len(), expected.len(), "{what}: number of areas");
            assert!(expected.len() <= MAX_AREAS);

            let genome = builder.export_as_storage_genome_lite();
            assert_eq!(genome.get_cortical_areas().len(), expected.len(), "{what}: areas in the genome");
            for (index, (id, new)) in response.generated_cortical_identifiers().iter().zip(&expected).enumerate() {
                let area = &genome.get_cortical_areas()[id];
                // The order of the answer is the order of the numbers of the areas
                assert_eq!(area.get_unit_area(), Some(new.unit_area()), "{what}: area {index} facts");
                assert_eq!(new.unit_area().area() as usize, index, "{what}: area {index} number");
                assert_eq!(new.unit_area().channels(), Some(channels(count)), "{what}: area {index} channels");

                let [width, height, depth] = new.size();
                let [x, y, z] = new.position();
                // The area holds no neuron model settings a caller can read, so the text of it is read
                let text = format!("{area:?}");
                let has = |part: String| assert!(text.contains(&part), "{what}: area {index} lacks `{part}` in {text}");
                has(format!("name: {:?}", new.name().to_string()));
                has("description: \"\"".to_string());
                has(format!(
                    "data: [{}, {}, {}]",
                    i64::from(x) + ANCHOR[0],
                    i64::from(y) + ANCHOR[1],
                    i64::from(z) + ANCHOR[2]
                ));
                has(format!("dimensions: [{width}, {height}, {depth}, 1]"));
                has(format!("firing_threshold: CorticalAreaNeuronPotential({:?})", new.firing_threshold()));
                // The settings a new unit starts with
                has("FeagiLegacy(Standard32Bit(".to_string());
                has("cortical_level_psp: CorticalAreaNeuronPotential(1.0)".to_string());
                has("is_psp_uniform: false".to_string());
                has("is_psp_using_neuron_potential: true".to_string());
                has("refractory_period: Period(0.0)".to_string());
                has("refractory_countdown: Period(0.0)".to_string());
                for zero in [
                    "leak_coefficient",
                    "leak_variability",
                    "postsynaptic_current",
                    "postsynaptic_current_max",
                    "degeneration",
                    "firing_threshold_limit",
                ] {
                    has(format!("{zero}: CorticalAreaNeuronPotential(0.0)"));
                }
                has("excitability: CorticalAreaNeuronPotential(1.0)".to_string());
                has("consecutive_fire_count_max: 0".to_string());
                has("snooze_period: Period(0.0)".to_string());
                has("is_accumulating_charge: false".to_string());
            }
        }
    }
}

#[test]
fn two_groups_of_one_unit_are_in_rows() {
    let (mut builder, inner) = builder();
    let unit = Unit::Sensor(SensorUnit::Infrared);
    let mut first_positions = Vec::new();
    for row in [0u16, 1] {
        let request = CorticalUnitSpawnRequest::new(unit).with_group(row);
        let expected: Vec<_> = request.check().unwrap().areas(row).collect();
        let response = builder.add_cortical_unit(request, anchor(), inner).unwrap();
        assert_eq!(response.generated_cortical_identifiers().len(), expected.len());
        first_positions.push(expected[0].position());
    }
    assert_ne!(first_positions[0], first_positions[1], "the rows share a place");
    assert_eq!(number_of_areas(builder), 2 * unit.definition().areas.len());
}

#[test]
fn the_same_group_twice_is_refused_and_adds_nothing() {
    for unit in every_unit() {
        let (mut builder, inner) = builder();
        let request = CorticalUnitSpawnRequest::new(unit).with_group(5);
        builder.add_cortical_unit(request, anchor(), inner).unwrap();
        let error = builder
            .add_cortical_unit(request.with_channels(channels(2)), anchor(), inner)
            .unwrap_err();
        assert!(
            matches!(error, GenomeBuilderError::UnitAreaPlaceTaken { group: 5, .. }),
            "{unit:?}: {error}"
        );
        assert_eq!(
            number_of_areas(builder),
            unit.definition().areas.len(),
            "{unit:?}: the refused request added areas"
        );
    }
}

#[test]
fn a_request_with_an_error_is_refused_and_adds_nothing() {
    let (mut builder, inner) = builder();
    let unit = Unit::Sensor(SensorUnit::SimpleVision);
    let request = CorticalUnitSpawnRequest::new(unit).with_channel_size(0, [0, 1, 3]).unwrap();
    let error = builder.add_cortical_unit(request, anchor(), inner).unwrap_err();
    assert!(
        matches!(error, GenomeBuilderError::UnitRequestRefused(RequestError::SizeBelowLimit { .. })),
        "{error}"
    );
    assert_eq!(number_of_areas(builder), 0);
}

/// As in the old core, the root region holds sensor and motor areas, and so may an inner region
#[test]
fn sensor_and_motor_units_are_allowed_in_the_root_region_and_in_an_inner_one() {
    let (mut builder, inner) = builder();
    let root = *builder.get_root_region_id();
    let units = [Unit::Sensor(SensorUnit::SimpleVision), Unit::Motor(MotorUnit::RotaryMotor)];
    let mut expected = 0;
    for (parent, unit) in [root, inner].into_iter().flat_map(|parent| units.into_iter().map(move |unit| (parent, unit))) {
        let request = CorticalUnitSpawnRequest::new(unit).with_group(u16::from(parent == root));
        builder.add_cortical_unit(request, anchor(), parent).unwrap();
        expected += unit.definition().areas.len();
    }
    assert_eq!(number_of_areas(builder), expected);
}

#[test]
fn a_parent_that_is_not_in_the_genome_is_refused() {
    let (mut builder, _) = builder();
    let missing = BrainRegionID::new_from_unix_millis(1_700_000_000_000, &[9; 10]);
    let error = builder
        .add_cortical_unit(CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::SimpleVision)), anchor(), missing)
        .unwrap_err();
    assert!(matches!(error, GenomeBuilderError::NonexistentParentBrainRegionID(_)), "{error}");
}

#[test]
fn a_size_above_32_bits_of_voxels_is_refused() {
    let (mut builder, inner) = builder();
    let request = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::SimpleVision))
        .with_channel_size(0, [4096, 4096, 3])
        .unwrap()
        .with_channels(channels(1000));
    let error = builder.add_cortical_unit(request, anchor(), inner).unwrap_err();
    assert!(
        matches!(error, GenomeBuilderError::UnitRequestRefused(RequestError::TooManyVoxels { .. })),
        "{error}"
    );
    assert_eq!(number_of_areas(builder), 0);
}

#[test]
fn a_position_at_the_edge_of_the_numbers_does_not_overflow() {
    let (mut builder, inner) = builder();
    let anchor = GenomeObjectCoordinate3D::new_from_array([i64::MAX, i64::MIN, i64::MAX]);
    builder
        .add_cortical_unit(CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::SimpleVision)), anchor, inner)
        .unwrap();
    assert_eq!(number_of_areas(builder), 1);
}

//region Facts Given Directly

fn sensor_facts(group: u16, coding: AreaCoding) -> UnitArea {
    UnitArea::new(
        UnitAreaRole::Sensor {
            unit: SensorUnit::ServoEncoder,
            hold_last_frame: false,
        },
        0,
        group,
        None,
        coding,
    )
    .unwrap()
}

fn motor_facts(group: u16) -> UnitArea {
    UnitArea::new(
        UnitAreaRole::Motor {
            unit: MotorUnit::RotaryMotor,
        },
        0,
        group,
        None,
        AreaCoding::Boolean,
    )
    .unwrap()
}

fn percentage() -> AreaCoding {
    AreaCoding::Percentage {
        values: ValueCount::One,
        signed: false,
        frames: Frames::Absolute,
        placement: Placement::Linear,
    }
}

macro_rules! add_facts {
    ($builder:expr, $region:expr, $cst:ty, $number:expr, $facts:expr) => {{
        let neurogenesis = <$cst>::new_default_spawning_request_for::<Fiq, NMFeagiLegacyQuantStandard32Bit>(()).export_internal_neurogenesis();
        $builder.add_unit_area_with_neurogenesis_and_specific_id(
            GenomeObjectMetadata::new("Area".to_string(), String::new()),
            GenomeObjectPositioning::default(),
            $region,
            <$cst>::wrap_cortical_identifier_from_bytes([$number, 1, 2, 3, 4, 5]).unwrap(),
            neurogenesis,
            $facts,
        )
    }};
}

#[test]
fn facts_on_the_wrong_kind_of_area_are_refused() {
    let (mut builder, inner) = builder();
    let error = add_facts!(builder, inner, CSTMotorUnitArea, 1, sensor_facts(0, percentage())).unwrap_err();
    assert!(matches!(error, GenomeBuilderError::UnitAreaOnWrongKindOfArea(_)), "{error}");
    let error = add_facts!(builder, inner, CSTSensorUnitArea, 2, motor_facts(0)).unwrap_err();
    assert!(matches!(error, GenomeBuilderError::UnitAreaOnWrongKindOfArea(_)), "{error}");
    assert_eq!(number_of_areas(builder), 0);
}

#[test]
fn a_taken_place_is_refused_but_the_same_place_with_another_coding_is_not() {
    let (mut builder, inner) = builder();
    add_facts!(builder, inner, CSTSensorUnitArea, 1, sensor_facts(3, percentage())).unwrap();
    // The number of channels and holding the last frame do not make another place
    let other_channels = UnitArea::new(
        UnitAreaRole::Sensor {
            unit: SensorUnit::ServoEncoder,
            hold_last_frame: true,
        },
        0,
        3,
        NonZeroU16::new(8),
        percentage(),
    )
    .unwrap();
    let error = add_facts!(builder, inner, CSTSensorUnitArea, 2, other_channels).unwrap_err();
    assert!(
        matches!(error, GenomeBuilderError::UnitAreaPlaceTaken { group: 3, area: 0, .. }),
        "{error}"
    );
    add_facts!(builder, inner, CSTSensorUnitArea, 3, sensor_facts(3, AreaCoding::Boolean)).unwrap();
    add_facts!(builder, inner, CSTSensorUnitArea, 4, sensor_facts(4, percentage())).unwrap();
    assert_eq!(number_of_areas(builder), 3);
}

//endregion

//region Kept Through Export And A File

/// A genome with sensor units of several areas and a motor unit
fn genome_with_units() -> (GenomeBuilder<Fiq>, Vec<CorticalIdentifier>) {
    let (mut builder, inner) = builder();
    let mut ids = Vec::new();
    for unit in [
        Unit::Sensor(SensorUnit::RawImu),
        Unit::Sensor(SensorUnit::SimpleVision),
        Unit::Motor(MotorUnit::PositionalServo),
    ] {
        let request = CorticalUnitSpawnRequest::new(unit).with_group(7).with_channels(channels(3));
        ids.extend_from_slice(
            builder
                .add_cortical_unit(request, anchor(), inner)
                .unwrap()
                .generated_cortical_identifiers(),
        );
    }
    (builder, ids)
}

#[test]
fn facts_are_kept_by_export_lite_and_full() {
    let (builder, ids) = genome_with_units();
    let lite = builder.export_as_storage_genome_lite();
    let (builder, ids_full) = genome_with_units();
    let full = builder.export_as_storage_genome_full();
    for (genome_len, ids) in [(lite.get_cortical_areas().len(), &ids), (full.get_cortical_areas().len(), &ids_full)] {
        assert_eq!(genome_len, ids.len());
    }
    for id in &ids {
        let facts = lite.get_cortical_areas()[id].get_unit_area().expect("the area has facts");
        assert_eq!(facts.group(), 7);
        assert_eq!(facts.channels(), Some(channels(3)));
    }
    for id in &ids_full {
        let facts = full.get_cortical_areas()[id].get_unit_area().expect("the area has facts");
        assert_eq!(facts.group(), 7);
        assert_eq!(facts.channels(), Some(channels(3)));
    }
}

#[test]
fn facts_are_kept_by_a_file() {
    let (builder, ids) = genome_with_units();
    let genome = GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite());
    let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&genome.to_file_bytes().unwrap()).unwrap();
    let (GenomeStorageLiteOrFull::Lite(genome), GenomeStorageLiteOrFull::Lite(loaded)) = (genome, loaded) else {
        panic!("lite genomes")
    };
    for id in &ids {
        let facts = genome.get_cortical_areas()[id].get_unit_area();
        assert!(facts.is_some());
        assert_eq!(facts, loaded.get_cortical_areas()[id].get_unit_area());
    }
}

/// The part of an area's text that holds its dimensions
fn dimensions_of(area: &impl core::fmt::Debug) -> String {
    let text = format!("{area:?}");
    let start = text.find("dimensions: [").expect("an area has dimensions");
    text[start..].split(']').next().expect("a closing bracket").to_string()
}

/// The picture units, made from a request, saved to a file and loaded again: the facts and sizes stay.
#[test]
fn picture_units_are_kept_by_a_file() {
    let (mut builder, inner) = builder();
    let mut ids = Vec::new();
    for (unit, group) in [
        (Unit::Sensor(SensorUnit::SegmentedVision), 4u16),
        (Unit::Motor(MotorUnit::SimpleVisionOutput), 4),
        (Unit::Sensor(SensorUnit::SimpleVision), 4),
    ] {
        let request = CorticalUnitSpawnRequest::new(unit).with_group(group).with_channels(channels(2));
        ids.extend_from_slice(
            builder
                .add_cortical_unit(request, anchor(), inner)
                .unwrap()
                .generated_cortical_identifiers(),
        );
    }
    // nine areas of Segmented Vision, one of the picture output, one of Simple Vision
    assert_eq!(ids.len(), 9 + 1 + 1);
    let genome = GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite());
    let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&genome.to_file_bytes().unwrap()).unwrap();
    let (GenomeStorageLiteOrFull::Lite(genome), GenomeStorageLiteOrFull::Lite(loaded)) = (genome, loaded) else {
        panic!("lite genomes")
    };
    assert_eq!(loaded.get_cortical_areas().len(), 11);
    let centre = |index: usize| dimensions_of(&loaded.get_cortical_areas()[&ids[index]]);
    // the centre is 128 x 128 x 3 per channel, the eight around it 32 x 32 x 1, times 2 channels across
    assert_eq!(centre(4), "dimensions: [256, 128, 3, 1");
    assert_eq!(centre(0), "dimensions: [64, 32, 1, 1");
    assert_eq!(centre(9), "dimensions: [256, 128, 3, 1");
    for id in &ids {
        let facts = genome.get_cortical_areas()[id].get_unit_area().expect("the area has facts");
        assert_eq!(Some(facts), loaded.get_cortical_areas()[id].get_unit_area());
        assert_eq!(facts.group(), 4);
        assert_eq!(facts.channels(), Some(channels(2)));
        assert_eq!(
            dimensions_of(&genome.get_cortical_areas()[id]),
            dimensions_of(&loaded.get_cortical_areas()[id])
        );
    }
}

/// The grid, text and pose units, made from a request, saved to a file and loaded again: the facts and sizes stay.
#[test]
fn grid_text_and_pose_units_are_kept_by_a_file() {
    let (mut builder, inner) = builder();
    let units = [
        (Unit::Sensor(SensorUnit::MiscInput), "dimensions: [16, 8, 1, 1"),
        (Unit::Sensor(SensorUnit::TextInput), "dimensions: [2, 1, 16, 1"),
        (Unit::Sensor(SensorUnit::DepthMap), "dimensions: [128, 64, 1, 1"),
        (Unit::Sensor(SensorUnit::ObjectSegmentationInput), "dimensions: [64, 32, 1, 1"),
        (Unit::Motor(MotorUnit::MiscOutput), "dimensions: [16, 8, 1, 1"),
        (Unit::Motor(MotorUnit::TextOutput), "dimensions: [2, 1, 16, 1"),
        (Unit::Motor(MotorUnit::ObjectSegmentationOutput), "dimensions: [64, 32, 1, 1"),
        (Unit::Motor(MotorUnit::PoseEstimation), "dimensions: [128, 64, 17, 1"),
    ];
    let mut ids = Vec::new();
    for (unit, _) in units {
        let request = CorticalUnitSpawnRequest::new(unit).with_group(4).with_channels(channels(2));
        ids.extend_from_slice(
            builder
                .add_cortical_unit(request, anchor(), inner)
                .unwrap()
                .generated_cortical_identifiers(),
        );
    }
    assert_eq!(ids.len(), units.len());
    let genome = GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite());
    let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&genome.to_file_bytes().unwrap()).unwrap();
    let (GenomeStorageLiteOrFull::Lite(genome), GenomeStorageLiteOrFull::Lite(loaded)) = (genome, loaded) else {
        panic!("lite genomes")
    };
    assert_eq!(loaded.get_cortical_areas().len(), units.len());
    for (id, (unit, dimensions)) in ids.iter().zip(units) {
        let facts = genome.get_cortical_areas()[id].get_unit_area().expect("the area has facts");
        assert_eq!(Some(facts), loaded.get_cortical_areas()[id].get_unit_area(), "{unit:?}");
        assert_eq!((facts.unit(), facts.group(), facts.channels()), (unit, 4, Some(channels(2))), "{unit:?}");
        assert_eq!(dimensions_of(&loaded.get_cortical_areas()[id]), dimensions, "{unit:?}");
        assert_eq!(
            dimensions_of(&genome.get_cortical_areas()[id]),
            dimensions_of(&loaded.get_cortical_areas()[id]),
            "{unit:?}"
        );
    }
}

/// The sound units, made from a request, saved to a file and loaded again: the facts, sizes and names stay.
#[test]
fn sound_units_are_kept_by_a_file() {
    let (mut builder, inner) = builder();
    let units: [(Unit, &[&str]); 4] = [
        (Unit::Sensor(SensorUnit::AudioInput), &["dimensions: [1026, 16, 1, 1"]),
        (Unit::Sensor(SensorUnit::MidiInput), &["dimensions: [256, 1, 1, 1", "dimensions: [10, 1, 10, 1"]),
        (Unit::Motor(MotorUnit::AudioOutput), &["dimensions: [1026, 16, 1, 1"]),
        (Unit::Motor(MotorUnit::MidiOutput), &["dimensions: [256, 1, 1, 1", "dimensions: [10, 1, 10, 1"]),
    ];
    let mut ids = Vec::new();
    for (unit, areas) in units {
        let request = CorticalUnitSpawnRequest::new(unit).with_group(4).with_channels(channels(2));
        let made = builder.add_cortical_unit(request, anchor(), inner).unwrap();
        assert_eq!(made.generated_cortical_identifiers().len(), areas.len(), "{unit:?}");
        ids.extend(made.generated_cortical_identifiers().iter().zip(areas.iter()).map(|(id, dimensions)| (*id, unit, *dimensions)));
    }
    let genome = GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite());
    let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&genome.to_file_bytes().unwrap()).unwrap();
    let (GenomeStorageLiteOrFull::Lite(genome), GenomeStorageLiteOrFull::Lite(loaded)) = (genome, loaded) else {
        panic!("lite genomes")
    };
    assert_eq!(loaded.get_cortical_areas().len(), ids.len());
    for (index, (id, unit, dimensions)) in ids.iter().enumerate() {
        let facts = genome.get_cortical_areas()[id].get_unit_area().expect("the area has facts");
        assert_eq!(Some(facts), loaded.get_cortical_areas()[id].get_unit_area(), "{unit:?}");
        assert_eq!((facts.unit(), facts.group(), facts.channels()), (*unit, 4, Some(channels(2))), "{unit:?}");
        assert_eq!(dimensions_of(&loaded.get_cortical_areas()[id]), *dimensions, "{unit:?} area {index}");
        assert_eq!(
            dimensions_of(&genome.get_cortical_areas()[id]),
            dimensions_of(&loaded.get_cortical_areas()[id]),
            "{unit:?}"
        );
    }
}

/// The two pin motors, made from a request, saved to a file and loaded again: the facts and sizes stay.
#[test]
fn pin_outputs_are_kept_by_a_file() {
    let (mut builder, inner) = builder();
    let units = [
        (Unit::Motor(MotorUnit::DigitalGpioOutput), "dimensions: [2, 1, 1, 1"),
        (Unit::Motor(MotorUnit::AnalogGpioOutput), "dimensions: [2, 1, 10, 1"),
    ];
    let mut ids = Vec::new();
    for (unit, _) in units {
        let request = CorticalUnitSpawnRequest::new(unit).with_group(4).with_channels(channels(2));
        ids.extend_from_slice(builder.add_cortical_unit(request, anchor(), inner).unwrap().generated_cortical_identifiers());
    }
    assert_eq!(ids.len(), units.len());
    let genome = GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite());
    let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&genome.to_file_bytes().unwrap()).unwrap();
    let (GenomeStorageLiteOrFull::Lite(genome), GenomeStorageLiteOrFull::Lite(loaded)) = (genome, loaded) else {
        panic!("lite genomes")
    };
    for (id, (unit, dimensions)) in ids.iter().zip(units) {
        let facts = genome.get_cortical_areas()[id].get_unit_area().expect("the area has facts");
        assert_eq!(Some(facts), loaded.get_cortical_areas()[id].get_unit_area(), "{unit:?}");
        assert_eq!((facts.unit(), facts.group(), facts.channels()), (unit, 4, Some(channels(2))), "{unit:?}");
        assert_eq!(dimensions_of(&loaded.get_cortical_areas()[id]), dimensions, "{unit:?}");
    }
}

/// Old bug 4: a gaze area used as a plane was read as two columns after its registration was loaded
/// again, because the size of the plane was not kept. The size is kept.
#[test]
fn the_size_of_a_gaze_plane_is_kept_by_a_file() {
    let (mut builder, inner) = builder();
    let request = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::Gaze))
        .with_channel_size(0, [8, 8, 1])
        .unwrap()
        .with_channels(channels(2));
    let ids = builder
        .add_cortical_unit(request, anchor(), inner)
        .unwrap()
        .generated_cortical_identifiers()
        .to_vec();
    let genome = GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite());
    let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&genome.to_file_bytes().unwrap()).unwrap();
    let GenomeStorageLiteOrFull::Lite(loaded) = loaded else {
        panic!("a lite genome")
    };
    // the plane is 8 x 8 per channel, 16 x 8 for two channels; the size area is 1 x 1 x 10 per channel
    assert_eq!(dimensions_of(&loaded.get_cortical_areas()[&ids[0]]), "dimensions: [16, 8, 1, 1");
    assert_eq!(dimensions_of(&loaded.get_cortical_areas()[&ids[1]]), "dimensions: [2, 1, 10, 1");
    assert_eq!(
        loaded.get_cortical_areas()[&ids[0]].get_unit_area().unwrap().channels(),
        Some(channels(2))
    );
}

//endregion

#[test]
fn the_places_of_a_unit_and_of_single_areas_are_taken_together() {
    let (mut builder, inner) = builder();
    let unit = Unit::Sensor(SensorUnit::ServoEncoder);
    // A unit made from a request takes its place: a single area with the same facts is refused
    builder
        .add_cortical_unit(CorticalUnitSpawnRequest::new(unit).with_group(7), anchor(), inner)
        .unwrap();
    let error = add_facts!(builder, inner, CSTSensorUnitArea, 1, sensor_facts(7, percentage())).unwrap_err();
    assert!(
        matches!(error, GenomeBuilderError::UnitAreaPlaceTaken { group: 7, area: 0, .. }),
        "{error}"
    );
    // And the other way round, with nothing added by the refused request
    add_facts!(builder, inner, CSTSensorUnitArea, 2, sensor_facts(8, percentage())).unwrap();
    let error = builder
        .add_cortical_unit(CorticalUnitSpawnRequest::new(unit).with_group(8), anchor(), inner)
        .unwrap_err();
    assert!(
        matches!(error, GenomeBuilderError::UnitAreaPlaceTaken { group: 8, area: 0, .. }),
        "{error}"
    );
    assert_eq!(number_of_areas(builder), 2);
}
