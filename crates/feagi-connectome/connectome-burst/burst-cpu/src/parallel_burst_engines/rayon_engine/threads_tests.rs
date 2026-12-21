//! That the bursts run on as many threads as asked for, and give the same on any number of them

use super::plastic_synapses_tests::recorded;
use super::plastic_synapses_tests::{add_area, add_plastic_mapping, fire, new_engine_with, run_burst, Engine};
use super::threads::{automatic_threads, NEURONS_AND_SYNAPSES_FOR_TWO_THREADS};
use super::{BurstThreads, CPURayonBurstEngineInitParameters};
use std::num::NonZeroUsize;
use std::thread::available_parallelism;

fn new_engine_on(threads: BurstThreads) -> Engine {
    new_engine_with(CPURayonBurstEngineInitParameters {
        threads,
        ..Default::default()
    })
}

fn exactly(threads: usize) -> BurstThreads {
    BurstThreads::Exactly(NonZeroUsize::new(threads).unwrap())
}

fn threads_of(engine: &Engine) -> Option<usize> {
    engine.threads.pool.as_ref().map(|pool| pool.current_num_threads())
}

#[test]
fn larger_brains_get_more_threads_up_to_the_number_of_cores() {
    let two = NEURONS_AND_SYNAPSES_FOR_TWO_THREADS;
    let sizes = [0, two - 1, two, 4 * two - 1, 4 * two, 16 * two, 64 * two, usize::MAX];
    assert_eq!(sizes.map(|size| automatic_threads(size, 14)), [1, 1, 2, 2, 4, 8, 14, 14]);
    assert_eq!(sizes.map(|size| automatic_threads(size, 1)), [1; 8]);
}

#[test]
fn a_brain_that_grows_gets_more_threads() {
    let mut engine = new_engine_on(BurstThreads::Automatic);
    run_burst(&mut engine);
    add_area(&mut engine, 3, 1.0);
    run_burst(&mut engine);
    // `None` is the global pool, for a brain that gets all cores
    let cores = available_parallelism().unwrap().get();
    assert_eq!(threads_of(&engine), (cores > 1).then_some(1));

    add_area(&mut engine, NEURONS_AND_SYNAPSES_FOR_TWO_THREADS, 1.0);
    run_burst(&mut engine);
    assert_eq!(threads_of(&engine), (cores > 2).then_some(2));
}

#[test]
fn an_exact_number_is_kept_and_only_automatic_uses_the_pool_it_is_run_from() {
    let outer = rayon::ThreadPoolBuilder::new().num_threads(3).build().unwrap();
    let threads_after_a_burst = |setting| {
        let mut engine = new_engine_on(setting);
        add_area(&mut engine, 3, 1.0);
        run_burst(&mut engine);
        threads_of(&engine)
    };
    assert_eq!(threads_after_a_burst(exactly(5)), Some(5));
    assert_eq!(outer.install(|| threads_after_a_burst(exactly(5))), Some(5));
    assert_eq!(outer.install(|| threads_after_a_burst(BurstThreads::Automatic)), None);
}

/// Many synapses of different strength into the same neurons, so another order of adding them up would show
#[test]
fn what_a_burst_does_does_not_depend_on_the_threads() {
    const SOURCES: usize = 40;
    const DESTINATIONS: usize = 60;
    let run = |setting| {
        let mut engine = new_engine_on(setting);
        let source = add_area(&mut engine, SOURCES, 1.0);
        let destination = add_area(&mut engine, DESTINATIONS, 1.0);
        let properties = recorded::PLAYS[0].properties();
        let mapping = add_plastic_mapping(&mut engine, (source, SOURCES), (destination, DESTINATIONS), properties, |place| {
            0.1 + place as f32 / 7.0
        });
        let mut found = vec![];
        for burst in 0..12 {
            (0..SOURCES)
                .filter(|neuron| (neuron + burst) % 3 != 0)
                .for_each(|neuron| fire(&mut engine, &source, neuron));
            run_burst(&mut engine);
            let potentials = engine.rayon_data.neuron_potentials.feagi_legacy_32_bit.store().iter();
            let weights = mapping.synapses(&engine).into_iter().map(|synapse| synapse.weight.to_bits());
            found.push(
                potentials
                    .map(|potential| potential.deref().to_bits())
                    .chain(weights)
                    .collect::<Vec<u32>>(),
            );
        }
        found
    };
    let expected = run(exactly(1));
    assert!(
        expected.iter().any(|burst| *burst != expected[0]),
        "nothing changes, so this shows nothing"
    );
    for setting in [exactly(2), exactly(8), BurstThreads::Automatic] {
        assert!(run(setting) == expected, "{setting:?} gives something else than one thread");
    }
}
