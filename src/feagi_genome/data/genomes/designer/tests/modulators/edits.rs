//! Edits of a running brain with modulators: what goes, what stays, what is refused, and what the gates and effects do meanwhile. Judged by
//! what fires, in bursts that the test runs one by one

use super::*;
use crate::feagi_genome::data::containers::modulator::ModulatorListError;
use crate::feagi_genome::data::genomes::designer::regions::{DeleteBrainRegionAndMembersError, MemberRelocation, RegionMember};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;

type EditError = EditModulatorError<F>;

/// Bursts enough for the gate to open five times
const BURSTS: usize = 60;

impl Rig {
    fn delete(&mut self, areas: &[CorticalIdentifier]) -> Result<Vec<ModulatorID>, DeleteCorticalAreasError<F>> {
        block_on_thread(self.designer.delete_cortical_areas(areas))
    }

    fn delete_modulator(&mut self, id: ModulatorID) -> Result<(), EditError> {
        block_on_thread(self.designer.delete_modulator(&id))
    }

    fn resize(&mut self, area: CorticalIdentifier, dimensions: [u32; 3]) -> Result<(), ResizeCorticalAreaError<F>> {
        block_on_thread(
            self.designer
                .resize_cortical_area(&area, dimensions, None, None, None, ResizeMemories::Forget),
        )
        .map(|_| ())
    }

    fn replace(
        &mut self,
        from: CorticalIdentifier,
        to: CorticalIdentifier,
        rules: &[NewMappingRule],
    ) -> Result<MappingApplied, ReplaceMappingError<F>> {
        block_on_thread(self.designer.replace_mapping(from, to, rules))
    }

    fn list_on_area(&mut self, area: CorticalIdentifier, list: &[ModulatorID]) -> Result<(), EditError> {
        block_on_thread(self.designer.set_area_modulators(&area, list.to_vec()))
    }

    fn watch(&mut self, modulator: ModulatorID, area: CorticalIdentifier) -> Result<(), EditError> {
        let settings = self
            .designer
            .get_modulators()
            .get(&modulator)
            .ok_or(EditError::ModulatorNotFound(modulator))?
            .settings;
        block_on_thread(self.designer.change_modulator(&modulator, settings, Some(area)))
    }

    /// Runs bursts up to this one, and gives the fires of the areas in each of them, as pairs of a burst and an area
    fn run(&mut self, from: usize, to: usize) -> Vec<(usize, CorticalIdentifier)> {
        (from..to)
            .flat_map(|burst| self.burst().into_iter().map(move |area| (burst, area)).collect::<Vec<_>>())
            .collect()
    }
}

/// The bursts in which an area fired
fn of(fires: &[(usize, CorticalIdentifier)], area: CorticalIdentifier) -> Vec<usize> {
    fires.iter().filter(|(_, fired)| *fired == area).map(|(burst, _)| *burst).collect()
}

fn with_modulators(multiplier: f32, modulators: &[ModulatorID]) -> NewMappingRule {
    NewMappingRule {
        modulators: modulators.to_vec(),
        ..rule(multiplier)
    }
}

/// The parts of a scene a test needs after it is loaded
#[derive(Clone, Copy)]
struct Parts {
    power: CorticalIdentifier,
    gear: CorticalIdentifier,
    clock: CorticalIdentifier,
    gated: CorticalIdentifier,
    held: CorticalIdentifier,
    gate_driver: CorticalIdentifier,
    gate: ModulatorID,
    hold: ModulatorID,
}

fn parts(scene: &Scene) -> Parts {
    Parts {
        power: scene.power,
        gear: scene.gear,
        clock: scene.clock,
        gated: scene.gated,
        held: scene.held,
        gate_driver: scene.gate_driver,
        gate: scene.gate,
        hold: scene.hold,
    }
}

fn load() -> (Rig, Parts) {
    let scene = scene();
    let parts = parts(&scene);
    (scene.load(), parts)
}

/// How long the effects last in [`watched_scene`]
const LONG: usize = 6;

/// [`scene`], where Clock starts the gate of Gated itself, and also a reward and a leak that Held and a learning mapping list
fn watched_scene() -> (Rig, Parts, ModulatorID, ModulatorID) {
    let mut scene = scene();
    let builder = &mut scene.builder;
    let clock = Some(scene.clock);
    let gate = builder
        .add_modulator(None, "Direct".to_string(), settings(ModulatorKind::Gate, 100.0, LONG as u16, 0), clock)
        .unwrap();
    let reward = builder
        .add_modulator(None, "Reward".to_string(), settings(ModulatorKind::Reward, 100.0, LONG as u16, 0), clock)
        .unwrap();
    let leak = builder
        .add_modulator(None, "Leak".to_string(), settings(ModulatorKind::Leak, 100.0, LONG as u16, 0), clock)
        .unwrap();
    builder
        .set_mapping_entry_modulators(scene.power, scene.gated, scene.gated_entry, vec![gate])
        .unwrap();
    builder.set_area_modulators(scene.held, vec![leak]).unwrap();
    let learned = learning(builder, scene.gated, scene.held);
    builder
        .set_mapping_entry_modulators(scene.gated, scene.held, learned, vec![reward])
        .unwrap();
    let mut parts = parts(&scene);
    parts.gate = gate;
    (scene.load(), parts, reward, leak)
}

/// A mapping between single neurons that learns
fn learning(builder: &mut GenomeBuilder<F>, from: CorticalIdentifier, to: CorticalIdentifier) -> MappingEntryID {
    let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout([1, 1, 1]), layout([1, 1, 1]), ())
        .unwrap()
        .into_enum();
    let parameters = plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(learns(1, 1, 1, 3, 1.0)).unwrap();
    let generator = VoxelToVoxelSynaptogenesisGenerator::<F, SMV2VPlasticFloat32Definition>::new(mapper, parameters);
    let data = SMV2VPlasticQuantEnum::Float32(generator.into_storage_or_generator_enum()).into();
    builder
        .add_cortical_mapping_entry_voxel_to_voxel(from, to, ConnectivityRuleIdentifier::AllToAll, data, None, SynapticDelay::SHORTEST)
        .unwrap()
}

//region Deleting

#[test]
fn a_modulator_in_use_can_not_be_deleted_and_the_refusal_names_its_users() {
    let (mut rig, it) = load();
    let before = dump(&rig.designer);
    let gated = ModulatorUser::Mapping {
        source: it.power,
        destination: it.gated,
    };
    assert!(matches!(rig.delete_modulator(it.gate), Err(EditError::InUse { users: 1, first }) if first == gated));
    assert!(matches!(rig.delete_modulator(it.hold), Err(EditError::InUse { users: 1, first: ModulatorUser::Area(area) }) if area == it.held));
    assert_eq!(dump(&rig.designer), before);
    // Every entry of a mapping is a user of its own. Areas come first
    rig.list_on_area(it.gated, &[it.hold]).unwrap();
    rig.replace(
        it.gear,
        it.clock,
        &[
            with_modulators(1.0, &[]),
            with_modulators(1.0, &[it.gate]),
            with_modulators(2.0, &[it.gate]),
        ],
    )
    .unwrap();
    let clock = ModulatorUser::Mapping {
        source: it.gear,
        destination: it.clock,
    };
    assert_eq!(rig.designer.users_of_modulator(&it.gate), [clock, clock, gated]);
    assert_eq!(
        rig.designer.users_of_modulator(&it.hold),
        [ModulatorUser::Area(it.gated), ModulatorUser::Area(it.held)]
    );
    assert!(matches!(rig.delete_modulator(it.gate), Err(EditError::InUse { users: 3, first }) if first == clock));
    let unknown = ModulatorID::new_random();
    assert!(matches!(rig.delete_modulator(unknown), Err(EditError::ModulatorNotFound(id)) if id == unknown));
}

#[test]
fn an_unused_modulator_takes_the_driver_it_made_with_it_and_leaves_an_area_that_was_there() {
    let (mut rig, it) = load();
    rig.run(0, 5);
    assert_eq!(
        rig.replace(it.power, it.gated, &[with_modulators(FEED, &[])]).unwrap(),
        MappingApplied::InPlace
    );
    rig.delete_modulator(it.gate).unwrap();
    assert!(!rig.designer.cortical_areas.contains_key(&it.gate_driver));
    assert!(!rig
        .designer
        .mappings_voxel_to_voxel
        .keys()
        .any(|mapping| mapping.destination == it.gate_driver));
    rig.list_on_area(it.held, &[]).unwrap();
    rig.delete_modulator(it.hold).unwrap();
    assert!(rig.designer.modulators.is_empty() && rig.designer.cortical_areas.contains_key(&it.clock));
    let fires = rig.run(5, 40);
    assert_eq!(of(&fires, it.clock), [11, 21, 31]);
    // Nothing holds them back any more. Gated gets its first charge in burst 5
    assert_eq!(of(&fires, it.gated), (6..40).collect::<Vec<_>>());
    assert_eq!(of(&fires, it.held), (5..40).collect::<Vec<_>>());
}

#[test]
fn a_driver_that_a_modulator_made_goes_stays_and_changes_only_with_it() {
    let (mut rig, it) = load();
    let before = dump(&rig.designer);
    for areas in [vec![it.gate_driver], vec![it.held, it.gate_driver]] {
        let error = rig.delete(&areas).unwrap_err();
        assert!(
            matches!(error, DeleteCorticalAreasError::AreaBelongsToModulator { area, modulator } if area == it.gate_driver && modulator == it.gate)
        );
    }
    assert!(matches!(rig.resize(it.gate_driver, [2, 1, 1]), Err(ResizeCorticalAreaError::AreaBelongsToModulator(area)) if area == it.gate_driver));
    let NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(plain)) = rig.designer.get_editable_cortical_properties(&it.gate_driver).unwrap()
    else {
        panic!("legacy")
    };
    let mut timed = [plain.clone(), plain.clone(), plain.clone()];
    timed[0].cortical_properties.consecutive_fire_count_max = 5;
    timed[1].cortical_properties.snooze_period = Period::new(1.0);
    timed[2].cortical_properties.refractory_period = Period::new(1.0);
    let set = |rig: &mut Rig, properties| {
        block_on_thread(rig.designer.set_editable_cortical_properties(
            &it.gate_driver,
            NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties)),
            ResizeMemories::Refuse,
        ))
    };
    for properties in timed {
        assert!(matches!(
            set(&mut rig, properties),
            Err(SetCorticalPropertiesError::TimingBelongsToModulator(_))
        ));
    }
    let request = CSTProcessingModulatorDriver::new_default_spawning_request_for::<F, NMFeagiLegacyQuantStandard32Bit>(());
    let root = *rig.designer.get_root_brain_region_id();
    let made = block_on_thread(rig.designer.create_cortical_area(
        GenomeObjectMetadata::new("Alone".to_string(), String::new()),
        Default::default(),
        root,
        request, None));
    assert!(matches!(made, Err(CreateCorticalAreaError::DriverWithoutModulator(_))));
    assert_eq!(dump(&rig.designer), before);
    // Its other settings can change. This one makes it never fire, so the gate stays closed
    let mut deaf = plain;
    deaf.cortical_properties.firing_threshold = CorticalAreaNeuronPotential::new(1000.0);
    set(&mut rig, deaf).unwrap();
    assert!(of(&rig.run(0, 30), it.gated).is_empty());
}

/// In the middle of an effect, before it and after it: from the next burst on the gate is closed, the reward is 0 and the leak is normal
#[test]
fn a_watched_area_can_always_be_deleted_and_its_modulators_stay_silent() {
    for deleted_before in [5, 13, 19] {
        let (mut rig, it, reward, leak) = watched_scene();
        let undisturbed = watched_scene().0.run(0, deleted_before);
        assert_eq!(rig.run(0, deleted_before), undisturbed);
        assert_eq!(rig.signal(reward) > 0.0, deleted_before == 13);
        let without = rig.delete(&[it.clock]).unwrap();
        let mut names: Vec<String> = rig.designer.modulator_names(&without);
        assert!(names.is_sorted());
        names.sort();
        assert_eq!(names, ["Direct", "Hold", "Leak", "Reward"]);
        assert!(without.iter().all(|id| rig.designer.modulators[id].driver.is_none()));
        // All that list them still do
        assert_eq!(
            rig.designer.users_of_modulator(&it.gate),
            [ModulatorUser::Mapping {
                source: it.power,
                destination: it.gated
            }]
        );
        assert_eq!(rig.designer.users_of_modulator(&leak), [ModulatorUser::Area(it.held)]);
        let mut late = Vec::new();
        for burst in deleted_before..deleted_before + 30 {
            if rig.burst().contains(&it.gated) {
                late.push(burst);
            }
            assert!(
                [it.gate, reward, leak].iter().all(|modulator| rig.signal(*modulator) == 0.0),
                "burst {burst}"
            );
        }
        // What passed the gate in the last burst before still arrives
        assert_eq!(
            late,
            if deleted_before == 13 { vec![13] } else { vec![] },
            "deleted before burst {deleted_before}"
        );

        // Now nothing watches or uses the area, and a new one in its place, or with its ID, starts nothing
        let area = CorticalAreaContainer::new(
            GenomeObjectMetadata::new("Clock".to_string(), String::new()),
            Default::default(),
            rig.designer.cortical_areas[&it.held].0.parent_region,
            one_neuron(1.0),
            None,
            Vec::new(),
        );
        block_on_thread(rig.designer.insert_cortical_area(it.clock, area)).unwrap();
        block_on_thread(rig.designer.resume_connectome()).unwrap();
        rig.replace(it.gear, it.clock, &[rule(1.0)]).unwrap();
        let fires = rig.run(0, 10);
        assert_eq!((of(&fires, it.clock).len(), of(&fires, it.gated).len()), (9, 0));
        // Until a modulator is told to watch it
        rig.watch(it.gate, it.clock).unwrap();
        assert_eq!(of(&rig.run(0, 10), it.gated), (2..10).collect::<Vec<_>>());
        assert_eq!((rig.signal(reward), rig.signal(leak)), (0.0, 0.0));
        assert!(matches!(rig.watch(it.gate, it.held), Err(EditError::HasDriver)));
        assert!(matches!(rig.watch(reward, it.clock), Err(EditError::AreaDrivesAnother(area)) if area == it.clock));
        assert!(matches!(rig.watch(reward, it.gate_driver), Err(EditError::AreaDrivesAnother(area)) if area == it.gate_driver));
        assert!(matches!(rig.watch(reward, area_number(99)), Err(EditError::CorticalAreaNotFound(area)) if area == area_number(99)));
    }
}

#[test]
fn a_modulator_without_a_driver_can_be_deleted_once_nothing_uses_it() {
    let (mut rig, it) = load();
    assert_eq!(rig.delete(&[it.clock]).unwrap(), [it.hold]);
    assert!(matches!(rig.delete_modulator(it.hold), Err(EditError::InUse { .. })));
    // With its last user it has none
    assert_eq!(rig.delete(&[it.held]).unwrap(), []);
    rig.delete_modulator(it.hold).unwrap();
    assert_eq!(rig.designer.modulators.keys().copied().collect::<Vec<_>>(), [it.gate]);
    rig.run(0, 5);
}

#[test]
fn an_area_or_a_mapping_that_lists_a_modulator_goes_with_its_list() {
    let (mut rig, it) = load();
    rig.run(0, 13);
    block_on_thread(rig.designer.delete_mapping(it.power, it.gated)).unwrap();
    assert_eq!(rig.designer.users_of_modulator(&it.gate), []);
    assert_eq!(rig.delete(&[it.held, it.gated]).unwrap(), []);
    assert_eq!(rig.designer.users_of_modulator(&it.hold), []);
    let fires = rig.run(13, 40);
    assert_eq!((of(&fires, it.clock), of(&fires, it.gate_driver)), (vec![21, 31], vec![22, 32]));
    rig.delete_modulator(it.gate).unwrap();
    rig.delete_modulator(it.hold).unwrap();
}

/// A modulator goes with a region that holds the driver it made, but only if nothing outside of it uses the modulator. One that only watched
/// an area of the region stays
#[test]
fn a_region_takes_the_modulators_whose_drivers_it_holds_unless_something_outside_uses_them() {
    let mut scene = scene();
    let root = *scene.builder.get_root_region_id();
    let named = |name: &str| GenomeObjectMetadata::new(name.to_string(), String::new());
    let bells = scene
        .builder
        .add_brain_region(named("Bells"), Default::default(), root, BrainRegionIDBuilder::default())
        .unwrap();
    let it = parts(&scene);
    let mut rig = scene.load();
    let to = |parent| MemberRelocation {
        parent: Some(parent),
        ..Default::default()
    };
    let moved = HashMap::from([(RegionMember::Area(it.gate_driver), to(bells)), (RegionMember::Area(it.clock), to(bells))]);
    rig.designer.relocate_members(&moved).unwrap();
    let before = dump(&rig.designer);
    let error = block_on_thread(rig.designer.delete_brain_region_and_members(&bells)).unwrap_err();
    let refused = |error| matches!(error, DeleteBrainRegionAndMembersError::Areas(DeleteCorticalAreasError::ModulatorUsedElsewhere { area, users: 1 }) if area == it.gate_driver);
    assert!(refused(error));
    assert_eq!(dump(&rig.designer), before);
    // With the target of the gated connection in the region too, everything that uses the gate goes with it
    rig.designer
        .relocate_members(&HashMap::from([(RegionMember::Area(it.gated), to(bells))]))
        .unwrap();
    rig.run(0, 13);
    let without_driver = block_on_thread(rig.designer.delete_brain_region_and_members(&bells)).unwrap();
    assert_eq!(without_driver, [it.hold]);
    assert_eq!(rig.designer.modulators.keys().copied().collect::<Vec<_>>(), [it.hold]);
    assert!([it.gate_driver, it.clock, it.gated]
        .iter()
        .all(|area| !rig.designer.cortical_areas.contains_key(area)));
    // Hold watches nothing any more, and did not hold Held back in the last burst
    assert_eq!(of(&rig.run(13, 30), it.held), (13..30).collect::<Vec<_>>());

    // The region alone goes at any time, as its areas go to the one above
    let mut scene = self::scene();
    let bells = scene
        .builder
        .add_brain_region(named("Bells"), Default::default(), root_of(&scene), BrainRegionIDBuilder::default())
        .unwrap();
    let it = parts(&scene);
    let mut rig = scene.load();
    rig.designer
        .relocate_members(&HashMap::from([(RegionMember::Area(it.gate_driver), to(bells))]))
        .unwrap();
    rig.designer.delete_brain_region(&bells).unwrap();
    assert_eq!(of(&rig.run(0, BURSTS), it.gated), gated_fires(BURSTS));
}

fn root_of(scene: &Scene) -> BrainRegionID {
    *scene.builder.get_root_region_id()
}

//endregion

//region Copies, and other rules

/// A copy is held and gated as the area is that it is a copy of. Before, during and after an effect, and nothing watches the copy
#[test]
fn a_copy_of_an_area_has_the_same_modulators_and_so_have_its_connections() {
    for before in [5, 14, 25] {
        let (mut rig, it) = load();
        // Power feeds the copied areas from the root, and a copy is no port: for this test power is in their region, so no edge is crossed
        let region = rig.designer.cortical_areas[&it.gated].0.parent_region;
        rig.designer
            .cortical_areas
            .get_mut(&it.power)
            .expect("Power is in the genome")
            .0
            .parent_region = region;
        rig.run(0, before);
        let mut copy = |area, with_mappings| {
            let name = GenomeObjectMetadata::new("Copy".to_string(), String::new());
            block_on_thread(rig.designer.clone_cortical_area(area, name, Default::default(), with_mappings, None)).unwrap()
        };
        let (gated, held, clock) = (copy(it.gated, true), copy(it.held, true), copy(it.clock, false));
        assert_eq!(rig.designer.cortical_areas[&held].0.modulators, [it.hold]);
        assert_eq!(rig.designer.modulators_watching(&[clock]), []);
        assert_eq!(rig.designer.users_of_modulator(&it.gate).len(), 2);
        // Power has two synapses more now, so its targets get less. Gear has to fire in every burst still, for the gate to open when it did
        rig.replace(it.power, it.gear, &[rule(FEED * 2.0)]).unwrap();
        let fires = rig.run(before, BURSTS);
        for burst in of(&fires, gated) {
            assert!(
                gated_fires(BURSTS).contains(&burst) || burst == before,
                "the copy fires in burst {burst}, when the gate is closed"
            );
        }
        assert!(of(&fires, gated).len() >= 6, "the copy gets through too");
    }
}

/// A connectivity rule that gets another definition makes its connections again, with the modulators they have
#[test]
fn a_connection_keeps_its_modulators_when_its_connectivity_rule_changes() {
    let old = load().0.designer.connectivity_rules[&ConnectivityRuleIdentifier::AllToAll].0.clone();
    for before in 21..32 {
        let (mut rig, it) = load();
        rig.run(0, before);
        let all_to_all = ConnectivityRuleIdentifier::AllToAll;
        block_on_thread(rig.designer.redefine_connectivity_rule(all_to_all, all_to_all, old.clone())).unwrap();
        let expected: Vec<usize> = gated_fires(BURSTS).into_iter().filter(|burst| *burst >= before).collect();
        assert_eq!(of(&rig.run(before, BURSTS), it.gated), expected, "changed before burst {before}");
        assert_eq!(
            rig.designer.users_of_modulator(&it.gate),
            [ModulatorUser::Mapping {
                source: it.power,
                destination: it.gated
            }]
        );
    }
}

//endregion

//region Edits around an effect

/// The fires of an undisturbed brain, and those of one that is edited before a burst
fn around(edited_before: usize, edit: impl Fn(&mut Rig, Parts)) -> (Vec<(usize, CorticalIdentifier)>, Vec<(usize, CorticalIdentifier)>, Parts) {
    let (mut reference, mut rig) = (load().0, load());
    let expected = reference.run(0, BURSTS);
    let mut fires = rig.0.run(0, edited_before);
    edit(&mut rig.0, rig.1);
    fires.extend(rig.0.run(edited_before, BURSTS));
    (expected, fires, rig.1)
}

/// Before every burst of a period: closed, opening, open and closing
#[test]
fn an_edit_that_does_not_concern_a_gate_leaves_its_effect_as_it_is() {
    for before in 21..32 {
        let (expected, fires, it) = around(before, |rig, it| rig.resize(it.held, [2, 1, 1]).unwrap());
        assert_eq!(of(&fires, it.gated), of(&expected, it.gated), "Held resized before burst {before}");
        let (expected, fires, it) = around(before, |rig, it| {
            rig.delete(&[it.held]).unwrap();
        });
        assert_eq!(of(&fires, it.gated), of(&expected, it.gated), "Held deleted before burst {before}");
        let (expected, fires, _) = around(before, |rig, it| {
            rig.list_on_area(it.gated, &[it.hold])
                .and_then(|()| rig.list_on_area(it.gated, &[]))
                .unwrap()
        });
        assert_eq!(fires, expected, "lists changed and changed back before burst {before}");
    }
}

/// The gate of a connection that is made again, or whose target is, is as open or closed as before
#[test]
fn a_gate_keeps_its_state_while_its_connection_is_made_again() {
    for before in 21..32 {
        let (expected, fires, it) = around(before, |rig, it| {
            assert_eq!(
                rig.replace(it.power, it.gated, &[with_modulators(FEED + 0.5, &[it.gate])]).unwrap(),
                MappingApplied::Rebuilt
            );
        });
        assert_eq!(fires, expected, "connection made again before burst {before}");
        let (expected, fires, it2) = around(before, |rig, it| rig.resize(it.gated, [2, 1, 1]).unwrap());
        // Its neurons are new, so what reached the old ones in the burst before is gone
        let expected: Vec<usize> = of(&expected, it.gated).into_iter().filter(|burst| *burst != before).collect();
        assert_eq!(of(&fires, it2.gated), expected, "Gated resized before burst {before}");
    }
}

/// The neurons are new, so a running effect ends. The gate closes, and opens again once the area fires again
#[test]
fn resizing_a_watched_area_ends_a_running_effect_and_keeps_it_watched() {
    let (mut rig, it, reward, leak) = watched_scene();
    rig.run(0, 13);
    assert!(rig.signal(it.gate) > 0.0);
    rig.resize(it.clock, [2, 1, 1]).unwrap();
    assert!([it.gate, reward, leak]
        .iter()
        .all(|modulator| rig.designer.modulators[modulator].driver == Some(it.clock)));
    rig.burst();
    assert!([it.gate, reward, leak].iter().all(|modulator| rig.signal(*modulator) == 0.0));
    let fires = rig.run(14, 40);
    let clock = of(&fires, it.clock);
    // The charge begins at 0, with the first input a burst after the edit
    assert_eq!(clock[0], 13 + PERIOD);
    assert_eq!(of(&fires, it.gated)[0], clock[0] + 2);
}

#[test]
fn a_gate_that_is_put_on_a_running_connection_closes_it_and_taking_it_off_opens_it() {
    let (mut rig, it) = load();
    rig.run(0, 5);
    // Without a modulator Held keeps firing. The connection to it gets the gate, which is closed
    rig.list_on_area(it.held, &[]).unwrap();
    let bundle = |rig: &Rig| {
        let (_, context) = &rig.designer.mappings_voxel_to_voxel[&CorticalMappingVoxelToVoxelIdentifier {
            source: it.power,
            destination: it.held,
        }];
        context.axon_bundle_indexes.clone()
    };
    let before = bundle(&rig);
    assert_eq!(
        rig.replace(it.power, it.held, &[with_modulators(FEED, &[it.gate])]).unwrap(),
        MappingApplied::InPlace
    );
    assert_eq!(bundle(&rig), before);
    let fires = rig.run(5, 30);
    let through_the_gate: Vec<usize> = gated_fires(30).into_iter().filter(|burst| *burst > 5).collect();
    assert_eq!(of(&fires, it.gated), through_the_gate);
    // What reached Held in the burst before
    assert_eq!(of(&fires, it.held), [vec![5], through_the_gate].concat());
    // The same rules again change nothing
    assert_eq!(
        rig.replace(it.power, it.held, &[with_modulators(FEED, &[it.gate])]).unwrap(),
        MappingApplied::InPlace
    );
    rig.replace(it.power, it.held, &[with_modulators(FEED, &[])]).unwrap();
    assert_eq!(of(&rig.run(30, 40), it.held), (31..40).collect::<Vec<_>>());
}

/// Of rules that differ in nothing else, each keeps its own, so that asking for what is there changes nothing whatever the order
#[test]
fn equal_rules_are_told_apart_by_their_modulators() {
    let (mut rig, it) = load();
    let gain = settings(ModulatorKind::TransmissionGain, 50.0, 1, 0);
    let gain_id = ModulatorID::new_random();
    rig.designer.modulators.insert(
        gain_id,
        ModulatorContainer {
            name: "Gain".to_string(),
            settings: gain,
            driver: None,
        },
    );
    let [open, gated, stronger] = [
        with_modulators(2.0, &[]),
        with_modulators(2.0, &[it.gate]),
        with_modulators(2.0, &[gain_id]),
    ];
    rig.replace(it.gear, it.clock, &[open.clone(), gated.clone(), stronger.clone()]).unwrap();
    let before = dump(&rig.designer);
    for rules in [[stronger.clone(), open.clone(), gated.clone()], [gated.clone(), stronger, open.clone()]] {
        assert_eq!(rig.replace(it.gear, it.clock, &rules).unwrap(), MappingApplied::InPlace);
        assert_eq!(dump(&rig.designer), before);
    }
    // One of them changes, the others stay where they are
    rig.replace(it.gear, it.clock, &[open.clone(), gated, open]).unwrap();
    assert_eq!(rig.designer.users_of_modulator(&gain_id), []);
    assert_eq!(rig.designer.users_of_modulator(&it.gate).len(), 2);
}

//endregion

//region Memory areas

/// A memory area that learned mappings leave, and a source of it with its twin. The twin is watched by the gate of the learned mapping, and
/// lists a leak. The memory area lists a freeze
fn memory_rig() -> (Rig, Ids, [ModulatorID; 4]) {
    let (mut builder, ids) = builder_without_mappings(false, &[]);
    let add = |builder: &mut GenomeBuilder<F>, name: &str, kind, driver| {
        builder
            .add_modulator(None, name.to_string(), settings(kind, 100.0, 5, 0), driver)
            .unwrap()
    };
    let gate = add(&mut builder, "Gate", ModulatorKind::Gate, Some(ids.twin));
    let leak = add(&mut builder, "Leak", ModulatorKind::Leak, Some(ids.e));
    let freeze = add(&mut builder, "Freeze", ModulatorKind::MemoryFreeze, Some(ids.e));
    let reward = add(&mut builder, "Reward", ModulatorKind::Reward, Some(ids.b));
    builder
        .add_learned_mapping(ids.memory, ids.c, associative(3, PlasticityMode::CoFiring), SynapticDelay::SHORTEST, None)
        .unwrap();
    builder.set_learned_mapping_modulators(ids.memory, ids.c, vec![gate]).unwrap();
    builder.set_area_modulators(ids.twin, vec![leak]).unwrap();
    builder.set_area_modulators(ids.memory, vec![freeze]).unwrap();
    (Rig::new(builder.export_as_storage_genome_lite()), ids, [gate, leak, freeze, reward])
}

/// The twin goes with the memory input. That it is watched and lists a modulator doesn't keep it
#[test]
fn a_memory_input_goes_with_a_twin_that_is_watched_and_has_a_list() {
    let (mut rig, ids, [gate, leak, freeze, _]) = memory_rig();
    rig.run(0, 3);
    let watching = rig.designer.modulators_with_a_driver();
    // Refused in the middle, everything stays
    let before = dump(&rig.designer);
    rig.refuse(&[Refused::MemoryInputRemoval]);
    assert!(block_on_thread(rig.designer.delete_mapping(ids.s, ids.memory)).is_err());
    assert_eq!(dump(&rig.designer), before);
    rig.burst();
    block_on_thread(rig.designer.delete_mapping(ids.s, ids.memory)).unwrap();
    assert!(!rig.designer.cortical_areas.contains_key(&ids.twin));
    assert_eq!(rig.designer.without_driver_among(&watching), [gate]);
    assert_eq!(rig.designer.users_of_modulator(&leak), []);
    assert_eq!(rig.designer.users_of_modulator(&freeze), [ModulatorUser::Area(ids.memory)]);
    assert_eq!(
        rig.designer.users_of_modulator(&gate),
        [ModulatorUser::LearnedMapping {
            source: ids.memory,
            destination: ids.c
        }]
    );
    rig.run(0, 3);
}

/// A twin gets the size of its source in the same step, and both can be watched or have a list
#[test]
fn a_source_is_resized_with_a_twin_that_is_watched_and_has_a_list() {
    let (mut rig, ids, [gate, leak, _, _]) = memory_rig();
    rig.run(0, 3);
    let before = dump(&rig.designer);
    rig.refuse(&[Refused::AreaResize]);
    assert!(rig.resize(ids.s, [3, 1, 2]).is_err());
    assert_eq!(dump(&rig.designer), before);
    rig.resize(ids.s, [3, 1, 2]).unwrap();
    assert_eq!(rig.designer.modulators[&gate].driver, Some(ids.twin));
    assert_eq!(rig.designer.users_of_modulator(&leak), [ModulatorUser::Area(ids.twin)]);
    rig.run(0, 3);
}

/// Made, changed and removed with its list. A learned mapping never ends at an area that starts a reward for something that learns
#[test]
fn a_learned_mapping_takes_changes_and_loses_its_modulators_while_the_brain_runs() {
    let (mut rig, ids, [gate, leak, _, reward]) = memory_rig();
    let set = |rig: &mut Rig, to, window, list: &[ModulatorID]| {
        let settings = associative(window, PlasticityMode::CoFiring);
        block_on_thread(
            rig.designer
                .set_learned_mapping(ids.memory, to, settings, SynapticDelay::SHORTEST, list.to_vec()),
        )
    };
    let listed = |rig: &Rig, to| rig.designer.learned_mapping(ids.memory, to).unwrap().modulators.clone();
    assert_eq!(set(&mut rig, ids.c, 3, &[gate, reward]).unwrap(), MappingApplied::InPlace);
    assert_eq!(listed(&rig, ids.c), [gate, reward]);
    rig.run(0, 3);
    assert_eq!(set(&mut rig, ids.c, 5, &[reward]).unwrap(), MappingApplied::InPlace);
    assert_eq!(listed(&rig, ids.c), [reward]);
    let before = dump(&rig.designer);
    assert!(matches!(set(&mut rig, ids.b, 3, &[]), Err(SetLearnedMappingError::LearningIntoRewardDriver(area)) if area == ids.b));
    assert!(matches!(set(&mut rig, ids.c, 3, &[leak]), Err(SetLearnedMappingError::Modulators(ModulatorListError::WrongTarget(id))) if id == leak));
    assert_eq!(dump(&rig.designer), before);
    assert_eq!(set(&mut rig, ids.e, 3, &[gate]).unwrap(), MappingApplied::Rebuilt);
    assert_eq!(
        rig.designer.users_of_modulator(&gate),
        [ModulatorUser::LearnedMapping {
            source: ids.memory,
            destination: ids.e
        }]
    );
    rig.run(0, 3);
    rig.refuse(&[Refused::LearnedMappingRemoval]);
    let before = dump(&rig.designer);
    assert!(block_on_thread(rig.designer.delete_mapping(ids.memory, ids.e)).is_err());
    assert_eq!(dump(&rig.designer), before);
    block_on_thread(rig.designer.delete_mapping(ids.memory, ids.e)).unwrap();
    assert_eq!(rig.designer.users_of_modulator(&gate), []);
    rig.run(0, 3);
}

//endregion

//region Refusals

#[test]
fn every_list_that_can_not_work_is_refused_and_changes_nothing() {
    let (mut rig, it) = load();
    let before = dump(&rig.designer);
    let unknown = ModulatorID::new_random();
    let cases = [
        (vec![unknown], ModulatorListError::Unknown(unknown)),
        (vec![it.gate, it.gate], ModulatorListError::ListedTwice(it.gate)),
        (vec![it.hold], ModulatorListError::WrongTarget(it.hold)),
    ];
    for (list, expected) in cases {
        let error = rig.replace(it.gear, it.clock, &[rule(1.0), with_modulators(1.0, &list)]).unwrap_err();
        assert!(matches!(error, ReplaceMappingError::Modulators(error) if error == expected));
    }
    let cases = [
        (it.gated, vec![unknown], ModulatorListError::Unknown(unknown)),
        (it.gated, vec![it.hold, it.hold], ModulatorListError::ListedTwice(it.hold)),
        (it.gated, vec![it.gate], ModulatorListError::WrongTarget(it.gate)),
        // Power has no neurons that a modulator acts on
        (it.power, vec![it.hold], ModulatorListError::WrongTarget(it.hold)),
    ];
    for (area, list, expected) in cases {
        assert!(matches!(rig.list_on_area(area, &list), Err(EditError::List(error)) if error == expected));
    }
    assert!(matches!(rig.list_on_area(area_number(99), &[]), Err(EditError::CorticalAreaNotFound(_))));
    assert_eq!(dump(&rig.designer), before);
    rig.burst();
}

/// A brain could learn to reward itself, so nothing that learns ends at an area that starts a reward for something that learns. Whatever comes
/// last is refused: the learning, the list, or the area to watch
#[test]
fn nothing_learns_into_an_area_that_starts_a_reward_for_learning() {
    let (mut rig, it, reward, _) = watched_scene();
    let before = dump(&rig.designer);
    let learning_rule = |modulators: &[ModulatorID]| NewMappingRule {
        modulators: modulators.to_vec(),
        ..learning_rule(learns(1, 1, 1, 3, 1.0))
    };
    let refused = |result: Result<MappingApplied, ReplaceMappingError<F>>, area| matches!(result, Err(ReplaceMappingError::LearningIntoRewardDriver(into)) if into == area);
    assert!(refused(rig.replace(it.gear, it.clock, &[learning_rule(&[])]), it.clock));
    assert_eq!(dump(&rig.designer), before);
    // Fine as long as nothing that learns has the reward. Also not one that is switched off, as it keeps its weights
    let switched = NewMappingRule {
        modulators: vec![reward],
        ..NewMappingRule::fixed(ConnectivityRuleIdentifier::AllToAll, 1.0, SynapticDelay::SHORTEST)
    };
    rig.replace(it.gated, it.held, &[learning_rule(&[])]).unwrap();
    rig.replace(it.gear, it.clock, &[learning_rule(&[])]).unwrap();
    let before = dump(&rig.designer);
    assert!(refused(rig.replace(it.gated, it.held, &[learning_rule(&[reward])]), it.clock));
    assert!(refused(rig.replace(it.gated, it.held, &[switched]), it.clock));
    assert_eq!(dump(&rig.designer), before);
    // The reward watches nothing once Clock is gone, so it can be listed. Then it can't watch an area that something learns into
    rig.delete(&[it.clock]).unwrap();
    rig.replace(it.gated, it.held, &[learning_rule(&[reward])]).unwrap();
    let before = dump(&rig.designer);
    assert!(matches!(rig.watch(reward, it.held), Err(EditError::LearningIntoRewardDriver(area)) if area == it.held));
    assert_eq!(dump(&rig.designer), before);
    rig.watch(reward, it.gated).unwrap();
}

/// The connectome refuses a step in the middle, when the lists are already off. The brain goes on as if nothing was asked: closed gates are
/// closed and open ones open
#[test]
fn an_edit_that_is_refused_in_the_middle_leaves_the_brain_as_it_was() {
    type Edit = fn(&mut Rig, Parts) -> bool;
    let cases: [(Refused, Edit); 7] = [
        (Refused::MappingRemoval, |rig, it| rig.delete(&[it.gated]).is_err()),
        (Refused::MappingRemoval, |rig, it| rig.delete(&[it.held]).is_err()),
        (Refused::AreaResize, |rig, it| rig.resize(it.gated, [2, 1, 1]).is_err()),
        (Refused::MappingAdd, |rig, it| {
            rig.replace(it.power, it.gated, &[with_modulators(FEED + 1.0, &[])]).is_err()
        }),
        (Refused::MappingRemoval, |rig, it| {
            block_on_thread(rig.designer.delete_mapping(it.power, it.gated)).is_err()
        }),
        (Refused::Modulators, |rig, it| {
            rig.replace(it.power, it.gated, &[with_modulators(FEED, &[])]).is_err()
        }),
        (Refused::Modulators, |rig, it| rig.list_on_area(it.held, &[]).is_err()),
    ];
    for before in [15, 23, 25, 29] {
        for (number, (refused, edit)) in cases.iter().enumerate() {
            let (expected, fires, _) = around(before, |rig, it| {
                let genome = dump(&rig.designer);
                rig.refuse(&[*refused]);
                assert!(edit(rig, it), "case {number} was not refused");
                assert_eq!(dump(&rig.designer), genome, "case {number}");
            });
            assert_eq!(fires, expected, "case {number} before burst {before}");
        }
    }
}

/// The same for settings of learning, and for a modulator with the driver it made
#[test]
fn a_refused_step_after_the_modulators_were_sent_takes_them_back() {
    let (mut rig, it, reward, _) = watched_scene();
    let before = dump(&rig.designer);
    rig.refuse(&[Refused::Plasticity]);
    let faster = learning_rule(learns(5, 1, 1, 3, 1.0));
    assert!(rig.replace(it.gated, it.held, &[faster.clone()]).is_err());
    assert_eq!(dump(&rig.designer), before);
    assert_eq!(rig.replace(it.gated, it.held, &[faster]).unwrap(), MappingApplied::InPlace);
    assert_eq!(rig.designer.users_of_modulator(&reward), []);

    let (mut rig, it) = load();
    rig.replace(it.power, it.gated, &[with_modulators(FEED, &[])]).unwrap();
    let before = dump(&rig.designer);
    // The first step that takes the driver off
    rig.refuse(&[Refused::MappingRemoval]);
    assert!(matches!(rig.delete_modulator(it.gate), Err(EditError::Connectome(_))));
    assert_eq!(dump(&rig.designer), before);
    rig.burst();
    rig.delete_modulator(it.gate).unwrap();
}

/// If the lists can't be put back either, a gate would stand open. So the brain stays paused, and nothing can be edited any more
#[test]
fn a_brain_whose_lists_can_not_be_put_back_stays_paused() {
    let edits: [(Refused, fn(&mut Rig, Parts)); 3] = [
        (Refused::AreaRemoval, |rig, it| assert!(rig.delete(&[it.gated]).is_err())),
        (Refused::AreaResize, |rig, it| assert!(rig.resize(it.gated, [2, 1, 1]).is_err())),
        (Refused::MappingRemoval, |rig, it| {
            assert!(block_on_thread(rig.designer.delete_mapping(it.power, it.gated)).is_err())
        }),
    ];
    for (refused, edit) in edits {
        let (mut rig, it) = load();
        rig.refuse(&[refused, Refused::Modulators]);
        edit(&mut rig, it);
        assert!(rig.designer.is_engine_damaged() && matches!(rig.designer.state, DesignerGenomeState::Paused));
        assert!(matches!(rig.delete(&[it.held]), Err(DeleteCorticalAreasError::EngineDamaged)));
        assert!(matches!(
            rig.list_on_area(it.held, &[]),
            Err(EditError::Connectome(GenomeConnectomeEditError::EngineDamaged))
        ));
    }
}

//endregion

//region Making and changing modulators

impl Rig {
    fn create(&mut self, name: &str, settings: ModulatorSettings, driver: Option<CorticalIdentifier>) -> Result<ModulatorID, EditError> {
        block_on_thread(self.designer.create_modulator(name.to_string(), settings, driver, None))
    }

    fn change(&mut self, modulator: ModulatorID, settings: ModulatorSettings) -> Result<(), EditError> {
        block_on_thread(self.designer.change_modulator(&modulator, settings, None))
    }

    /// Runs bursts up to this one, and gives what the modulator says after each
    fn signals_of(&mut self, modulator: ModulatorID, from: usize, to: usize) -> Vec<f32> {
        (from..to)
            .map(|_| {
                self.burst();
                self.signal(modulator)
            })
            .collect()
    }
}

/// It gets an area of its own in the root region, which has to be connected. Then it does what one from a file does
#[test]
fn a_modulator_made_in_a_running_brain_opens_a_connection_like_one_from_a_file() {
    let (mut rig, it) = load();
    let gate = settings(ModulatorKind::Gate, 100.0, OPEN as u16, 1);
    // Refused at any step, nothing is left of it
    let mut before = dump(&rig.designer);
    let counter = rig.designer.get_visualization_change_counter();
    rig.refuse(&[Refused::Modulators]);
    assert!(matches!(rig.create("New", gate, None), Err(EditError::Connectome(_))));
    // Only the counter shows that an area came and went
    before = before.replace(&format!("{counter:?}"), &format!("{:?}", rig.designer.get_visualization_change_counter()));
    assert_eq!(dump(&rig.designer), before);

    let new = rig.create("New", gate, None).unwrap();
    let driver = rig.designer.get_modulators()[&new].get_own_driver().unwrap();
    let (area, _) = &rig.designer.cortical_areas[&driver];
    assert_eq!(
        (area.metadata.name.as_str(), rig.designer.is_root_region_id(&area.parent_region)),
        ("New", Some(true))
    );
    rig.replace(it.clock, driver, &[rule(1.0)]).unwrap();
    rig.replace(it.power, it.gated, &[with_modulators(FEED, &[new])]).unwrap();
    let fires = rig.run(0, BURSTS);
    assert_eq!(of(&fires, it.gated), gated_fires(BURSTS));

    // Its area goes with it, once nothing uses it
    assert!(matches!(rig.delete_modulator(new), Err(EditError::InUse { users: 1, .. })));
    rig.replace(it.power, it.gated, &[rule(FEED)]).unwrap();
    rig.delete_modulator(new).unwrap();
    assert!(!rig.designer.cortical_areas.contains_key(&driver));
    rig.run(0, 3);
}

#[test]
fn a_modulator_is_made_on_an_area_that_no_other_one_watches() {
    let (mut rig, it) = load();
    let gain = settings(ModulatorKind::TransmissionGain, 50.0, 1, 0);
    let before = dump(&rig.designer);
    assert!(matches!(rig.create("Gate", gain, None), Err(EditError::NameTaken)));
    // Clock starts Hold already, and nothing else may use what a modulator made
    for taken in [it.clock, it.gate_driver] {
        assert!(matches!(rig.create("New", gain, Some(taken)), Err(EditError::AreaDrivesAnother(area)) if area == taken));
    }
    let nowhere = area_number(99);
    assert!(matches!(rig.create("New", gain, Some(nowhere)), Err(EditError::CorticalAreaNotFound(area)) if area == nowhere));
    assert_eq!(dump(&rig.designer), before);

    let new = rig.create("New", gain, Some(it.gear)).unwrap();
    assert_eq!(rig.designer.get_modulators()[&new].get_own_driver(), None);
    // Gear fires in every burst from burst 1 on
    assert_eq!(rig.signals_of(new, 0, 4), [0.0, 0.5, 0.5, 0.5]);
    rig.delete_modulator(new).unwrap();
    assert!(rig.designer.cortical_areas.contains_key(&it.gear));
}

/// Its driver fires in bursts 12 and 22, and the effect is there from the same burst on
#[test]
fn a_change_of_strength_acts_at_once_and_a_change_of_time_ends_the_effect() {
    let gate = |percent, duration| settings(ModulatorKind::Gate, percent, duration, 1);
    let (mut rig, it) = load();
    assert_eq!(rig.signals_of(it.gate, 0, 14)[11..], [0.0, 1.0, 1.0]);
    rig.change(it.gate, gate(50.0, OPEN as u16)).unwrap();
    assert_eq!(rig.signals_of(it.gate, 14, 23), [0.5, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.5]);
    rig.change(it.gate, gate(50.0, 2)).unwrap();
    assert_eq!(
        rig.signals_of(it.gate, 23, 35),
        [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.0]
    );
}

#[test]
fn a_refused_change_leaves_the_effect_running() {
    let (mut rig, it) = load();
    rig.run(0, 14);
    let before = dump(&rig.designer);
    rig.refuse(&[Refused::Modulators]);
    assert!(rig.change(it.gate, settings(ModulatorKind::Gate, 50.0, 2, 0)).is_err());
    assert_eq!(dump(&rig.designer), before);
    assert_eq!(rig.signals_of(it.gate, 14, 23), [1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]);

    // Another kind may not act on what lists it
    let gain = settings(ModulatorKind::TransmissionGain, 50.0, 1, 0);
    assert!(matches!(rig.change(it.gate, gain), Err(EditError::KindInUse { users: 1, .. })));
    assert_eq!(dump(&rig.designer), before);
    rig.replace(it.power, it.gated, &[rule(FEED)]).unwrap();
    rig.change(it.gate, gain).unwrap();
    assert_eq!(rig.designer.get_modulators()[&it.gate].settings, gain);
}

//endregion
