//! The ports of the regions, after edits of the running brain

use super::*;
use crate::feagi_genome::basis::brain_region_ports::{PortKind, PortSignal, PortSignalSource, RegionPorts};
use crate::feagi_genome::basis::cortical_area::motor::unit_area::CSTMotorUnitArea;
use crate::feagi_genome::basis::cortical_area::sensor::unit_area::CSTSensorUnitArea;
use crate::feagi_io_units::{AreaCoding, Frames, MotorUnit, Placement, SensorUnit, UnitArea, UnitAreaRole, ValueCount};

/// Two sensors in the root that feed A, and B that feeds a motor in the root. A and B are in Inner, which is in Outer.
/// Both regions list A as input and B as output
struct PortIds {
    outer: BrainRegionID,
    inner: BrainRegionID,
    a: CorticalIdentifier,
    b: CorticalIdentifier,
    spare: CorticalIdentifier,
    first_sensor: CorticalIdentifier,
    second_sensor: CorticalIdentifier,
    motor: CorticalIdentifier,
}

const STATED: PortSignal = PortSignal {
    kind: Some(PortKind::Boolean),
    signed: None,
    frame: None,
    positioning: None,
    source: PortSignalSource::Author,
};

fn percentage(frames: Frames) -> AreaCoding {
    AreaCoding::Percentage {
        values: ValueCount::One,
        signed: true,
        frames,
        placement: Placement::Linear,
    }
}

fn named(name: &str) -> GenomeObjectMetadata {
    GenomeObjectMetadata::new(name.to_string(), String::new())
}

fn port_genome(of_b: Vec<(CorticalIdentifier, PortSignal)>) -> (GenomeStorageLite<F>, PortIds) {
    let mut builder = GenomeBuilder::<F>::init_void(
        named("Ports"),
        TargetFrequency::new_from_frequency(1000.0).unwrap(),
        BrainRegionIDBuilder::default(),
    );
    let root = *builder.get_root_region_id();
    let outer = builder
        .add_brain_region(named("Outer"), Default::default(), root, BrainRegionIDBuilder::default())
        .unwrap();
    let inner = builder
        .add_brain_region(named("Inner"), Default::default(), outer, BrainRegionIDBuilder::default())
        .unwrap();
    let mut add = |name: &str, number: u8| {
        builder
            .add_cortical_area_with_neurogenesis_and_specific_id(
                named(name),
                Default::default(),
                inner,
                id::<CSTProcessingInterconnect>(number),
                interconnect([2, 2, 1]),
            )
            .unwrap()
    };
    let (a, b, spare) = (add("A", 1), add("B", 2), add("Spare", 3));
    let mut sensor = |number: u8, group: u16, frames: Frames| {
        let neurogenesis =
            CSTSensorUnitArea::new_default_spawning_request_for::<F, NMFeagiLegacyQuantStandard32Bit>(()).export_internal_neurogenesis();
        let role = UnitAreaRole::Sensor {
            unit: SensorUnit::ServoEncoder,
            hold_last_frame: true,
        };
        let unit_area = UnitArea::new(role, 0, group, None, percentage(frames)).unwrap();
        builder
            .add_unit_area_with_neurogenesis_and_specific_id(
                named("Sensor"),
                Default::default(),
                root,
                id::<CSTSensorUnitArea>(number),
                neurogenesis,
                unit_area,
            )
            .unwrap()
    };
    let (first_sensor, second_sensor) = (sensor(4, 1, Frames::Absolute), sensor(5, 2, Frames::Incremental));
    let neurogenesis = CSTMotorUnitArea::new_default_spawning_request_for::<F, NMFeagiLegacyQuantStandard32Bit>(()).export_internal_neurogenesis();
    let unit_area = UnitArea::new(
        UnitAreaRole::Motor {
            unit: MotorUnit::RotaryMotor,
        },
        0,
        1,
        None,
        percentage(Frames::Incremental),
    )
    .unwrap();
    let motor = builder
        .add_unit_area_with_neurogenesis_and_specific_id(
            named("Motor"),
            Default::default(),
            root,
            id::<CSTMotorUnitArea>(6),
            neurogenesis,
            unit_area,
        )
        .unwrap();

    let sensor_layout = <CSTSensorUnitArea as CorticalSubType>::NeuronLayoutDefault::<F>::default_neuron_layout();
    let motor_layout = <CSTMotorUnitArea as CorticalSubType>::NeuronLayoutDefault::<F>::default_neuron_layout();
    for (from, to, from_layout, to_layout) in [
        (first_sensor, a, sensor_layout.clone(), layout([2, 2, 1])),
        (second_sensor, a, sensor_layout, layout([2, 2, 1])),
        (b, motor, layout([2, 2, 1]), motor_layout),
    ] {
        let mapper = ConnectivityRuleMapperAllToAll::init_generator(from_layout, to_layout, ())
            .unwrap()
            .into_enum();
        let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper);
        builder
            .add_cortical_mapping_entry_voxel_to_voxel(
                from,
                to,
                ConnectivityRuleIdentifier::AllToAll,
                SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into(),
                None,
                SynapticDelay::SHORTEST,
            )
            .unwrap();
    }
    builder.set_region_ports(inner, RegionPorts::new(vec![a], vec![b], of_b)).unwrap();
    builder.set_region_ports(outer, RegionPorts::new(vec![a], vec![b], Vec::new())).unwrap();
    (
        builder.export_as_storage_genome_lite(),
        PortIds {
            outer,
            inner,
            a,
            b,
            spare,
            first_sensor,
            second_sensor,
            motor,
        },
    )
}

fn ports(brain: &TestBrain, region: BrainRegionID) -> &RegionPorts {
    brain.designer.inner_brain_regions[&region].0.get_ports()
}

/// The frame of the signal type of A, which the two sensors decide
fn frame_of_a(brain: &TestBrain, ids: &PortIds) -> Option<Frames> {
    ports(brain, ids.inner).signal(&ids.a).unwrap().frame
}

#[test]
fn a_field_the_wired_sensors_disagree_on_is_empty_and_is_derived_again_after_an_edit() {
    let (genome, ids) = port_genome(Vec::new());
    let mut brain = TestBrain::new(genome);
    let of_a = *ports(&brain, ids.inner).signal(&ids.a).unwrap();
    let agreed = PortSignal {
        frame: None,
        ..PortSignal::of_coding(percentage(Frames::Absolute))
    };
    assert_eq!(of_a, agreed);
    assert_eq!(
        ports(&brain, ids.inner).signal(&ids.b),
        Some(&PortSignal::of_coding(percentage(Frames::Incremental)))
    );
    // An exported port has no signal type of its own
    assert_eq!(ports(&brain, ids.outer).inputs(), [ids.a]);
    assert!(ports(&brain, ids.outer).signals().is_empty());

    brain.delete_mapping(ids.second_sensor, ids.a).unwrap();
    assert_eq!(frame_of_a(&brain, &ids), Some(Frames::Absolute));
    // With nothing wired to it any more, the stored entry stays
    brain.delete_mapping(ids.first_sensor, ids.a).unwrap();
    assert_eq!(frame_of_a(&brain, &ids), Some(Frames::Absolute));
    brain.stop();
}

#[test]
fn a_stated_signal_type_stays_through_edits_and_moves_with_its_area() {
    let (_, ids) = port_genome(Vec::new());
    let (genome, ids) = port_genome(vec![(ids.b, STATED)]);
    let mut brain = TestBrain::new(genome);
    assert_eq!(ports(&brain, ids.inner).signal(&ids.b), Some(&STATED));
    brain.delete_mapping(ids.b, ids.motor).unwrap();
    assert_eq!(ports(&brain, ids.inner).signal(&ids.b), Some(&STATED));

    let root = *brain.designer.get_root_brain_region_id();
    let relocation = MemberRelocation {
        parent: Some(ids.outer),
        ..Default::default()
    };
    brain
        .designer
        .relocate_members(&HashMap::from([(RegionMember::Area(ids.b), relocation)]))
        .unwrap();
    assert_eq!(ports(&brain, ids.outer).signal(&ids.b), Some(&STATED));
    // It left the list of Inner, and stays on that of Outer, whose member it is now
    assert!(ports(&brain, ids.inner).outputs().is_empty() && ports(&brain, ids.inner).signal(&ids.b).is_none());
    assert_eq!(ports(&brain, ids.outer).outputs(), [ids.b]);
    assert!(brain.designer.root_brain_region.0.get_ports().signal(&ids.b).is_none(), "{root}");

    // Deleting the region moves A up, where it stays a port
    brain.designer.delete_brain_region(&ids.inner).unwrap();
    assert_eq!(ports(&brain, ids.outer).inputs(), [ids.a]);
    assert!(ports(&brain, ids.outer).signal(&ids.a).is_some());
    brain.stop();
}

#[test]
fn a_deleted_area_is_gone_from_the_ports_of_every_region() {
    let (genome, ids) = port_genome(Vec::new());
    let mut brain = TestBrain::new(genome);
    brain.delete(&[ids.a]).unwrap();
    for region in [ids.inner, ids.outer] {
        assert!(ports(&brain, region).inputs().is_empty());
        assert!(ports(&brain, region).signal(&ids.a).is_none());
        assert_eq!(ports(&brain, region).outputs(), [ids.b]);
    }
    brain.stop();
}

#[test]
fn an_edit_that_fails_part_way_still_leaves_the_ports_right() {
    let (genome, ids) = port_genome(Vec::new());
    let mut brain = TestBrain::new(genome);
    assert_eq!(frame_of_a(&brain, &ids), None);
    // The sensor is deleted, and then the connectome fails at the second area
    brain.fates.send(Fate::CorruptRemovalAfter(1)).unwrap();
    brain.delete(&[ids.second_sensor, ids.spare]).unwrap_err();
    assert!(!brain.designer.cortical_areas.contains_key(&ids.second_sensor));
    assert!(brain.designer.cortical_areas.contains_key(&ids.spare));
    assert_eq!(frame_of_a(&brain, &ids), Some(Frames::Absolute));
    brain.stop();
}

fn stated(brain: &mut TestBrain, region: BrainRegionID, area: CorticalIdentifier, signal: Option<PortSignal>) {
    let edit = RegionPortsEdit {
        signals: vec![(area, signal)],
        ..Default::default()
    };
    brain.designer.edit_region_ports(&region, edit).unwrap();
}

fn remap(brain: &mut TestBrain, from: CorticalIdentifier, to: CorticalIdentifier) {
    let rule = NewMappingRule::fixed(ConnectivityRuleIdentifier::AllToAll, 1.0, SynapticDelay::SHORTEST);
    block_on_thread(brain.designer.replace_mapping(from, to, &[rule])).unwrap();
}

#[test]
fn the_type_of_a_port_follows_the_sensors_it_is_rewired_to() {
    let (genome, ids) = port_genome(Vec::new());
    let mut brain = TestBrain::new(genome);
    brain.delete_mapping(ids.second_sensor, ids.a).unwrap();
    assert_eq!(
        ports(&brain, ids.inner).signal(&ids.a),
        Some(&PortSignal::of_coding(percentage(Frames::Absolute)))
    );
    brain.delete_mapping(ids.first_sensor, ids.a).unwrap();
    // The root holds the sensors, and Inner has its port already
    remap(&mut brain, ids.second_sensor, ids.a);
    assert_eq!(
        ports(&brain, ids.inner).signal(&ids.a),
        Some(&PortSignal::of_coding(percentage(Frames::Incremental)))
    );
    brain.stop();
}

#[test]
fn a_mapping_without_rules_says_nothing_about_a_port() {
    let (genome, ids) = port_genome(Vec::new());
    let mut brain = TestBrain::new(genome);
    brain.delete_mapping(ids.second_sensor, ids.a).unwrap();
    let pair = CorticalMappingVoxelToVoxelIdentifier {
        source: ids.second_sensor,
        destination: ids.a,
    };
    let context = CorticalMappingDesignerContext {
        axon_bundle_indexes: HashMap::new(),
    };
    brain
        .designer
        .mappings_voxel_to_voxel
        .insert(pair, (CorticalMappingVoxelToVoxelContainer::new(HashMap::new()), context));
    brain.designer.refresh_ports();
    assert_eq!(frame_of_a(&brain, &ids), Some(Frames::Absolute));
    brain.stop();
}

#[test]
fn a_stated_type_is_kept_through_rewiring_and_taking_it_back_lets_the_wiring_decide() {
    let (genome, ids) = port_genome(Vec::new());
    let mut brain = TestBrain::new(genome);
    stated(&mut brain, ids.inner, ids.a, Some(STATED));
    stated(&mut brain, ids.inner, ids.b, Some(STATED));
    brain.delete_mapping(ids.first_sensor, ids.a).unwrap();
    assert_eq!(ports(&brain, ids.inner).signal(&ids.a), Some(&STATED));
    stated(&mut brain, ids.inner, ids.a, None);
    let derived = PortSignal::of_coding(percentage(Frames::Incremental));
    assert_eq!(ports(&brain, ids.inner).signal(&ids.a), Some(&derived));
    // Stating one is a change of that one only
    assert_eq!(ports(&brain, ids.inner).signal(&ids.b), Some(&STATED));
    // Taking back what the wiring says, or what was never stated, does nothing
    stated(&mut brain, ids.inner, ids.a, None);
    stated(&mut brain, ids.inner, ids.spare, None);
    assert_eq!(ports(&brain, ids.inner).signal(&ids.a), Some(&derived));
    assert!(ports(&brain, ids.inner).signal(&ids.spare).is_none());
    brain.stop();
}

#[test]
fn a_sensor_that_is_a_port_has_the_type_of_its_own_coding() {
    let (genome, ids) = port_genome(Vec::new());
    let mut brain = TestBrain::new(genome);
    let root = *brain.designer.get_root_brain_region_id();
    let edit = RegionPortsEdit {
        inputs: Some(vec![ids.second_sensor]),
        ..Default::default()
    };
    brain.designer.edit_region_ports(&root, edit).unwrap();
    assert_eq!(
        brain.designer.root_brain_region.0.get_ports().signal(&ids.second_sensor),
        Some(&PortSignal::of_coding(percentage(Frames::Incremental)))
    );
    brain.stop();
}
