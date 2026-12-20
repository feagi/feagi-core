//! The firing phase against how the visualization was made before it: byte by byte, from the same fire flags

use super::combined_tests::add_memory;
use super::connectome::RayonVisualizedAreaKind;
use super::firing::NEURONS_PER_GROUP;
use super::plastic_synapses_tests::{add_area, new_engine, Area, Engine, Fiq};
use connectome_basis::visualization::BurstVisualizationData;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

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
