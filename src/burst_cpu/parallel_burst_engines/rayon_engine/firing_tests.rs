//! The firing phase against how the visualization was made before it: byte by byte, from the same fire flags.
//! And its spike trains against the plain form the design gives them

use super::combined_tests::add_memory;
use super::connectome::RayonVisualizedAreaKind;
use super::firing::NEURONS_PER_GROUP;
use super::plastic_synapses_tests::{add_area, new_engine, Area, Engine, Fiq};
use crate::connectome_basis::spike_train::SpikeTrain;
use crate::connectome_basis::visualization::BurstVisualizationData;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use std::collections::VecDeque;

/// Sizes around the edges of bytes and of groups
const SIZES: [usize; 14] = [1, 7, 8, 9, 31, 32, 33, 63, 64, 65, 100, 1000, 4097, 3];

/// If a neuron fires in a burst, the same every run. About one in three does, and whole areas stay silent at times
fn fires(burst: usize, neuron: usize) -> bool {
    let mixed = ((burst as u64) << 32 | neuron as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mixed = (mixed ^ (mixed >> 29)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    burst % 4 != 3 && mixed >> 62 == 0
}

/// How phase 3 made the visualization before the firing phase: one byte at a time, area by area
fn as_before(engine: &Engine) -> Vec<u8> {
    let data = &engine.rayon_data;
    let flags = data.phase_2_neuron_dynamics.neuron_flags.store();
    let mut bytes = vec![];
    for (area, kind, neurons) in data.phase_3_visualization.areas_for_tests() {
        let start = data
            .table_cortical
            .cortical_lookups
            .get(area)
            .unwrap()
            .engine_neuron_start
            .quant_to_usize();
        let flags = &flags[start..start + neurons];
        let mut of_area = match kind {
            RayonVisualizedAreaKind::EveryNeuron => (0..neurons.div_ceil(8))
                .map(|byte| {
                    (0..8)
                        .filter(|bit| flags.get(byte * 8 + bit).is_some_and(|f| f.scratch_is_firing()))
                        .fold(0u8, |b, bit| b | 1 << bit)
                })
                .collect(),
            RayonVisualizedAreaKind::AnyNeuron => vec![u8::from(flags.iter().any(|f| f.scratch_is_firing()))],
        };
        of_area.resize(of_area.len().next_multiple_of(4), 0);
        bytes.extend(of_area);
    }
    bytes
}

fn set_fires(engine: &mut Engine, burst: usize) {
    for (neuron, flags) in engine.rayon_data.phase_2_neuron_dynamics.neuron_flags.store_mut().iter_mut().enumerate() {
        flags.set_scratch_is_firing(fires(burst, neuron));
    }
}

/// Every size of area, a memory area that shows as one voxel, and an old visualization in the slot
#[test]
fn the_visualization_is_the_same_as_before_on_any_number_of_threads() {
    let mut expected: Option<Vec<Vec<u8>>> = None;
    for threads in [1, 2, 8] {
        let found = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap().install(|| {
            let mut engine = new_engine();
            let areas: Vec<Area> = SIZES.iter().map(|size| add_area(&mut engine, *size, 1.0)).collect();
            add_memory(&mut engine, areas[2]);
            add_area(&mut engine, 40, 1.0);
            let mut visualization = BurstVisualizationData::<Fiq>::new();
            (0..12)
                .map(|burst| {
                    set_fires(&mut engine, burst);
                    // Skipped bursts leave the slot as it was, so it must be overwritten in full
                    let is_shown = burst % 3 != 1;
                    engine.rayon_data.burst_phase_3_firing(is_shown.then_some(&mut visualization));
                    if is_shown {
                        assert_eq!(visualization.bit_data.store(), &as_before(&engine), "burst {burst}, {threads} threads");
                    }
                    // What fired, also in bursts without a visualization
                    let flags = engine.rayon_data.phase_2_neuron_dynamics.neuron_flags.store();
                    let fired = engine.rayon_data.firing.fired().store();
                    let mut group = 0;
                    for area in engine.rayon_data.table_cortical.cortical_lookups.iter() {
                        assert_eq!(area.first_group.quant_to_usize(), group, "the groups of an area follow each other");
                        let start = area.engine_neuron_start.quant_to_usize();
                        let neurons = (start..flags.len())
                            .take_while(|n| {
                                engine.rayon_data.phase_2_neuron_dynamics.neuron_indexes_dynamics.store()[*n]
                                    == engine.rayon_data.phase_2_neuron_dynamics.neuron_indexes_dynamics.store()[start]
                            })
                            .count();
                        for local in 0..neurons.div_ceil(NEURONS_PER_GROUP) * NEURONS_PER_GROUP {
                            let bit = fired[group + local / NEURONS_PER_GROUP] >> (local % NEURONS_PER_GROUP) & 1 == 1;
                            assert_eq!(
                                bit,
                                local < neurons && flags[start + local].scratch_is_firing(),
                                "neuron {local}, burst {burst}"
                            );
                        }
                        group += neurons.div_ceil(NEURONS_PER_GROUP);
                    }
                    visualization.bit_data.store().clone()
                })
                .collect::<Vec<_>>()
        });
        match &expected {
            None => expected = Some(found),
            Some(expected) => assert_eq!(&found, expected, "{threads} threads"),
        }
    }
}

/// The spike trains as the design says they are, one bool per burst and the newest first: keeping a longer train
/// adds silent bursts at its old end, and each burst goes in at the front
#[derive(Default)]
struct PlainTrains(Vec<VecDeque<bool>>);

impl PlainTrains {
    fn keep(&mut self, neurons: usize, bursts: usize) {
        self.0.resize(neurons, VecDeque::new());
        let bursts = bursts.next_multiple_of(32);
        for train in &mut self.0 {
            if train.len() < bursts {
                train.resize(bursts, false);
            }
        }
    }

    fn record(&mut self, fired: impl Fn(usize) -> bool) {
        for (neuron, train) in self.0.iter_mut().enumerate() {
            train.pop_back();
            train.push_front(fired(neuron));
        }
    }
}

fn read_fired(engine: &Engine, area: Area, neurons: usize, age: usize) -> Vec<u32> {
    let first_group = engine.rayon_data.table_cortical.cortical_lookups.get(area).unwrap().first_group;
    let fires = engine.rayon_data.firing.area_fires(&area, first_group, neurons);
    (0..neurons)
        .filter(|&neuron| if age == 0 { fires.fired_newest(neuron) } else { SpikeTrain::new(fires.train(neuron)).fired_ago(age as u32) })
        .map(|neuron| neuron as u32)
        .collect()
}

fn check_trains(engine: &Engine, area: Area, plain: &PlainTrains, what: &str) {
    for (neuron, expected) in plain.0.iter().enumerate() {
        let train = engine.rayon_data.firing.spike_train(&area, neuron);
        assert_eq!(train.bursts() as usize, expected.len(), "{what}, neuron {neuron}");
        let found: VecDeque<bool> = (0..expected.len()).map(|ago| train.fired_ago(ago as u32)).collect();
        assert_eq!(&found, expected, "{what}, neuron {neuron}");
    }
}

/// Lengths around the edges of words, trains that grow while bursts run, an area without trains between the
/// others, and the same words on any number of threads
#[test]
fn spike_trains_hold_what_fired_on_any_number_of_threads() {
    const LENGTHS: [usize; 8] = [31, 32, 33, 63, 64, 65, 50 * 32, 1];
    let mut expected: Option<Vec<Vec<u32>>> = None;
    for threads in [1, 2, 8] {
        let found = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap().install(|| {
            let mut engine = new_engine();
            let areas: Vec<Area> = SIZES.iter().map(|size| add_area(&mut engine, *size, 1.0)).collect();
            let mut plain: Vec<Option<PlainTrains>> = SIZES.iter().map(|_| None).collect();
            // Every third area has none
            let keep = |engine: &mut Engine, plain: &mut Vec<Option<PlainTrains>>, step: usize| {
                for (index, area) in areas.iter().enumerate().filter(|(index, _)| index % 3 != 2) {
                    let bursts = LENGTHS[(index + step) % LENGTHS.len()];
                    engine.rayon_data.firing.keep_spike_trains(*area, SIZES[index], bursts);
                    plain[index].get_or_insert_with(PlainTrains::default).keep(SIZES[index], bursts);
                }
            };
            keep(&mut engine, &mut plain, 0);
            let mut first_neuron = vec![];
            for area in &areas {
                first_neuron.push(engine.rayon_data.table_cortical.cortical_lookups.get(*area).unwrap().engine_neuron_start.quant_to_usize());
            }
            for burst in 0..100 {
                // Longer trains, and shorter ones that stay as they are, while bursts run
                if burst == 40 || burst == 70 {
                    keep(&mut engine, &mut plain, burst / 30);
                }
                set_fires(&mut engine, burst);
                engine.rayon_data.burst_phase_3_firing(None);
                for (index, area) in areas.iter().enumerate() {
                    let what = format!("area of {}, burst {burst}, {threads} threads", SIZES[index]);
                    let Some(plain) = plain[index].as_mut() else {
                        assert!(!engine.rayon_data.firing.has_spike_trains(area));
                        // Only the newest burst can be read
                        let fired = |age| read_fired(&engine, *area, SIZES[index], age);
                        let expected: Vec<u32> = (0..SIZES[index]).filter(|n| fires(burst, first_neuron[index] + n)).map(|n| n as u32).collect();
                        assert_eq!(fired(0), expected, "{what}");
                        assert!(fired(1).is_empty(), "{what}");
                        continue;
                    };
                    plain.record(|neuron| fires(burst, first_neuron[index] + neuron));
                    check_trains(&engine, *area, plain, &what);
                    // As memory reads them: by age, of the first neurons only, and nothing past the end of the trains
                    let length = plain.0.first().map_or(0, VecDeque::len);
                    for neurons in [SIZES[index], SIZES[index] / 2] {
                        for age in (0..length.min(70)).chain([length, length + 1]) {
                            let expected: Vec<u32> =
                                (0..neurons).filter(|n| plain.0[*n].get(age).copied().unwrap_or(false)).map(|n| n as u32).collect();
                            assert_eq!(read_fired(&engine, *area, neurons, age), expected, "{what}, {neurons} neurons, age {age}");
                        }
                    }
                }
            }
            areas
                .iter()
                .filter(|area| engine.rayon_data.firing.has_spike_trains(area))
                .flat_map(|area| (0..SIZES[area.quant_to_usize()]).map(|neuron| engine.rayon_data.firing.spike_train(area, neuron).words().to_vec()))
                .collect::<Vec<_>>()
        });
        match &expected {
            None => expected = Some(found),
            Some(expected) => assert_eq!(&found, expected, "{threads} threads"),
        }
    }
}

/// The longest window learning has, 1,024 words, filled to its end: each bit passes every word edge once
#[test]
fn the_longest_spike_train_carries_bits_through_all_its_words() {
    let bursts = usize::from(crate::connectome_basis::synapse_models::plasticity::PlasticityWindow::MAX_BURSTS);
    let mut engine = new_engine();
    let area = add_area(&mut engine, 2, 1.0);
    engine.rayon_data.firing.keep_spike_trains(area, 2, bursts);
    let mut plain = PlainTrains::default();
    plain.keep(2, bursts);
    for burst in 0..bursts + 40 {
        set_fires(&mut engine, burst);
        engine.rayon_data.burst_phase_3_firing(None);
        plain.record(|neuron| fires(burst, neuron));
    }
    check_trains(&engine, area, &plain, "longest train");
    assert_eq!(engine.rayon_data.firing.spike_train_bursts(&area), 32 * 1024);
    let without = add_area(&mut engine, 3, 1.0);
    assert_eq!(engine.rayon_data.firing.spike_train_bursts(&without), 0);
    assert_eq!(engine.rayon_data.firing.spike_train(&area, 0).words().len(), 1024);
}
