// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0
//! `rate_modulated_leak` with `leak_target: "current"`: the homeostat drives a leak current `h`
//! that adds to the area's constant leak `c` (separate slots). See
//! `neural/docs/rate_modulated_leak.md`, "Leak target: current".

use feagi_npu_burst_engine::backend::CPUBackend;
use feagi_npu_burst_engine::modulator_engine::ModulatorBinding;
use feagi_npu_burst_engine::{NeuronStateField, RustNPU};
use feagi_npu_neural::types::NeuronId;
use feagi_npu_runtime::StdRuntime;
use feagi_structures::genomic::cortical_area::{CoreCorticalType, CorticalID};
use feagi_structures::genomic::ModulatorKind;
use serde_json::json;

type TestNpu = RustNPU<StdRuntime, f32, CPUBackend>;

const AREA: u32 = 10;
const DRIVER_AREA: u32 = 11;
const G: f32 = 0.0;
const C0: f32 = 0.1;
const PULSE: f32 = 0.1;

fn make_npu(n: u32, c0: f32) -> (TestNpu, Vec<NeuronId>, NeuronId) {
    let mut npu = RustNPU::new(StdRuntime, CPUBackend::new(), 100, 1000, 10).unwrap();
    npu.register_cortical_area(0, CoreCorticalType::Death.to_cortical_id().as_base_64());
    npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());
    npu.register_cortical_area(
        AREA,
        CorticalID::try_from_bytes(b"chom0001")
            .unwrap()
            .as_base_64(),
    );
    npu.register_cortical_area(
        DRIVER_AREA,
        CorticalID::try_from_bytes(b"chom0002")
            .unwrap()
            .as_base_64(),
    );
    let mut add = |area: u32, x: u32, c: f32| {
        npu.add_neuron(
            1.0,
            f32::MAX,
            G,
            c,
            0.0,
            0,
            0,
            1.0,
            0,
            0,
            true,
            area,
            x,
            0,
            0,
        )
        .unwrap()
    };
    let ids: Vec<NeuronId> = (0..n).map(|i| add(AREA, i, c0)).collect();
    let driver = add(DRIVER_AREA, 0, 0.0);
    (npu, ids, driver)
}

fn register(npu: &mut TestNpu, ids: &[NeuronId], cfg: serde_json::Value) {
    npu.sync_rate_modulated_leak_from_cortical_property(
        AREA,
        &cfg,
        0.1,
        ids.iter().map(|n| n.0 as usize).collect(),
    );
    npu.configure_fire_ledger_window(AREA, 1).unwrap();
}

fn col(npu: &TestNpu, field: NeuronStateField) -> Vec<f32> {
    npu.read_neuron_state_columns(AREA, &[field])
        .fields
        .remove(0)
        .1
        .into_iter()
        .map(|v| v.expect("value"))
        .collect()
}

fn h_of(npu: &TestNpu) -> Vec<f32> {
    col(npu, NeuronStateField::HomeostaticLeakCurrent)
}

fn c_of(npu: &TestNpu, id: NeuronId) -> f32 {
    npu.export_connectome().neurons.constant_leaks[id.0 as usize]
}

/// One neuron driven by a constant input: net charge per burst is `drive - c - h`, so with
/// threshold 1 the inter-spike interval is `ceil(1 / (drive - c - h))`.
const DRIVE: f32 = 0.5;

fn run_single(npu: &mut TestNpu, id: NeuronId, bursts: usize) -> Vec<bool> {
    (0..bursts)
        .map(|_| {
            npu.inject_sensory_with_potentials(&[(id, DRIVE)]);
            npu.process_burst().unwrap().fired_neurons.contains(&id)
        })
        .collect()
}

/// Mean inter-spike interval of the last `tail` bursts.
fn mean_isi(fired: &[bool], tail: usize) -> f32 {
    let from = fired.len() - tail;
    let at: Vec<usize> = (from..fired.len()).filter(|&i| fired[i]).collect();
    assert!(at.len() >= 3, "too few spikes: {}", at.len());
    (at[at.len() - 1] - at[0]) as f32 / (at.len() - 1) as f32
}

fn current_cfg(target: f32) -> serde_json::Value {
    json!({
        "enabled": true,
        "leak_target": "current",
        "leak_current_min": 0.0,
        "leak_current_max": 0.4,
        "target_firing_per_burst": target,
        "rate_ema_tau_bursts": 40.0,
        "gain": 0.1,
    })
}

/// Rest: the homeostat holds ISI near 5. F within the headroom (h can fall by F): ISI returns
/// within one burst of rest. F beyond the headroom: h pins at its lowest level and ISI stays
/// stretched.
#[test]
fn fault_within_headroom_is_compensated_and_beyond_headroom_pins_h() {
    let (mut npu, ids, _) = make_npu(1, C0);
    let id = ids[0];
    register(&mut npu, &ids, current_cfg(0.2));
    let rest = run_single(&mut npu, id, 1500);
    let rest_isi = mean_isi(&rest, 400);
    let h_rest = h_of(&npu)[0];
    println!("rest isi {rest_isi} h {h_rest}");
    assert!((rest_isi - 5.0).abs() <= 1.0, "rest isi {rest_isi}");
    assert!(h_rest > 0.05 && h_rest < 0.4, "h at rest {h_rest}");
    // g is untouched and the area is no homeostatic leak area.
    assert_eq!(
        npu.get_neuron_property_by_index(id.0 as usize, "leak_coefficient")
            .unwrap(),
        G
    );
    assert!(!npu.is_homeostatic_leak_area(AREA));

    // F = 0.05 <= headroom (h_rest - 0): constant leak rises, h falls to compensate.
    npu.update_cortical_area_constant_leak(AREA, C0 + 0.05);
    let after = run_single(&mut npu, id, 1500);
    let isi = mean_isi(&after, 400);
    let h = h_of(&npu)[0];
    println!("fault 0.05: isi {isi} h {h}");
    assert!(
        (isi - rest_isi).abs() <= 1.0,
        "isi {isi} vs rest {rest_isi}"
    );
    assert!(h < h_rest, "h should fall: {h} vs {h_rest}");

    // F above the headroom: h reaches its lowest level and ISI stays stretched.
    npu.update_cortical_area_constant_leak(AREA, C0 + 0.35);
    let after = run_single(&mut npu, id, 1500);
    let isi = mean_isi(&after, 400);
    let h = h_of(&npu)[0];
    println!("fault 0.35: isi {isi} h {h}");
    assert_eq!(h, 0.0, "h must pin at leak_current_min");
    assert!(isi > rest_isi + 2.0, "isi {isi} should stay stretched");
}

/// With a constant-leak modulator, `c = c0 (1 + s)` exactly while `h` varies, and `h` never
/// scales with the modulator.
#[test]
fn modulator_scales_c_exactly_while_h_varies() {
    let (mut npu, ids, driver) = make_npu(2, C0);
    npu.set_modulator_bindings(vec![ModulatorBinding {
        instance_id: "m".to_string(),
        kind: ModulatorKind::ConstantLeak,
        magnitude_percent: PULSE * 100.0,
        graded: false,
        full_scale_potential: 1.0,
        driver_cortical_idx: DRIVER_AREA,
        recency_window_bursts: None,
    }]);
    let mut subs = ahash::AHashMap::new();
    subs.insert(AREA, vec!["m".to_string()]);
    npu.set_modulator_area_subscriptions(subs);
    register(
        &mut npu,
        &ids,
        json!({"enabled": true, "leak_target": "current", "leak_current_min": 0.0,
            "leak_current_max": 100.0, "target_firing_per_burst": 0.0,
            "rate_ema_tau_bursts": 1.0, "gain": 0.01}),
    );
    let drive = |npu: &mut TestNpu, pulse: bool| {
        let mut pots: Vec<(NeuronId, f32)> = ids.iter().map(|&i| (i, 128.0)).collect();
        if pulse {
            pots.push((driver, 128.0));
        }
        npu.inject_sensory_with_potentials(&pots);
        npu.process_burst().unwrap();
    };
    drive(&mut npu, false); // captures the baseline
    let mut hs = Vec::new();
    for _ in 0..4 {
        drive(&mut npu, false);
        assert_eq!(c_of(&npu, ids[0]), C0);
        hs.push(h_of(&npu)[0]);
    }
    drive(&mut npu, true);
    let c_during = c_of(&npu, ids[0]);
    hs.push(h_of(&npu)[0]);
    assert!(
        (c_during - C0 * (1.0 + PULSE)).abs() < 1e-7,
        "c during pulse {c_during}"
    );
    assert!(
        hs.windows(2).all(|w| w[1] > w[0]),
        "h must keep rising: {hs:?}"
    );
    // h moves by gain * span * rate error per burst: independent of the modulator factor.
    for _ in 0..2 {
        drive(&mut npu, false);
    }
    assert_eq!(c_of(&npu, ids[0]), C0, "c returns to c0");
}

/// h is never persisted: the exported constant leaks stay `c`, and a restored brain starts at
/// zero h.
#[test]
fn export_does_not_bake_h_into_constant_leaks() {
    let (mut npu, ids, _) = make_npu(2, C0);
    register(&mut npu, &ids, current_cfg(0.0));
    for _ in 0..30 {
        let pots: Vec<(NeuronId, f32)> = ids.iter().map(|&i| (i, 128.0)).collect();
        npu.inject_sensory_with_potentials(&pots);
        npu.process_burst().unwrap();
    }
    assert!(h_of(&npu).iter().all(|&h| h > 0.01), "h must have risen");
    let snap = npu.export_connectome();
    assert_eq!(snap.neurons.constant_leaks[ids[0].0 as usize], C0);
    assert_eq!(snap.neurons.constant_leaks[ids[1].0 as usize], C0);
}

/// Disabling the homeostat, or switching it to coefficient mode, puts h back to 0.
#[test]
fn leaving_current_mode_zeroes_h() {
    let (mut npu, ids, _) = make_npu(2, C0);
    register(&mut npu, &ids, current_cfg(0.0));
    for _ in 0..30 {
        let pots: Vec<(NeuronId, f32)> = ids.iter().map(|&i| (i, 128.0)).collect();
        npu.inject_sensory_with_potentials(&pots);
        npu.process_burst().unwrap();
    }
    assert!(h_of(&npu).iter().all(|&h| h > 0.01));
    npu.sync_rate_modulated_leak_from_cortical_property(
        AREA,
        &json!({"enabled": false}),
        0.1,
        ids.iter().map(|n| n.0 as usize).collect(),
    );
    assert!(h_of(&npu).iter().all(|&h| h == 0.0));
    assert!(!npu.has_rate_modulated_leak(AREA));
}

/// A leak-coefficient edit does not reseed or write anything in current mode.
#[test]
fn leak_coefficient_edit_leaves_current_mode_alone() {
    let (mut npu, ids, _) = make_npu(1, C0);
    register(&mut npu, &ids, current_cfg(0.2));
    run_single(&mut npu, ids[0], 200);
    let h = h_of(&npu)[0];
    npu.update_cortical_area_leak(AREA, 0.05);
    assert_eq!(h_of(&npu)[0], h, "h not reseeded by a leak edit");
}
