// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0
//! Reward-modulated STDP (R-STDP) integration tests.
//!
//! These tests exercise the unified plasticity loop with `PlasticityMode::RStdp`:
//!   - Eligibility traces accumulate on co-firing without committing weight.
//!   - End-of-burst commits scale by `R(t) = density(reward) - density(pain)`.
//!   - Trace decays each burst with `eligibility_decay_bursts`.
//!   - `PlasticityMode::Off` is a true no-op even on co-firing.
//!
//! Network topology (shared across tests):
//!   area 10: src   (3 LIF neurons)
//!   area 11: dst   (3 LIF neurons)
//!   area 12: reward detector (1 LIF neuron)
//!   area 13: punishment detector (1 LIF neuron)
//!
//! Plastic mapping is always 10→11 with one pre-existing src[0]→dst[0] synapse so we can
//! observe weight evolution without invoking the bidirectional synapse-creation path.

use feagi_npu_burst_engine::backend::CPUBackend;
use feagi_npu_burst_engine::modulator_engine::ModulatorBinding;
use feagi_npu_burst_engine::npu::{OneSidedFiring, PlasticityMode, StdpMappingParams};
use feagi_npu_burst_engine::RustNPU;
use feagi_npu_neural::types::{NeuronId, SynapticPsp, SynapticWeight};
use feagi_npu_neural::SynapseType;
use feagi_npu_runtime::StdRuntime;
use feagi_structures::genomic::cortical_area::{CoreCorticalType, CorticalID};
use feagi_structures::genomic::ModulatorKind;

type RstdpTestNetwork = (
    RustNPU<StdRuntime, f32, CPUBackend>,
    Vec<NeuronId>,
    Vec<NeuronId>,
    NeuronId,
    NeuronId,
);

/// Build a network with src(10), dst(11), reward(12), punishment(13) areas.
///
/// Returns (npu, src_neurons, dst_neurons, reward_neuron, pain_neuron).
fn create_rstdp_network() -> RstdpTestNetwork {
    let runtime = StdRuntime;
    let backend = CPUBackend::new();
    let mut npu = RustNPU::new(runtime, backend, 100, 1000, 10).unwrap();

    npu.register_cortical_area(0, CoreCorticalType::Death.to_cortical_id().as_base_64());
    npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

    npu.register_cortical_area(
        10,
        CorticalID::try_from_bytes(b"csrc0001")
            .unwrap()
            .as_base_64(),
    );
    npu.register_cortical_area(
        11,
        CorticalID::try_from_bytes(b"cdst0001")
            .unwrap()
            .as_base_64(),
    );
    npu.register_cortical_area(
        12,
        CorticalID::try_from_bytes(b"crew0001")
            .unwrap()
            .as_base_64(),
    );
    npu.register_cortical_area(
        13,
        CorticalID::try_from_bytes(b"cpun0001")
            .unwrap()
            .as_base_64(),
    );

    let mut src = Vec::new();
    let mut dst = Vec::new();
    for i in 0..3 {
        src.push(
            npu.add_neuron(
                1.0,
                f32::MAX,
                0.1,
                0.0,
                0.0,
                0,
                0,
                1.0,
                0,
                0,
                true,
                10,
                i,
                0,
                0,
            )
            .unwrap(),
        );
        dst.push(
            npu.add_neuron(
                1.0,
                f32::MAX,
                0.1,
                0.0,
                0.0,
                0,
                0,
                1.0,
                0,
                0,
                true,
                11,
                i,
                0,
                0,
            )
            .unwrap(),
        );
    }
    let reward = npu
        .add_neuron(
            1.0,
            f32::MAX,
            0.1,
            0.0,
            0.0,
            0,
            0,
            1.0,
            0,
            0,
            true,
            12,
            0,
            0,
            0,
        )
        .unwrap();
    let pain = npu
        .add_neuron(
            1.0,
            f32::MAX,
            0.1,
            0.0,
            0.0,
            0,
            0,
            1.0,
            0,
            0,
            true,
            13,
            0,
            0,
            0,
        )
        .unwrap();

    // Fire-ledger tracking: plasticity_window=1 needs depth≥1; reward/pain density needs depth≥1.
    npu.configure_fire_ledger_window(10, 1).unwrap();
    npu.configure_fire_ledger_window(11, 1).unwrap();
    npu.configure_fire_ledger_window(12, 1).unwrap();
    npu.configure_fire_ledger_window(13, 1).unwrap();

    npu.set_modulator_bindings(vec![
        ModulatorBinding {
            instance_id: "pleasure".to_string(),
            kind: ModulatorKind::Reward,
            magnitude_percent: 100.0,
            graded: false,
            full_scale_potential: 1.0,
            driver_cortical_idx: 12,

            recency_window_bursts: None,
        },
        ModulatorBinding {
            instance_id: "pain".to_string(),
            kind: ModulatorKind::Reward,
            magnitude_percent: -100.0,
            graded: false,
            full_scale_potential: 1.0,
            driver_cortical_idx: 13,

            recency_window_bursts: None,
        },
    ]);
    let group = npu.allocate_modulation_group(&["pleasure".to_string(), "pain".to_string()]);
    assert_eq!(group, 1, "reward group id is stable for these tests");

    (npu, src, dst, reward, pain)
}

/// Plastic mapping params with a default R-STDP shape; tests override mode/decay/sources.
fn rstdp_params(mode: PlasticityMode, eligibility_decay_bursts: u32) -> StdpMappingParams {
    StdpMappingParams {
        plasticity_window: 1,
        plasticity_constant: 4,
        ltp_multiplier: 2,
        ltd_multiplier: 1,
        bidirectional_stdp: false,
        associative_memory_mapping: false,
        synapse_psp: 100.0,
        synapse_type: SynapseType::Excitatory,
        synapse_delay_bursts: 1,
        plasticity_mode: mode,
        eligibility_decay_bursts,
        max_weight: f32::INFINITY,
        plasticity_eta: 1.0,
        modulation_group: 1,
        one_sided_firing: OneSidedFiring::Decrement,
    }
}

/// Add a single src[0]→dst[0] excitatory synapse with `initial_weight`.
///
/// PSP is set to 0.0 so propagated contribution (`weight * psp`) is always 0. This prevents
/// dst from firing on subsequent bursts via delayed propagation (the synapse delay is 1
/// burst, so a src fire at burst T would otherwise drive dst to threshold at burst T+1 and
/// trip an unintended LTD step). Plasticity itself still operates on `weight` directly, so
/// dropping PSP keeps the test focused on R-STDP weight-commit semantics.
///
/// `rebuild_synapse_index` ensures the propagation engine and STDP mapping index both pick
/// up the new edge. `register_stdp_mapping` rebuilds the mapping index again afterwards, so
/// callers may register the plastic mapping either before or after this call.
fn wire_test_synapse(
    npu: &mut RustNPU<StdRuntime, f32, CPUBackend>,
    src: NeuronId,
    dst: NeuronId,
    initial_weight: f32,
) {
    npu.add_synapse(
        src,
        dst,
        SynapticWeight(initial_weight),
        SynapticPsp(0.0),
        SynapseType::Excitatory,
        0,
        1,
    )
    .unwrap();
    npu.rebuild_synapse_index();
}

fn synapse_weight(npu: &RustNPU<StdRuntime, f32, CPUBackend>, src: NeuronId) -> f32 {
    let outgoing = npu.get_outgoing_synapses(src.0);
    assert_eq!(outgoing.len(), 1, "expected exactly one outgoing synapse");
    outgoing[0].1
}

/// A directional associative R-STDP mapping begins without synapses. Co-firing without reward
/// must not create an edge; positive reward gates its creation and later strengthening.
#[test]
fn test_associative_rstdp_synthesizes_and_updates_memory_to_non_memory_synapse() {
    const MEMORY_NEURON_ID_START: u32 = 50_000_000;
    let (mut npu, _src, dst, reward, _pain) = create_rstdp_network();
    let mut params = rstdp_params(PlasticityMode::RStdp, 10);
    params.associative_memory_mapping = true;
    npu.register_stdp_mapping(10, 11, params).unwrap();

    let source_memory_neuron = NeuronId(MEMORY_NEURON_ID_START + 10);
    let destination_neuron = dst[0];
    let second_source_memory_neuron = NeuronId(MEMORY_NEURON_ID_START + 11);
    npu.register_dynamic_neuron_mapping(
        source_memory_neuron.0,
        CorticalID::try_from_bytes(b"csrc0001").unwrap(),
    );
    npu.register_dynamic_neuron_mapping(
        second_source_memory_neuron.0,
        CorticalID::try_from_bytes(b"csrc0001").unwrap(),
    );
    npu.inject_memory_neuron_to_fcl_with_kind(
        source_memory_neuron.0,
        10,
        2.0,
        feagi_npu_burst_engine::fire_structures::FIRE_KIND_STDP_ELIGIBLE,
    );
    npu.inject_sensory_with_potentials(&[(destination_neuron, 128.0)]);
    npu.process_burst().unwrap();
    assert!(
        npu.get_outgoing_synapses(source_memory_neuron.0).is_empty(),
        "co-firing without reward must not create an associative R-STDP synapse"
    );

    npu.inject_memory_neuron_to_fcl_with_kind(
        second_source_memory_neuron.0,
        10,
        2.0,
        feagi_npu_burst_engine::fire_structures::FIRE_KIND_STDP_ELIGIBLE,
    );
    npu.inject_sensory_with_potentials(&[(destination_neuron, 128.0), (reward, 128.0)]);
    npu.process_burst().unwrap();
    // Reward from the previous burst is active now; co-fire again so synthesis sees it.
    npu.inject_memory_neuron_to_fcl_with_kind(
        second_source_memory_neuron.0,
        10,
        2.0,
        feagi_npu_burst_engine::fire_structures::FIRE_KIND_STDP_ELIGIBLE,
    );
    npu.inject_sensory_with_potentials(&[(destination_neuron, 128.0)]);
    npu.process_burst().unwrap();

    // Strengthening needs the learned link's own memory endpoint to fire; a different
    // memory neuron firing in the same area must not credit it.
    let initial_weight = synapse_weight(&npu, second_source_memory_neuron);
    assert!(
        initial_weight > 0.0,
        "co-firing with reward must create a forward associative synapse"
    );

    npu.inject_memory_neuron_to_fcl_with_kind(
        second_source_memory_neuron.0,
        10,
        2.0,
        feagi_npu_burst_engine::fire_structures::FIRE_KIND_STDP_ELIGIBLE,
    );
    npu.inject_sensory_with_potentials(&[(destination_neuron, 128.0), (reward, 128.0)]);
    npu.process_burst().unwrap();
    npu.inject_memory_neuron_to_fcl_with_kind(
        second_source_memory_neuron.0,
        10,
        2.0,
        feagi_npu_burst_engine::fire_structures::FIRE_KIND_STDP_ELIGIBLE,
    );
    npu.inject_sensory_with_potentials(&[(destination_neuron, 128.0)]);
    npu.process_burst().unwrap();

    let updated_weight = synapse_weight(&npu, second_source_memory_neuron);
    assert!(
        updated_weight > initial_weight,
        "co-firing with reward must strengthen the associative R-STDP synapse; initial={}, updated={}",
        initial_weight,
        updated_weight
    );
}

const CONSOLIDATION_MEMORY_START: u32 = 50_000_000;

/// Register one memory neuron per area (10 and 11) and fire both for one burst. When
/// `rewarded`, the reward driver also fires one burst earlier so its density is visible.
fn cofire_memory_pair(
    npu: &mut RustNPU<StdRuntime, f32, CPUBackend>,
    reward: NeuronId,
    rewarded: bool,
) -> (u32, u32) {
    use feagi_npu_burst_engine::fire_structures::FIRE_KIND_STDP_ELIGIBLE;
    let a = CONSOLIDATION_MEMORY_START + 1;
    let b = CONSOLIDATION_MEMORY_START + 2;
    npu.register_dynamic_neuron_mapping(a, CorticalID::try_from_bytes(b"csrc0001").unwrap());
    npu.register_dynamic_neuron_mapping(b, CorticalID::try_from_bytes(b"cdst0001").unwrap());
    for _ in 0..3 {
        npu.inject_memory_neuron_to_fcl_with_kind(a, 10, 2.0, FIRE_KIND_STDP_ELIGIBLE);
        npu.inject_memory_neuron_to_fcl_with_kind(b, 11, 2.0, FIRE_KIND_STDP_ELIGIBLE);
        if rewarded {
            npu.inject_sensory_with_potentials(&[(reward, 128.0)]);
        }
        npu.process_burst().unwrap();
    }
    (a, b)
}

/// Positive reward that commits associative LTP marks both memory endpoints for long-term
/// promotion; the mark is consumed by one drain.
#[test]
fn test_reward_gated_associative_ltp_marks_both_memory_endpoints() {
    let (mut npu, _src, _dst, reward, _pain) = create_rstdp_network();
    let mut params = rstdp_params(PlasticityMode::RStdp, 10);
    params.associative_memory_mapping = true;
    npu.register_stdp_mapping(10, 11, params).unwrap();
    let (a, b) = cofire_memory_pair(&mut npu, reward, true);
    assert_eq!(npu.get_outgoing_synapses(a).len(), 1, "synapse synthesized");
    let mut marked = npu.drain_reward_consolidated_memory_neurons();
    marked.sort_unstable();
    assert_eq!(marked, vec![a, b]);
    assert!(npu.drain_reward_consolidated_memory_neurons().is_empty());
}

/// Co-firing without reward creates nothing and marks nothing.
#[test]
fn test_reward_gated_associative_without_reward_does_not_mark() {
    let (mut npu, _src, _dst, reward, _pain) = create_rstdp_network();
    let mut params = rstdp_params(PlasticityMode::RStdp, 10);
    params.associative_memory_mapping = true;
    npu.register_stdp_mapping(10, 11, params).unwrap();
    let (a, _b) = cofire_memory_pair(&mut npu, reward, false);
    assert!(npu.get_outgoing_synapses(a).is_empty());
    assert!(npu.drain_reward_consolidated_memory_neurons().is_empty());
}

/// Negative reward (punishment driver only) marks nothing.
#[test]
fn test_reward_gated_associative_negative_reward_does_not_mark() {
    let (mut npu, _src, _dst, _reward, pain) = create_rstdp_network();
    let mut params = rstdp_params(PlasticityMode::RStdp, 10);
    params.associative_memory_mapping = true;
    npu.register_stdp_mapping(10, 11, params).unwrap();
    let (a, _b) = cofire_memory_pair(&mut npu, pain, true);
    assert!(npu.get_outgoing_synapses(a).is_empty());
    assert!(npu.drain_reward_consolidated_memory_neurons().is_empty());
}

/// Plain (not reward-gated) STDP associative mapping learns but does not consolidate.
#[test]
fn test_plain_stdp_associative_does_not_mark() {
    let (mut npu, _src, _dst, reward, _pain) = create_rstdp_network();
    let mut params = rstdp_params(PlasticityMode::Stdp, 0);
    params.associative_memory_mapping = true;
    params.modulation_group = 0;
    npu.register_stdp_mapping(10, 11, params).unwrap();
    let (a, _b) = cofire_memory_pair(&mut npu, reward, false);
    assert_eq!(
        npu.get_outgoing_synapses(a).len(),
        1,
        "plain STDP still learns"
    );
    assert!(npu.drain_reward_consolidated_memory_neurons().is_empty());
}

/// `PlasticityMode::Off` must not change weights, even on perfect co-firing.
#[test]
fn test_off_mode_is_no_op() {
    let (mut npu, src, dst, _reward, _pain) = create_rstdp_network();
    wire_test_synapse(&mut npu, src[0], dst[0], 5.0);

    let params = rstdp_params(PlasticityMode::Off, 0);
    npu.register_stdp_mapping(10, 11, params).unwrap();

    npu.inject_sensory_with_potentials(&[(src[0], 128.0), (dst[0], 128.0)]);
    npu.process_burst().unwrap();

    assert_eq!(
        synapse_weight(&npu, src[0]),
        5.0,
        "Off mode must leave weight untouched"
    );
}

/// R-STDP with no reward/pain firing accumulates a positive eligibility trace on co-firing
/// but commits zero weight change (R(t)=0).
#[test]
fn test_rstdp_no_reward_means_no_weight_change() {
    let (mut npu, src, dst, _reward, _pain) = create_rstdp_network();
    wire_test_synapse(&mut npu, src[0], dst[0], 5.0);

    let params = rstdp_params(PlasticityMode::RStdp, 10);
    npu.register_stdp_mapping(10, 11, params).unwrap();

    // Burst 1: src + dst co-fire, reward+pain silent. Trace builds, R(t)=0, weight unchanged.
    npu.inject_sensory_with_potentials(&[(src[0], 128.0), (dst[0], 128.0)]);
    npu.process_burst().unwrap();

    assert_eq!(
        synapse_weight(&npu, src[0]),
        5.0,
        "Without reward, R-STDP must not commit weight change"
    );
}

/// R-STDP with a delayed reward: build a trace on burst 1, then fire the reward detector on
/// burst 2 → weight grows by ~ decay_factor * delta_plus. Validates eligibility persistence
/// and end-of-burst R(t) modulation.
#[test]
fn test_rstdp_delayed_reward_commits_weight() {
    let (mut npu, src, dst, reward, _pain) = create_rstdp_network();
    wire_test_synapse(&mut npu, src[0], dst[0], 5.0);

    let decay_bursts = 10u32;
    let params = rstdp_params(PlasticityMode::RStdp, decay_bursts);
    npu.register_stdp_mapping(10, 11, params).unwrap();

    // Burst 1: src+dst co-fire, reward silent.
    npu.inject_sensory_with_potentials(&[(src[0], 128.0), (dst[0], 128.0)]);
    npu.process_burst().unwrap();
    assert_eq!(
        synapse_weight(&npu, src[0]),
        5.0,
        "burst 1: trace builds but no reward yet"
    );

    // Burst 2 stores the reward. Burst 3 commits it after a second decay.
    npu.inject_sensory_with_potentials(&[(reward, 128.0)]);
    npu.process_burst().unwrap();
    npu.process_burst().unwrap();

    let w_after = synapse_weight(&npu, src[0]);
    assert!(
        w_after > 5.0,
        "reward should drive positive weight commit, got {}",
        w_after
    );

    // Sanity: commit cannot exceed delta_plus * R (R = 1.0 with single reward neuron firing).
    // delta_plus = plasticity_constant * ltp_multiplier = 4 * 2 = 8. Decay over 1 burst at
    // tau=10 leaves trace ≈ 8 * exp(-1/10) ≈ 7.24. So expected delta ≈ 7.24, weight ≈ 12.24.
    // Reward fired on burst 2 is visible to STDP on burst 3, so the trace decays twice.
    let expected_delta = 8.0_f32 * (-2.0_f32 / decay_bursts as f32).exp();
    let observed_delta = w_after - 5.0;
    assert!(
        (observed_delta - expected_delta).abs() < 0.1,
        "expected weight delta near {}, got {}",
        expected_delta,
        observed_delta
    );
}

/// `plasticity_eta` scales the weight commit `w += eta * R * e` without changing trace build-up.
/// At `0.5`, the first reward commit should be half the `eta = 1.0` reference.
#[test]
fn test_rstdp_plasticity_eta_scales_weight_commit() {
    let (mut npu, src, dst, reward, _pain) = create_rstdp_network();
    wire_test_synapse(&mut npu, src[0], dst[0], 5.0);

    let decay_bursts = 10u32;
    let mut params = rstdp_params(PlasticityMode::RStdp, decay_bursts);
    params.plasticity_eta = 0.5;
    npu.register_stdp_mapping(10, 11, params).unwrap();

    npu.inject_sensory_with_potentials(&[(src[0], 128.0), (dst[0], 128.0)]);
    npu.process_burst().unwrap();
    npu.inject_sensory_with_potentials(&[(reward, 128.0)]);
    npu.process_burst().unwrap();
    npu.process_burst().unwrap();

    let w_eta = synapse_weight(&npu, src[0]) - 5.0;
    let expected_full = 8.0_f32 * (-2.0_f32 / decay_bursts as f32).exp();
    assert!(
        (w_eta - 0.5 * expected_full).abs() < 0.1,
        "eta=0.5 should halve the weight delta; got {}, expected ~{}",
        w_eta,
        0.5 * expected_full
    );
}

/// Punishment area firing produces R(t) < 0 → weight decreases despite co-firing.
#[test]
fn test_rstdp_punishment_drives_negative_weight_change() {
    let (mut npu, src, dst, _reward, pain) = create_rstdp_network();
    wire_test_synapse(&mut npu, src[0], dst[0], 20.0);

    let params = rstdp_params(PlasticityMode::RStdp, 10);
    npu.register_stdp_mapping(10, 11, params).unwrap();

    // Burst 1: src+dst co-fire, no reward/pain.
    npu.inject_sensory_with_potentials(&[(src[0], 128.0), (dst[0], 128.0)]);
    npu.process_burst().unwrap();
    assert_eq!(synapse_weight(&npu, src[0]), 20.0);

    // Burst 2: pain fires. R(t) = 0 - 1.0 = -1.0; trace is positive → negative weight delta.
    npu.inject_sensory_with_potentials(&[(pain, 128.0)]);
    npu.process_burst().unwrap();
    npu.process_burst().unwrap();

    let w_after = synapse_weight(&npu, src[0]);
    assert!(
        w_after < 20.0,
        "punishment should reduce weight, got {}",
        w_after
    );
}

/// Pleasure and punishment that fire together cancel: R(t) = density(reward) - density(pain) = 0,
/// so no weight change even with a positive eligibility trace.
#[test]
fn test_rstdp_balanced_reward_and_punishment_zero_change() {
    let (mut npu, src, dst, reward, pain) = create_rstdp_network();
    wire_test_synapse(&mut npu, src[0], dst[0], 5.0);

    let params = rstdp_params(PlasticityMode::RStdp, 10);
    npu.register_stdp_mapping(10, 11, params).unwrap();

    // Burst 1: build trace.
    npu.inject_sensory_with_potentials(&[(src[0], 128.0), (dst[0], 128.0)]);
    npu.process_burst().unwrap();
    assert_eq!(synapse_weight(&npu, src[0]), 5.0);

    // Burst 2: equal reward and pain density (both 1-neuron areas, both fire fully).
    npu.inject_sensory_with_potentials(&[(reward, 128.0), (pain, 128.0)]);
    npu.process_burst().unwrap();
    npu.process_burst().unwrap();

    assert_eq!(
        synapse_weight(&npu, src[0]),
        5.0,
        "Balanced reward and punishment must net to zero weight change"
    );
}

/// Trace decay: a long delay between trace formation and reward yields a smaller commit than
/// an immediate one. Compares weight delta after 1 vs 5 silent bursts of separation.
#[test]
fn test_rstdp_trace_decay_reduces_late_commit() {
    fn run(silent_bursts: usize) -> f32 {
        let (mut npu, src, dst, reward, _pain) = create_rstdp_network();
        wire_test_synapse(&mut npu, src[0], dst[0], 5.0);
        let params = rstdp_params(PlasticityMode::RStdp, 5);
        npu.register_stdp_mapping(10, 11, params).unwrap();

        // Build trace.
        npu.inject_sensory_with_potentials(&[(src[0], 128.0), (dst[0], 128.0)]);
        npu.process_burst().unwrap();

        // Let trace decay across silent bursts.
        for _ in 0..silent_bursts {
            npu.process_burst().unwrap();
        }

        // Apply reward.
        npu.inject_sensory_with_potentials(&[(reward, 128.0)]);
        npu.process_burst().unwrap();
        npu.process_burst().unwrap();

        synapse_weight(&npu, src[0]) - 5.0
    }

    let early = run(0); // 1 burst of decay (the reward burst itself)
    let late = run(4); // 5 bursts of decay before the reward burst

    assert!(early > 0.0, "early reward must commit a positive delta");
    assert!(late > 0.0, "late reward must still commit a positive delta");
    assert!(
        late < early,
        "late commit must be smaller than early commit (decay): early={}, late={}",
        early,
        late
    );
}

/// Verifies that `eligibility_decay_bursts == 0` makes R-STDP trace fully reset each burst —
/// meaning it behaves like classic STDP with R(t) modulation but no temporal credit assignment.
/// Without persistent traces, a delayed reward cannot commit anything (trace was wiped).
#[test]
fn test_rstdp_zero_decay_means_no_temporal_credit() {
    let (mut npu, src, dst, reward, _pain) = create_rstdp_network();
    wire_test_synapse(&mut npu, src[0], dst[0], 5.0);

    let params = rstdp_params(PlasticityMode::RStdp, 0);
    npu.register_stdp_mapping(10, 11, params).unwrap();

    // Burst 1: build trace via co-fire (no reward).
    npu.inject_sensory_with_potentials(&[(src[0], 128.0), (dst[0], 128.0)]);
    npu.process_burst().unwrap();

    // Burst 2: reward fires alone. Trace was wiped at start of this burst (decay=0) → R*0 = 0.
    npu.inject_sensory_with_potentials(&[(reward, 128.0)]);
    npu.process_burst().unwrap();

    assert_eq!(
        synapse_weight(&npu, src[0]),
        5.0,
        "Zero-decay R-STDP must lose pre-reward eligibility"
    );
}

/// Wireheading lint check 1: register a plastic mapping that declares area 12 as the
/// reward source, then attempt to register a second plastic mapping whose destination is
/// area 12. The second registration must fail.
#[test]
fn test_wireheading_rejects_plastic_input_into_reward_area() {
    let (mut npu, src, dst, reward, _pain) = create_rstdp_network();
    wire_test_synapse(&mut npu, src[0], dst[0], 5.0);

    // First mapping: 10 -> 11, declares 12 (reward) and 13 (pain) as protected.
    let p1 = rstdp_params(PlasticityMode::RStdp, 10);
    npu.register_stdp_mapping(10, 11, p1).unwrap();

    // Second mapping: 10 -> 12 with plain STDP. dst=12 is protected -> must reject.
    let p2 = rstdp_params(PlasticityMode::Stdp, 0);
    let err = npu
        .register_stdp_mapping(10, 12, p2)
        .expect_err("expected wireheading rejection for plastic mapping into reward area");
    let msg = format!("{}", err);
    assert!(
        msg.contains("Wireheading"),
        "error must explicitly mention wireheading, got: {}",
        msg
    );

    // The reward area neuron is still inert in this assertion; we only care about registration.
    let _ = reward;
}

/// Wireheading lint check 2: register a plain plastic mapping that targets area 12 first,
/// then attempt to declare area 12 as a reward source on a *different* plastic mapping. The
/// declaration must fail because area 12 already receives plastic input.
#[test]
fn test_wireheading_rejects_protected_area_with_existing_plastic_input() {
    let (mut npu, src, dst, _reward, _pain) = create_rstdp_network();
    wire_test_synapse(&mut npu, src[0], dst[0], 5.0);

    // First mapping: 10 -> 12 with plain STDP. Area 12 is now plastic-input.
    let p1 = rstdp_params(PlasticityMode::Stdp, 0);
    npu.register_stdp_mapping(10, 12, p1).unwrap();

    // Second mapping: 10 -> 11, R-STDP, declares 12 as reward source -> must reject.
    let p2 = rstdp_params(PlasticityMode::RStdp, 10);
    let err = npu
        .register_stdp_mapping(10, 11, p2)
        .expect_err("expected wireheading rejection for declaring already-plastic dst as reward");
    let msg = format!("{}", err);
    assert!(
        msg.contains("Wireheading"),
        "error must explicitly mention wireheading, got: {}",
        msg
    );
}

/// Off-mode mappings are exempt from the wireheading lint: a mapping with plasticity_mode=Off
/// pointing into a reward source area is the legitimate hard-wired detector path itself.
#[test]
fn test_wireheading_allows_off_mode_input_into_reward_area() {
    let (mut npu, src, dst, _reward, _pain) = create_rstdp_network();
    wire_test_synapse(&mut npu, src[0], dst[0], 5.0);

    // Mapping declaring area 12 as reward source.
    let p1 = rstdp_params(PlasticityMode::RStdp, 10);
    npu.register_stdp_mapping(10, 11, p1).unwrap();

    // Off-mode mapping into the reward area. This represents the hard-wired sensor->detector
    // path that builds the reward signal and must be allowed.
    let p2 = rstdp_params(PlasticityMode::Off, 0);
    npu.register_stdp_mapping(10, 12, p2)
        .expect("Off-mode mapping into reward area must be allowed");
}

/// `max_weight` clamps positive R-STDP commits at the configured ceiling. Drives sustained
/// pre-post co-firing with continuous reward and verifies the synaptic weight saturates at
/// `max_weight` rather than growing without bound. Regression for the runaway-PSP postmortem
/// (cartpole motor weights reached ~5.4M before the clamp existed; see
/// feagi-mcp/docs/FAQ.md "My motor PSPs are saturating to millions").
#[test]
fn test_rstdp_max_weight_clamps_runaway_potentiation() {
    let (mut npu, src, dst, reward, _pain) = create_rstdp_network();
    wire_test_synapse(&mut npu, src[0], dst[0], 5.0);

    let cap: f32 = 7.5;
    let mut params = rstdp_params(PlasticityMode::RStdp, 10);
    params.max_weight = cap;
    npu.register_stdp_mapping(10, 11, params).unwrap();

    // Drive 50 bursts of co-fire + reward. With delta_plus=8 and decay=10 the steady-state
    // trace is ≈ 8/(1-exp(-1/10)) ≈ 84 per burst; without a clamp the weight would grow into
    // the thousands. Clamp must hold the weight at exactly `cap` instead.
    for _ in 0..50 {
        npu.inject_sensory_with_potentials(&[(src[0], 128.0), (dst[0], 128.0), (reward, 128.0)]);
        npu.process_burst().unwrap();
    }

    let w_final = synapse_weight(&npu, src[0]);
    assert!(
        (w_final - cap).abs() < 1e-4,
        "max_weight must clamp positive growth at cap={}, got w_final={}",
        cap,
        w_final
    );
}

/// `max_weight = f32::INFINITY` (the default) preserves the legacy unbounded-growth behaviour
/// so existing genomes round-trip cleanly through the new code path. Mirrors the "delayed
/// reward commits weight" regression but adds an explicit infinity cap to confirm the
/// .min(f32::INFINITY) edge case behaves as identity.
#[test]
fn test_rstdp_max_weight_infinity_preserves_legacy_growth() {
    let (mut npu, src, dst, reward, _pain) = create_rstdp_network();
    wire_test_synapse(&mut npu, src[0], dst[0], 5.0);

    let mut params = rstdp_params(PlasticityMode::RStdp, 10);
    params.max_weight = f32::INFINITY;
    npu.register_stdp_mapping(10, 11, params).unwrap();

    // Single co-fire burst, then a reward burst (matches existing
    // test_rstdp_delayed_reward_commits_weight scenario).
    npu.inject_sensory_with_potentials(&[(src[0], 128.0), (dst[0], 128.0)]);
    npu.process_burst().unwrap();
    npu.inject_sensory_with_potentials(&[(reward, 128.0)]);
    npu.process_burst().unwrap();
    npu.process_burst().unwrap();

    let w_after = synapse_weight(&npu, src[0]);
    assert!(
        w_after > 5.0,
        "infinity cap must allow weight to grow as in the legacy path, got {}",
        w_after
    );

    // Same expected_delta computation as test_rstdp_delayed_reward_commits_weight (delta_plus
    // = 4 * 2 = 8, two bursts of decay at tau=10).
    let expected_delta = 8.0_f32 * (-2.0_f32 / 10.0_f32).exp();
    let observed_delta = w_after - 5.0;
    assert!(
        (observed_delta - expected_delta).abs() < 0.1,
        "infinity cap must not perturb growth magnitude: expected ≈ {}, got {}",
        expected_delta,
        observed_delta
    );
}

/// `max_weight` is a one-sided ceiling: punishment / LTD must still be able to drive the
/// weight all the way to 0 even when a clamp is configured. Regression for the case where a
/// naïve clamp implementation would also clamp the lower bound.
#[test]
fn test_rstdp_max_weight_does_not_block_punishment_to_zero() {
    let (mut npu, src, dst, _reward, pain) = create_rstdp_network();
    wire_test_synapse(&mut npu, src[0], dst[0], 20.0);

    let mut params = rstdp_params(PlasticityMode::RStdp, 10);
    params.max_weight = 50.0; // Well above starting weight; clamp inactive on this path.
    npu.register_stdp_mapping(10, 11, params).unwrap();

    // Burst 1: build a positive trace via co-fire (no reward, no pain).
    npu.inject_sensory_with_potentials(&[(src[0], 128.0), (dst[0], 128.0)]);
    npu.process_burst().unwrap();
    assert_eq!(synapse_weight(&npu, src[0]), 20.0);

    // Drive sustained pain. R(t) = -1 each burst and the trace is positive, so commits are
    // negative. Floor must remain 0.0; the clamp must not interfere.
    for _ in 0..50 {
        npu.inject_sensory_with_potentials(&[(pain, 128.0)]);
        npu.process_burst().unwrap();
    }

    let w_final = synapse_weight(&npu, src[0]);
    assert!(
        (0.0..1.0).contains(&w_final),
        "punishment must drive weight toward 0 even with max_weight set; got {}",
        w_final
    );
}

/// Punishment against a negative (LTD) trace must never potentiate. One-sided firing (src
/// only) builds `e < 0`; with `R < 0` the raw product `eta * R * e` is positive, which the
/// commit guard must discard. Regression for punishment-only mappings saturating at
/// `max_weight`.
#[test]
fn test_rstdp_punishment_against_ltd_trace_never_potentiates() {
    let (mut npu, src, dst, _reward, pain) = create_rstdp_network();
    wire_test_synapse(&mut npu, src[0], dst[0], 20.0);

    let mut params = rstdp_params(PlasticityMode::RStdp, 10);
    params.max_weight = 1000.0;
    npu.register_stdp_mapping(10, 11, params).unwrap();
    let _ = dst;

    // Source fires alone, every burst, while pain is active: trace goes negative (LTD).
    for _ in 0..50 {
        npu.inject_sensory_with_potentials(&[(src[0], 128.0), (pain, 128.0)]);
        npu.process_burst().unwrap();
        let w = synapse_weight(&npu, src[0]);
        assert!(w <= 20.0, "punishment must never raise a weight, got {}", w);
    }
}

/// `ltp_multiplier = 0` disables potentiation: with positive reward, co-firing may not raise
/// the weight (LTP step 0) and one-sided firing may only depress, never raise, it.
#[test]
fn test_rstdp_zero_ltp_multiplier_never_increases_weight() {
    let (mut npu, src, dst, reward, _pain) = create_rstdp_network();
    wire_test_synapse(&mut npu, src[0], dst[0], 20.0);

    let mut params = rstdp_params(PlasticityMode::RStdp, 10);
    params.ltp_multiplier = 0;
    npu.register_stdp_mapping(10, 11, params).unwrap();

    for i in 0..30 {
        // Alternate co-firing and one-sided firing, always with reward present.
        let mut inputs = vec![(src[0], 128.0), (reward, 128.0)];
        if i % 2 == 0 {
            inputs.push((dst[0], 128.0));
        }
        npu.inject_sensory_with_potentials(&inputs);
        npu.process_burst().unwrap();
        let w = synapse_weight(&npu, src[0]);
        assert!(w <= 20.0, "ltp_multiplier=0 must not potentiate, got {}", w);
    }
}

/// Fire the given memory neurons (area, id) for `bursts` bursts; when `driver` is set it
/// also fires every burst so its modulator density is visible.
fn fire_memory_group(
    npu: &mut RustNPU<StdRuntime, f32, CPUBackend>,
    neurons: &[(u32, u32)],
    driver: Option<NeuronId>,
    bursts: usize,
) {
    use feagi_npu_burst_engine::fire_structures::FIRE_KIND_STDP_ELIGIBLE;
    for _ in 0..bursts {
        for &(area, id) in neurons {
            npu.inject_memory_neuron_to_fcl_with_kind(id, area, 2.0, FIRE_KIND_STDP_ELIGIBLE);
        }
        if let Some(d) = driver {
            npu.inject_sensory_with_potentials(&[(d, 128.0)]);
        }
        npu.process_burst().unwrap();
    }
}

/// Reward-gated associative mapping with two learned memory-neuron links, A->c0 and B->c1.
/// Returns (npu, reward, pain, [a, c0, b, c1]) after both links were learned.
fn learned_pair_of_links() -> (
    RustNPU<StdRuntime, f32, CPUBackend>,
    NeuronId,
    NeuronId,
    [u32; 4],
) {
    let (mut npu, _src, _dst, reward, pain) = create_rstdp_network();
    let mut params = rstdp_params(PlasticityMode::RStdp, 10);
    params.associative_memory_mapping = true;
    npu.register_stdp_mapping(10, 11, params).unwrap();
    let a = CONSOLIDATION_MEMORY_START + 1;
    let c0 = CONSOLIDATION_MEMORY_START + 2;
    let b = CONSOLIDATION_MEMORY_START + 3;
    let c1 = CONSOLIDATION_MEMORY_START + 4;
    for id in [a, b] {
        npu.register_dynamic_neuron_mapping(id, CorticalID::try_from_bytes(b"csrc0001").unwrap());
    }
    for id in [c0, c1] {
        npu.register_dynamic_neuron_mapping(id, CorticalID::try_from_bytes(b"cdst0001").unwrap());
    }
    fire_memory_group(&mut npu, &[(10, a), (11, c0)], Some(reward), 3);
    fire_memory_group(&mut npu, &[], None, 12);
    fire_memory_group(&mut npu, &[(10, b), (11, c1)], Some(reward), 3);
    fire_memory_group(&mut npu, &[], None, 12);
    assert_eq!(npu.get_outgoing_synapses(a).len(), 1, "A->c0 learned");
    assert_eq!(npu.get_outgoing_synapses(b).len(), 1, "B->c1 learned");
    (npu, reward, pain, [a, c0, b, c1])
}

fn learned_weight(npu: &RustNPU<StdRuntime, f32, CPUBackend>, src: u32, dst: u32) -> f32 {
    npu.get_outgoing_synapses(src)
        .iter()
        .find(|s| s.0 == dst)
        .unwrap_or_else(|| panic!("synapse {src}->{dst} missing"))
        .1
}

/// Punishing only A and c0 lowers A->c0 and leaves the unrelated learned B->c1 untouched.
#[test]
fn test_learned_memory_link_punishment_does_not_leak_to_unrelated_link() {
    let (mut npu, _reward, pain, [a, c0, b, c1]) = learned_pair_of_links();
    let (ac0_before, bc1_before) = (learned_weight(&npu, a, c0), learned_weight(&npu, b, c1));
    fire_memory_group(&mut npu, &[(10, a), (11, c0)], Some(pain), 3);
    let (ac0_after, bc1_after) = (learned_weight(&npu, a, c0), learned_weight(&npu, b, c1));
    assert!(
        ac0_after < ac0_before,
        "punished link must drop: {ac0_before} -> {ac0_after}"
    );
    assert_eq!(
        bc1_after, bc1_before,
        "link whose endpoints never fired must not change"
    );
    assert_eq!(npu.get_outgoing_synapses(a).len(), 1, "no A->c1 created");
}

/// Rewarding only A and c0 raises A->c0 and leaves the unrelated learned B->c1 untouched.
#[test]
fn test_learned_memory_link_reward_does_not_leak_to_unrelated_link() {
    let (mut npu, reward, _pain, [a, c0, b, c1]) = learned_pair_of_links();
    let (ac0_before, bc1_before) = (learned_weight(&npu, a, c0), learned_weight(&npu, b, c1));
    fire_memory_group(&mut npu, &[(10, a), (11, c0)], Some(reward), 3);
    let (ac0_after, bc1_after) = (learned_weight(&npu, a, c0), learned_weight(&npu, b, c1));
    assert!(
        ac0_after > ac0_before,
        "rewarded link must rise: {ac0_before} -> {ac0_after}"
    );
    assert_eq!(
        bc1_after, bc1_before,
        "link whose endpoints never fired must not change"
    );
}

// ---------------------------------------------------------------------------------------------
// Event-count trace and sign-table commit: `w += eta * R * e * step`, with `e` counting events
// (+1 co-firing, -1 one-sided firing) and `step` = LTP / LTD per the sign table. Exact numbers
// use decay 0 (trace reset every burst), constant 1 and eta 1, so LTP step = ltp, LTD step = ltd.
// ---------------------------------------------------------------------------------------------

/// Fire `driver` alone in burst N (sets R for burst N+1), then co-fire src[0] and dst[0] in
/// burst N+1. Returns the synapse weight change.
fn drive_then_cofire(ltp: i8, ltd: i8, driver_is_pain: bool, associative: bool) -> f32 {
    let (mut npu, src, dst, reward, pain) = create_rstdp_network();
    let initial = 20.0_f32;
    if associative {
        npu.add_synapse(
            src[0],
            dst[0],
            SynapticWeight(initial),
            SynapticPsp(0.0),
            SynapseType::Excitatory,
            feagi_npu_neural::synapse::SYNAPSE_EDGE_ASSOCIATIVE_MEMORY,
            1,
        )
        .unwrap();
        npu.rebuild_synapse_index();
    } else {
        wire_test_synapse(&mut npu, src[0], dst[0], initial);
    }
    let mut params = rstdp_params(PlasticityMode::RStdp, 0);
    params.plasticity_constant = 1;
    params.ltp_multiplier = ltp;
    params.ltd_multiplier = ltd;
    params.associative_memory_mapping = associative;
    npu.register_stdp_mapping(10, 11, params).unwrap();

    let driver = if driver_is_pain { pain } else { reward };
    npu.inject_sensory_with_potentials(&[(driver, 128.0)]);
    npu.process_burst().unwrap();
    assert_eq!(synapse_weight(&npu, src[0]), initial, "driver burst alone");

    npu.inject_sensory_with_potentials(&[(src[0], 128.0), (dst[0], 128.0)]);
    npu.process_burst().unwrap();
    synapse_weight(&npu, src[0]) - initial
}

#[test]
fn test_rstdp_punished_cofiring_falls_by_ltd() {
    assert_eq!(drive_then_cofire(2, 1, true, false), -1.0);
}

#[test]
fn test_rstdp_punishment_works_with_ltp_zero() {
    assert_eq!(drive_then_cofire(0, 1, true, false), -1.0);
}

#[test]
fn test_rstdp_ltd_zero_disables_punishment() {
    assert_eq!(drive_then_cofire(2, 0, true, false), 0.0);
}

#[test]
fn test_rstdp_rewarded_cofiring_rises_by_ltp() {
    assert_eq!(drive_then_cofire(2, 1, false, false), 2.0);
}

#[test]
fn test_associative_punished_cofiring_falls_by_ltd() {
    assert_eq!(drive_then_cofire(2, 1, true, true), -1.0);
}

#[test]
fn test_associative_punishment_works_with_ltp_zero() {
    assert_eq!(drive_then_cofire(0, 1, true, true), -1.0);
}

#[test]
fn test_associative_ltd_zero_disables_punishment() {
    assert_eq!(drive_then_cofire(2, 0, true, true), 0.0);
}

/// With decay > 0 and LTD > 0, a co-firing burst followed by a one-sided burst nearly cancels
/// the event count (e = decay - 1, about -0.1 at 10 bursts), so a later reward commits only a
/// tiny LTD step and never potentiates. Pins the known shift of the trace toward depression.
#[test]
fn test_rstdp_cofire_then_one_sided_leaves_no_potentiation_for_reward() {
    let (mut npu, src, dst, reward, _pain) = create_rstdp_network();
    wire_test_synapse(&mut npu, src[0], dst[0], 20.0);
    let mut params = rstdp_params(PlasticityMode::RStdp, 10);
    params.plasticity_constant = 1;
    npu.register_stdp_mapping(10, 11, params).unwrap();

    npu.inject_sensory_with_potentials(&[(src[0], 128.0), (dst[0], 128.0)]);
    npu.process_burst().unwrap();
    npu.inject_sensory_with_potentials(&[(src[0], 128.0)]);
    npu.process_burst().unwrap();
    assert_eq!(synapse_weight(&npu, src[0]), 20.0, "no reward yet");

    npu.inject_sensory_with_potentials(&[(reward, 128.0)]);
    npu.process_burst().unwrap();
    npu.process_burst().unwrap();
    let delta = synapse_weight(&npu, src[0]) - 20.0;
    assert!(delta <= 0.0, "reward must not potentiate, got {delta}");
    assert!(delta > -0.2, "net event count is near zero, got {delta}");
}

/// Trace of the single test synapse (the first one added, index 0).
fn trace_of(npu: &RustNPU<StdRuntime, f32, CPUBackend>) -> f32 {
    npu.get_synapse_eligibility_trace(0)
        .expect("test synapse index 0 exists")
}

/// One-sided firing lowers the trace by 1 under `Decrement` and leaves it unchanged under
/// `Ignore`; co-firing adds 1 under both. Decay 0 resets the trace each burst, so each burst's
/// value is exactly its own event.
#[test]
fn test_one_sided_firing_trace_update() {
    for (policy, one_sided_expected) in [
        (OneSidedFiring::Decrement, -1.0_f32),
        (OneSidedFiring::Ignore, 0.0_f32),
    ] {
        let (mut npu, src, dst, _reward, _pain) = create_rstdp_network();
        wire_test_synapse(&mut npu, src[0], dst[0], 5.0);
        let mut params = rstdp_params(PlasticityMode::RStdp, 0);
        params.one_sided_firing = policy;
        npu.register_stdp_mapping(10, 11, params).unwrap();

        npu.inject_sensory_with_potentials(&[(src[0], 128.0), (dst[0], 128.0)]);
        npu.process_burst().unwrap();
        assert_eq!(trace_of(&npu), 1.0, "{policy:?}: co-fire adds 1");

        npu.inject_sensory_with_potentials(&[(src[0], 128.0)]);
        npu.process_burst().unwrap();
        assert_eq!(
            trace_of(&npu),
            one_sided_expected,
            "{policy:?}: source-only burst"
        );

        npu.inject_sensory_with_potentials(&[(dst[0], 128.0)]);
        npu.process_burst().unwrap();
        assert_eq!(
            trace_of(&npu),
            one_sided_expected,
            "{policy:?}: destination-only burst"
        );
    }
}

/// Reward after a co-fire followed by interleaved one-sided bursts: `Decrement` drives the
/// trace negative (no potentiation), `Ignore` keeps the co-fire credit (potentiates). Reward
/// with a positive trace still goes through `delta_plus`; with `Ignore`, R < 0 on the same
/// trace depresses via `delta_minus` (commit rules unchanged).
#[test]
fn test_one_sided_firing_commit_with_reward_and_punishment() {
    let run = |policy: OneSidedFiring, driver_is_pain: bool| -> f32 {
        let (mut npu, src, dst, reward, pain) = create_rstdp_network();
        wire_test_synapse(&mut npu, src[0], dst[0], 20.0);
        let mut params = rstdp_params(PlasticityMode::RStdp, 10);
        params.plasticity_constant = 1;
        params.one_sided_firing = policy;
        npu.register_stdp_mapping(10, 11, params).unwrap();

        npu.inject_sensory_with_potentials(&[(src[0], 128.0), (dst[0], 128.0)]);
        npu.process_burst().unwrap();
        for _ in 0..3 {
            npu.inject_sensory_with_potentials(&[(src[0], 128.0)]);
            npu.process_burst().unwrap();
        }
        assert_eq!(synapse_weight(&npu, src[0]), 20.0, "no reward yet");

        let driver = if driver_is_pain { pain } else { reward };
        npu.inject_sensory_with_potentials(&[(driver, 128.0)]);
        npu.process_burst().unwrap();
        npu.process_burst().unwrap();
        synapse_weight(&npu, src[0]) - 20.0
    };

    let decrement = run(OneSidedFiring::Decrement, false);
    assert!(
        decrement <= 0.0,
        "decrement must not potentiate, got {decrement}"
    );
    let ignore = run(OneSidedFiring::Ignore, false);
    assert!(
        ignore > 0.0,
        "ignore keeps the co-fire credit, got {ignore}"
    );
    // Commit rules are unchanged: punishment on a positive trace applies LTD.
    let ignore_pain = run(OneSidedFiring::Ignore, true);
    assert!(
        ignore_pain < 0.0,
        "R<0 with e>0 depresses, got {ignore_pain}"
    );
}

// ---- learning_rate factor <= 0 is a full stop ----

const LEARNING_STOP_BURSTS: usize = 24;

/// Add a `synaptic.learning_rate` -100% instance driven by a new neuron and return that neuron
/// with the modulation group `[extra_ids..., "stop"]`. Firing the neuron in a burst drives the
/// group's learning factor to 0 from the next burst on.
fn add_learning_stop(
    npu: &mut RustNPU<StdRuntime, f32, CPUBackend>,
    with_reward: bool,
) -> (NeuronId, u16) {
    npu.register_cortical_area(
        14,
        CorticalID::try_from_bytes(b"cstp0001")
            .unwrap()
            .as_base_64(),
    );
    let stopper = npu
        .add_neuron(
            1.0,
            f32::MAX,
            0.1,
            0.0,
            0.0,
            0,
            0,
            1.0,
            0,
            0,
            true,
            14,
            0,
            0,
            0,
        )
        .unwrap();
    npu.configure_fire_ledger_window(14, 1).unwrap();
    let mut bindings = vec![ModulatorBinding {
        instance_id: "stop".to_string(),
        kind: ModulatorKind::LearningRate,
        magnitude_percent: -100.0,
        graded: false,
        full_scale_potential: 1.0,
        driver_cortical_idx: 14,

        recency_window_bursts: None,
    }];
    let mut ids = vec!["stop".to_string()];
    if with_reward {
        bindings.push(ModulatorBinding {
            instance_id: "pleasure".to_string(),
            kind: ModulatorKind::Reward,
            magnitude_percent: 100.0,
            graded: false,
            full_scale_potential: 1.0,
            driver_cortical_idx: 12,

            recency_window_bursts: None,
        });
        ids.push("pleasure".to_string());
    }
    npu.set_modulator_bindings(bindings);
    let group = npu.allocate_modulation_group(&ids);
    assert!(group > 0);
    (stopper, group)
}

/// Run R-STDP co-firing with reward for many bursts; `stopped` fires the stop driver each burst.
/// Returns (weight, trace, synapse count).
fn run_rstdp_learning_stop(stopped: bool) -> (f32, f32, usize) {
    let (mut npu, src, dst, reward, _pain) = create_rstdp_network();
    let (stopper, group) = add_learning_stop(&mut npu, true);
    wire_test_synapse(&mut npu, src[0], dst[0], 5.0);
    let mut params = rstdp_params(PlasticityMode::RStdp, 10);
    params.modulation_group = group;
    npu.register_stdp_mapping(10, 11, params).unwrap();
    if stopped {
        // The factor is committed at the end of a burst and read in the next one.
        npu.inject_sensory_with_potentials(&[(stopper, 128.0)]);
        npu.process_burst().unwrap();
    }
    assert!(npu.set_synapse_eligibility_trace(0, 0.7));
    for _ in 0..LEARNING_STOP_BURSTS {
        let mut drive = vec![(src[0], 128.0), (dst[0], 128.0), (reward, 128.0)];
        if stopped {
            drive.push((stopper, 128.0));
        }
        npu.inject_sensory_with_potentials(&drive);
        npu.process_burst().unwrap();
    }
    (
        synapse_weight(&npu, src[0]),
        npu.get_synapse_eligibility_trace(0).unwrap(),
        npu.get_synapse_count(),
    )
}

#[test]
fn test_learning_rate_factor_zero_stops_rstdp_commit_and_traces() {
    let (w, trace, count) = run_rstdp_learning_stop(true);
    assert_eq!(w, 5.0, "weight must not move at learning factor 0");
    assert_eq!(
        trace, 0.7,
        "trace must be neither built, committed nor decayed"
    );
    assert_eq!(count, 1, "synapse count must not change");

    let (w_ctl, trace_ctl, _) = run_rstdp_learning_stop(false);
    assert!(w_ctl > 5.0, "control must learn, got {w_ctl}");
    assert_ne!(trace_ctl, 0.7, "control trace must move");
}

/// Plain-STDP associative mapping: no synapse synthesis and no trace work at factor 0.
fn run_assoc_learning_stop(stopped: bool) -> (usize, usize) {
    use feagi_npu_burst_engine::fire_structures::FIRE_KIND_STDP_ELIGIBLE;
    let (mut npu, _src, dst, _reward, _pain) = create_rstdp_network();
    let (stopper, group) = add_learning_stop(&mut npu, false);
    let mut params = rstdp_params(PlasticityMode::Stdp, 10);
    params.associative_memory_mapping = true;
    params.modulation_group = group;
    npu.register_stdp_mapping(10, 11, params).unwrap();
    let a = CONSOLIDATION_MEMORY_START + 21;
    npu.register_dynamic_neuron_mapping(a, CorticalID::try_from_bytes(b"csrc0001").unwrap());
    let before = npu.get_synapse_count();
    if stopped {
        npu.inject_sensory_with_potentials(&[(stopper, 128.0)]);
        npu.process_burst().unwrap();
    }
    for _ in 0..LEARNING_STOP_BURSTS {
        npu.inject_memory_neuron_to_fcl_with_kind(a, 10, 2.0, FIRE_KIND_STDP_ELIGIBLE);
        let mut drive = vec![(dst[0], 128.0)];
        if stopped {
            drive.push((stopper, 128.0));
        }
        npu.inject_sensory_with_potentials(&drive);
        npu.process_burst().unwrap();
    }
    (
        npu.get_outgoing_synapses(a).len(),
        npu.get_synapse_count() - before,
    )
}

#[test]
fn test_learning_rate_factor_zero_stops_associative_synthesis() {
    assert_eq!(run_assoc_learning_stop(true), (0, 0));
    let (outgoing, added) = run_assoc_learning_stop(false);
    assert!(outgoing >= 1 && added >= 1, "control must synthesize");
}

/// Detailed synapse reads expose the packed edge flags (associative-memory edge) and the
/// modulation group alongside the existing tuple fields.
#[test]
fn test_detailed_synapse_reads_report_edge_flags_and_modulation_group() {
    use feagi_npu_neural::synapse::edge_flags::SYNAPSE_EDGE_ASSOCIATIVE_MEMORY;
    let (mut npu, _src, _dst, reward, _pain) = create_rstdp_network();
    let mut params = rstdp_params(PlasticityMode::RStdp, 10);
    params.associative_memory_mapping = true;
    npu.register_stdp_mapping(10, 11, params).unwrap();
    let (a, b) = cofire_memory_pair(&mut npu, reward, true);

    let out = npu.get_outgoing_synapses_detailed(a);
    assert_eq!(out.len(), 1, "associative synapse synthesized");
    assert_eq!(out[0].0, b);
    assert_eq!(
        out[0].4 & SYNAPSE_EDGE_ASSOCIATIVE_MEMORY,
        SYNAPSE_EDGE_ASSOCIATIVE_MEMORY
    );
    assert_eq!(out[0].5, 0, "unstamped synapse is in modulation group 0");
    // Same synapse, same order as the tuple read.
    let plain = npu.get_outgoing_synapses(a);
    assert_eq!((plain[0].0, plain[0].1), (out[0].0, out[0].1));

    npu.stamp_synapse_modulation_group(0, usize::MAX / 2, 3);
    let out = npu.get_outgoing_synapses_detailed(a);
    assert_eq!(out[0].5, 3, "stamped modulation group is reported");
    let inc = npu.get_incoming_synapses_detailed(b);
    assert_eq!(inc.len(), 1);
    assert_eq!(inc[0].0, a);
    assert_eq!(
        inc[0].4 & SYNAPSE_EDGE_ASSOCIATIVE_MEMORY,
        SYNAPSE_EDGE_ASSOCIATIVE_MEMORY
    );
    assert_eq!(inc[0].5, 3);
}
