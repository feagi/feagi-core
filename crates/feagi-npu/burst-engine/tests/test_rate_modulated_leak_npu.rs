// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0
//! NPU-level tests for the rate-modulated leak homeostat (`rate_modulated_leak.rs`).
//!
//! Each test builds a real `RustNPU`, registers the homeostat through
//! `sync_rate_modulated_leak_from_cortical_property`, drives bursts and reads the leak back
//! from neuron storage.

use feagi_npu_burst_engine::backend::CPUBackend;
use feagi_npu_burst_engine::{NeuronStateField, RustNPU};
use feagi_npu_neural::types::NeuronId;
use feagi_npu_runtime::StdRuntime;
use feagi_structures::genomic::cortical_area::{CoreCorticalType, CorticalID};
use serde_json::json;

type TestNpu = RustNPU<StdRuntime, f32, CPUBackend>;

const AREA: u32 = 10;
const BASE_LEAK: f32 = 0.1;

/// Build an NPU with one area (`AREA`) of `n` LIF neurons, leak `BASE_LEAK`, threshold 1.0.
fn make_npu(n: u32) -> (TestNpu, Vec<NeuronId>) {
    let mut npu = RustNPU::new(StdRuntime, CPUBackend::new(), 100, 1000, 10).unwrap();
    npu.register_cortical_area(0, CoreCorticalType::Death.to_cortical_id().as_base_64());
    npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());
    npu.register_cortical_area(
        AREA,
        CorticalID::try_from_bytes(b"chom0001")
            .unwrap()
            .as_base_64(),
    );
    let ids = (0..n)
        .map(|i| {
            npu.add_neuron(
                1.0,
                f32::MAX,
                BASE_LEAK,
                0.0,
                0.0,
                0,
                0,
                1.0,
                0,
                0,
                true,
                AREA,
                i,
                0,
                0,
            )
            .unwrap()
        })
        .collect();
    (npu, ids)
}

fn leak_of(npu: &TestNpu, id: NeuronId) -> f32 {
    npu.get_neuron_property_by_index(id.0 as usize, "leak_coefficient")
        .unwrap()
}

fn register(npu: &mut TestNpu, ids: &[NeuronId], target: f32) {
    let cfg = json!({
        "enabled": true,
        "target_firing_per_burst": target,
        "rate_ema_tau_bursts": 1.0,
        "gain": 1.0,
        "leak_min": 0.02,
        "leak_max": 0.5,
    });
    npu.sync_rate_modulated_leak_from_cortical_property(
        AREA,
        &cfg,
        BASE_LEAK,
        ids.iter().map(|n| n.0 as usize).collect(),
    );
}

fn fire_bursts(npu: &mut TestNpu, ids: &[NeuronId], bursts: usize) {
    for _ in 0..bursts {
        let pots: Vec<(NeuronId, f32)> = ids.iter().map(|&i| (i, 128.0)).collect();
        npu.inject_sensory_with_potentials(&pots);
        let r = npu.process_burst().unwrap();
        println!("burst {} fired {}", r.burst, r.neuron_count);
    }
}

/// (a) Without `configure_fire_ledger_window` the homeostat should still work.
#[test]
fn a_untracked_area_leak_rises_when_firing_above_target() {
    let (mut npu, ids) = make_npu(3);
    register(&mut npu, &ids, 0.0);
    // Deliberately no configure_fire_ledger_window.
    fire_bursts(&mut npu, &ids, 5);
    let leaks: Vec<f32> = ids.iter().map(|&i| leak_of(&npu, i)).collect();
    println!("untracked leaks after 5 firing bursts: {leaks:?}");
    for l in leaks {
        assert!(
            l > BASE_LEAK + 1e-4,
            "leak should rise above {BASE_LEAK}, got {l}"
        );
    }
}

/// (b) With ledger tracking, firing neurons raise leak.
#[test]
fn b_tracked_area_leak_rises_when_firing_above_target() {
    let (mut npu, ids) = make_npu(3);
    register(&mut npu, &ids, 0.0);
    npu.configure_fire_ledger_window(AREA, 1).unwrap();
    fire_bursts(&mut npu, &ids, 5);
    let leaks: Vec<f32> = ids.iter().map(|&i| leak_of(&npu, i)).collect();
    println!("tracked leaks after 5 firing bursts: {leaks:?}");
    for l in leaks {
        assert!(
            l > BASE_LEAK + 1e-4,
            "leak should rise above {BASE_LEAK}, got {l}"
        );
    }
}

/// (b) With ledger tracking, a silent area with target 0.5 drops toward leak_min (0.02).
#[test]
fn b_tracked_silent_area_leak_drops_toward_leak_min() {
    let (mut npu, ids) = make_npu(3);
    register(&mut npu, &ids, 0.5);
    npu.configure_fire_ledger_window(AREA, 1).unwrap();
    for _ in 0..5 {
        npu.process_burst().unwrap();
    }
    let leaks: Vec<f32> = ids.iter().map(|&i| leak_of(&npu, i)).collect();
    println!("tracked silent leaks after 5 bursts: {leaks:?}");
    for l in leaks {
        assert!(
            l < BASE_LEAK - 1e-4,
            "leak should drop below {BASE_LEAK}, got {l}"
        );
        assert!(
            (l - 0.02).abs() < 1e-3,
            "leak should reach leak_min 0.02, got {l}"
        );
    }
}

/// (c) A user leak edit through the bulk NPU update reseeds the homeostat: it survives the
/// next update burst as the new starting point (gain 0 keeps it exactly).
#[test]
fn c_bulk_leak_edit_with_homeostat_active() {
    let (mut npu, ids) = make_npu(3);
    let cfg = json!({
        "enabled": true,
        "target_firing_per_burst": 0.5,
        "rate_ema_tau_bursts": 1.0,
        "gain": 0.0,
        "leak_min": 0.02,
        "leak_max": 0.5,
    });
    npu.sync_rate_modulated_leak_from_cortical_property(
        AREA,
        &cfg,
        BASE_LEAK,
        ids.iter().map(|n| n.0 as usize).collect(),
    );
    npu.configure_fire_ledger_window(AREA, 1).unwrap();
    for _ in 0..3 {
        npu.process_burst().unwrap();
    }
    let n = npu.update_cortical_area_leak(AREA, 0.3);
    assert_eq!(n, 3);
    assert!((leak_of(&npu, ids[0]) - 0.3).abs() < 1e-6);
    npu.process_burst().unwrap();
    for &i in &ids {
        let after = leak_of(&npu, i);
        assert!(
            (after - 0.3).abs() < 1e-6,
            "edit should survive a burst, got {after}"
        );
    }
}

/// (c2) With gain > 0 the homeostat continues from the edited value, not from its old state.
#[test]
fn c2_leak_edit_is_new_starting_point_for_active_homeostat() {
    let (mut npu, ids) = make_npu(3);
    register(&mut npu, &ids, 0.5); // gain 1.0, silent neurons: leak falls by 0.5 per burst
    npu.configure_fire_ledger_window(AREA, 1).unwrap();
    for _ in 0..3 {
        npu.process_burst().unwrap();
    }
    npu.update_cortical_area_leak(AREA, 0.4);
    npu.process_burst().unwrap();
    let after = leak_of(&npu, ids[0]);
    // 0.4 + gain * (r_ema - target) is clamped to leak_min; it must not be a stale value > leak_max.
    assert!((0.02..=0.5).contains(&after), "got {after}");
}

/// Deleting an area removes it from the registry and the modulator engine's homeostat set.
#[test]
fn f_area_delete_clears_registry_and_modulator_set() {
    let (mut npu, ids) = make_npu(3);
    register(&mut npu, &ids, 0.5);
    npu.set_homeostatic_leak_areas([AREA].into_iter().collect());
    assert!(npu.has_rate_modulated_leak(AREA));
    assert!(npu.is_homeostatic_leak_area(AREA));
    npu.remove_rate_modulated_leak(AREA);
    assert!(!npu.has_rate_modulated_leak(AREA));
    assert!(!npu.is_homeostatic_leak_area(AREA));
}

/// Clearing the registry drops every area.
#[test]
fn g_clear_registry_drops_all_areas() {
    let (mut npu, ids) = make_npu(3);
    register(&mut npu, &ids, 0.5);
    assert!(npu.has_rate_modulated_leak(AREA));
    npu.clear_rate_modulated_leak();
    assert!(!npu.has_rate_modulated_leak(AREA));
}

/// (e) Removing the area from the registry stops all leak writes.
#[test]
fn e_removed_area_leak_unchanged() {
    let (mut npu, ids) = make_npu(3);
    register(&mut npu, &ids, 0.0);
    npu.configure_fire_ledger_window(AREA, 1).unwrap();
    npu.remove_rate_modulated_leak(AREA);
    fire_bursts(&mut npu, &ids, 3);
    for &i in &ids {
        let l = leak_of(&npu, i);
        assert!(
            (l - BASE_LEAK).abs() < 1e-6,
            "leak changed after removal: {l}"
        );
    }
}

// ---------------------------------------------------------------------------------------
// target_mode = "per_neuron"
// ---------------------------------------------------------------------------------------

const ARM_BURSTS: usize = 400;

fn per_neuron_cfg(epoch: u32) -> serde_json::Value {
    json!({
        "enabled": true,
        "target_mode": "per_neuron",
        "arm_bursts": ARM_BURSTS,
        "arm_tau_bursts": 100.0,
        "min_target_firing_per_burst": 0.01,
        "arm_epoch": epoch,
        "rate_ema_tau_bursts": 20.0,
        "gain": 0.02,
        "leak_min": 0.0,
        "leak_max": 0.9,
    })
}

fn register_per_neuron(npu: &mut TestNpu, ids: &[NeuronId], epoch: u32) {
    npu.sync_rate_modulated_leak_from_cortical_property(
        AREA,
        &per_neuron_cfg(epoch),
        BASE_LEAK,
        ids.iter().map(|n| n.0 as usize).collect(),
    );
    npu.configure_fire_ledger_window(AREA, 1).unwrap();
}

/// Drive each neuron with its own constant per-burst input for `bursts` bursts.
fn drive(npu: &mut TestNpu, ids: &[NeuronId], inputs: &[f32], bursts: usize) {
    for _ in 0..bursts {
        let pots: Vec<(NeuronId, f32)> = ids
            .iter()
            .zip(inputs)
            .filter(|(_, &p)| p > 0.0)
            .map(|(&i, &p)| (i, p))
            .collect();
        npu.inject_sensory_with_potentials(&pots);
        npu.process_burst().unwrap();
    }
}

fn column(npu: &TestNpu, field: NeuronStateField) -> Vec<f32> {
    npu.read_neuron_state_columns(AREA, &[field])
        .fields
        .remove(0)
        .1
        .into_iter()
        .map(|v| v.expect("area is registered"))
        .collect()
}

/// Arming sets each neuron's target to its own rate (no leak change), the silent neuron is not
/// regulated, and after a constant extra input the rate moves back toward the target.
#[test]
fn per_neuron_arms_to_own_rate_then_holds_under_added_input() {
    let (mut npu, ids) = make_npu(3);
    register_per_neuron(&mut npu, &ids, 0);
    drive(&mut npu, &ids, &[0.3, 0.0, 0.45], ARM_BURSTS);

    let ema = column(&npu, NeuronStateField::RateEma);
    let target = column(&npu, NeuronStateField::RateTarget);
    let reg = column(&npu, NeuronStateField::HomeostatRegulated);
    let leak = column(&npu, NeuronStateField::LeakCoefficient);
    println!("armed: ema {ema:?} target {target:?} regulated {reg:?} leak {leak:?}");
    // Each target is the neuron's own rate, not an area mean.
    assert!((target[0] - ema[0]).abs() < 0.05, "{target:?} vs {ema:?}");
    assert!((target[2] - ema[2]).abs() < 0.05, "{target:?} vs {ema:?}");
    assert!(
        target[0] > 0.15 && target[2] > target[0] + 0.03,
        "{target:?}"
    );
    assert_eq!(target[1], 0.0);
    assert_eq!(
        reg,
        vec![1.0, 0.5, 1.0],
        "silent neuron is one-sided by default"
    );
    // No leak adjustment while arming, and the silent neuron is never pinned.
    assert!(
        leak.iter().all(|&l| (l - BASE_LEAK).abs() < 1e-6),
        "{leak:?}"
    );

    // Constant extra input: rate jumps above the frozen target, then the leak pulls it back.
    drive(&mut npu, &ids, &[0.4, 0.0, 0.6], 50);
    let early = column(&npu, NeuronStateField::RateEma);
    drive(&mut npu, &ids, &[0.4, 0.0, 0.6], 600);
    let late = column(&npu, NeuronStateField::RateEma);
    let leak = column(&npu, NeuronStateField::LeakCoefficient);
    let target_after = column(&npu, NeuronStateField::RateTarget);
    println!("early {early:?} late {late:?} leak {leak:?}");
    assert_eq!(target_after, target, "targets stay frozen");
    for j in [0usize, 2] {
        assert!(
            early[j] > target[j] + 0.03,
            "disturbance raises rate: {early:?}"
        );
        assert!(
            (late[j] - target[j]).abs() < (early[j] - target[j]).abs() * 0.6,
            "neuron {j} rate should return toward target: early {early:?} late {late:?} target {target:?}"
        );
        assert!(leak[j] > BASE_LEAK + 0.01, "leak rose: {leak:?}");
    }
    assert!(
        (leak[1] - BASE_LEAK).abs() < 1e-6,
        "silent neuron leak stays at base: {leak:?}"
    );
}

/// A re-sync with the same `arm_epoch` keeps the armed targets; a new epoch restarts arming
/// from the base leak.
#[test]
fn per_neuron_rearm_resets() {
    let (mut npu, ids) = make_npu(2);
    register_per_neuron(&mut npu, &ids, 0);
    drive(&mut npu, &ids, &[0.3, 0.0], ARM_BURSTS);
    drive(&mut npu, &ids, &[0.5, 0.0], 200);
    let leak = column(&npu, NeuronStateField::LeakCoefficient);
    let target = column(&npu, NeuronStateField::RateTarget);
    assert!(
        leak[0] > BASE_LEAK + 0.005,
        "regulated leak moved: {leak:?}"
    );

    // Same epoch: parameters update, armed state kept.
    register_per_neuron(&mut npu, &ids, 0);
    assert_eq!(column(&npu, NeuronStateField::RateTarget), target);
    assert_eq!(column(&npu, NeuronStateField::HomeostatRegulated)[0], 1.0);

    // New epoch: arming restarts (not regulated), leaks go back to the base value.
    register_per_neuron(&mut npu, &ids, 1);
    drive(&mut npu, &ids, &[0.5, 0.0], 10);
    assert_eq!(
        column(&npu, NeuronStateField::HomeostatRegulated),
        vec![0.0, 0.0]
    );
    let leak = column(&npu, NeuronStateField::LeakCoefficient);
    assert!(
        leak.iter().all(|&l| (l - BASE_LEAK).abs() < 1e-6),
        "{leak:?}"
    );
    // It re-arms to the new input's own rate.
    drive(&mut npu, &ids, &[0.5, 0.0], ARM_BURSTS);
    let target2 = column(&npu, NeuronStateField::RateTarget);
    assert_eq!(
        column(&npu, NeuronStateField::HomeostatRegulated),
        vec![1.0, 0.5]
    );
    assert!(target2[0] > target[0] + 0.03, "{target2:?} vs {target:?}");
}

/// Area mode reports its single target and `regulated = 1` for every neuron.
#[test]
fn area_mode_reports_area_target_and_regulated() {
    let (mut npu, ids) = make_npu(2);
    register(&mut npu, &ids, 0.2);
    assert_eq!(column(&npu, NeuronStateField::RateTarget), vec![0.2, 0.2]);
    assert_eq!(
        column(&npu, NeuronStateField::HomeostatRegulated),
        vec![1.0, 1.0]
    );
}

// ---------------------------------------------------------------------------------------
// BUG 1 regression tests: disable resets per-neuron leaks to area base_leak
// ---------------------------------------------------------------------------------------

/// Enable the homeostat, drive per-neuron leaks away from BASE_LEAK via `remove_rate_modulated_leak`,
/// then verify every neuron's stored leak is reset to BASE_LEAK.
#[test]
fn disable_via_remove_resets_per_neuron_leaks_to_base_leak() {
    let (mut npu, ids) = make_npu(3);
    register(&mut npu, &ids, 0.0); // target 0: firing raises leak above BASE_LEAK
    npu.configure_fire_ledger_window(AREA, 1).unwrap();

    // Drive leaks away from BASE_LEAK by firing for many bursts.
    fire_bursts(&mut npu, &ids, 20);
    for &id in &ids {
        let l = leak_of(&npu, id);
        assert!(
            l > BASE_LEAK + 1e-4,
            "pre-condition: leak should be above BASE_LEAK before disable, got {l}"
        );
    }

    // Disable the homeostat.
    npu.remove_rate_modulated_leak(AREA);
    assert!(!npu.has_rate_modulated_leak(AREA));

    // Every neuron must be back at BASE_LEAK immediately after disable.
    for &id in &ids {
        let l = leak_of(&npu, id);
        assert!(
            (l - BASE_LEAK).abs() < 1e-6,
            "after remove_rate_modulated_leak: expected {BASE_LEAK}, got {l}"
        );
    }

    // Additional bursts must not change the leak (homeostat is gone).
    fire_bursts(&mut npu, &ids, 3);
    for &id in &ids {
        let l = leak_of(&npu, id);
        assert!(
            (l - BASE_LEAK).abs() < 1e-6,
            "after post-disable bursts: expected {BASE_LEAK}, got {l}"
        );
    }
}

/// Same as above but via sync_rate_modulated_leak_from_cortical_property with `enabled: false`.
#[test]
fn disable_via_sync_disabled_config_resets_per_neuron_leaks_to_base_leak() {
    let (mut npu, ids) = make_npu(3);
    register(&mut npu, &ids, 0.0);
    npu.configure_fire_ledger_window(AREA, 1).unwrap();

    fire_bursts(&mut npu, &ids, 20);
    for &id in &ids {
        let l = leak_of(&npu, id);
        assert!(l > BASE_LEAK + 1e-4, "pre-condition failed: {l}");
    }

    // Disable via sync with enabled=false — the same path used by the service on restore.
    let disabled_cfg = serde_json::json!({ "enabled": false });
    npu.sync_rate_modulated_leak_from_cortical_property(
        AREA,
        &disabled_cfg,
        BASE_LEAK,
        ids.iter().map(|n| n.0 as usize).collect(),
    );
    assert!(!npu.has_rate_modulated_leak(AREA));

    for &id in &ids {
        let l = leak_of(&npu, id);
        assert!(
            (l - BASE_LEAK).abs() < 1e-6,
            "after sync(disabled): expected {BASE_LEAK}, got {l}"
        );
    }
}

/// `gain: 0` keeps the homeostat REGISTERED (hold semantics): disabling it is not triggered,
/// so per-neuron leaks are NOT reset to base. Only an explicit disable/remove resets them.
#[test]
fn gain_zero_holds_leaks_and_does_not_reset_to_base() {
    let (mut npu, ids) = make_npu(2);
    // Drive leaks away first with gain=1.
    register(&mut npu, &ids, 0.0);
    npu.configure_fire_ledger_window(AREA, 1).unwrap();
    fire_bursts(&mut npu, &ids, 20);
    let driven_leak = leak_of(&npu, ids[0]);
    assert!(
        driven_leak > BASE_LEAK + 1e-4,
        "pre-condition: {driven_leak}"
    );

    // Switch to gain=0 (hold): still registered, leaks frozen at their current values.
    let hold_cfg = serde_json::json!({
        "enabled": true,
        "target_firing_per_burst": 0.0,
        "rate_ema_tau_bursts": 1.0,
        "gain": 0.0,
        "leak_min": 0.02,
        "leak_max": 0.5,
    });
    npu.sync_rate_modulated_leak_from_cortical_property(
        AREA,
        &hold_cfg,
        BASE_LEAK,
        ids.iter().map(|n| n.0 as usize).collect(),
    );
    assert!(
        npu.has_rate_modulated_leak(AREA),
        "gain=0 keeps the area registered"
    );

    // After gain=0 sync, per-neuron leaks are NOT reset to BASE_LEAK.
    let after_hold = leak_of(&npu, ids[0]);
    assert!(
        (after_hold - driven_leak).abs() < 1e-5,
        "gain=0 must not reset leaks: expected ~{driven_leak}, got {after_hold}"
    );
}

/// Calling update_cortical_area_leak with the same value as the stored base_leak (the
/// "restore to same value" case) correctly resets per-neuron leaks in storage even when
/// they were previously adjusted by the homeostat.
#[test]
fn set_leak_same_value_rewrites_per_neuron_leaks_when_homeostat_active() {
    let (mut npu, ids) = make_npu(3);
    register(&mut npu, &ids, 0.0);
    npu.configure_fire_ledger_window(AREA, 1).unwrap();

    fire_bursts(&mut npu, &ids, 20);
    for &id in &ids {
        let l = leak_of(&npu, id);
        assert!(l > BASE_LEAK + 1e-4, "pre-condition: {l}");
    }

    // Write BASE_LEAK to all neurons even though it is the same as the area's base_leak.
    let updated = npu.update_cortical_area_leak(AREA, BASE_LEAK);
    assert_eq!(updated, 3, "all neurons must be updated");

    for &id in &ids {
        let l = leak_of(&npu, id);
        assert!(
            (l - BASE_LEAK).abs() < 1e-6,
            "update_cortical_area_leak to same value must rewrite neuron storage: expected {BASE_LEAK}, got {l}"
        );
    }
}

// ---------------------------------------------------------------------------------------
// Edits to a modulated parameter become the new baseline (modulator engine cache refresh).
// ---------------------------------------------------------------------------------------

const DRIVER_AREA: u32 = 11;
const PULSE: f32 = 0.1;

use feagi_npu_burst_engine::modulator_engine::ModulatorBinding;
use feagi_npu_neural::types::NeuralValue;
use feagi_structures::genomic::ModulatorKind;

/// NPU with `n` neurons in `AREA` (threshold `threshold`, leak `BASE_LEAK`) and a driver
/// neuron whose firing scales `kind` on `AREA` by `1 + PULSE`.
fn modulated_npu<T: NeuralValue>(
    n: u32,
    threshold: f32,
    kind: ModulatorKind,
) -> (RustNPU<StdRuntime, T, CPUBackend>, Vec<NeuronId>, NeuronId) {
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
    let add = |npu: &mut RustNPU<StdRuntime, T, CPUBackend>, area: u32, x: u32| {
        npu.add_neuron(
            T::from_f32(threshold),
            T::from_f32(f32::MAX),
            BASE_LEAK,
            0.0,
            T::from_f32(0.0),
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
    let ids: Vec<NeuronId> = (0..n).map(|i| add(&mut npu, AREA, i)).collect();
    let driver = add(&mut npu, DRIVER_AREA, 0);
    npu.set_modulator_bindings(vec![ModulatorBinding {
        instance_id: "m".to_string(),
        kind,
        magnitude_percent: PULSE * 100.0,
        graded: false,
        full_scale_potential: 1.0,
        driver_cortical_idx: DRIVER_AREA,

        recency_window_bursts: None,
    }]);
    let mut subs = ahash::AHashMap::new();
    subs.insert(AREA, vec!["m".to_string()]);
    npu.set_modulator_area_subscriptions(subs);
    (npu, ids, driver)
}

fn prop<T: NeuralValue>(npu: &RustNPU<StdRuntime, T, CPUBackend>, id: NeuronId, name: &str) -> f32 {
    npu.get_neuron_property_by_index(id.0 as usize, name)
        .unwrap()
}

/// One burst in which the driver fires (a modulator pulse), then one burst without it.
/// Returns the property while the pulse is active and after it ends.
fn pulse<T: NeuralValue>(
    npu: &mut RustNPU<StdRuntime, T, CPUBackend>,
    driver: NeuronId,
    probe: NeuronId,
    name: &str,
) -> (f32, f32) {
    npu.inject_sensory_with_potentials(&[(driver, 128.0)]);
    npu.process_burst().unwrap();
    let during = prop(npu, probe, name);
    npu.process_burst().unwrap();
    npu.process_burst().unwrap();
    (during, prop(npu, probe, name))
}

/// Disabling a stepped homeostat and then editing the leak: the modulator must scale the
/// edited leak, not the value the homeostat had stepped to.
#[test]
fn leak_edit_after_homeostat_disable_becomes_modulator_baseline() {
    let (mut npu, ids, driver) = modulated_npu::<f32>(3, 1.0, ModulatorKind::Leak);
    register(&mut npu, &ids, 0.0);
    npu.configure_fire_ledger_window(AREA, 1).unwrap();
    for _ in 0..20 {
        let pots: Vec<(NeuronId, f32)> = ids.iter().map(|&i| (i, 128.0)).collect();
        npu.inject_sensory_with_potentials(&pots);
        npu.process_burst().unwrap();
    }
    let stepped = prop(&npu, ids[0], "leak_coefficient");
    assert!(
        stepped > BASE_LEAK + 1e-4,
        "pre-condition: stepped {stepped}"
    );

    npu.remove_rate_modulated_leak(AREA);
    let edited = 0.082;
    npu.update_cortical_area_leak(AREA, edited);

    let (during, after) = pulse(&mut npu, driver, ids[0], "leak_coefficient");
    assert!(
        (during - edited * (1.0 + PULSE)).abs() < 1e-5,
        "pulse should scale the edit: expected {}, got {during}",
        edited * (1.0 + PULSE)
    );
    assert!(
        (after - edited).abs() < 1e-6,
        "leak must return to the edit, got {after}"
    );
}

/// Threshold edit (integer value) then a pulse: baseline is the edit.
#[test]
fn threshold_edit_becomes_modulator_baseline() {
    let (mut npu, ids, driver) = modulated_npu::<f32>(2, 1.0, ModulatorKind::FiringThreshold);
    // One quiet burst captures the original threshold as the baseline.
    npu.process_burst().unwrap();
    npu.update_cortical_area_threshold(AREA, 5.0);
    let (during, after) = pulse(&mut npu, driver, ids[0], "threshold");
    assert!((during - 5.5).abs() < 1e-5, "expected 5.5, got {during}");
    assert!((after - 5.0).abs() < 1e-6, "expected 5.0, got {after}");
}

/// Same with a fractional threshold on f32 storage (fraction is always zero there).
#[test]
fn threshold_edit_with_fraction_f32() {
    let (mut npu, ids, driver) = modulated_npu::<f32>(2, 1.0, ModulatorKind::FiringThreshold);
    npu.process_burst().unwrap();
    npu.update_cortical_area_threshold(AREA, 5.5);
    let (during, after) = pulse(&mut npu, driver, ids[0], "threshold");
    assert!((during - 6.05).abs() < 1e-4, "expected 6.05, got {during}");
    assert!((after - 5.5).abs() < 1e-6, "expected 5.5, got {after}");
}

/// Probe: fractional threshold on INT8 storage, where level and fraction are stored apart.
/// Prints the measured values; asserts only that the pulse ends back on the edit.
#[test]
fn threshold_edit_with_fraction_int8_probe() {
    use feagi_npu_neural::types::INT8Value;
    let (mut npu, ids, driver) = modulated_npu::<INT8Value>(2, 1.0, ModulatorKind::FiringThreshold);
    npu.process_burst().unwrap();
    npu.update_cortical_area_threshold(AREA, 5.5);
    let edited = prop(&npu, ids[0], "threshold");
    let (during, after) = pulse(&mut npu, driver, ids[0], "threshold");
    println!("INT8 fractional threshold: edited {edited}, during pulse {during}, after {after}");
    assert!(
        (after - edited).abs() < 1e-5,
        "after {after} vs edit {edited}"
    );
}

/// Excitability edit then a pulse: baseline is the edit.
#[test]
fn excitability_edit_becomes_modulator_baseline() {
    let (mut npu, ids, driver) = modulated_npu::<f32>(2, 1.0, ModulatorKind::FiringProbability);
    npu.process_burst().unwrap();
    npu.update_cortical_area_excitability(AREA, 0.5);
    let (during, after) = pulse(&mut npu, driver, ids[0], "excitability");
    assert!((during - 0.55).abs() < 1e-5, "expected 0.55, got {during}");
    assert!((after - 0.5).abs() < 1e-6, "expected 0.5, got {after}");
}
