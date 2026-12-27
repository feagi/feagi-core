//! The fire limit of the legacy model, read from spike trains (`28-firing-phase-design.md`, section 6). One test per row of
//! its table of cases that come out differently from the count kept before, and the rule against that count everywhere else

use super::combined_tests::{connect, edit};
use super::plastic_synapses_tests::{add_area, add_area_with, area_neurogenesis_with, fire, new_engine, run_burst, Area, Engine};
use crate::burst_basis::connectome_editing::ConnectomeEditCorticalAreaProperties;
use crate::burst_basis::connectome_reshaping::ConnectomeReshapeStepCorticalAreaResize;
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelEditableCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineNeuronIndex;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::{NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance};
use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::basis::neurons::CorticalAreaNeuronPotential;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

type Properties = NMFeagiLegacyDataCorticalProperties<NMFeagiLegacyQuantStandard32Bit>;

/// Neurons of a limited area. 33, so that they reach into a second group of 32
const NEURONS: usize = 33;

/// The rest, pause and fire limit of an area
#[derive(Clone, Copy, Debug)]
struct Limit {
    rest: u32,
    pause: u32,
    most_fires: u32,
}

fn set_limit(properties: &mut Properties, limit: Limit) {
    properties.firing_threshold = CorticalAreaNeuronPotential::QUANT_ONE;
    properties.is_accumulating_charge = false;
    properties.refractory_period = Period::new(limit.rest as f32);
    properties.snooze_period = Period::new(limit.pause as f32);
    properties.consecutive_fire_count_max = limit.most_fires;
}

/// An input of one neuron, and an area of [`NEURONS`] with this limit that fires in every burst after one the input fired in
fn add_limited(engine: &mut Engine, limit: Limit) -> (Area, Area) {
    let input = add_area(engine, 1, 1.0);
    let limited = add_area_with(engine, NEURONS, 1.0, |properties| set_limit(properties, limit));
    connect(engine, (input, 1), (limited, NEURONS));
    (input, limited)
}

/// Gives the area other settings while the engine runs
fn edit_limit(engine: &mut Engine, area: Area, limit: Limit) {
    let mut properties = engine.rayon_data.cortical_model_data.feagi_legacy_32_bit.store()[engine
        .rayon_data
        .table_cortical
        .cortical_lookups
        .get(area)
        .unwrap()
        .model_cortical_quant_start
        .quant_to_usize()]
    .properties
    .clone();
    set_limit(&mut properties, limit);
    let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
    let new_properties = NeuronModelEditableCorticalProperties {
        universal_properties: crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties {
            cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
            is_psp_uniform: true,
            is_psp_using_neuron_potential: false,
        },
        cortical_properties: properties,
        cortical_variance: NMFeagiLegacyDataCorticalVariance {
            firing_threshold_increment_x: zero,
            firing_threshold_increment_y: zero,
            firing_threshold_increment_z: zero,
        },
    };
    edit(
        engine,
        ConnectomeEditCorticalAreaProperties {
            engine_cortical_index: area,
            new_properties: NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(new_properties)),
        }
        .into(),
    );
}

/// The flags of a neuron of an area, to set them before a burst
fn flags(engine: &mut Engine, area: Area, neuron: usize) -> &mut crate::burst_cpu::shared_structs::PerNeuronUbiquitousFlags {
    let start = engine
        .rayon_data
        .table_cortical
        .cortical_lookups
        .get(area)
        .unwrap()
        .engine_neuron_start
        .quant_to_usize();
    engine
        .rayon_data
        .phase_2_neuron_dynamics
        .neuron_flags
        .get_mut(EngineNeuronIndex::quant_from_usize_unchecked(start + neuron))
        .unwrap()
}

/// How many of the [`NEURONS`] of a limited area fired in the burst that ran last
fn fired(engine: &Engine, area: Area) -> usize {
    let start = engine
        .rayon_data
        .table_cortical
        .cortical_lookups
        .get(area)
        .unwrap()
        .engine_neuron_start
        .quant_to_usize();
    let flags = engine.rayon_data.phase_2_neuron_dynamics.neuron_flags.store();
    flags[start..start + NEURONS].iter().filter(|flags| flags.scratch_is_firing()).count()
}

/// Runs a burst, and gives if every neuron of the area fired ('1'), none did ('_'), or some ('?')
fn burst(engine: &mut Engine, area: Area) -> char {
    run_burst(engine);
    match fired(engine, area) {
        NEURONS => '1',
        0 => '_',
        _ => '?',
    }
}

/// What the engine fired in each burst for its first `bursts`, with the input firing in every burst before. `before` runs ahead of each
/// burst, with its number
fn run_driven(engine: &mut Engine, (input, limited): (Area, Area), bursts: usize, mut before: impl FnMut(&mut Engine, usize)) -> String {
    (0..bursts)
        .map(|number| {
            fire(engine, &input, 0);
            before(engine, number);
            burst(engine, limited)
        })
        .collect()
}

/// The count the legacy model kept before, and its rules: a rest after a fire keeps a run, a burst that neither rests nor fires ends
/// it, and the rest that follows the fire at the limit ends it too. One neuron that fires at an input of 1
#[derive(Default)]
struct CountedBefore {
    count: u32,
    countdown: u32,
}

impl CountedBefore {
    fn burst(&mut self, limit: Limit, has_input: bool) -> bool {
        if self.countdown > 0 {
            self.countdown -= 1;
            if self.countdown == 0 && limit.most_fires > 0 && self.count >= limit.most_fires {
                self.count = 0;
            }
            return false;
        }
        if has_input && !(limit.most_fires > 0 && self.count >= limit.most_fires) {
            self.countdown = limit.rest;
            if limit.most_fires > 0 {
                self.count += 1;
                if self.count >= limit.most_fires {
                    self.countdown += limit.pause;
                }
            }
            return true;
        }
        self.count = 0;
        false
    }
}

/// Inputs by chance, the same in every run: the input fires in about `percent` of all bursts
fn random_inputs(seed: u64, bursts: usize, percent: u64) -> Vec<bool> {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..bursts)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % 100 < percent
        })
        .collect()
}

/// Every area against the count kept before, with the given inputs. The input fires one burst ahead. Many silent neurons of an area with
/// a limit as well, so that the phases have enough to split up
fn check_against_counted_before(limits: &[Limit], inputs: &[Vec<bool>]) -> Vec<String> {
    let mut engine = new_engine();
    let areas: Vec<_> = limits.iter().map(|limit| add_limited(&mut engine, *limit)).collect();
    add_area_with(&mut engine, 8_192, 1.0, |properties| {
        set_limit(
            properties,
            Limit {
                rest: 0,
                pause: 0,
                most_fires: 3,
            },
        )
    });
    let mut counted: Vec<CountedBefore> = limits.iter().map(|_| CountedBefore::default()).collect();
    let mut patterns = vec![String::new(); limits.len()];
    for burst_number in 0..inputs[0].len() {
        for (area, (input, _)) in areas.iter().enumerate() {
            if inputs[area][burst_number] {
                fire(&mut engine, input, 0);
            }
        }
        run_burst(&mut engine);
        for (area, (_, limited)) in areas.iter().enumerate() {
            let has_input = burst_number > 0 && inputs[area][burst_number - 1];
            let expected = counted[area].burst(limits[area], has_input);
            let fires = fired(&engine, *limited);
            assert!(fires == 0 || fires == NEURONS, "all neurons of an area do the same");
            assert_eq!(fires > 0, expected, "{:?}, burst {burst_number}", limits[area]);
            patterns[area].push(if expected { '1' } else { '_' });
        }
    }
    patterns
}

fn on_threads<T: Send>(threads: usize, run: impl FnOnce() -> T + Send) -> T {
    rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap().install(run)
}

//region The cases of section 6

/// Case 1: two forced fires, then input. The two count, so with a limit of 2 the neuron pauses. Before, it would have fired
#[test]
fn a_forced_fire_counts_towards_the_limit() {
    let mut engine = new_engine();
    let areas = add_limited(
        &mut engine,
        Limit {
            rest: 0,
            pause: 0,
            most_fires: 2,
        },
    );
    let mut pattern = String::new();
    for number in 0..5 {
        if number < 2 {
            (0..NEURONS).for_each(|neuron| fire(&mut engine, &areas.1, neuron));
        }
        if number >= 1 {
            fire(&mut engine, &areas.0, 0);
        }
        pattern.push(burst(&mut engine, areas.1));
    }
    // Forced, forced, then the input from burst 1 arrives and is paused, and the count starts again. Before: 1111_
    assert_eq!(pattern, "11_11");
}

/// Case 2: a burst held silent leaves no fire, so it ends the run. Before, the run went on through it
#[test]
fn a_neuron_held_silent_ends_its_run() {
    let mut engine = new_engine();
    let areas = add_limited(
        &mut engine,
        Limit {
            rest: 0,
            pause: 0,
            most_fires: 3,
        },
    );
    let pattern = run_driven(&mut engine, areas, 9, |engine, number| {
        if number == 3 {
            (0..NEURONS).for_each(|neuron| flags(engine, areas.1, neuron).set_scratch_is_held_silent(true));
        }
    });
    // Before: _11_1_111, as the count of 2 was kept over the burst held silent
    assert_eq!(pattern, "_11_111_1");
}

/// Case 3: a fire the probe suppressed leaves no fire, so it doesn't count. Before, it did
#[test]
fn a_fire_suppressed_by_a_probe_does_not_count() {
    let mut engine = new_engine();
    let areas = add_limited(
        &mut engine,
        Limit {
            rest: 0,
            pause: 0,
            most_fires: 3,
        },
    );
    let pattern = run_driven(&mut engine, areas, 9, |engine, number| {
        let is_suppressed = number == 3;
        (0..NEURONS).for_each(|neuron| flags(engine, areas.1, neuron).set_property_is_probe_repressing_fire(is_suppressed));
    });
    // Before: _11__111_, as the suppressed fire was the third
    assert_eq!(pattern, "_11_111_1");
}

/// Case 4: the rest changes from 1 to 2 while a run goes on. The fires so far are 2 bursts apart, not 3, so the run is over and
/// the next fire is the first of a new one. Before, the run went on
#[test]
fn a_run_is_over_when_its_rest_changes() {
    let mut engine = new_engine();
    let areas = add_limited(
        &mut engine,
        Limit {
            rest: 1,
            pause: 2,
            most_fires: 3,
        },
    );
    let first = run_driven(&mut engine, areas, 4, |_, _| {});
    assert_eq!(first, "_1_1", "two fires of a run");
    edit_limit(
        &mut engine,
        areas.1,
        Limit {
            rest: 2,
            pause: 2,
            most_fires: 3,
        },
    );
    let then = run_driven(&mut engine, areas, 16, |_, _| {});
    // The rest of 1 from the fire of burst 3 ends, a new run: 5, 8, 11, then a rest of 2 and a pause of 2. Before: the third fire in
    // burst 5, then the rest of 2 and the pause, and the next fire in burst 10
    assert_eq!(first + &then, "_1_1_1__1__1____1__1");
}

/// Case 5: a limit switched on while running counts the fires before, if a spike train was there already. Here the area had a limit of
/// 50, so it pauses at once when the limit becomes 2. An area that had no limit, and so no train, starts at 0
#[test]
fn a_limit_switched_on_counts_earlier_fires_only_with_a_train() {
    let mut engine = new_engine();
    let with_train = add_limited(
        &mut engine,
        Limit {
            rest: 0,
            pause: 0,
            most_fires: 50,
        },
    );
    let without_train = add_limited(
        &mut engine,
        Limit {
            rest: 0,
            pause: 0,
            most_fires: 0,
        },
    );
    assert_eq!(engine.rayon_data.firing.spike_train_bursts(&with_train.1), 64);
    assert_eq!(engine.rayon_data.firing.spike_train_bursts(&without_train.1), 0, "no limit, no train");
    let drive = |engine: &mut Engine| {
        fire(engine, &with_train.0, 0);
        fire(engine, &without_train.0, 0);
        run_burst(engine);
        [with_train.1, without_train.1].map(|area| if fired(engine, area) == NEURONS { '1' } else { '_' })
    };
    let before: Vec<_> = (0..6).map(|_| drive(&mut engine)).collect();
    assert!(before[1..].iter().all(|fires| *fires == ['1', '1']));
    for area in [with_train.1, without_train.1] {
        edit_limit(
            &mut engine,
            area,
            Limit {
                rest: 0,
                pause: 0,
                most_fires: 2,
            },
        );
    }
    assert_eq!(
        engine.rayon_data.firing.spike_train_bursts(&with_train.1),
        64,
        "a shorter train stays as it was"
    );
    assert_eq!(engine.rayon_data.firing.spike_train_bursts(&without_train.1), 32);
    let after: Vec<_> = (0..6).map(|_| drive(&mut engine)).collect();
    let pattern = |place: usize| after.iter().map(|fires| fires[place]).collect::<String>();
    assert_eq!(pattern(0), "_11_11", "5 fires before, so it pauses at once");
    assert_eq!(pattern(1), "11_11_", "no train before, so the count starts at 0");
}

/// Each neuron reads its own train: the odd ones of an area were forced to fire twice, so with a limit of 2 only they pause when
/// the input reaches all. 33 neurons, so one of them is in a second group
#[test]
fn each_neuron_counts_its_own_fires() {
    let mut engine = new_engine();
    let areas = add_limited(
        &mut engine,
        Limit {
            rest: 0,
            pause: 0,
            most_fires: 2,
        },
    );
    let odd: Vec<usize> = (1..NEURONS).step_by(2).collect();
    let even: Vec<usize> = (0..NEURONS).step_by(2).collect();
    let all: Vec<usize> = (0..NEURONS).collect();
    for number in 0..4 {
        if number < 2 {
            odd.iter().for_each(|neuron| fire(&mut engine, &areas.1, *neuron));
        }
        if number >= 1 {
            fire(&mut engine, &areas.0, 0);
        }
        run_burst(&mut engine);
        let fired: Vec<usize> = (0..NEURONS)
            .filter(|neuron| flags(&mut engine, areas.1, *neuron).scratch_is_firing())
            .collect();
        // Then the odd ones start again, and the even ones have one fire of two
        let expected = match number {
            0 | 1 => &odd,
            2 => &even,
            _ => &all,
        };
        assert_eq!(&fired, expected, "burst {number}");
    }
}

/// A resize gives an area new properties too. With a longer limit the spike trains get as long as it needs
#[test]
fn a_resize_that_brings_a_longer_limit_keeps_longer_trains() {
    let mut engine = new_engine();
    let limited = add_area_with(&mut engine, 5, 1.0, |properties| {
        set_limit(properties, Limit { rest: 0, pause: 0, most_fires: 3 })
    });
    assert_eq!(engine.rayon_data.firing.spike_train_bursts(&limited), 32);
    let resize = ConnectomeReshapeStepCorticalAreaResize {
        area: limited,
        cortical_area_neurogenesis: area_neurogenesis_with(NEURONS, 1.0, |properties| {
            set_limit(properties, Limit { rest: 0, pause: 0, most_fires: 40 })
        }),
    };
    edit(&mut engine, resize.into());
    assert_eq!(engine.rayon_data.firing.spike_train_bursts(&limited), 64);
    let input = add_area(&mut engine, 1, 1.0);
    connect(&mut engine, (input, 1), (limited, NEURONS));
    let pattern = run_driven(&mut engine, (input, limited), 45, |_, _| {});
    assert_eq!(pattern, format!("_{}_111", "1".repeat(40)));
}

//endregion

//region Where the limit does nothing, and memory

/// A rest of at least 1 without a pause: the count started again with every rest, so the limit did nothing. The area asks for no train
#[test]
fn a_rest_without_a_pause_asks_for_no_train_and_never_pauses() {
    let mut engine = new_engine();
    let areas = add_limited(
        &mut engine,
        Limit {
            rest: 1,
            pause: 0,
            most_fires: 2,
        },
    );
    assert_eq!(engine.rayon_data.firing.spike_train_bursts(&areas.1), 0);
    assert_eq!(run_driven(&mut engine, areas, 12, |_, _| {}), "_1_1_1_1_1_1");
}

/// Memory areas keep their own count, and their model asks for no train
#[test]
fn a_memory_area_asks_for_no_train_of_its_own() {
    let mut engine = new_engine();
    let source = add_area(&mut engine, 1, 1.0);
    let memory = super::combined_tests::add_memory(&mut engine, source);
    assert_eq!(engine.rayon_data.firing.spike_train_bursts(&memory), 0);
}

//endregion

//region Against the count kept before

/// Every mix of limit (word edges included), rest and pause, on inputs by chance with gaps, on 1, 2 and 8 threads
#[test]
fn fires_in_a_row_are_the_same_as_the_count_kept_before_on_any_number_of_threads() {
    let mut limits = vec![];
    for most_fires in [1, 2, 3, 5, 20, 31, 32, 33] {
        for rest in 0..=3 {
            for pause in 0..=2 {
                limits.push(Limit { rest, pause, most_fires });
            }
        }
    }
    // Mostly firing, so that long runs happen, and some with fewer inputs
    let inputs: Vec<_> = (0..limits.len())
        .map(|area| random_inputs(area as u64, 400, if area % 3 == 0 { 70 } else { 97 }))
        .collect();
    let expected = on_threads(1, || check_against_counted_before(&limits, &inputs));
    let paused = expected
        .iter()
        .zip(&limits)
        .filter(|(pattern, limit)| limit.rest == 0 && pattern.contains(&format!("{}_", "1".repeat(limit.most_fires as usize))))
        .count();
    assert!(paused > 10, "runs reached the limit and paused: {paused}");
    for threads in [2, 8] {
        assert_eq!(
            on_threads(threads, || check_against_counted_before(&limits, &inputs)),
            expected,
            "{threads} threads"
        );
    }
}

/// Runs of exactly 31, 32 and 33 fires, with fires 1 and 2 bursts apart, so that trains end right at and after the edge of a word
#[test]
fn limits_at_the_edges_of_words() {
    let mut limits = vec![];
    for most_fires in [31, 32, 33] {
        for (rest, pause) in [(0, 0), (0, 1), (1, 1)] {
            limits.push(Limit { rest, pause, most_fires });
        }
    }
    let inputs = vec![vec![true; 300]; limits.len()];
    for threads in [1, 2, 8] {
        let patterns = on_threads(threads, || check_against_counted_before(&limits, &inputs));
        for (pattern, limit) in patterns.iter().zip(&limits) {
            let spacing = limit.rest as usize + 1;
            let run: String = (0..limit.most_fires).map(|_| format!("1{}", "_".repeat(spacing - 1))).collect();
            assert!(pattern.contains(&format!("{run}_")), "{limit:?}: a run of exactly the limit");
        }
    }
}

/// A limit of 1,600, as in six genomes from 2026: a train of 50 words
#[test]
fn a_limit_of_1600() {
    let limits = [
        Limit {
            rest: 0,
            pause: 0,
            most_fires: 1_600,
        },
        Limit {
            rest: 0,
            pause: 3,
            most_fires: 1_600,
        },
        Limit {
            rest: 1,
            pause: 1,
            most_fires: 1_600,
        },
    ];
    let mut inputs = vec![vec![true; 3_600]; limits.len()];
    // A gap ends the run of the second, which starts again from 0
    inputs[1][700] = false;
    let expected = on_threads(1, || {
        let patterns = check_against_counted_before(&limits, &inputs);
        let mut engine = new_engine();
        let (_, limited) = add_limited(&mut engine, limits[0]);
        assert_eq!(engine.rayon_data.firing.spike_train_bursts(&limited), 1_600);
        patterns
    });
    assert_eq!(
        expected[0].matches('_').count(),
        3,
        "the first burst, then a pause after each 1,600 fires"
    );
    for threads in [2, 8] {
        assert_eq!(
            on_threads(threads, || check_against_counted_before(&limits, &inputs)),
            expected,
            "{threads} threads"
        );
    }
}

//endregion
