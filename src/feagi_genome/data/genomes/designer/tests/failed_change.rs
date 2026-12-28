//! A step the engine refuses, at every step of every edit, leaves the brain as it was and bursting. An unknown failure still damages it

use super::add_block::gate;
use super::*;
use crate::feagi_genome::basis::cortical_area::CorticalTypedSpawningRequest;
use crate::feagi_genome::basis::cortical_unit::{CorticalUnitSpawnRequest, MotorUnit, SensorUnit, Unit};
use crate::feagi_genome::basis::modulator::ModulatorID;
use crate::feagi_genome::data::containers::{GenomeObjectCoordinate2D, GenomeObjectCoordinate3D};
use crate::feagi_genome::data::genomes::addition::AdditionRequest;
use crate::feagi_connectome::connectome_basis::modulation::{ModulatorKind, ModulatorSettings, ModulatorStrength, ModulatorTiming};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_16::NMExclusivePowerQuantFloat16;

/// The test genome with learned mappings and a gate on B
struct Brain {
    test: TestBrain,
    ids: Ids,
    gate: ModulatorID,
    /// Acts on connections, and nothing lists it after loading
    gain: ModulatorID,
    /// A modulator with a driver of its own that nothing lists, made after loading
    unused: Option<ModulatorID>,
}

fn brain() -> Brain {
    let (mut builder, ids) = builder_without_mappings(false, &[]);
    builder.add_learned_mapping(ids.memory, ids.c, associative(5, PlasticityMode::CoFiring), SynapticDelay::SHORTEST, None).unwrap();
    let gate = gate(&mut builder, 40, ids.b);
    let root = *builder.get_root_region_id();
    let driver = CSTProcessingModulatorDriver::new_default_spawning_request_for::<F, NMFeagiLegacyQuantStandard32Bit>(()).export_internal_neurogenesis();
    let timing = ModulatorTiming { duration_bursts: 2, pause_bursts: 1 };
    let gain = ModulatorSettings::new(ModulatorKind::TransmissionGain, 2.0, ModulatorStrength::Fixed, timing).unwrap();
    let gain = builder
        .add_modulator_with_own_driver(None, "Gain".to_string(), gain, id::<CSTProcessingModulatorDriver>(41), GenomeObjectMetadata::new("Gain driver".to_string(), String::new()), Default::default(), root, driver)
        .unwrap();
    Brain { test: TestBrain::new(builder.export_as_storage_genome_lite()), ids, gate, gain, unused: None }
}

fn with_a_modulated_learned_mapping() -> Brain {
    let mut brain = brain();
    let (gain, area) = (brain.gain, brain.ids.c);
    assert!(set_learned(&mut brain, area, 5, vec![gain]));
    brain
}

/// B has its own modulator, a connection with one and a learned mapping with one
fn with_every_list_on_b() -> Brain {
    let mut brain = brain();
    let (gain, from, area) = (brain.gain, brain.ids.d, brain.ids.b);
    let mut modulated = rule(1.0);
    modulated.modulators = vec![gain];
    brain.test.replace(from, area, &[modulated]).unwrap();
    assert!(set_learned(&mut brain, area, 3, vec![gain]));
    brain
}

fn copy_area(brain: &mut Brain, area: CorticalIdentifier) -> bool {
    let metadata = GenomeObjectMetadata::new("Copy".to_string(), String::new());
    block_on_thread(brain.test.designer.clone_cortical_area(area, metadata, Default::default(), true, None)).is_ok()
}

fn with_an_unused_modulator() -> Brain {
    let mut brain = brain();
    let made = block_on_thread(brain.test.designer.create_modulator("Unused".to_string(), settings(20.0), None, None));
    brain.unused = Some(made.unwrap());
    brain
}

fn settings(amount: f32) -> ModulatorSettings {
    let timing = ModulatorTiming { duration_bursts: 2, pause_bursts: 1 };
    ModulatorSettings::new(ModulatorKind::FiringThreshold, amount, ModulatorStrength::Fixed, timing).unwrap()
}

fn root_place(brain: &Brain) -> NewUnitPlace {
    NewUnitPlace {
        parent_region: *brain.test.designer.get_root_brain_region_id(),
        anchor: GenomeObjectCoordinate3D::new_from_array([0, 0, 0]),
        position_2d: GenomeObjectCoordinate2D::new_from_array([0, 0]),
    }
}

fn create_area(brain: &mut Brain, request: CorticalTypedSpawningRequest<F>) -> bool {
    let region = brain.ids.region;
    block_on_thread(brain.test.designer.create_cortical_area(GenomeObjectMetadata::new("New".to_string(), String::new()), Default::default(), region, request, None)).is_ok()
}

type Edit = fn(&mut Brain) -> bool;
/// An edit's name, the brain it needs and the edit itself
type Case = (&'static str, fn() -> Brain, Edit);

/// Every edit whose steps the engine can refuse with nothing left to take back but what the edit added
fn edits() -> Vec<Case> {
    let edits: Vec<Case> = vec![
        ("add area", brain, |brain| create_area(brain, CSTProcessingInterconnect::new_default_spawning_request_for::<F, NMFeagiLegacyQuantStandard32Bit>(()))),
        ("add memory area", brain, |brain| create_area(brain, CSTProcessingMemory::new_default_spawning_request_for::<F, NMFeagiLegacyMemoryQuantStandard32Bit>(()))),
        ("add unit", brain, |brain| {
            let (place, request) = (root_place(brain), CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::Gaze)));
            block_on_thread(brain.test.designer.create_cortical_unit(request, place, None, ResizeMemories::Refuse, None)).is_ok()
        }),
        ("add missing units", brain, |brain| {
            let units = [
                CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Infrared)).with_group(1),
                CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::RotaryMotor)).with_group(1),
            ];
            block_on_thread(brain.test.designer.create_missing_unit_areas(&units, &[], |_| true)).is_ok()
        }),
        ("add block", brain, |brain| {
            let block = brain.test.designer.to_storage().into_region(&brain.ids.region).unwrap();
            let request = AdditionRequest {
                title: "Block".to_string(),
                origin: GenomeObjectCoordinate3D::new_from_array([10, 20, 30]),
                parent_region: *brain.test.designer.get_root_brain_region_id(),
                new_region: BrainRegionID::new_now(),
                from_this_brain: true,
            };
            block_on_thread(brain.test.designer.add_block(block, &request)).is_ok()
        }),
        ("set area modulators", brain, |brain| {
            let (area, gate) = (brain.ids.a, brain.gate);
            block_on_thread(brain.test.designer.set_area_modulators(&area, vec![gate])).is_ok()
        }),
        ("change modulator", brain, |brain| {
            let gate = brain.gate;
            block_on_thread(brain.test.designer.change_modulator(&gate, settings(30.0), None)).is_ok()
        }),
        ("create modulator with its driver", brain, |brain| {
            block_on_thread(brain.test.designer.create_modulator("Own".to_string(), settings(20.0), None, None)).is_ok()
        }),
        ("create modulator on an area", brain, |brain| {
            let area = brain.ids.d;
            block_on_thread(brain.test.designer.create_modulator("Watching".to_string(), settings(20.0), Some(area), None)).is_ok()
        }),
        ("new learned mapping with modulators", brain, |brain| {
            let gain = brain.gain;
            set_learned(brain, brain.ids.d, 3, vec![gain])
        }),
        ("change a learned mapping's modulators", brain, |brain| {
            let gain = brain.gain;
            set_learned(brain, brain.ids.c, 5, vec![gain])
        }),
        ("change a learned mapping's settings and modulators", brain, |brain| {
            let gain = brain.gain;
            set_learned(brain, brain.ids.c, 7, vec![gain])
        }),
        ("copy an area with modulators", brain, |brain| {
            let area = brain.ids.b;
            copy_area(brain, area)
        }),
        ("copy an area with a modulated learned mapping", with_a_modulated_learned_mapping, |brain| {
            let area = brain.ids.c;
            copy_area(brain, area)
        }),
        ("new connection with a modulator", brain, |brain| {
            let (gain, from, area) = (brain.gain, brain.ids.d, brain.ids.b);
            let mut modulated = rule(1.0);
            modulated.modulators = vec![gain];
            brain.test.replace(from, area, &[modulated]).is_ok()
        }),
        ("copy an area with every kind of list", with_every_list_on_b, |brain| {
            let area = brain.ids.b;
            copy_area(brain, area)
        }),
        ("remove a learned mapping", with_a_modulated_learned_mapping, |brain| {
            let (memory, area) = (brain.ids.memory, brain.ids.c);
            block_on_thread(brain.test.designer.remove_learned_mapping(memory, area)).is_ok()
        }),
        ("add memory input", brain, |brain| {
            let (area, memory) = (brain.ids.d, brain.ids.memory);
            brain.test.create_memory_input(area, memory).is_ok()
        }),
        ("delete modulator", with_an_unused_modulator, |brain| {
            let unused = brain.unused.unwrap();
            block_on_thread(brain.test.designer.delete_modulator(&unused)).is_ok()
        }),
    ];
    edits
}

fn set_learned(brain: &mut Brain, destination: CorticalIdentifier, window: u16, modulators: Vec<ModulatorID>) -> bool {
    let (memory, properties) = (brain.ids.memory, associative(window, PlasticityMode::CoFiring));
    block_on_thread(brain.test.designer.set_learned_mapping(memory, destination, properties, SynapticDelay::SHORTEST, modulators)).is_ok()
}

/// How many steps the edit sends when the engine takes them all
fn steps_of(setup: fn() -> Brain, edit: Edit) -> u8 {
    let mut brain = setup();
    brain.test.steps_sent();
    assert!(edit(&mut brain));
    let steps = brain.test.steps_sent();
    brain.test.stop();
    u8::try_from(steps).unwrap()
}

/// Bytes are compared on a paused brain, as a bursting one changes what it has learned between two reads. A second, running brain shows that bursts resume
#[test]
fn a_refused_step_of_any_edit_leaves_the_brain_as_it_was_and_bursting() {
    let mut covered = Vec::new();
    for (name, setup, edit) in edits() {
        let steps = steps_of(setup, edit);
        assert!(steps > 0, "{name}");
        for step in 0..steps {
            let mut brain = setup();
            brain.test.pause();
            let before = brain.test.file(GenomeFileKind::Connectome);
            brain.test.fates.send(Fate::RefuseStepAfter(step)).unwrap();
            assert!(!edit(&mut brain), "{name}: step {step} was not refused");
            assert!(!brain.test.designer.is_engine_damaged(), "{name}: step {step} damaged the engine");
            assert!(brain.test.file(GenomeFileKind::Connectome) == before, "{name}: step {step} changed the brain");
            brain.test.stop();

            let mut brain = setup();
            brain.test.fates.send(Fate::RefuseStepAfter(step)).unwrap();
            assert!(!edit(&mut brain), "{name}: step {step} was not refused while bursting");
            assert!(!brain.test.designer.is_engine_damaged(), "{name}: step {step} damaged the running engine");
            assert!(brain.test.is_bursting(), "{name}: step {step} left the engine paused");
            brain.test.check_counts();
            // The edit is taken when the engine has room again
            assert!(edit(&mut brain), "{name}: step {step} cannot be tried again");
            brain.test.check_counts();
            brain.test.stop();
        }
        covered.push((name, steps));
    }
    println!("edit kinds and their steps: {covered:?}");
}

#[test]
fn an_unknown_failure_at_any_step_of_any_edit_damages_the_engine() {
    for (name, setup, edit) in edits() {
        for step in 0..steps_of(setup, edit) {
            let mut brain = setup();
            brain.test.fates.send(Fate::FailStepAfter(step)).unwrap();
            assert!(!edit(&mut brain), "{name}: step {step} did not fail");
            assert!(brain.test.designer.is_engine_damaged(), "{name}: step {step} did not damage the engine");
            brain.test.stop();
        }
    }
}

/// The engine that has no room for modulators refuses the restore as it refused what came before it. Nothing is missing then
#[test]
fn a_restore_refused_after_a_refused_leave_out_is_no_damage() {
    let mut brain = with_an_unused_modulator();
    brain.test.pause();
    let before = brain.test.file(GenomeFileKind::Connectome);
    brain.test.fates.send(Fate::RefuseEveryModulators).unwrap();
    let unused = brain.unused.unwrap();
    block_on_thread(brain.test.designer.delete_modulator(&unused)).unwrap_err();
    assert!(!brain.test.designer.is_engine_damaged());
    assert!(brain.test.file(GenomeFileKind::Connectome) == before);
    brain.test.stop();
}

/// The area that was made stays, in the genome and in the engine alike, so the brain stays usable
#[test]
fn a_refused_take_back_of_new_areas_is_no_damage() {
    for (name, setup, edit) in edits().into_iter().filter(|(name, ..)| ["add unit", "add missing units"].contains(name)) {
        let mut brain = setup();
        let areas = brain.test.designer.cortical_areas.len();
        brain.test.fates.send(Fate::RefuseSecondAreaAndRemoval).unwrap();
        assert!(!edit(&mut brain), "{name}");
        assert!(!brain.test.designer.is_engine_damaged(), "{name}");
        assert_eq!(brain.test.designer.cortical_areas.len(), areas + 1, "{name}");
        assert!(brain.test.is_bursting(), "{name}");
        brain.test.check_counts();
        brain.test.stop();
    }
}

#[test]
fn an_area_the_genome_can_tell_is_wrong_never_reaches_the_engine() {
    let mut brain = brain();
    brain.test.pause();
    let before = brain.test.file(GenomeFileKind::Connectome);
    brain.test.steps_sent();
    let power = CSTFoundationPower::new_default_spawning_request_for::<F, NMExclusivePowerQuantFloat32>(()).export_internal_neurogenesis();
    let insert = |brain: &mut Brain, id: CorticalIdentifier, parent: BrainRegionID, neurogenesis: CorticalTypedStorageOrGenerator<F>| {
        let area = CorticalAreaContainer::new(GenomeObjectMetadata::new("Bad".to_string(), String::new()), Default::default(), parent, neurogenesis, None, Vec::new());
        block_on_thread(brain.test.designer.insert_cortical_area(id, area)).unwrap_err()
    };
    let (taken, free, region) = (brain.ids.a, id::<CSTProcessingInterconnect>(90), brain.ids.region);
    assert!(matches!(insert(&mut brain, taken, region, interconnect([1, 1, 1])), GenomeConnectomeEditError::AreaExists(_)));
    assert!(matches!(insert(&mut brain, free, BrainRegionID::new_now(), power), GenomeConnectomeEditError::AreaRegionMissing(_)));
    let unsupported = CSTFoundationPower::new_default_spawning_request_for::<F, NMExclusivePowerQuantFloat16>(()).export_internal_neurogenesis();
    assert!(matches!(insert(&mut brain, free, region, unsupported), GenomeConnectomeEditError::AreaNotRunnable(_)));
    // Stored neurons with one value fewer than their layout has places
    let short = keeps_learned_forms_full(keeps_learned_forms_genome(false).0, true, (1, 0));
    let stored = short.cortical_areas.into_values().map(|area| area.neurogenesis).find(|stored| !stored.stored_neurons_match_layout()).unwrap();
    assert!(matches!(insert(&mut brain, free, region, stored), GenomeConnectomeEditError::AreaLayoutMismatch(_)));
    assert_eq!(brain.test.steps_sent(), 0);
    assert!(!brain.test.designer.is_engine_damaged());
    assert!(brain.test.file(GenomeFileKind::Connectome) == before);
    brain.test.stop();
}

