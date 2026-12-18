// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0
//! A leak write must not apply retroactively over a neuron's idle stretch.
//!
//! Each test charges one neuron at burst `T0`, leaves it idle, changes the leak at `T1`
//! through one write path, and reads the membrane at `T2`. The reading must equal
//! `V * (1 - g_old)^(T1 - T0) * (1 - g_new)^(T2 - T1)`.

use feagi_npu_burst_engine::backend::CPUBackend;
use feagi_npu_burst_engine::RustNPU;
use feagi_npu_neural::types::{INT8Value, NeuralValue, NeuronId};
use feagi_npu_runtime::StdRuntime;
use feagi_structures::genomic::cortical_area::CoreCorticalType;

const AREA: u32 = 10;
const CHARGE: f32 = 5.0;
const G_OLD: f32 = 0.1;
const G_NEW: f32 = 0.3;
const T0: u64 = 1;
const T1: u64 = 5;
const T2: u64 = 10;
const TOLERANCE: f32 = 1e-6;

fn expected_membrane() -> f32 {
    CHARGE * (1.0 - G_OLD).powi((T1 - T0) as i32) * (1.0 - G_NEW).powi((T2 - T1) as i32)
}

macro_rules! leak_write_tests {
    ($mod_name:ident, $ty:ty) => {
        mod $mod_name {
            use super::*;

            type TestNpu = RustNPU<StdRuntime, $ty, CPUBackend>;

            /// One neuron in `AREA` with leak `G_OLD`, charged by the input of burst `T0`.
            fn charged_npu() -> (TestNpu, NeuronId) {
                let mut npu = RustNPU::new(StdRuntime, CPUBackend::new(), 100, 1000, 10).unwrap();
                npu.register_cortical_area(
                    AREA,
                    CoreCorticalType::Death.to_cortical_id().as_base_64(),
                );
                let id = npu
                    .add_neuron(
                        <$ty>::from_f32(200.0),
                        <$ty>::max_value(),
                        G_OLD,
                        0.0,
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
                npu.inject_sensory_with_potentials(&[(id, CHARGE)]);
                npu.process_burst().unwrap();
                assert_eq!(npu.get_burst_count(), T0);
                (npu, id)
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

            fn leak(npu: &TestNpu, id: NeuronId) -> f32 {
                npu.get_neuron_property_by_index(id.0 as usize, "leak_coefficient")
                    .unwrap()
            }

            /// Change the leak at `T1` through `write`, then read the membrane at `T2`.
            fn membrane_after(write: impl FnOnce(&mut TestNpu, NeuronId)) -> f32 {
                let (mut npu, id) = charged_npu();
                run_until(&npu, T1);
                write(&mut npu, id);
                run_until(&npu, T2);
                assert_eq!(npu.get_burst_count(), T2);
                membrane(&npu, id)
            }

            fn assert_exact_decay(actual: f32) {
                let expected = expected_membrane();
                assert!(
                    (actual - expected).abs() < TOLERANCE,
                    "membrane {actual} != {expected}"
                );
            }

            #[test]
            fn update_neuron_leak_decays_idle_stretch_with_old_leak() {
                let v = membrane_after(|npu, id| {
                    assert!(npu.update_neuron_leak(id.0, G_NEW));
                });
                assert_exact_decay(v);
            }

            #[test]
            fn update_cortical_area_leak_decays_idle_stretch_with_old_leak() {
                let v = membrane_after(|npu, _| {
                    assert_eq!(npu.update_cortical_area_leak(AREA, G_NEW), 1);
                });
                assert_exact_decay(v);
            }

            #[test]
            fn batch_update_leak_coefficient_decays_idle_stretch_with_old_leak() {
                let v = membrane_after(|npu, id| {
                    assert_eq!(npu.batch_update_leak_coefficient(&[id.0], &[G_NEW]), 1);
                });
                assert_exact_decay(v);
            }

            #[test]
            fn unchanged_leak_write_leaves_membrane_untouched() {
                let (mut npu, id) = charged_npu();
                run_until(&npu, T1);
                let before = membrane(&npu, id);
                assert!(npu.update_neuron_leak(id.0, G_OLD));
                assert_eq!(membrane(&npu, id), before);
            }

            #[test]
            fn update_cortical_area_leak_clamps_to_unit_interval() {
                let (mut npu, id) = charged_npu();
                assert_eq!(npu.update_cortical_area_leak(AREA, 1.7), 1);
                assert_eq!(leak(&npu, id), 1.0);
                assert_eq!(npu.update_cortical_area_leak(AREA, -0.2), 1);
                assert_eq!(leak(&npu, id), 0.0);
            }
        }
    };
}

leak_write_tests!(f32_membrane, f32);
leak_write_tests!(int8_membrane, INT8Value);
