//! A brain of one proximity sensor and one servo, for the live tests. The example `sensor_to_motor_brain` loads it from a file:
//! `cargo test -p feagi --features runtime_feagi_design_server,old-formats --lib write_the_example_genome -- --ignored` writes that file again

use super::{allowed_burst, free_address, id, network, next_burst, start_brain_with_genome, stop_brain, test_uuid, FeagiAgent, SafeStop, LIMIT};
use std::time::Instant;
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::DimensionalCorticalAreaDimensions;
use crate::basis::target_frequency::TargetFrequency;
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::projector::ConnectivityRuleMapperProjector;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use crate::feagi_genome::basis::brain_region::{BrainRegionAncestryID, BrainRegionID};
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::ConnectivityRuleIdentifier;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::MappingEntryID;
use crate::feagi_genome::basis::cortical_unit::{CorticalUnitSpawnRequest, MotorUnit, SensorUnit, Unit};
use crate::feagi_genome::data::containers::{GenomeObjectCoordinate3D, GenomeObjectMetadata, GenomeObjectPositioning};
use crate::feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};
use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;

pub type Fiq = FeagiIndexQuantizationLegacy;

/// Both areas have it, so that each voxel of the sensor can drive the same one of the servo
pub const DEPTH: u32 = 100;

pub fn proximity() -> CorticalUnitSpawnRequest {
    CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Proximity))
        .with_channel_size(0, [1, 1, DEPTH])
        .expect("a proximity sensor has an area 0")
}

pub fn servo() -> CorticalUnitSpawnRequest {
    CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo))
        .with_channel_size(0, [1, 1, DEPTH])
        .expect("a servo has an area 0")
}

/// A motor whose value is the one the brain gives. A servo moves towards it step by step
pub fn count_motor() -> CorticalUnitSpawnRequest {
    CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::CountOutput))
        .with_channel_size(0, [1, 1, DEPTH])
        .expect("a motor has an area 0")
}

/// Every voxel of the proximity sensor is connected to the same voxel of the count motor's area
pub fn sensor_to_motor_genome(bursts_per_second: f64) -> GenomeStorageLiteOrFull<Fiq> {
    connected_genome(bursts_per_second, &[proximity(), count_motor()], &[(0, 1)])
}

/// The areas of these units. Every voxel of an area is connected to the same voxel of another one of the same size, by their
/// places in the list of all areas of all units
pub fn connected_genome(bursts_per_second: f64, units: &[CorticalUnitSpawnRequest], connections: &[(usize, usize)]) -> GenomeStorageLiteOrFull<Fiq> {
    let (builder, _) = connected_builder(bursts_per_second, units, connections);
    GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite())
}

/// The same before it is finished, with the IDs of the areas
pub fn connected_builder(
    bursts_per_second: f64,
    units: &[CorticalUnitSpawnRequest],
    connections: &[(usize, usize)],
) -> (GenomeBuilder<Fiq>, Vec<CorticalIdentifier>) {
    builder_with_ids(bursts_per_second, units, connections, false)
}

/// With `fixed`, the IDs of regions and mapping entries are the same at every build. Those of areas are always rolled anew
fn builder_with_ids(
    bursts_per_second: f64,
    units: &[CorticalUnitSpawnRequest],
    connections: &[(usize, usize)],
    fixed: bool,
) -> (GenomeBuilder<Fiq>, Vec<CorticalIdentifier>) {
    let region_ids = |number: u8| match fixed {
        true => {
            let id = BrainRegionID::new_from_unix_millis(1_700_000_000_000, &[number; 10]);
            BrainRegionIDBuilder::Specific(id, BrainRegionAncestryID::from(id))
        }
        false => BrainRegionIDBuilder::default(),
    };
    let mut builder = GenomeBuilder::<Fiq>::init_void(
        GenomeObjectMetadata::new("Sensor to motor".to_string(), String::new()),
        TargetFrequency::new_from_frequency(bursts_per_second).expect("a valid burst rate"),
        region_ids(1),
    );
    let root = *builder.get_root_region_id();
    let region = builder
        .add_brain_region(
            GenomeObjectMetadata::new("Body".to_string(), String::new()),
            GenomeObjectPositioning::default(),
            root,
            region_ids(2),
        )
        .expect("the region is valid");
    let mut areas = Vec::new();
    for unit in units {
        let added = builder
            .add_cortical_unit(*unit, GenomeObjectCoordinate3D::new_from_array([0, 0, 0]), region)
            .expect("the unit is valid");
        let sizes = unit.check().expect("the unit is valid").areas(0).map(|area| area.size());
        areas.extend(added.generated_cortical_identifiers().iter().copied().zip(sizes));
    }

    for (number, (source, destination)) in connections.iter().enumerate() {
        let ((source, size), (destination, _)) = (areas[*source], areas[*destination]);
        let [x, y, z] = size.map(|side| side as usize);
        let layout = || {
            NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([
                x, y, z, 1,
            ]))
        };
        let mapper = ConnectivityRuleMapperProjector::init_generator(layout(), layout(), ())
            .expect("the areas are the same size")
            .into_enum();
        let synapses = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper).into_storage_or_generator_enum();
        builder
            .add_cortical_mapping_entry_voxel_to_voxel(
                source,
                destination,
                ConnectivityRuleIdentifier::Projector,
                SMV2VMultiplierQuantEnum::Float32(synapses).into(),
                fixed.then(|| MappingEntryID::from_id_bytes([number as u8 + 1; 8])),
                SynapticDelay::SHORTEST,
            )
            .expect("the connection is valid");
    }
    (builder, areas.into_iter().map(|(id, _)| id).collect())
}

/// The file of the example, at its burst rate
fn example_genome_file() -> Vec<u8> {
    let (builder, _) = builder_with_ids(30.0, &[proximity(), servo()], &[(0, 1)], true);
    GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite())
        .to_file_bytes()
        .unwrap()
}

const EXAMPLE_GENOME: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/sensor_to_motor_brain.genome");

#[test]
fn the_saved_example_genome_is_what_the_builder_makes() {
    let saved = std::fs::read(EXAMPLE_GENOME).unwrap();
    assert_eq!(
        super::super::brain_by_area_names(&saved),
        super::super::brain_by_area_names(&example_genome_file())
    );
}

/// The saved brain serves what `simple_agent` asks for, and takes the servo to the distance. It makes no missing area
#[test]
fn the_example_brain_moves_the_servo_to_the_distance() {
    let genome = GenomeStorageLiteOrFull::from_file_bytes(&std::fs::read(EXAMPLE_GENOME).unwrap()).unwrap();
    let address = free_address();
    let brain = start_brain_with_genome(address, free_address(), genome);
    let mut agent = FeagiAgent::new(network(address), test_uuid("example"), id("example"), &[proximity(), servo()], SafeStop::LeftToController).unwrap();
    allowed_burst(&mut agent);
    let mut position = 0.5;
    for distance in [0.2f32, 0.8] {
        let start = Instant::now();
        while (position - distance).abs() > 0.02 {
            assert!(start.elapsed() < LIMIT, "the servo is at {position} and not at {distance}");
            agent.report_position(1, 0, position).expect("a position of the servo");
            agent.set_sensor(0, 0, 0, &[distance]).expect("a value of the sensor");
            agent.send();
            next_burst(&mut agent);
            position = agent.read_servo(1, 0).unwrap_or(position);
        }
        println!("distance {distance}: servo {position}");
    }
    agent.disconnect();
    stop_brain(brain);
}

#[test]
#[ignore = "writes the genome file of the example"]
fn write_the_example_genome() {
    std::fs::write(EXAMPLE_GENOME, example_genome_file()).unwrap();
}
