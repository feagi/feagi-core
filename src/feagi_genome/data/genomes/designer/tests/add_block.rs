//! Adding a stored genome to the running brain

use super::*;
use crate::feagi_genome::basis::brain_region_ports::{PortKind, PortSignal, PortSignalSource, RegionPorts};
use crate::feagi_genome::basis::cortical_area::processing::modulator_driver::CSTProcessingModulatorDriver;
use crate::feagi_genome::basis::cortical_area::sensor::unit_area::CSTSensorUnitArea;
use crate::feagi_genome::basis::cortical_area::CorticalSubTypeNM;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::UserDefinedConnectivityRuleID;
use crate::feagi_genome::basis::modulator::ModulatorID;
use crate::feagi_genome::data::containers::{GenomeObjectCoordinate2D, GenomeObjectCoordinate3D};
use crate::feagi_genome::data::genomes::addition::{prepare_addition, AdditionReport};
use crate::feagi_genome::data::genomes::addition::{AdditionError, AdditionRequest};
use crate::feagi_genome::data::genomes::designer::add_block::AddBlockError;
use crate::basis::voxels::CorticalAreaVoxelCoordinates;
use crate::feagi_connectome::connectome_basis::modulation::{ModulatorKind, ModulatorSettings, ModulatorStrength, ModulatorTiming};
use crate::feagi_connectome::connectome_basis::neuron_layout::{CorticalLayoutContextEnum, NeuronLayoutParameters};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::single_voxel_map::{
    ConnectivityRuleMapperSingleVoxelMap, ConnectivityRuleSingleVoxelMapParameters,
};
use crate::feagi_io_units::{AreaCoding, Frames, Placement, SensorUnit, UnitArea, UnitAreaRole, ValueCount};
use std::collections::BTreeSet;

fn named(name: &str) -> GenomeObjectMetadata {
    GenomeObjectMetadata::new(name.to_string(), String::new())
}

fn request(brain: &TestBrain, from_this_brain: bool) -> AdditionRequest {
    AdditionRequest {
        title: "Block".to_string(),
        origin: GenomeObjectCoordinate3D::new_from_array([10, 20, 30]),
        parent_region: *brain.designer.get_root_brain_region_id(),
        new_region: BrainRegionID::new_now(),
        from_this_brain,
    }
}

pub(super) fn gate(builder: &mut GenomeBuilder<F>, number: u8, listed_by: CorticalIdentifier) -> ModulatorID {
    let root = *builder.get_root_region_id();
    let timing = ModulatorTiming {
        duration_bursts: 2,
        pause_bursts: 1,
    };
    let settings = ModulatorSettings::new(ModulatorKind::FiringThreshold, 50.0, ModulatorStrength::Fixed, timing).unwrap();
    let driver =
        CSTProcessingModulatorDriver::new_default_spawning_request_for::<F, NMFeagiLegacyQuantStandard32Bit>(()).export_internal_neurogenesis();
    let gate = builder
        .add_modulator_with_own_driver(
            None,
            "Gate".to_string(),
            settings,
            id::<CSTProcessingModulatorDriver>(number),
            named("Gate driver"),
            Default::default(),
            root,
            driver,
        )
        .unwrap();
    builder.set_area_modulators(listed_by, vec![gate]).unwrap();
    gate
}

/// The test genome with a modulator on B and a stated signal type on the port of A
fn modulated() -> (GenomeStorageLite<F>, Ids) {
    let (mut builder, ids) = builder_without_mappings(false, &[]);
    gate(&mut builder, 40, ids.b);
    let ports = builder.get_region_ports(&ids.region).unwrap().clone();
    let stated = PortSignal {
        kind: Some(PortKind::Boolean),
        signed: None,
        frame: None,
        positioning: None,
        source: PortSignalSource::Author,
    };
    let ports = RegionPorts::new(ports.inputs().to_vec(), ports.outputs().to_vec(), vec![(ids.a, stated)]);
    builder.set_region_ports(ids.region, ports).unwrap();
    let mut genome = builder.export_as_storage_genome_lite();
    // Apart, so that a copy moved by the origin keeps the places of its areas
    for (number, area) in (0..).zip(genome.cortical_areas.values_mut()) {
        area.positioning.position_3d = GenomeObjectCoordinate3D::new_from_array([100 * number, 0, 0]);
    }
    (genome, ids)
}

fn saved(brain: &TestBrain) -> Vec<u8> {
    GenomeStorageLiteOrFull::Lite(brain.designer.to_storage()).to_file_bytes().unwrap()
}

/// The genome of these file bytes
fn read(bytes: &[u8]) -> GenomeStorageLite<F> {
    let GenomeStorageLiteOrFull::Lite(genome) = GenomeStorageLiteOrFull::<F>::from_file_bytes(bytes).unwrap() else {
        panic!("not a lite genome")
    };
    genome
}

fn loads(brain: &TestBrain) {
    GenomeStorageLiteOrFull::<F>::from_file_bytes(&saved(brain)).unwrap();
}

/// A region and what connects inside it, by the names of its areas
fn of_region(brain: &TestBrain, region: BrainRegionID, moved_back: i64) -> BTreeSet<String> {
    let designer = &brain.designer;
    let name = |id: &CorticalIdentifier| designer.cortical_areas[id].0.metadata.name.clone();
    let inside = |id: &CorticalIdentifier| designer.cortical_areas[id].0.parent_region == region;
    let mut found = BTreeSet::new();
    for (area, _) in designer.cortical_areas.values().filter(|(area, _)| area.parent_region == region) {
        let [x, y, z] = *area.positioning.position_3d.as_data_slice();
        let place = [x - moved_back, y - 2 * moved_back, z - 3 * moved_back];
        found.insert(format!(
            "area {} {place:?} {:?} {:?}",
            area.metadata.name, area.neurogenesis, area.modulators
        ));
    }
    for (id, (mapping, _)) in designer
        .mappings_voxel_to_voxel
        .iter()
        .filter(|(id, _)| inside(&id.source) && inside(&id.destination))
    {
        for entry in mapping.get_mappings().values() {
            found.insert(format!(
                "mapping {} {} {:?} {:?} {:?}",
                name(&id.source),
                name(&id.destination),
                entry.connectivity_rule_id(),
                entry.delay(),
                entry.synapse_model_parameters()
            ));
        }
    }
    for (id, input) in designer.memory_inputs.iter().filter(|(id, _)| inside(&id.source)) {
        found.insert(format!(
            "input {} {} {:?}",
            name(&id.source),
            name(&id.memory),
            input.twin.as_ref().map(name)
        ));
    }
    let ports = designer.inner_brain_regions[&region].0.get_ports();
    found.extend(ports.inputs().iter().map(|area| format!("in {}", name(area))));
    found.extend(ports.outputs().iter().map(|area| format!("out {}", name(area))));
    found.extend(ports.signals().iter().map(|(area, signal)| format!("signal {} {signal:?}", name(area))));
    found
}

#[test]
fn a_region_added_to_its_own_brain_is_like_the_region() {
    let (genome, ids) = modulated();
    let mut brain = TestBrain::new(genome);
    let block = brain.designer.to_storage().into_region(&ids.region).unwrap();
    let synapses_before = brain.genome_counts().1;
    let request = request(&brain, true);

    let report = block_on_thread(brain.designer.add_block(block, &request)).unwrap();

    assert_eq!(of_region(&brain, ids.region, 0), of_region(&brain, request.new_region, 10));
    assert_eq!(report.added_areas.len(), 8);
    assert_eq!(report.new_area_ids.len(), 8);
    // The driver of the modulator the brain has is not named
    assert!(report.used_areas.is_empty());
    assert_eq!((report.modulators_added, report.connections_left_out), (0, 0));
    assert_eq!(brain.designer.modulators.len(), 1);
    assert!(brain.genome_counts().1 > synapses_before);
    brain.check_counts();
    loads(&brain);
    brain.stop();
}

fn add_sensor(builder: &mut GenomeBuilder<F>, number: u8) -> CorticalIdentifier {
    let root = *builder.get_root_region_id();
    let neurogenesis = CSTSensorUnitArea::new_default_spawning_request_for::<F, NMFeagiLegacyQuantStandard32Bit>(()).export_internal_neurogenesis();
    add_sensor_to(builder, number, root, neurogenesis)
}

/// The neurogenesis of a sensor area of `width` voxels in a row
fn sensor_of(width: usize) -> CorticalTypedStorageOrGenerator<F> {
    type Legacy = NMFeagiLegacyQuantStandard32Bit;
    let mut generator = <Legacy as CorticalSubTypeNM<CSTSensorUnitArea>>::spawn_neurogenesis_generator::<
        F,
        <CSTSensorUnitArea as CorticalSubType>::NeuronLayoutDefault<F>,
    >();
    generator.neuron_layout = layout([width, 1, 1]);
    let neurogenesis = <Legacy as CorticalSubTypeNM<CSTSensorUnitArea>>::wrap_for_subtype::<NMNeurogenesisGeneratorTag<F>>(generator);
    CSTSensorUnitArea::new_spawning_request::<F, NMNeurogenesisGeneratorTag<F>>(neurogenesis, ()).export_internal_neurogenesis()
}

fn add_sensor_to(
    builder: &mut GenomeBuilder<F>,
    number: u8,
    parent: BrainRegionID,
    neurogenesis: CorticalTypedStorageOrGenerator<F>,
) -> CorticalIdentifier {
    let role = UnitAreaRole::Sensor {
        unit: SensorUnit::ServoEncoder,
        hold_last_frame: true,
    };
    let coding = AreaCoding::Percentage {
        values: ValueCount::One,
        signed: true,
        frames: Frames::Absolute,
        placement: Placement::Linear,
    };
    let unit_area = UnitArea::new(role, 0, 1, None, coding).unwrap();
    builder
        .add_unit_area_with_neurogenesis_and_specific_id(
            named("Sensor"),
            Default::default(),
            parent,
            id::<CSTSensorUnitArea>(number),
            neurogenesis,
            unit_area,
        )
        .unwrap()
}

/// A block with the areas N, of 2 by 2 by 2 voxels, and O in one region, and nothing else
fn small_block() -> (GenomeBuilder<F>, CorticalIdentifier, CorticalIdentifier) {
    let (builder, _, n, o) = small_block_in_region();
    (builder, n, o)
}

/// [`small_block`], with its region
fn small_block_in_region() -> (GenomeBuilder<F>, BrainRegionID, CorticalIdentifier, CorticalIdentifier) {
    let mut builder = GenomeBuilder::<F>::init_void(
        named("Small"),
        TargetFrequency::new_from_frequency(1000.0).unwrap(),
        BrainRegionIDBuilder::default(),
    );
    let root = *builder.get_root_region_id();
    let region = builder
        .add_brain_region(named("Small region"), Default::default(), root, BrainRegionIDBuilder::default())
        .unwrap();
    let mut add = |name: &str, number: u8| {
        builder
            .add_cortical_area_with_neurogenesis_and_specific_id(
                named(name),
                Default::default(),
                region,
                id::<CSTProcessingInterconnect>(number),
                interconnect([2, 2, 2]),
            )
            .unwrap()
    };
    let (n, o) = (add("N", 50), add("O", 51));
    (builder, region, n, o)
}

fn connect_by(
    builder: &mut GenomeBuilder<F>,
    from: CorticalIdentifier,
    to: CorticalIdentifier,
    rule: ConnectivityRuleIdentifier,
    from_layout: NeuronLayoutVoxel<F>,
    to_layout: NeuronLayoutVoxel<F>,
) {
    let mapper = ConnectivityRuleMapperAllToAll::init_generator(from_layout, to_layout, ())
        .unwrap()
        .into_enum();
    let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper);
    let data = SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into();
    builder
        .add_cortical_mapping_entry_voxel_to_voxel(from, to, rule, data, None, SynapticDelay::SHORTEST)
        .unwrap();
}

#[test]
fn a_sensor_whose_place_is_taken_is_used() {
    let (mut builder, ids) = builder_without_mappings(false, &[]);
    let sensor = add_sensor(&mut builder, 60);
    let mut genome = builder.export_as_storage_genome_lite();
    // Where the block's two areas, both at zero, would go
    let at = |x| GenomeObjectCoordinate3D::new_from_array([x, 20, 30]);
    genome.cortical_areas.get_mut(&ids.a).unwrap().positioning.position_3d = at(10);
    let mut brain = TestBrain::new(genome);
    let (mut block, n, _) = small_block();
    let of_block = add_sensor(&mut block, 61);
    let sensor_layout = <CSTSensorUnitArea as CorticalSubType>::NeuronLayoutDefault::<F>::default_neuron_layout();
    connect_by(
        &mut block,
        of_block,
        n,
        ConnectivityRuleIdentifier::AllToAll,
        sensor_layout.clone(),
        layout([2, 2, 2]),
    );
    connect_by(
        &mut block,
        n,
        of_block,
        ConnectivityRuleIdentifier::AllToAll,
        layout([2, 2, 2]),
        sensor_layout,
    );
    let areas_before = brain.designer.cortical_areas.len();
    let request = request(&brain, false);
    let mut block = block.export_as_storage_genome_lite();
    for region in block.inner_brain_regions.values_mut() {
        region.hierarchy.positioning.position_2d = GenomeObjectCoordinate2D::new_from_array([7, 8]);
    }

    let report = block_on_thread(brain.designer.add_block(block, &request)).unwrap();

    // Steps of the width and a fifth of it along x, in the order of the block's IDs
    let place = |name| brain.designer.cortical_areas[&added(&brain, &report, name)].0.positioning.position_3d;
    assert_eq!((place("N"), place("O")), (at(13), at(16)));
    let region = &brain.designer.inner_brain_regions[&request.new_region].0;
    assert_eq!(region.hierarchy.positioning.position_2d, GenomeObjectCoordinate2D::new_zero());

    assert_eq!(report.used_areas, [sensor]);
    assert_eq!(brain.designer.cortical_areas.len(), areas_before + 2);
    // The one from the sensor that is used is not counted
    assert_eq!((report.connections_added, report.connections_left_out), (1, 0));
    assert_eq!(brain.designer.cortical_areas[&sensor].1.incoming_mappings.len(), 1);
    assert!(brain.designer.cortical_areas[&sensor].1.outgoing_mappings.is_empty());
    brain.check_counts();
    loads(&brain);
    brain.stop();
}

fn voxel_rule(builder: &mut GenomeBuilder<F>, name: &str, id: UserDefinedConnectivityRuleID, to: usize) -> ConnectivityRuleIdentifier {
    builder
        .add_connectivity_rule_with_typed_parameters::<ConnectivityRuleMapperSingleVoxelMap<F>>(named(name), voxel_map(to), Some(id))
        .unwrap()
}

/// Connects two areas of 2 by 2 by 2 voxels by a rule of [`voxel_rule`]
fn connect_voxel(
    builder: &mut GenomeBuilder<F>,
    from: CorticalIdentifier,
    to: CorticalIdentifier,
    rule: ConnectivityRuleIdentifier,
    voxel: usize,
    to_layout: NeuronLayoutVoxel<F>,
) {
    let mapper = ConnectivityRuleMapperSingleVoxelMap::init_generator(layout([2, 2, 2]), to_layout, voxel_map(voxel))
        .unwrap()
        .into_enum();
    let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper);
    let data = SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into();
    builder
        .add_cortical_mapping_entry_voxel_to_voxel(from, to, rule, data, None, SynapticDelay::SHORTEST)
        .unwrap();
}

/// The first voxel to the one at `x`
fn voxel_map(x: usize) -> ConnectivityRuleSingleVoxelMapParameters<F> {
    ConnectivityRuleSingleVoxelMapParameters {
        source: CorticalAreaVoxelCoordinates::new_from_usizes_unchecked([0, 0, 0]),
        destination: CorticalAreaVoxelCoordinates::new_from_usizes_unchecked([x, 0, 0]),
    }
}

#[test]
fn the_brain_keeps_its_names_for_rules_and_modulators() {
    let shared_id = UserDefinedConnectivityRuleID::new_random();
    let (mut builder, ids) = builder_without_mappings(false, &[]);
    gate(&mut builder, 40, ids.b);
    let shared = voxel_rule(&mut builder, "Shared", shared_id, 0);
    let mut brain = TestBrain::new(builder.export_as_storage_genome_lite());
    let (mut block, n, o) = small_block();
    gate(&mut block, 41, n);
    // Of the brain's name but another kind of connection, and of the brain's ID but another name
    let of_block = voxel_rule(&mut block, "Shared", UserDefinedConnectivityRuleID::new_random(), 1);
    let fresh = voxel_rule(&mut block, "Fresh", shared_id, 1);
    connect_voxel(&mut block, n, o, of_block, 1, layout([2, 2, 2]));
    connect_voxel(&mut block, o, n, fresh, 1, layout([2, 2, 2]));
    // A second rule, a built-in one, on the first pair
    connect_by(
        &mut block,
        n,
        o,
        ConnectivityRuleIdentifier::AllToAll,
        layout([2, 2, 2]),
        layout([2, 2, 2]),
    );
    let request = request(&brain, false);

    let report = block_on_thread(brain.designer.add_block(block.export_as_storage_genome_lite(), &request)).unwrap();

    assert_eq!((report.rules_added, report.rules_already_there, report.modulators_added), (1, 2, 1));
    assert_eq!((report.connections_added, report.connections_left_out), (2, 0));
    assert_eq!(
        report.notices,
        ["Renamed modulator 'Gate' to 'Gate (Block)' because it already exists in this brain."]
    );
    let used: Vec<ConnectivityRuleIdentifier> = brain
        .designer
        .mappings_voxel_to_voxel
        .values()
        .flat_map(|(mapping, _)| mapping.get_mappings().values().map(|entry| entry.connectivity_rule_id()))
        .filter(|rule| !rule.is_built_in_connectivity_rule())
        .collect();
    assert!(used.contains(&shared) && used.iter().any(|rule| *rule != shared) && used.len() == 2);
    brain.check_counts();
    loads(&brain);
    brain.stop();
}

#[test]
fn a_refused_addition_changes_nothing() {
    let (mut builder, ids) = builder_without_mappings(false, &[]);
    let timing = ModulatorTiming {
        duration_bursts: 2,
        pause_bursts: 1,
    };
    let settings = ModulatorSettings::new(ModulatorKind::FiringThreshold, 50.0, ModulatorStrength::Fixed, timing).unwrap();
    builder.add_modulator(None, "Watch".to_string(), settings, Some(ids.power)).unwrap();
    let mut brain = TestBrain::new(builder.export_as_storage_genome_lite());
    let (bytes, counts) = (saved(&brain), brain.engine_counts());
    brain.steps_sent();

    let mut unknown = request(&brain, false);
    unknown.parent_region = BrainRegionID::new_now();
    let block = small_block().0.export_as_storage_genome_lite();
    let refused = block_on_thread(brain.designer.add_block(block, &unknown));
    assert!(matches!(refused, Err(AddBlockError::Block(AdditionError::UnknownParent(_)))));

    // Its modulator would watch Power, which the brain's modulator watches already
    let (mut block, _, _) = small_block();
    let root = *block.get_root_region_id();
    let power = block
        .add_cortical_area_with_spawning_request(
            named("Power"),
            Default::default(),
            root,
            CSTFoundationPower::new_default_spawning_request_for::<F, NMExclusivePowerQuantFloat32>(()),
        )
        .unwrap();
    block.add_modulator(None, "Other".to_string(), settings, Some(power)).unwrap();
    let request = request(&brain, false);
    let refused = block_on_thread(brain.designer.add_block(block.export_as_storage_genome_lite(), &request));
    assert!(matches!(refused, Err(AddBlockError::Driver(_))));

    assert_eq!(brain.steps_sent(), 0);
    assert_eq!(saved(&brain), bytes);
    assert_eq!(brain.engine_counts(), counts);
    brain.stop();
}

/// All of the brain that a block taken out again must leave as it was
fn state_of(brain: &mut TestBrain) -> (Vec<u8>, (usize, usize), String, String) {
    let designer = &brain.designer;
    let mut uses: Vec<String> = designer
        .connectivity_rules
        .iter()
        .map(|(id, (_, context))| format!("{id:?} {}", context.number_uses))
        .collect();
    uses.sort();
    let mut places: Vec<String> = designer.cortical_areas.keys().map(|id| format!("{id} {}", brain.start_of(id))).collect();
    places.sort();
    let noted = format!("{uses:?} {places:?} {}", designer.modulator_places.len());
    (saved(brain), brain.engine_counts(), brain.engine_shape(), noted)
}

/// A block with a sensor in its root, a region inside its region, a modulator with a driver of its own and one without, a rule the brain
/// lacks, and a connection into Power
fn large_block() -> Vec<u8> {
    let (mut block, region, n, o) = small_block_in_region();
    let root = *block.get_root_region_id();
    let inside = block
        .add_brain_region(named("Inside"), Default::default(), region, BrainRegionIDBuilder::default())
        .unwrap();
    let p = block
        .add_cortical_area_with_neurogenesis_and_specific_id(
            named("P"),
            Default::default(),
            inside,
            id::<CSTProcessingInterconnect>(53),
            interconnect([2, 2, 2]),
        )
        .unwrap();
    let sensor = add_sensor_to(&mut block, 61, root, sensor_of(2));
    let power = block
        .add_cortical_area_with_spawning_request(
            named("Power"),
            Default::default(),
            root,
            CSTFoundationPower::new_default_spawning_request_for::<F, NMExclusivePowerQuantFloat32>(()),
        )
        .unwrap();
    gate(&mut block, 41, n);
    let timing = ModulatorTiming {
        duration_bursts: 2,
        pause_bursts: 1,
    };
    let settings = ModulatorSettings::new(ModulatorKind::FiringThreshold, 50.0, ModulatorStrength::Fixed, timing).unwrap();
    let bare = block.add_modulator(None, "Bare".to_string(), settings, None).unwrap();
    block.set_area_modulators(o, vec![bare]).unwrap();
    let rule = voxel_rule(&mut block, "Fresh", UserDefinedConnectivityRuleID::new_random(), 1);
    connect_voxel(&mut block, n, o, rule, 1, layout([2, 2, 2]));
    connect_by(
        &mut block,
        n,
        p,
        ConnectivityRuleIdentifier::AllToAll,
        layout([2, 2, 2]),
        layout([2, 2, 2]),
    );
    connect_by(
        &mut block,
        sensor,
        n,
        ConnectivityRuleIdentifier::AllToAll,
        layout([2, 1, 1]),
        layout([2, 2, 2]),
    );
    connect_by(
        &mut block,
        n,
        power,
        ConnectivityRuleIdentifier::AllToAll,
        layout([2, 2, 2]),
        layout([1, 1, 1]),
    );
    GenomeStorageLiteOrFull::Lite(block.export_as_storage_genome_lite())
        .to_file_bytes()
        .unwrap()
}

/// Adds the block while the engine refuses something, checks that the brain is as before, and adds it again
fn is_taken_out(brain: &mut TestBrain, block: &[u8], fate: Fate) {
    let before = state_of(brain);
    let request = request(brain, false);
    brain.fates.send(fate).unwrap();

    let refused = block_on_thread(brain.designer.add_block(read(block), &request));

    assert!(matches!(refused, Err(AddBlockError::Undone(_))), "{refused:?}");
    assert_eq!(state_of(brain), before);
    assert!(brain.is_bursting());
    block_on_thread(brain.designer.add_block(read(block), &request)).unwrap();
    brain.check_counts();
    loads(brain);
}

#[test]
fn a_refused_area_takes_the_block_out_again() {
    let block = large_block();
    for fate in [Fate::RefuseAreaAddAfter(2), Fate::RefuseModulators] {
        let mut brain = TestBrain::new(modulated().0);
        is_taken_out(&mut brain, &block, fate);
        brain.stop();
    }
}

#[test]
fn a_refused_connection_or_modulator_takes_a_region_out_again() {
    for fate in [Fate::RefuseAddAfter(1), Fate::RefuseModulators] {
        let (genome, ids) = modulated();
        let mut brain = TestBrain::new(genome);
        let block = brain.designer.to_storage().into_region(&ids.region).unwrap();
        let block = GenomeStorageLiteOrFull::Lite(block).to_file_bytes().unwrap();
        is_taken_out(&mut brain, &block, fate);
        brain.stop();
    }
}

#[test]
fn a_block_that_cannot_be_taken_out_is_named() {
    let (genome, ids) = modulated();
    let mut brain = TestBrain::new(genome);
    let block = brain.designer.to_storage().into_region(&ids.region).unwrap();
    let request = request(&brain, false);
    let areas_before = brain.designer.cortical_areas.len();
    brain.fates.send(Fate::RefuseAddAfter(1)).unwrap();
    brain.fates.send(Fate::CorruptRemovalAfter(1)).unwrap();

    let Err(AddBlockError::Partly { regions, areas, .. }) = block_on_thread(brain.designer.add_block(block, &request)) else {
        panic!("not partly added")
    };

    assert_eq!((regions.len(), areas.len()), (1, 8));
    assert_eq!(brain.designer.cortical_areas.len(), areas_before + 8);
    assert!(brain.designer.is_engine_damaged);
    loads(&brain);
    brain.stop();
}

/// The new ID the area of this name got
fn added(brain: &TestBrain, report: &AdditionReport, name: &str) -> CorticalIdentifier {
    let is_named = |id: &&CorticalIdentifier| brain.designer.cortical_areas[*id].0.metadata.name == name;
    *report.added_areas.iter().find(is_named).unwrap()
}

#[test]
fn regions_below_the_root_go_into_one_new_region() {
    let (mut builder, _) = builder_without_mappings(false, &[]);
    add_sensor(&mut builder, 60);
    let mut brain = TestBrain::new(builder.export_as_storage_genome_lite());
    let (mut block, n, _) = small_block();
    let root = *block.get_root_region_id();
    let second = block
        .add_brain_region(named("Second"), Default::default(), root, BrainRegionIDBuilder::default())
        .unwrap();
    add_sensor_to(&mut block, 61, second, sensor_of(1));
    block
        .add_cortical_area_with_neurogenesis_and_specific_id(
            named("R"),
            Default::default(),
            second,
            id::<CSTProcessingInterconnect>(52),
            interconnect([1, 1, 1]),
        )
        .unwrap();
    gate(&mut block, 41, n);
    let sensor = id::<CSTSensorUnitArea>(61);
    block
        .set_region_ports(second, RegionPorts::new(vec![sensor], Vec::new(), Vec::new()))
        .unwrap();
    let block = GenomeStorageLiteOrFull::Lite(block.export_as_storage_genome_lite())
        .to_file_bytes()
        .unwrap();

    // Two regions that are each other's parent hang below nothing
    let mut looped = read(&block);
    let ids: Vec<BrainRegionID> = looped.inner_brain_regions.keys().copied().collect();
    for (region, parent) in [(ids[0], ids[1]), (ids[1], ids[0])] {
        looped.inner_brain_regions.get_mut(&region).unwrap().hierarchy.parent_region = parent;
    }
    let bytes = saved(&brain);
    let looped_request = request(&brain, false);
    let refused = block_on_thread(brain.designer.add_block(looped, &looped_request));
    assert!(matches!(refused, Err(AddBlockError::Block(AdditionError::UnknownRegion(_)))));
    assert!(brain.designer.modulators.is_empty());
    assert_eq!(saved(&brain), bytes);

    // The builder puts no custom area in a root, so it is moved there
    let mut block = read(&block);
    let block_root = *block.root_brain_region.get_root_id();
    block.cortical_areas.get_mut(&id::<CSTProcessingInterconnect>(52)).unwrap().parent_region = block_root;
    let request = request(&brain, false);
    let report = block_on_thread(brain.designer.add_block(block, &request)).unwrap();

    let below = |region: &BrainRegionID| brain.designer.inner_brain_regions[region].0.hierarchy.parent_region;
    let below_new: Vec<_> = brain
        .designer
        .inner_brain_regions
        .keys()
        .filter(|region| below(region) == request.new_region)
        .collect();
    assert_eq!((below_new.len(), report.sub_regions), (2, 2));
    // Both stood at zero in the block
    let place = |region: &&BrainRegionID| brain.designer.inner_brain_regions[*region].0.hierarchy.positioning.position_3d;
    assert!(below_new.iter().all(|region| place(region) == request.origin));
    assert_eq!(
        brain.designer.cortical_areas[&added(&brain, &report, "R")].0.parent_region,
        request.new_region
    );
    assert_eq!(report.dropped_ports, ["Sensor"]);
    loads(&brain);
    brain.stop();
}

#[test]
fn a_connection_into_a_used_area_of_another_size_is_made_anew() {
    let (mut builder, _) = builder_without_mappings(false, &[]);
    let root = *builder.get_root_region_id();
    let sensor = add_sensor_to(&mut builder, 60, root, sensor_of(2));
    let mut brain = TestBrain::new(builder.export_as_storage_genome_lite());
    let (mut block, n, _) = small_block();
    let root = *block.get_root_region_id();
    let of_block = add_sensor_to(&mut block, 61, root, sensor_of(4));
    connect_by(
        &mut block,
        n,
        of_block,
        ConnectivityRuleIdentifier::AllToAll,
        layout([2, 2, 2]),
        layout([4, 1, 1]),
    );
    let request = request(&brain, false);

    let block = GenomeStorageLiteOrFull::Lite(block.export_as_storage_genome_lite())
        .to_file_bytes()
        .unwrap();

    // A sensor so large that there would be more synapses than can be numbered. Only prepared: no engine holds it
    let mut view = brain.designer.running_genome();
    view.areas.get_mut(&sensor).unwrap().layout = CorticalLayoutContextEnum::Voxel(layout([1 << 29, 1, 1]).get_cortical_layout_context());
    let (parts, report) = prepare_addition(read(&block), &view, &request).unwrap();
    assert_eq!((report.connections_added, report.connections_left_out), (0, 1));
    assert!(parts.mappings_voxel_to_voxel.is_empty());

    let report = block_on_thread(brain.designer.add_block(read(&block), &request)).unwrap();

    assert_eq!((report.connections_added, report.connections_left_out), (1, 0));
    assert_eq!(brain.designer.mapping_synapse_count(added(&brain, &report, "N"), sensor), 16);
    brain.check_counts();
    loads(&brain);
    brain.stop();
}

#[test]
fn a_damaged_engine_leaves_a_genome_that_can_be_saved() {
    let (builder, _) = builder_without_mappings(false, &[]);
    let mut brain = TestBrain::new(builder.export_as_storage_genome_lite());
    let (mut block, n, o) = small_block();
    let gate = gate(&mut block, 41, n);
    block.set_area_modulators(o, vec![gate]).unwrap();
    let block = GenomeStorageLiteOrFull::Lite(block.export_as_storage_genome_lite())
        .to_file_bytes()
        .unwrap();
    brain.fates.send(Fate::CorruptAreaAddAfter(1)).unwrap();
    let request = request(&brain, false);

    let refused = block_on_thread(brain.designer.add_block(read(&block), &request));

    let Err(AddBlockError::Partly { areas, .. }) = refused else {
        panic!("not partly added")
    };
    assert_eq!(areas.len(), 1);
    assert!(brain.designer.is_engine_damaged);
    let designer = &brain.designer;
    let mut listed = designer.cortical_areas.values().flat_map(|(area, _)| &area.modulators);
    assert!(listed.all(|id| designer.modulators.contains_key(id)));
    // The driver of the block's modulator was not added, so the modulator is on no list
    assert!(designer.modulators.is_empty());
    loads(&brain);
    let timing = ModulatorTiming {
        duration_bursts: 2,
        pause_bursts: 1,
    };
    let settings = ModulatorSettings::new(ModulatorKind::FiringThreshold, 50.0, ModulatorStrength::Fixed, timing).unwrap();
    assert!(block_on_thread(brain.designer.create_modulator("Late".to_string(), settings, None, None)).is_err());
    let again = block_on_thread(brain.designer.add_block(read(&block), &request));
    assert!(matches!(again, Err(AddBlockError::Connectome(GenomeConnectomeEditError::EngineDamaged))));
    brain.stop();
}
