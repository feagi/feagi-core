//! Axon bundle removal tests: a brain after removal must behave and hold the same as one made without the bundle.

use super::area_removal_tests::{
    compare_runs, id, refusals, some_fire_everywhere, Brain, Bundle, Kind, RemoveError, Refusals, FREE_SOURCE, GAIN_FROM, GAIN_TO,
};
use super::plastic_synapses_tests::Fiq;
use crate::burst_basis::burst_engine::BurstEngine;
use crate::burst_basis::connectome_editing::{AxonBundleRemovalRefusal, ConnectomeEditCheckAxonBundleRemoval, ConnectomeEditEnum, ConnectomeEditError, ConnectomeEditResultantEnum};
use crate::burst_basis::connectome_reshaping::{ConnectomeReshapeError, ConnectomeReshapeStepAxonBundleRemove, ConnectomeReshapeStepResultantEnum};
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::EngineAxonBundleIndex;
use crate::basis::parallelism::block_on_thread;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

//region Removing from a brain made from a list

impl Brain {
    /// What the engine says it would do, without pausing
    pub(super) fn check_bundle(&mut self, bundle: Bundle) -> Option<AxonBundleRemovalRefusal> {
        let edit: ConnectomeEditEnum<Fiq> = ConnectomeEditCheckAxonBundleRemoval { bundle }.into();
        assert!(!edit.pauses_bursting());
        match block_on_thread(self.engine.run_connectome_edit(edit)) {
            Ok(ConnectomeEditResultantEnum::CheckAxonBundleRemoval(answer)) => answer.0,
            _ => panic!("the engine answered with something else"),
        }
    }

    pub(super) fn try_remove_bundle(&mut self, bundle: Bundle) -> Result<(), RemoveError> {
        self.try_remove_bundles(&[bundle])
    }

    pub(super) fn try_remove_bundles(&mut self, bundles: &[Bundle]) -> Result<(), RemoveError> {
        let edit: ConnectomeEditEnum<Fiq> = ConnectomeReshapeStepAxonBundleRemove { bundles: bundles.to_vec() }.into();
        match block_on_thread(self.engine.run_connectome_edit(edit)) {
            Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::AxonBundleRemove(_))) => {
                self.links.retain(|link| !bundles.contains(&link.bundle));
                Ok(())
            }
            Err(ConnectomeEditError::ConnectomeReshapingError(error)) => Err(error),
            _ => panic!("the engine answered with something else"),
        }
    }

    /// The bundle of the `number`th link made, which has to be there
    pub(super) fn remove_bundle_of_link(&mut self, number: usize) {
        let bundle = self.links[number].bundle;
        assert_eq!(self.check_bundle(bundle), None);
        self.try_remove_bundle(bundle).unwrap_or_else(|error| panic!("bundle of link {number} was not removed: {error}"));
        assert_eq!(self.check_bundle(bundle), Some(AxonBundleRemovalRefusal::Missing), "gone");
    }
}

#[derive(Clone, Copy)]
enum How {
    Plain,
    Learn,
    Delayed(u8),
}

#[derive(Clone, Copy)]
struct Spec {
    from: usize,
    to: usize,
    how: How,
}

const fn spec(from: usize, to: usize, how: How) -> Spec {
    Spec { from, to, how }
}

/// The silent area: what it fires carries 0, so the bundles that leave it change nothing in the others
const SILENT: usize = 5;

/// Four areas and a silent one, and the connections of the list but the ones named by `skip`
fn build(specs: &[Spec], skip: &[usize], chance: bool) -> Brain {
    let mut brain = if chance { Brain::new() } else { Brain::without_chance() };
    brain.add(1, 3, Kind::Input, 1.0);
    brain.add(2, 4, Kind::Relay, 1.0);
    brain.add(3, 3, Kind::Relay, 1.0);
    brain.add(4, 2, Kind::Relay, 1.0);
    brain.add(SILENT, 2, Kind::Input, 0.0);
    for (number, spec) in specs.iter().enumerate() {
        if skip.contains(&number) {
            continue;
        }
        match spec.how {
            How::Plain => brain.link(spec.from, spec.to),
            How::Learn => brain.learn(spec.from, spec.to),
            How::Delayed(bursts) => brain.link_delayed(spec.from, spec.to, SynapticDelay::new(bursts).unwrap()),
        }
    }
    // Made last, so the numbers of the others are those of the list. They keep the areas that the list feeds busy whatever goes
    brain.link(1, 2);
    brain.link(1, 3);
    brain
}

/// Removes the connections `gone` of a brain made from `specs` as one list, after `before` bursts, and compares it with a brain that
/// never had them, right after and in the bursts that follow, and with one that lost them one by one. Connections that go after bursts have to leave a silent area, or they were not silent
fn goes(specs: &[Spec], gone: &[usize], before: usize, chance: bool) {
    let mut edited = build(specs, &[], chance);
    let mut single = build(specs, &[], chance);
    let mut reference = build(specs, gone, chance);
    if before > 0 {
        assert!(gone.iter().all(|number| specs[*number].from == SILENT), "only silent connections can go after bursts");
        let first = edited.run(before);
        let first_reference = reference.run(before);
        compare_runs(&first, &first_reference, "before the removal");
        single.run(before);
    }
    edited.check_integrity();
    let synapses_before = edited.engine.rayon_data.phase_5_synapse_dynamics.synapses.len();
    // The links are in the order of the specs
    let bundles: Vec<Bundle> = gone.iter().map(|number| edited.links[*number].bundle).collect();
    for bundle in &bundles {
        single.remove_bundle_of_link(single.links.iter().position(|link| link.bundle == *bundle).unwrap());
    }
    edited.try_remove_bundles(&bundles).unwrap();
    edited.check_integrity();
    edited.check_visualization();
    assert_eq!(edited.state(), single.state(), "as one by one");
    assert_eq!(edited.lengths(), single.lengths());
    assert_eq!(edited.engine.connectome_allocator.next_free_axon_bundle(), single.engine.connectome_allocator.next_free_axon_bundle());
    assert!(edited.engine.rayon_data.phase_5_synapse_dynamics.synapses.len() < synapses_before, "synapses were cut");
    assert_eq!(edited.state().without_spike_trains(), reference.state().without_spike_trains(), "right after the removal");
    assert_eq!(edited.lengths(), reference.lengths(), "the arrays are as long as those of a brain that never had it");

    let after = edited.run(200);
    let after_reference = reference.run(200);
    compare_runs(&after, &after_reference, "after the removal");
    assert_eq!(edited.state().without_spike_trains(), reference.state().without_spike_trains(), "after 200 bursts");
    edited.check_integrity();
    edited.check_visualization();
    // The brain does something, or the comparison says nothing
    some_fire_everywhere(&after_reference, &[2]);
}

//endregion

//region A: each bundle of four, a self-connection among them

const FOUR: [Spec; 4] = [spec(1, 2, How::Plain), spec(2, 3, How::Learn), spec(1, 3, How::Delayed(3)), spec(3, 3, How::Plain)];

#[test]
fn the_first_of_four_bundles_goes() {
    goes(&FOUR, &[0], 0, true);
}

#[test]
fn a_plastic_bundle_goes() {
    goes(&FOUR, &[1], 0, true);
}

#[test]
fn a_delayed_bundle_goes() {
    goes(&FOUR, &[2], 0, true);
}

#[test]
fn a_bundle_from_an_area_to_itself_goes() {
    goes(&FOUR, &[3], 0, true);
}

#[test]
fn each_of_four_bundles_goes_without_chance_too() {
    for number in 0..4 {
        goes(&FOUR, &[number], 0, false);
    }
}

//endregion

//region B: two on one pair, silent ones after bursts

#[test]
fn two_bundles_on_one_pair_and_one_of_them_goes() {
    let specs = [spec(1, 2, How::Plain), spec(1, 2, How::Learn), spec(2, 3, How::Plain), spec(1, 2, How::Plain)];
    for number in 0..3 {
        if number != 2 {
            goes(&specs, &[number], 0, true);
        }
    }
    // The one in the middle of three on the same pair
    goes(&specs, &[1], 0, false);
    goes(&specs, &[3], 0, false);
}

#[test]
fn silent_bundles_of_every_kind_go_after_bursts_and_learning_of_the_others_goes_on() {
    let specs = [
        spec(1, 2, How::Plain),
        spec(2, 3, How::Learn),
        spec(SILENT, 2, How::Plain),
        spec(SILENT, 3, How::Learn),
        spec(SILENT, 3, How::Delayed(4)),
        spec(SILENT, SILENT, How::Learn),
        spec(SILENT, 4, How::Plain),
        spec(3, 4, How::Learn),
    ];
    goes(&specs, &[3], 100, true);
    goes(&specs, &[2, 4, 5, 6], 100, true);
    goes(&specs, &[2, 3, 4, 5, 6], 100, false);
}

//endregion

//region C: rings and the last input of an area

#[test]
fn a_delayed_bundle_into_an_area_with_rings_goes_and_the_others_are_unaffected() {
    let specs = [spec(1, 3, How::Delayed(2)), spec(2, 3, How::Delayed(5)), spec(1, 2, How::Plain), spec(2, 3, How::Plain), spec(3, 4, How::Plain)];
    // The longest, a shorter one, and the plain one beside them
    goes(&specs, &[1], 0, true);
    goes(&specs, &[0], 0, true);
    goes(&specs, &[3], 0, true);
    // Both delayed ones: the rings are longer than anything left needs, which changes no fire
    goes(&specs, &[0, 1], 0, true);
}

#[test]
fn the_last_input_of_an_area_goes_and_the_area_takes_a_new_one() {
    let specs = [spec(1, 2, How::Plain), spec(2, 3, How::Plain), spec(3, 4, How::Learn)];
    goes(&specs, &[2], 0, true);
    goes(&specs, &[1, 2], 0, true);

    // The area is left without any, then takes one again, as a brain that was made with it
    let mut edited = build(&specs, &[], true);
    edited.remove_bundle_of_link(2);
    let area = edited.area(4);
    let table = edited.engine.rayon_data.table_cortical.cortical_lookups.get(area).unwrap();
    let start = table.engine_neuron_start.quant_to_usize();
    assert!(edited.engine.rayon_data.phase_6_consolidator_dynamics.neuron_inputs.store()[start..start + 2].iter().all(|slots| slots.count.quant_to_usize() == 0));
    edited.link(3, 4);
    edited.check_integrity();
    let mut fresh = build(&specs[..2], &[], true);
    fresh.link(3, 4);
    let edited_fires = edited.run(150);
    let fresh_fires = fresh.run(150);
    compare_runs(&edited_fires, &fresh_fires, "an input made again");
    assert_eq!(edited.state().without_spike_trains(), fresh.state().without_spike_trains());
}

//endregion

//region D: refusals

#[test]
fn a_bundle_that_does_not_exist_has_a_list_or_is_named_twice_refuses_the_whole_list() {
    let Refusals { mut brain } = refusals();
    brain.run(40);
    let listed = brain.bundle_of(GAIN_FROM, GAIN_TO);
    let missing: Bundle = EngineAxonBundleIndex::quant_from_usize_unchecked(999);
    // Would go if it was named once, and with no bad one beside it
    let free = brain.bundle_of(id::INPUT, FREE_SOURCE);
    let cases = [
        (vec![free, listed], Some(AxonBundleRemovalRefusal::HasMappingList)),
        (vec![free, missing], Some(AxonBundleRemovalRefusal::Missing)),
        (vec![free, free], None),
    ];
    for (bundles, refusal) in cases {
        let before = brain.state();
        let lengths = brain.lengths();
        let synapses = format!("{:?}", brain.engine.rayon_data.phase_5_synapse_dynamics.synapses.store());
        let allocator = (brain.engine.connectome_allocator.axon_bundles.len(), brain.engine.connectome_allocator.cortical_areas.len());
        if let Some(refusal) = refusal {
            assert_eq!(brain.check_bundle(bundles[1]), Some(refusal));
        }
        let error = brain.try_remove_bundles(&bundles).expect_err("the engine refuses");
        assert!(!error.is_corrupted(), "{error}");
        let matches = match refusal {
            Some(AxonBundleRemovalRefusal::HasMappingList) => matches!(error, ConnectomeReshapeError::RemoveAxonBundleHasMappingList(_)),
            Some(AxonBundleRemovalRefusal::Missing) => matches!(error, ConnectomeReshapeError::RemoveAxonBundleMissing(_)),
            None => matches!(error, ConnectomeReshapeError::RemoveAxonBundleNamedTwice(_)),
        };
        assert!(matches, "{error}");
        assert_eq!(brain.state(), before, "nothing changed by the refusal");
        assert_eq!(brain.lengths(), lengths);
        assert_eq!(synapses, format!("{:?}", brain.engine.rayon_data.phase_5_synapse_dynamics.synapses.store()), "the synapses are as they were");
        assert_eq!(allocator, (brain.engine.connectome_allocator.axon_bundles.len(), brain.engine.connectome_allocator.cortical_areas.len()));
        brain.check_integrity();
    }
    // An empty list changes nothing. The free one goes, and the one with the list stays refused
    let before = brain.state();
    brain.try_remove_bundles(&[]).unwrap();
    assert_eq!(brain.state(), before);
    assert_eq!(brain.check_bundle(free), None);
    brain.try_remove_bundle(free).unwrap();
    brain.check_integrity();
    brain.run(10);
    assert_eq!(brain.check_bundle(listed), Some(AxonBundleRemovalRefusal::HasMappingList));
}

//endregion

//region Times, not under test

/// Prints how long removing one axon bundle takes in a brain of about a million neurons and ten million synapses, the bundle going
/// into the oldest area, so that everything behind it moves. Built as the timing of removing an area. Not a number from a quiet machine
#[test]
#[ignore]
fn time_of_removing_one_bundle_into_a_large_destination() {
    let mut brain = Brain::without_chance();
    brain.add(500, 10_000, Kind::Relay, 1.0);
    brain.add(0, 1_000, Kind::Input, 1.0);
    for area in 1..=96 {
        brain.add(area, 10_000, Kind::Relay, 1.0);
    }
    // The first connection made, which is the one that goes: into the oldest area
    for neighbour in 1001..=1020 {
        brain.add(neighbour, 10, Kind::Relay, 1.0);
        if neighbour % 2 == 0 {
            brain.link(500, neighbour);
        } else {
            brain.link(neighbour, 500);
        }
    }
    for chain in 2000..=2008 {
        brain.add(chain, 1_000, Kind::Relay, 1.0);
        if chain > 2000 {
            brain.link(chain - 1, chain);
        }
    }
    let neurons: usize = brain.areas.iter().map(|placed| placed.neurons).sum();
    let synapses = brain.engine.rayon_data.phase_5_synapse_dynamics.synapses.len();
    println!("{neurons} neurons, {synapses} synapses, {} connections", brain.links.len());
    let started = std::time::Instant::now();
    brain.remove_bundle_of_link(0);
    println!("remove one bundle into the large destination: {:?}", started.elapsed());
}

//endregion
