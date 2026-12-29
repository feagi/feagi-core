//! The board rule, port lists and moves, on the running brain

use super::*;
use crate::feagi_genome::basis::brain_region_ports::{PortKind, PortSignal, PortSignalSource, RegionPorts};
use crate::feagi_genome::data::genomes::storage::{GenomeStorage, GenomeStorageLiteOrFull as Saved};

const REFUSAL: &str = "Rejected: it would add mappings that cross a brain region edge without going through its ports: ";

const STATED: PortSignal = PortSignal {
    kind: Some(PortKind::Boolean),
    signed: None,
    frame: None,
    positioning: None,
    source: PortSignalSource::Author,
};

/// Power in the root. R1 holds A and B, R2 holds C and a memory area. L1 holds P and L2, which holds L3, which holds G
struct BoardIds {
    root: BrainRegionID,
    r1: BrainRegionID,
    r2: BrainRegionID,
    l1: BrainRegionID,
    l2: BrainRegionID,
    l3: BrainRegionID,
    power: CorticalIdentifier,
    a: CorticalIdentifier,
    b: CorticalIdentifier,
    c: CorticalIdentifier,
    g: CorticalIdentifier,
    memory: CorticalIdentifier,
}

fn board_genome(wires: &[(char, char)], ports: &[(char, &str, &str)]) -> (GenomeStorageLite<F>, BoardIds) {
    let named = |name: &str| GenomeObjectMetadata::new(name.to_string(), String::new());
    let mut builder = GenomeBuilder::<F>::init_void(
        named("Board"),
        TargetFrequency::new_from_frequency(1000.0).unwrap(),
        BrainRegionIDBuilder::default(),
    );
    let root = *builder.get_root_region_id();
    let mut region = |name: &str, parent| {
        builder
            .add_brain_region(named(name), Default::default(), parent, BrainRegionIDBuilder::default())
            .unwrap()
    };
    let (r1, r2) = (region("R1", root), region("R2", root));
    let l1 = region("L1", root);
    let l2 = region("L2", l1);
    let l3 = region("L3", l2);
    let power = builder
        .add_cortical_area_with_spawning_request(
            named("Power"),
            Default::default(),
            root,
            CSTFoundationPower::new_default_spawning_request_for::<F, NMExclusivePowerQuantFloat32>(()),
        )
        .unwrap();
    let mut add = |name: &str, number: u8, region| {
        builder
            .add_cortical_area_with_neurogenesis_and_specific_id(
                named(name),
                Default::default(),
                region,
                id::<CSTProcessingInterconnect>(number),
                interconnect([2, 2, 1]),
            )
            .unwrap()
    };
    let (a, b, c, _p, g) = (add("A", 1, r1), add("B", 2, r1), add("C", 3, r2), add("P", 4, l1), add("G", 5, l3));
    let memory = builder
        .add_cortical_area_with_neurogenesis_and_specific_id(
            named("Memory"),
            Default::default(),
            r2,
            id::<CSTProcessingMemory>(6),
            CSTProcessingMemory::new_default_spawning_request_for::<F, NMFeagiLegacyMemoryQuantStandard32Bit>(()).export_internal_neurogenesis(),
        )
        .unwrap();
    let area = |letter: char| match letter {
        'w' => power,
        'a' => a,
        'b' => b,
        'c' => c,
        _ => g,
    };
    for &(from, to) in wires {
        match from {
            'w' => {
                let power_layout = <CSTFoundationPower as CorticalSubType>::NeuronLayoutDefault::<F>::default_neuron_layout();
                let mapper = ConnectivityRuleMapperAllToAll::init_generator(power_layout, layout([2, 2, 1]), ())
                    .unwrap()
                    .into_enum();
                let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper);
                builder
                    .add_cortical_mapping_entry_voxel_to_voxel(
                        power,
                        area(to),
                        ConnectivityRuleIdentifier::AllToAll,
                        SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into(),
                        None,
                        SynapticDelay::SHORTEST,
                    )
                    .unwrap();
            }
            _ => {
                map_all_to_all(&mut builder, area(from), [2, 2, 1], area(to), [2, 2, 1]);
            }
        }
    }
    for &(which, inputs, outputs) in ports {
        let region = match which {
            '1' => r1,
            '2' => r2,
            _ => l3,
        };
        let list = |letters: &str| letters.chars().map(area).collect();
        builder
            .set_region_ports(region, RegionPorts::new(list(inputs), list(outputs), Vec::new()))
            .unwrap();
    }
    (
        builder.export_as_storage_genome_lite(),
        BoardIds {
            root,
            r1,
            r2,
            l1,
            l2,
            l3,
            power,
            a,
            b,
            c,
            g,
            memory,
        },
    )
}

fn start(wires: &[(char, char)], ports: &[(char, &str, &str)]) -> (TestBrain, BoardIds) {
    let (genome, ids) = board_genome(wires, ports);
    let mut brain = TestBrain::new(genome);
    brain.steps_sent();
    (brain, ids)
}

/// The genome as it would be saved
fn saved(brain: &TestBrain) -> Vec<u8> {
    let designer = &brain.designer;
    let genome: GenomeStorageLite<F> = GenomeStorage {
        target_frequency: designer.get_target_frequency(),
        root_brain_region: designer.root_brain_region.0.clone(),
        inner_brain_regions: designer
            .inner_brain_regions
            .iter()
            .map(|(id, (region, _))| (*id, region.clone()))
            .collect(),
        cortical_areas: designer
            .cortical_areas
            .iter()
            .map(|(id, (area, _))| {
                let neurogenesis = area.neurogenesis.copy_neurogenesis_as_generator();
                let copy = CorticalAreaContainer::new(
                    area.metadata.clone(),
                    area.positioning,
                    area.parent_region,
                    neurogenesis,
                    area.unit_area,
                    area.modulators.clone(),
                );
                (*id, copy)
            })
            .collect(),
        connectivity_rules: designer.connectivity_rules.iter().map(|(id, (rule, _))| (*id, rule.clone())).collect(),
        mappings_voxel_to_voxel: designer
            .mappings_voxel_to_voxel
            .iter()
            .map(|(id, (mapping, _))| {
                let entries = mapping
                    .get_mappings()
                    .iter()
                    .map(|(entry_id, entry)| {
                        let SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator)) = entry.synapse_model_parameters() else {
                            panic!("these brains have no mapping that learns");
                        };
                        let data = SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator.copy_as_generator()));
                        (
                            *entry_id,
                            CorticalMappingEntryContainer::new(entry.connectivity_rule_id(), data, entry.delay(), entry.modulators().to_vec()),
                        )
                    })
                    .collect();
                (*id, CorticalMappingVoxelToVoxelContainer::new(entries))
            })
            .collect(),
        memory_inputs: designer.memory_inputs.clone(),
        learned_mappings: designer.learned_mappings.clone(),
        modulators: designer.modulators.clone(),
        unit_owners: designer.unit_owners.clone(),
        owner_scope: designer.owner_scope.clone(),
        learned: None,
    };
    Saved::Lite(genome).to_file_bytes().unwrap()
}

fn map(brain: &mut TestBrain, from: CorticalIdentifier, to: CorticalIdentifier, multiplier: f32) -> Result<MappingApplied, ReplaceMappingError<F>> {
    let rule = NewMappingRule::fixed(ConnectivityRuleIdentifier::AllToAll, multiplier, SynapticDelay::SHORTEST);
    block_on_thread(brain.designer.replace_mapping(from, to, &[rule]))
}

fn refusal(brain: &mut TestBrain, from: CorticalIdentifier, to: CorticalIdentifier) -> String {
    match map(brain, from, to, 1.0) {
        Err(ReplaceMappingError::BoardRule(refused)) => refused.to_string(),
        other => panic!("not refused: {other:?}"),
    }
}

fn edit(
    brain: &mut TestBrain,
    region: BrainRegionID,
    inputs: Option<Vec<CorticalIdentifier>>,
    outputs: Option<Vec<CorticalIdentifier>>,
) -> Result<(), EditRegionPortsError> {
    brain.designer.edit_region_ports(
        &region,
        RegionPortsEdit {
            inputs,
            outputs,
            signals: Vec::new(),
        },
    )
}

fn state(brain: &mut TestBrain, region: BrainRegionID, area: CorticalIdentifier, signal: Option<PortSignal>) -> Result<(), EditRegionPortsError> {
    brain.designer.edit_region_ports(
        &region,
        RegionPortsEdit {
            signals: vec![(area, signal)],
            ..Default::default()
        },
    )
}

fn view(brain: &TestBrain, region: BrainRegionID) -> RegionPortView {
    brain.designer.region_port_views().remove(&region).unwrap()
}

fn move_to(brain: &mut TestBrain, area: CorticalIdentifier, parent: BrainRegionID) -> Result<MoveReport, EditBrainRegionError> {
    let relocation = MemberRelocation {
        parent: Some(parent),
        ..Default::default()
    };
    brain.designer.relocate_members(&HashMap::from([(RegionMember::Area(area), relocation)]))
}

#[test]
fn a_mapping_from_the_root_is_refused_until_its_end_is_a_port_and_the_refusal_changes_nothing() {
    let (mut brain, ids) = start(&[], &[]);
    let before = saved(&brain);
    assert_eq!(
        refusal(&mut brain, ids.power, ids.a),
        format!("{REFUSAL}Power -> A: destination is not an input port of brain region R1")
    );
    assert_eq!(saved(&brain), before);
    assert_eq!(brain.steps_sent(), 0);
    edit(&mut brain, ids.r1, Some(vec![ids.a]), None).unwrap();
    map(&mut brain, ids.power, ids.a, 1.0).unwrap();
    assert!(brain.designer.crossing_violations().is_empty());
    let of_r1 = view(&brain, ids.r1);
    assert_eq!((of_r1.inputs, of_r1.designated_inputs), (vec![ids.a], vec![ids.a]));
    // The mapping needs the port now
    let before = saved(&brain);
    assert!(matches!(
        edit(&mut brain, ids.r1, Some(Vec::new()), None),
        Err(EditRegionPortsError::BoardRule(_))
    ));
    assert_eq!(saved(&brain), before);
    brain.stop();
}

#[test]
fn a_violation_of_the_file_stays_editable_and_a_new_one_is_refused() {
    let (mut brain, ids) = start(&[('a', 'c')], &[]);
    assert_eq!(brain.designer.crossing_violations().len(), 2);
    map(&mut brain, ids.a, ids.c, 2.0).unwrap();
    assert_eq!(
        refusal(&mut brain, ids.b, ids.c),
        format!("{REFUSAL}B -> C: source is not an output port of brain region R1; B -> C: destination is not an input port of brain region R2")
    );
    brain.delete_mapping(ids.a, ids.c).unwrap();
    assert!(brain.designer.crossing_violations().is_empty());
    brain.stop();
}

#[test]
fn an_area_marked_as_both_is_a_port_on_both_sides_and_has_one_signal_type() {
    let (mut brain, ids) = start(&[], &[]);
    edit(&mut brain, ids.r1, Some(vec![ids.a, ids.a]), Some(vec![ids.a])).unwrap();
    edit(&mut brain, ids.r2, Some(vec![ids.c]), None).unwrap();
    map(&mut brain, ids.power, ids.a, 1.0).unwrap();
    map(&mut brain, ids.a, ids.c, 1.0).unwrap();
    state(&mut brain, ids.r1, ids.a, Some(STATED)).unwrap();
    let of_r1 = view(&brain, ids.r1);
    assert_eq!((of_r1.designated_inputs, of_r1.designated_outputs), (vec![ids.a], vec![ids.a]));
    assert_eq!(of_r1.signals, vec![(ids.a, STATED)]);
    // Off one side, it keeps its type
    brain.delete_mapping(ids.power, ids.a).unwrap();
    edit(&mut brain, ids.r1, Some(Vec::new()), None).unwrap();
    assert_eq!(view(&brain, ids.r1).signals, vec![(ids.a, STATED)]);
    brain.stop();
}

#[test]
fn a_port_three_regions_deep_is_exported_by_each_region_above_it() {
    let (mut brain, ids) = start(&[], &[]);
    edit(&mut brain, ids.r2, Some(vec![ids.c]), None).unwrap();
    let line = |region: &str| format!("G -> C: source is not an output port of brain region {region}");
    assert_eq!(
        refusal(&mut brain, ids.g, ids.c),
        format!("{REFUSAL}{}; {}; {}", line("L3"), line("L2"), line("L1"))
    );
    // A region can't export what its child has not
    let error = edit(&mut brain, ids.l2, None, Some(vec![ids.g])).unwrap_err();
    assert_eq!(
        error.to_string(),
        "Designated area G is neither in brain region L2 nor an output port of one of its direct child regions"
    );
    for region in [ids.l3, ids.l2, ids.l1] {
        edit(&mut brain, region, None, Some(vec![ids.g])).unwrap();
    }
    map(&mut brain, ids.g, ids.c, 1.0).unwrap();
    let error = state(&mut brain, ids.l2, ids.g, Some(STATED)).unwrap_err();
    assert_eq!(
        error.to_string(),
        "Cannot set port_encoding for area G: it is an exported port of brain region L2; set it on the child region that owns it"
    );
    state(&mut brain, ids.l3, ids.g, Some(STATED)).unwrap();
    assert_eq!(view(&brain, ids.l1).signals, vec![(ids.g, STATED)]);
    assert!(brain.designer.inner_brain_regions[&ids.l1].0.get_ports().signals().is_empty());
    // Taking the port away below takes the exports with it, which the mapping needs
    assert!(matches!(
        edit(&mut brain, ids.l3, None, Some(Vec::new())),
        Err(EditRegionPortsError::BoardRule(_))
    ));
    brain.delete_mapping(ids.g, ids.c).unwrap();
    edit(&mut brain, ids.l3, None, Some(Vec::new())).unwrap();
    for region in [ids.l3, ids.l2, ids.l1] {
        let of = view(&brain, region);
        assert!(of.designated_outputs.is_empty() && of.signals.is_empty());
    }
    brain.stop();
}

#[test]
fn a_memory_input_across_an_edge_is_refused_and_a_moved_replay_twin_needs_ports() {
    let (mut brain, ids) = start(&[], &[]);
    let before = saved(&brain);
    assert!(matches!(
        brain.create_memory_input(ids.a, ids.memory),
        Err(CreateMemoryInputError::BoardRule(_))
    ));
    assert_eq!(saved(&brain), before);
    assert_eq!(brain.steps_sent(), 0);
    edit(&mut brain, ids.r1, None, Some(vec![ids.a])).unwrap();
    edit(&mut brain, ids.r2, Some(vec![ids.memory]), None).unwrap();
    assert!(brain.create_memory_input(ids.a, ids.memory).unwrap());
    let twin = brain.designer.memory_inputs.values().find_map(|input| input.twin).unwrap();
    // The twin was made in the region of its source without being judged. Next to its memory area, no edge is crossed
    let name = brain.designer.cortical_areas[&twin].0.metadata.name.clone();
    assert_eq!(brain.designer.cortical_areas[&twin].0.parent_region, ids.r1);
    assert!(move_to(&mut brain, twin, ids.r2).unwrap().violations.is_empty());
    // Moving it away is judged: it is marked, but the memory area, which stays, has to be a port
    let before = saved(&brain);
    let Err(EditBrainRegionError::BoardRule(refused)) = move_to(&mut brain, twin, ids.r1) else {
        panic!("not refused")
    };
    assert_eq!(
        refused.to_string(),
        format!("{REFUSAL}Memory -> {name}: source is not an output port of brain region R2")
    );
    assert_eq!(saved(&brain), before);
    edit(&mut brain, ids.r2, None, Some(vec![ids.memory])).unwrap();
    let report = move_to(&mut brain, twin, ids.r1).unwrap();
    assert_eq!(
        report.notices,
        [format!(
            "{name} was designated as an input port of R1 because its mappings cross that region's edge"
        )]
    );
    assert!(report.violations.is_empty(), "{report:?}");
    assert_eq!(view(&brain, ids.r1).designated_inputs, vec![twin]);
    assert_eq!(view(&brain, ids.r1).inputs, vec![twin]);
    assert_eq!(view(&brain, ids.r2).outputs, vec![ids.memory]);
    brain.stop();
}

#[test]
fn a_learned_mapping_across_an_edge_needs_ports() {
    let (mut brain, ids) = start(&[], &[]);
    let set = |brain: &mut TestBrain| {
        block_on_thread(brain.designer.set_learned_mapping(
            ids.memory,
            ids.a,
            associative(3, PlasticityMode::CoFiring),
            SynapticDelay::SHORTEST,
            Vec::new(),
        ))
    };
    let before = saved(&brain);
    assert!(matches!(set(&mut brain), Err(SetLearnedMappingError::BoardRule(_))));
    assert_eq!(saved(&brain), before);
    edit(&mut brain, ids.r2, None, Some(vec![ids.memory])).unwrap();
    edit(&mut brain, ids.r1, Some(vec![ids.a]), None).unwrap();
    set(&mut brain).unwrap();
    set(&mut brain).unwrap();
    brain.stop();
}

#[test]
fn a_move_marks_the_moved_area_and_is_refused_if_another_would_need_a_mark() {
    let (mut brain, ids) = start(&[('a', 'b')], &[]);
    let before = saved(&brain);
    let Err(EditBrainRegionError::BoardRule(refused)) = move_to(&mut brain, ids.b, ids.r2) else {
        panic!("not refused")
    };
    assert_eq!(
        refused.to_string(),
        format!("{REFUSAL}A -> B: source is not an output port of brain region R1")
    );
    assert_eq!(saved(&brain), before);
    edit(&mut brain, ids.r1, None, Some(vec![ids.a])).unwrap();
    let report = move_to(&mut brain, ids.b, ids.r2).unwrap();
    assert_eq!(
        report.notices,
        ["B was designated as an input port of R2 because its mappings cross that region's edge"]
    );
    assert!(report.violations.is_empty());
    assert_eq!(view(&brain, ids.r2).designated_inputs, vec![ids.b]);

    // A stated type moves with its area, which is marked again where it goes
    state(&mut brain, ids.r2, ids.b, Some(STATED)).unwrap();
    let report = move_to(&mut brain, ids.b, ids.l3).unwrap();
    assert_eq!(
        report.notices,
        [
            "B was an input port of R2 and was removed from its ports",
            "B was designated as an input port of L3 because its mappings cross that region's edge",
            "B was designated as an input port of L2 because its mappings cross that region's edge",
            "B was designated as an input port of L1 because its mappings cross that region's edge",
        ]
    );
    assert_eq!(view(&brain, ids.l3).signals, vec![(ids.b, STATED)]);
    // And goes when the area is taken off the lists
    brain.delete_mapping(ids.a, ids.b).unwrap();
    edit(&mut brain, ids.l3, Some(Vec::new()), None).unwrap();
    edit(&mut brain, ids.l3, Some(vec![ids.b]), None).unwrap();
    assert!(view(&brain, ids.l3).signals.is_empty());
    brain.stop();
}

#[test]
fn a_moved_area_that_no_mapping_makes_a_port_again_leaves_no_signal_type() {
    let (mut brain, ids) = start(&[], &[]);
    edit(&mut brain, ids.r1, Some(vec![ids.a]), None).unwrap();
    state(&mut brain, ids.r1, ids.a, Some(STATED)).unwrap();
    let report = move_to(&mut brain, ids.a, ids.r2).unwrap();
    assert_eq!(report.notices, ["A was an input port of R1 and was removed from its ports"]);
    for region in [ids.root, ids.r1, ids.r2] {
        assert!(view(&brain, region).signals.is_empty());
    }
    assert!(brain.designer.inner_brain_regions[&ids.r2].0.get_ports().signals().is_empty());
    brain.stop();
}

#[test]
fn a_new_region_and_a_deleted_one_mark_the_members_that_move() {
    let (mut brain, ids) = start(&[('a', 'b'), ('b', 'a')], &[]);
    let wrap = BrainRegionID::new_now();
    let make = |brain: &mut TestBrain, parent, members: &[RegionMember]| {
        brain.designer.create_brain_region(
            wrap,
            GenomeObjectMetadata::new("Wrap".to_string(), String::new()),
            Default::default(),
            parent,
            members,
            Default::default(),
        )
    };
    // Under R2, B would be connected to from outside of R1 without having moved
    let before = saved(&brain);
    assert!(matches!(
        make(&mut brain, ids.r2, &[RegionMember::Area(ids.a)]),
        Err(EditBrainRegionError::BoardRule(_))
    ));
    assert_eq!(saved(&brain), before);

    let report = make(&mut brain, ids.r1, &[RegionMember::Area(ids.a)]).unwrap();
    assert_eq!(
        report.notices,
        [
            "A was designated as an output port of Wrap because its mappings cross that region's edge",
            "A was designated as an input port of Wrap because its mappings cross that region's edge",
        ]
    );
    let report = brain.designer.delete_brain_region(&wrap).unwrap();
    assert_eq!(
        report.notices,
        [
            "A was an input port of Wrap and was removed from its ports",
            "A was an output port of Wrap and was removed from its ports"
        ]
    );
    assert!(report.violations.is_empty());
    assert!(view(&brain, ids.r1).designated_inputs.is_empty());

    // Deleting the region that exports moves its members up, where they are marked again
    let report = make(&mut brain, ids.r1, &[RegionMember::Area(ids.a), RegionMember::Area(ids.b)]).unwrap();
    assert!(report.notices.is_empty(), "nothing crosses: {:?}", report.notices);
    edit(&mut brain, ids.r2, Some(vec![ids.c]), None).unwrap();
    edit(&mut brain, wrap, None, Some(vec![ids.a])).unwrap();
    edit(&mut brain, ids.r1, None, Some(vec![ids.a])).unwrap();
    map(&mut brain, ids.a, ids.c, 1.0).unwrap();
    state(&mut brain, wrap, ids.a, Some(STATED)).unwrap();
    let report = brain.designer.delete_brain_region(&wrap).unwrap();
    assert_eq!(report.notices, ["A was an output port of Wrap and was removed from its ports"]);
    assert_eq!(view(&brain, ids.r1).designated_outputs, vec![ids.a]);
    assert_eq!(view(&brain, ids.r1).signals, vec![(ids.a, STATED)]);
    assert!(brain.designer.crossing_violations().is_empty());
    brain.stop();
}

#[test]
fn a_clone_that_would_cross_an_edge_is_refused_before_the_copy_is_made() {
    let (mut brain, ids) = start(&[('w', 'a')], &[('1', "a", "")]);
    let before = saved(&brain);
    let Err(CloneCorticalAreaError::BoardRule(refused)) = brain.clone_area(ids.a, true) else {
        panic!("not refused")
    };
    assert_eq!(
        refused.to_string(),
        format!("{REFUSAL}Power -> Clone: destination is not an input port of brain region R1")
    );
    assert_eq!(saved(&brain), before);
    assert_eq!(brain.steps_sent(), 0);
    brain.clone_area(ids.a, false).unwrap();
    brain.stop();
}

#[test]
fn a_port_edit_is_whole_or_nothing_and_states_types_of_member_ports_only() {
    let (mut brain, ids) = start(&[], &[]);
    let before = saved(&brain);
    let error = edit(&mut brain, ids.r1, Some(vec![ids.a]), Some(vec![ids.c])).unwrap_err();
    assert_eq!(
        error.to_string(),
        "Designated area C is neither in brain region R1 nor an output port of one of its direct child regions"
    );
    let error = state(&mut brain, ids.r1, ids.b, Some(STATED)).unwrap_err();
    assert_eq!(
        error.to_string(),
        "Cannot set port_encoding for area B: it is not a designated input or output of brain region R1"
    );
    assert_eq!(saved(&brain), before);
    // A list and a type of what it lists may come together, and whatever source the type names it is stated
    let signal = PortSignal {
        source: PortSignalSource::Wiring,
        ..STATED
    };
    brain
        .designer
        .edit_region_ports(
            &ids.r1,
            RegionPortsEdit {
                inputs: Some(vec![ids.a]),
                outputs: None,
                signals: vec![(ids.a, Some(signal))],
            },
        )
        .unwrap();
    edit(&mut brain, ids.r1, None, Some(vec![ids.b])).unwrap();
    state(&mut brain, ids.r1, ids.b, Some(STATED)).unwrap();
    assert_eq!(view(&brain, ids.r1).signals, vec![(ids.a, STATED), (ids.b, STATED)]);
    state(&mut brain, ids.r1, ids.a, None).unwrap();
    state(&mut brain, ids.r1, ids.memory, None).unwrap();
    assert_eq!(view(&brain, ids.r1).signals, vec![(ids.b, STATED)]);
    brain.stop();
}

#[test]
fn a_refusal_names_eight_violations_and_counts_the_rest() {
    let (genome, _) = board_genome(&[('g', 'c'), ('g', 'a'), ('g', 'b')], &[]);
    let brain = TestBrain::new(genome);
    let violations = brain.designer.crossing_violations();
    assert_eq!(violations.len(), 12);
    let text = BoardRuleError::new(&violations).to_string();
    assert!(text.ends_with("; ... and 4 more"), "{text}");
    assert_eq!(text.matches(" -> ").count(), 8);
    brain.stop();
}

#[test]
fn a_refusal_names_eight_entries_of_usual_length() {
    let brain = TestBrain::new(board_genome(&[('g', 'a')], &[]).0);
    let mut violation = brain.designer.crossing_violations().remove(0);
    violation.message =
        "servo_encoder_position_FL_hip-0 -> Stretch: destination is not an input port of brain region Stretch Reflex Stance".to_string();
    let entry = violation.message.clone();
    let text = BoardRuleError::new(&vec![violation; 10]).0;
    assert!(text.ends_with(&format!("{entry}; ... and 2 more")), "{text}");
    assert_eq!(text.matches(entry.as_str()).count(), 8);
    brain.stop();
}

#[test]
fn a_refusal_of_long_names_lists_fewer_whole_entries_and_counts_the_others() {
    let brain = TestBrain::new(board_genome(&[('g', 'a')], &[]).0);
    let mut violation = brain.designer.crossing_violations().remove(0);
    let name = "n".repeat(300);
    violation.message = format!("{name} -> {name}: source is not an output port of brain region {name}");
    let entry = violation.message.clone();
    let text = BoardRuleError::new(&vec![violation; 10]).0;
    let named = text.matches(entry.as_str()).count();
    assert!((1..8).contains(&named), "{named}");
    assert!(text.ends_with(&format!("{entry}; ... and {} more", 10 - named)), "{text}");
    assert!(
        text.len() <= text.capacity() && text.len() + entry.len() + 2 > text.capacity(),
        "{}",
        text.len()
    );
    brain.stop();
}
