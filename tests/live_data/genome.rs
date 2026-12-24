//! A brain of one proximity sensor and one servo, for the live tests and the example `sensor_to_motor_brain`

use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::DimensionalCorticalAreaDimensions;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::projector::ConnectivityRuleMapperProjector;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::ConnectivityRuleIdentifier;
use feagi_genome::basis::cortical_unit::{CorticalUnitSpawnRequest, MotorUnit, SensorUnit, Unit};
use feagi_genome::data::containers::{GenomeObjectCoordinate3D, GenomeObjectMetadata, GenomeObjectPositioning};
use feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};
use feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;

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
    let mut builder = GenomeBuilder::<Fiq>::init_void(
        GenomeObjectMetadata::new("Sensor to motor".to_string(), String::new()),
        TargetFrequency::new_from_frequency(bursts_per_second).expect("a valid burst rate"),
        BrainRegionIDBuilder::default(),
    );
    let root = *builder.get_root_region_id();
    let region = builder
        .add_brain_region(
            GenomeObjectMetadata::new("Body".to_string(), String::new()),
            GenomeObjectPositioning::default(),
            root,
            BrainRegionIDBuilder::default(),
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

    for (source, destination) in connections {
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
                None,
                SynapticDelay::SHORTEST,
            )
            .expect("the connection is valid");
    }
    (builder, areas.into_iter().map(|(id, _)| id).collect())
}
