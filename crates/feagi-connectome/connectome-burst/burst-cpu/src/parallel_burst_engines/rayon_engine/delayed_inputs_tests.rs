//! Delays on a whole engine. What must have arrived at a neuron is worked out from nothing but the meaning of a
//! delay, for every burst. All strengths are powers of two, so that a sum tells which inputs are in it

use super::plastic_synapses_tests::{add_area, add_mapping, add_plastic_mapping_by, all_to_all, fire, new_engine, run_burst, Area, Engine, Fiq};
use burst_basis::burst_engine::BurstEngine;
use burst_basis::connectome_reshaping::{ConnectomeReshapeStepCorticalAreaRemove, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd};
use connectome_basis::synapse_models::plasticity::{OneSidedFiring, PlasticityRuleSettings, PlasticityWindow};
use connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::{
    SMV2VMultiplierDataAxonBundleProperties, SMV2VMultiplierQuantEnum, V2VMultiplier,
};
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{PlasticityMode, SMV2VPlasticDataAxonBundleProperties};
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::{
    VoxelToVoxelSynaptogenesisGenerator, VoxelToVoxelSynaptogenesisGeneratorParameters,
};
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

fn delay(bursts: usize) -> SynapticDelay {
    SynapticDelay::new(bursts as u8).unwrap()
}

/// From all neurons to all
fn connect(engine: &mut Engine, source: (Area, usize), destination: (Area, usize), strength: f32, bursts: usize) {
    let generator = VoxelToVoxelSynaptogenesisGenerator::<Fiq, SMV2VMultiplierFloat32Definition>::new(
        all_to_all(source.1, destination.1),
        VoxelToVoxelSynaptogenesisGeneratorParameters {
            axon_bundle_properties: SMV2VMultiplierDataAxonBundleProperties {
                multiplier: V2VMultiplier::new(strength),
            },
            axon_bundle_internal: (),
            axon_bundle_scratch: (),
            axon_bundle_variance: (),
        },
    );
    let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
        source_index: source.0,
        destination_index: destination.0,
        synaptogenesis: SMV2VMultiplierQuantEnum::Float32(generator.into_storage_or_generator_enum()).into(),
        delay: delay(bursts),
    };
    add_mapping(engine, add);
}

/// The charge of every neuron of an area
fn charges(engine: &Engine, (area, neurons): (Area, usize)) -> Vec<f32> {
    let table = engine.rayon_data.table_cortical.cortical_lookups.get(area).unwrap();
    let start = table.model_neuron_quant_start.quant_to_usize();
    let potentials = engine.rayon_data.neuron_potentials.feagi_legacy_32_bit.store();
    potentials[start..start + neurons].iter().map(|potential| potential.deref()).collect()
}

/// If each neuron of an area got input, as the next burst sees it
fn got_input(engine: &Engine, (area, neurons): (Area, usize)) -> Vec<bool> {
    let table = engine.rayon_data.table_cortical.cortical_lookups.get(area).unwrap();
    let start = table.engine_neuron_start.quant_to_usize();
    let flags = engine.rayon_data.phase_2_neuron_dynamics.neuron_flags.store();
    flags[start..start + neurons]
        .iter()
        .map(|flags| flags.scratch_is_getting_incoming_fire())
        .collect()
}

struct Mapping {
    /// Which of the destination areas
    destination: usize,
    strength: f32,
    delay: usize,
    /// The burst before which it is added
    added_before: usize,
}

const DESTINATIONS: [usize; 3] = [3, 1, 4];
const SOURCES: usize = 2;

/// So irregular that no two delays look alike
fn fires(source: usize, burst: usize) -> bool {
    [[1, 2, 5, 11, 12, 26, 40], [1, 3, 5, 8, 21, 27, 39]][source].contains(&(burst % 47))
}

/// Compares every charge after every burst with the sum of what must have arrived
fn check(mappings: &[Mapping], bursts: usize) {
    for threads in [1, 8] {
        rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap().install(|| {
            let mut engine = new_engine();
            let source = (add_area(&mut engine, SOURCES, 1.0), SOURCES);
            let destinations = DESTINATIONS.map(|neurons| (add_area(&mut engine, neurons, 1.0), neurons));
            for burst in 0..bursts {
                for mapping in mappings.iter().filter(|mapping| mapping.added_before == burst) {
                    connect(&mut engine, source, destinations[mapping.destination], mapping.strength, mapping.delay);
                }
                for neuron in (0..SOURCES).filter(|neuron| fires(*neuron, burst)) {
                    fire(&mut engine, &source.0, neuron);
                }
                run_burst(&mut engine);

                for (number, destination) in destinations.into_iter().enumerate() {
                    // By the end of a burst, neurons hold what arrives in the next one
                    let arrived = |mapping: &Mapping, next: usize| {
                        let sent = (mapping.added_before..=burst).filter(|sent| {
                            if next == 0 {
                                sent + mapping.delay <= burst + 1
                            } else {
                                sent + mapping.delay == burst + 1
                            }
                        });
                        sent.map(|sent| (0..SOURCES).filter(|neuron| fires(*neuron, sent)).count()).sum::<usize>()
                    };
                    let entering = || {
                        mappings
                            .iter()
                            .filter(|mapping| mapping.destination == number && mapping.added_before <= burst)
                    };
                    let charge: f32 = entering().map(|mapping| mapping.strength * arrived(mapping, 0) as f32).sum();
                    assert_eq!(
                        charges(&engine, destination),
                        vec![charge; destination.1],
                        "area {number} after burst {burst}, {threads} threads"
                    );
                    let has_input = entering().any(|mapping| arrived(mapping, 1) > 0);
                    assert_eq!(
                        got_input(&engine, destination),
                        vec![has_input; destination.1],
                        "area {number} after burst {burst}, {threads} threads"
                    );
                }
            }
        });
    }
}

fn mapping(destination: usize, strength: f32, delay: usize, added_before: usize) -> Mapping {
    Mapping {
        destination,
        strength,
        delay,
        added_before,
    }
}

/// Areas side by side with rings of different lengths, and one without
#[test]
fn inputs_arrive_after_their_delay() {
    let mappings = [
        mapping(0, 1.0, 1, 0),
        mapping(0, 64.0, 4, 0),
        mapping(0, 4096.0, 3, 0),
        mapping(1, 1.0, 1, 0),
        mapping(2, 1.0, 255, 0),
        mapping(2, 1024.0, 2, 0),
    ];
    check(&mappings, 600);
}

/// The rings get longer, stay as long, and an area gets its first delay, while signals are on their way
#[test]
fn what_is_on_its_way_survives_changes_of_the_area() {
    let mappings = [
        mapping(0, 1.0, 7, 0),
        mapping(1, 1.0, 1, 0),
        mapping(2, 1.0, 3, 0),
        mapping(0, 64.0, 2, 13),
        mapping(1, 64.0, 5, 13),
        mapping(2, 64.0, 3, 14),
        mapping(0, 4096.0, 40, 28),
        mapping(2, 4096.0, 1, 28),
        mapping(0, 262144.0, 41, 41),
    ];
    check(&mappings, 150);
}

/// One input raises and one lowers a neuron by the same. Both arrive three bursts after they were sent
#[test]
fn inputs_that_cancel_each_other_out_still_arrive_as_input() {
    let mut engine = new_engine();
    let source = (add_area(&mut engine, 1, 1.0), 1);
    let destination = (add_area(&mut engine, 2, 1.0), 2);
    connect(&mut engine, source, destination, 1.0, 3);
    connect(&mut engine, source, destination, -1.0, 3);
    fire(&mut engine, &source.0, 0);
    let seen: Vec<bool> = (0..6)
        .map(|_| {
            run_burst(&mut engine);
            assert_eq!(charges(&engine, destination), [0.0, 0.0]);
            let got_input = got_input(&engine, destination);
            assert_eq!(got_input[0], got_input[1]);
            got_input[0]
        })
        .collect();
    assert_eq!(seen, [false, false, true, false, false, false]);
}

/// The weight goes down by 1 in every burst the source fires alone, long before anything arrives
#[test]
fn what_is_sent_is_fixed_when_the_source_fires() {
    let mut engine = new_engine();
    let source = add_area(&mut engine, 1, 1.0);
    let destination = (add_area(&mut engine, 1, 1.0), 1);
    let properties = SMV2VPlasticDataAxonBundleProperties {
        start_weight: 0.0,
        is_inhibitory: false,
        mode: PlasticityMode::CoFiring,
        rule: PlasticityRuleSettings {
            window: PlasticityWindow::SHORTEST,
            constant: 1,
            ltp_multiplier: 1,
            ltd_multiplier: 1,
            learning_rate: 1.0,
            trace_decay_bursts: 0,
            max_weight: None,
            one_sided_firing: OneSidedFiring::Weakens,
            is_associative: false,
        },
    };
    add_plastic_mapping_by(&mut engine, source, destination, all_to_all(1, 1), properties, delay(4), |_| 8.0);
    let charge: Vec<f32> = (0..8)
        .map(|burst| {
            if burst < 3 {
                fire(&mut engine, &source, 0);
            }
            run_burst(&mut engine);
            charges(&engine, destination)[0]
        })
        .collect();
    assert_eq!(charge, [0.0, 0.0, 0.0, 8.0, 15.0, 21.0, 21.0, 21.0]);
}

#[test]
fn what_is_on_its_way_to_an_area_can_be_dropped() {
    let mut engine = new_engine();
    let source = (add_area(&mut engine, 1, 1.0), 1);
    let destinations = [1.0, 1.0].map(|psp| (add_area(&mut engine, 2, psp), 2));
    for destination in destinations {
        connect(&mut engine, source, destination, 1.0, 5);
    }
    fire(&mut engine, &source.0, 0);
    run_burst(&mut engine);
    let area = engine
        .rayon_data
        .table_cortical
        .cortical_lookups
        .get(destinations[0].0)
        .unwrap()
        .delayed_inputs
        .unwrap();
    engine.rayon_data.delayed_inputs.forget_area(area);
    for burst in 1..10 {
        run_burst(&mut engine);
        assert_eq!(charges(&engine, destinations[0]), [0.0, 0.0]);
        assert_eq!(got_input(&engine, destinations[0]), [false, false]);
        assert_eq!(got_input(&engine, destinations[1]), [burst == 4, burst == 4]);
    }
    assert_eq!(charges(&engine, destinations[1]), [1.0, 1.0]);
}

/// The removed area has the first ring, gets delayed inputs, and sends the only delayed inputs of another area. What it sent before still
/// arrives, nothing else of the others changes, and the next area in its place starts with nothing on its way
#[test]
fn an_area_with_delayed_inputs_can_be_removed() {
    const REMOVED_BEFORE: usize = 22;
    const REPLACED_BEFORE: usize = 30;
    let mut engine = new_engine();
    let removed = (add_area(&mut engine, 2, 1.0), 2);
    let source = (add_area(&mut engine, 1, 1.0), 1);
    let loses_its_delay = (add_area(&mut engine, 3, 1.0), 3);
    let keeps_its_delay = (add_area(&mut engine, 4, 1.0), 4);
    connect(&mut engine, source, removed, 1.0, 9);
    connect(&mut engine, removed, loses_its_delay, 1.0, 6);
    connect(&mut engine, source, loses_its_delay, 1024.0, 1);
    connect(&mut engine, source, keeps_its_delay, 1.0, 5);
    connect(&mut engine, removed, keeps_its_delay, 1024.0, 2);

    let mut replacement = None;
    for burst in 0..120 {
        if burst == REMOVED_BEFORE {
            let remove = ConnectomeReshapeStepCorticalAreaRemove { area: removed.0 };
            assert!(block_on_thread(engine.run_connectome_edit(remove.into())).is_ok());
        }
        if burst == REPLACED_BEFORE {
            let area = (add_area(&mut engine, 5, 1.0), 5);
            assert_eq!(area.0, removed.0, "the test is about an area in the same place");
            connect(&mut engine, source, area, 1.0, 3);
            replacement = Some(area);
        }
        if fires(0, burst) {
            fire(&mut engine, &source.0, 0);
        }
        if burst < REMOVED_BEFORE {
            (0..removed.1).filter(|neuron| fires(1 - neuron, burst)).for_each(|neuron| fire(&mut engine, &removed.0, neuron));
        }
        run_burst(&mut engine);

        // By the end of a burst, neurons hold what arrives in the next one
        let arrived = |from: usize, until: usize, delay: usize, sources: &[usize]| -> f32 {
            let sent = (from..until.min(burst + 1)).filter(|sent| sent + delay <= burst + 1);
            sent.map(|sent| sources.iter().filter(|source| fires(**source, sent)).count()).sum::<usize>() as f32
        };
        let of_source = |delay: usize| arrived(0, usize::MAX, delay, &[0]);
        let of_removed = |delay: usize| arrived(0, REMOVED_BEFORE, delay, &[0, 1]);
        assert_eq!(charges(&engine, loses_its_delay), [of_removed(6) + 1024.0 * of_source(1); 3], "after burst {burst}");
        assert_eq!(charges(&engine, keeps_its_delay), [of_source(5) + 1024.0 * of_removed(2); 4], "after burst {burst}");
        if let Some(replacement) = replacement {
            assert_eq!(charges(&engine, replacement), [arrived(REPLACED_BEFORE, usize::MAX, 3, &[0]); 5], "after burst {burst}");
        }
    }
}
