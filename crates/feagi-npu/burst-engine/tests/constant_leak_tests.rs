// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0
//! Constant leak: charge removed from the membrane every burst, independent of its level.
//!
//! Per burst: `V' = V * (1 - g)`, then `V' -= min(c, max(V', 0))`, then the input is added.
//! A negative membrane is not touched by `c`. The lazy catch-up over idle bursts must equal a
//! per-burst loop, and every write of `g` or `c` must catch up with the old pair first.

use ahash::AHashSet;
use feagi_npu_burst_engine::backend::CPUBackend;
use feagi_npu_burst_engine::neural_dynamics::{
    finish_burst_refractory_period, process_neural_dynamics,
};
use feagi_npu_burst_engine::RustNPU;
use feagi_npu_neural::types::{FireCandidateList, INT8Value, NeuralValue, NeuronId};
use feagi_npu_runtime::{NeuronStorage, StdNeuronArray, StdRuntime};
use feagi_structures::genomic::cortical_area::CoreCorticalType;

const AREA: u32 = 10;
const CHARGE: f32 = 5.0;
const G: f32 = 0.05;
const C_OLD: f32 = 0.2;
const C_NEW: f32 = 0.6;
const G_NEW: f32 = 0.3;
const T0: u64 = 1;
const T1: u64 = 5;
const T2: u64 = 10;
const TOLERANCE: f32 = 1e-3;

/// The per-burst rule applied `n` times with no input, in f64.
fn brute_force_idle(v0: f64, g: f64, c: f64, n: u64) -> f64 {
    let mut v = v0;
    for _ in 0..n {
        v *= 1.0 - g;
        v -= c.min(v.max(0.0));
    }
    v
}

macro_rules! constant_leak_tests {
    ($mod_name:ident, $ty:ty) => {
        mod $mod_name {
            use super::*;

            type TestNpu = RustNPU<StdRuntime, $ty, CPUBackend>;

            fn new_npu() -> TestNpu {
                let mut npu = RustNPU::new(StdRuntime, CPUBackend::new(), 100, 1000, 10).unwrap();
                npu.register_cortical_area(
                    AREA,
                    CoreCorticalType::Death.to_cortical_id().as_base_64(),
                );
                npu
            }

            /// One neuron with leak `G` and constant leak `C_OLD`, charged by the input of burst `T0`.
            fn charged_npu() -> (TestNpu, NeuronId) {
                let mut npu = new_npu();
                let id = npu
                    .add_neuron(
                        <$ty>::from_f32(200.0),
                        <$ty>::max_value(),
                        G,
                        C_OLD,
                        <$ty>::zero(),
                        0,
                        0,
                        1.0,
                        u16::MAX,
                        0,
                        true,
                        AREA,
                        0,
                        0,
                        0,
                    )
                    .unwrap();
                charge(&mut npu, id);
                (npu, id)
            }

            fn charge(npu: &mut TestNpu, id: NeuronId) {
                npu.inject_sensory_with_potentials(&[(id, CHARGE)]);
                npu.process_burst().unwrap();
                assert_eq!(npu.get_burst_count(), T0);
            }

            fn run_until(npu: &TestNpu, burst: u64) {
                while npu.get_burst_count() < burst {
                    npu.process_burst().unwrap();
                }
            }

            fn membrane(npu: &TestNpu, id: NeuronId) -> f32 {
                npu.get_neuron_property_by_index(id.0 as usize, "membrane_potential")
                    .unwrap()
            }

            fn assert_close(actual: f32, expected: f64) {
                assert!(
                    (actual as f64 - expected).abs() < TOLERANCE as f64,
                    "membrane {actual} != {expected}"
                );
            }

            #[test]
            fn reader_removes_the_constant_leak_of_the_idle_stretch() {
                let (npu, id) = charged_npu();
                run_until(&npu, T2);
                assert_close(
                    membrane(&npu, id),
                    brute_force_idle(CHARGE as f64, G as f64, C_OLD as f64, T2 - T0),
                );
            }

            #[test]
            fn constant_leak_change_catches_up_with_the_old_value() {
                let (mut npu, id) = charged_npu();
                run_until(&npu, T1);
                assert_eq!(npu.update_cortical_area_constant_leak(AREA, C_NEW), 1);
                run_until(&npu, T2);
                let at_t1 = brute_force_idle(CHARGE as f64, G as f64, C_OLD as f64, T1 - T0);
                assert_close(
                    membrane(&npu, id),
                    brute_force_idle(at_t1, G as f64, C_NEW as f64, T2 - T1),
                );
            }

            #[test]
            fn leak_change_with_constant_leak_catches_up_with_the_old_pair() {
                let (mut npu, id) = charged_npu();
                run_until(&npu, T1);
                assert_eq!(npu.update_cortical_area_leak(AREA, G_NEW), 1);
                run_until(&npu, T2);
                let at_t1 = brute_force_idle(CHARGE as f64, G as f64, C_OLD as f64, T1 - T0);
                assert_close(
                    membrane(&npu, id),
                    brute_force_idle(at_t1, G_NEW as f64, C_OLD as f64, T2 - T1),
                );
            }

            #[test]
            fn unchanged_constant_leak_write_leaves_membrane_untouched() {
                let (mut npu, id) = charged_npu();
                run_until(&npu, T1);
                let before = membrane(&npu, id);
                assert_eq!(npu.update_cortical_area_constant_leak(AREA, C_OLD), 1);
                assert_eq!(membrane(&npu, id), before);
            }

            #[test]
            fn negative_or_non_finite_constant_leak_is_rejected() {
                let (mut npu, id) = charged_npu();
                run_until(&npu, T1);
                let before = membrane(&npu, id);
                for bad in [-0.1_f32, f32::NAN, f32::INFINITY] {
                    assert_eq!(npu.update_cortical_area_constant_leak(AREA, bad), 0);
                }
                assert_eq!(membrane(&npu, id), before);
                run_until(&npu, T2);
                assert_close(
                    membrane(&npu, id),
                    brute_force_idle(CHARGE as f64, G as f64, C_OLD as f64, T2 - T0),
                );
            }

            #[test]
            fn area_creation_applies_the_default_constant_leak() {
                let mut npu = new_npu();
                npu.create_cortical_area_neurons(
                    AREA,
                    1,
                    1,
                    1,
                    1,
                    200.0,
                    0.0,
                    0.0,
                    0.0,
                    f32::MAX,
                    G,
                    C_OLD,
                    0.0,
                    0,
                    0,
                    1.0,
                    u16::MAX,
                    0,
                    true,
                )
                .unwrap();
                let id = NeuronId(npu.get_neurons_in_cortical_area(AREA)[0]);
                charge(&mut npu, id);
                run_until(&npu, T2);
                assert_close(
                    membrane(&npu, id),
                    brute_force_idle(CHARGE as f64, G as f64, C_OLD as f64, T2 - T0),
                );
            }

            #[test]
            fn batch_creation_applies_the_per_neuron_constant_leak() {
                let mut npu = new_npu();
                let (created, failed) = npu.add_neurons_batch(
                    vec![<$ty>::from_f32(200.0); 2],
                    vec![<$ty>::max_value(); 2],
                    vec![G; 2],
                    vec![0.0, C_OLD],
                    vec![<$ty>::zero(); 2],
                    vec![0; 2],
                    vec![0; 2],
                    vec![1.0; 2],
                    vec![u16::MAX; 2],
                    vec![0; 2],
                    vec![true; 2],
                    vec![AREA; 2],
                    vec![0, 1],
                    vec![0, 0],
                    vec![0, 0],
                );
                assert_eq!((created, failed.len()), (2, 0));
                let ids = npu.get_neurons_in_cortical_area(AREA);
                npu.inject_sensory_with_potentials(&[
                    (NeuronId(ids[0]), CHARGE),
                    (NeuronId(ids[1]), CHARGE),
                ]);
                npu.process_burst().unwrap();
                run_until(&npu, T2);
                assert_close(
                    membrane(&npu, NeuronId(ids[0])),
                    brute_force_idle(CHARGE as f64, G as f64, 0.0, T2 - T0),
                );
                assert_close(
                    membrane(&npu, NeuronId(ids[1])),
                    brute_force_idle(CHARGE as f64, G as f64, C_OLD as f64, T2 - T0),
                );
            }

            #[test]
            fn connectome_snapshot_round_trip_preserves_the_constant_leak() {
                let (npu, id) = charged_npu();
                let snapshot = npu.export_connectome();
                assert_eq!(snapshot.neurons.constant_leaks, vec![C_OLD]);
                let mut restored = new_npu();
                restored.apply_connectome_snapshot(&snapshot).unwrap();
                // The snapshot carries V as of its burst; the restored neuron keeps leaking
                // with the same constant leak from that burst on.
                let restored_at = restored.get_burst_count();
                run_until(&restored, restored_at + 4);
                assert_close(
                    membrane(&restored, id),
                    brute_force_idle(CHARGE as f64, G as f64, C_OLD as f64, 4),
                );
            }
        }
    };
}

constant_leak_tests!(f32_membrane, f32);
constant_leak_tests!(int8_membrane, INT8Value);

/// One neuron with threshold 1, no fractional leak and constant leak `c`; every burst carries
/// the input `drive`. Returns the bursts (1-based) at which it fired over `bursts` bursts.
fn firing_bursts(c: f32, drive: f32, bursts: u64) -> Vec<u64> {
    let mut storage = StdNeuronArray::<f32>::new(4);
    let idx = NeuronStorage::add_neuron(
        &mut storage,
        1.0,
        f32::MAX,
        0.0,
        c,
        0.0,
        0,
        0,
        1.0,
        u16::MAX,
        0,
        true,
        0,
        0,
        0,
        0,
    )
    .unwrap();
    let id = NeuronId(idx as u32);
    let mut sparse = ahash::AHashMap::new();
    let mut fired_at = Vec::new();
    for burst in 1..=bursts {
        let mut fcl = FireCandidateList::new();
        fcl.add_candidate(id, drive);
        let result = process_neural_dynamics(
            &fcl,
            None,
            None,
            None,
            &mut sparse,
            None,
            &mut storage,
            burst,
            false,
        )
        .unwrap();
        let fired = result.fire_queue.get_all_neuron_ids().contains(&id);
        if fired {
            fired_at.push(burst);
        }
        let mut fired_set = AHashSet::new();
        if fired {
            fired_set.insert(id.0);
        }
        finish_burst_refractory_period(&mut storage, &fired_set);
    }
    fired_at
}

/// Bursts between fires of a pacer with threshold `t`, constant input `i`, constant leak `c`.
/// After a reset the first input lands on an empty membrane (`c` has nothing to remove), then
/// every burst adds `i - c`, so the k-th input after a fire leaves `i + (k - 1) * (i - c)`.
fn analytic_isi(t: f64, i: f64, c: f64) -> u64 {
    1 + ((t - i) / (i - c)).ceil() as u64
}

#[test]
fn constant_leak_lengthens_the_inter_spike_interval_as_analysed() {
    let (threshold, drive) = (1.0_f64, 0.45_f64);
    for c in [0.0_f32, 0.05, 0.2, 0.3] {
        let fires = firing_bursts(c, drive as f32, 40);
        let expected = analytic_isi(threshold, drive, c as f64);
        assert!(fires.len() >= 3, "c={c}: {fires:?}");
        for pair in fires.windows(2) {
            assert_eq!(pair[1] - pair[0], expected, "c={c}: {fires:?}");
        }
    }
    let plain = firing_bursts(0.0, 0.45, 40);
    let leaky = firing_bursts(0.2, 0.45, 40);
    assert!(leaky[1] - leaky[0] > plain[1] - plain[0]);
}

#[test]
fn constant_leak_at_least_the_input_silences_the_neuron() {
    for c in [0.45_f32, 0.5, 2.0] {
        assert!(firing_bursts(c, 0.45, 200).is_empty(), "c={c}");
    }
    // Just below the input the neuron still reaches threshold, slowly.
    assert!(!firing_bursts(0.44, 0.45, 400).is_empty());
}

#[test]
fn constant_leak_does_not_touch_a_negative_membrane() {
    let mut storage = StdNeuronArray::<f32>::new(4);
    let idx = NeuronStorage::add_neuron(
        &mut storage,
        100.0,
        f32::MAX,
        0.0,
        0.3,
        0.0,
        0,
        0,
        1.0,
        u16::MAX,
        0,
        false, // negative input accumulates only when charge accumulation is off
        0,
        0,
        0,
        0,
    )
    .unwrap();
    let id = NeuronId(idx as u32);
    let mut sparse = ahash::AHashMap::new();
    let mut step = |storage: &mut StdNeuronArray<f32>, burst: u64, drive: f32| {
        let mut fcl = FireCandidateList::new();
        fcl.add_candidate(id, drive);
        process_neural_dynamics(
            &fcl,
            None,
            None,
            None,
            &mut sparse,
            None,
            storage,
            burst,
            false,
        )
        .unwrap();
        storage.membrane_potentials()[idx] + storage.membrane_fractions()[idx]
    };
    let first = step(&mut storage, 1, -0.5);
    assert!((first + 0.5).abs() < 1e-6, "first={first}");
    // Five idle bursts, then a small input: the membrane is still -0.5 + 0.1.
    assert!((step(&mut storage, 6, 0.1) + 0.4).abs() < 1e-6);
}
