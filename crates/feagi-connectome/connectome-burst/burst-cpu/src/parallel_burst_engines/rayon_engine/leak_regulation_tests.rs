//! The self-tuning leak of the legacy model in the engine: what each neuron keeps of it is in the neuron's own data

use super::connectome::RayonConnectome;
use super::firing::NEURONS_PER_GROUP;
use super::memory_limit::bytes_per_spike_train;
use super::plastic_synapses_tests::{add_area_with, area_neurogenesis_with, new_engine, run_burst, Engine};
use crate::neuron_model_dynamics::feagi_legacy::leak_regulation::{
    current_leak, homeostat_burst, leak_homeostat, new_leak_state, step_leak_homeostat,
};
use crate::shared_structs::PerNeuronUbiquitousFlags;
use burst_basis::burst_engine::BurstEngine;
use burst_basis::connectome_editing::{ConnectomeEditCorticalAreaProperties, ConnectomeEditEnum};
use burst_basis::connectome_reshaping::{ConnectomeReshapeStepCorticalAreaResize, ResizeMemories};
use connectome_basis::neuron_models::model_basis::model_data::{NeuronModelEditableCorticalProperties, NeuronModelUniversalCorticalProperties};
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, EngineNeuronIndex};
use connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::{
    LeakHomeostat, LeakHomeostatSettings, LeakNeuronState, LeakRule, LeakSetPoint, LeakTarget, SilentNeurons,
};
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use connectome_basis::neuron_models::neuron_models::{NMEnum, NMKind};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_basis::neurons::CorticalAreaNeuronPotential;
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::prelude::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};

type Model = NMFeagiLegacyQuantStandard32Bit;
type LeakState = LeakNeuronState<Model>;
type Area<FIQ> = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;

/// The edit that gives an area of the legacy model this constant leak and homeostat, and leaves the rest of it as it is
pub(super) fn leak_edit<FIQ: FeagiIndexQuantization>(
    data: &RayonConnectome<FIQ>,
    area: Area<FIQ>,
    constant_leak: f32,
    homeostat: Option<LeakHomeostatSettings<NMFeagiLegacyQuantStandard32Bit>>,
) -> ConnectomeEditCorticalAreaProperties<FIQ> {
    let table = data.table_cortical.cortical_lookups.get(area).unwrap();
    let element = data.cortical_model_data.feagi_legacy_32_bit.get(table.model_cortical_quant_start).unwrap();
    let mut cortical_properties = element.properties.clone();
    cortical_properties.constant_leak = CorticalAreaNeuronPotential::new(constant_leak);
    cortical_properties.homeostat = homeostat;
    let universal_properties = NeuronModelUniversalCorticalProperties {
        cortical_level_psp: element.cortical_level_psp,
        is_psp_uniform: table.cortical_flags.property_is_psp_uniform(),
        is_psp_using_neuron_potential: table.cortical_flags.property_is_psp_using_neuron_potential(),
    };
    let properties = NeuronModelEditableCorticalProperties { universal_properties, cortical_properties, cortical_variance: element.variance.clone() };
    ConnectomeEditCorticalAreaProperties {
        engine_cortical_index: area,
        new_properties: NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties)),
    }
}

/// The homeostat of an area and what one of its neurons keeps of it, with the number of the bursts the area has had. None for an area
/// without a homeostat
fn kept<FIQ: FeagiIndexQuantization>(data: &RayonConnectome<FIQ>, area: Area<FIQ>, neuron: usize) -> Option<(LeakHomeostat<Model>, LeakState, u64)> {
    let table = data.table_cortical.cortical_lookups.get(area)?;
    if !matches!(table.neuron_model_quant_identifier, NMKind::FeagiLegacy(_)) {
        return None;
    }
    let element = data.cortical_model_data.feagi_legacy_32_bit.get(table.model_cortical_quant_start)?;
    let homeostat = leak_homeostat(&element.properties.homeostat?, element.properties.leak_coefficient.deref()).ok()?;
    let index = table.model_neuron_quant_start.quant_to_usize() + neuron;
    let state = data.neuron_model_data.feagi_legacy_32_bit.store()[index].internal.leak_state;
    let bursts = element.internal.leak_bursts;
    // Before its first burst a neuron has yet to be started
    let state = if bursts > 0 { state } else { new_leak_state(&homeostat) };
    Some((homeostat, state, bursts))
}

/// As `neuron_state`, with the last burst taken in as the neuron does it in the next one
pub(super) fn state_after_last_burst<FIQ: FeagiIndexQuantization>(data: &RayonConnectome<FIQ>, area: Area<FIQ>, neuron: usize) -> Option<(f32, f32)> {
    let (homeostat, mut state, bursts) = kept(data, area, neuron)?;
    let leak = if bursts > 0 {
        let table = data.table_cortical.cortical_lookups.get(area)?;
        let word = table.first_group.quant_to_usize() + neuron / NEURONS_PER_GROUP;
        let fired = data.firing.fired().store()[word] >> (neuron % NEURONS_PER_GROUP) & 1 == 1;
        step_leak_homeostat::<Model>(&homeostat, &homeostat_burst(&homeostat, bursts), &mut state, fired)
    } else {
        current_leak::<Model>(&homeostat, &homeostat_burst(&homeostat, 0), &state)
    };
    Some((state.average.deref(), leak))
}

/// The firing average and the driven leak of one neuron, as of the burst before the last: it takes a burst in during the next one
pub(super) fn neuron_state<FIQ: FeagiIndexQuantization>(data: &RayonConnectome<FIQ>, area: Area<FIQ>, neuron: usize) -> Option<(f32, f32)> {
    let (homeostat, state, bursts) = kept(data, area, neuron)?;
    let burst = homeostat_burst(&homeostat, bursts.saturating_sub(1));
    Some((state.average.deref(), current_leak::<Model>(&homeostat, &burst, &state)))
}

//region Tests

/// A leak share of 0.2 that a homeostat moves towards one fire in ten bursts
const BASE_LEAK: f32 = 0.2;

fn homeostat_settings() -> LeakHomeostatSettings<Model> {
    LeakHomeostatSettings {
        rule: LeakRule::Proportional,
        target: LeakTarget::Coefficient,
        set_point: LeakSetPoint::Area,
        silent_neurons: SilentNeurons::OneSided,
        target_firing_per_burst: 0.1,
        rate_ema_tau_bursts: 50.0,
        gain: 0.2,
        min: 0.02,
        max: 0.5,
        update_every_n_bursts: 1.0,
        arm_bursts: 20.0,
        arm_tau_bursts: None,
        min_target_firing_per_burst: 0.001,
        leak_levels: 2.0,
        counter_timeout_bursts: 1.0,
    }
}

/// An area of neurons that fire only when made to, with the homeostat
fn regulated_area(engine: &mut Engine, neurons: usize) -> Area<super::plastic_synapses_tests::Fiq> {
    add_area_with(engine, neurons, 1.0, |properties| {
        properties.leak_coefficient = CorticalAreaNeuronPotential::new(BASE_LEAK);
        properties.homeostat = Some(homeostat_settings());
    })
}

fn flags(engine: &mut Engine, area: Area<super::plastic_synapses_tests::Fiq>, neuron: usize) -> &mut PerNeuronUbiquitousFlags {
    let start = engine.rayon_data.table_cortical.cortical_lookups.get(area).unwrap().engine_neuron_start.quant_to_usize();
    let index = EngineNeuronIndex::quant_from_usize_unchecked(start + neuron);
    engine.rayon_data.phase_2_neuron_dynamics.neuron_flags.get_mut(index).unwrap()
}

/// The firing average and the driven leak a neuron has in its data
fn in_data(engine: &Engine, area: Area<super::plastic_synapses_tests::Fiq>, neuron: usize) -> (f32, f32) {
    let (_, state, _) = kept(&engine.rayon_data, area, neuron).unwrap();
    (state.average.deref(), state.drive.deref())
}

#[test]
fn every_legacy_neuron_holds_16_bytes_of_leak_state_and_a_homeostat_adds_a_spike_train() {
    assert_eq!(core::mem::size_of::<LeakState>(), 16);
    let mut engine = new_engine();
    let [first, second, third] = [3, 5, 7].map(|neurons| add_area_with(&mut engine, neurons, 1.0, |_| {}));
    let run = |engine: &mut Engine, edit: ConnectomeEditEnum<_>| {
        block_on_thread(engine.run_connectome_edit(edit)).expect("the engine takes the edit")
    };
    let before = engine.rayon_data.estimate_held().needed();
    let edit = leak_edit(&engine.rayon_data, third, 0.5, None);
    run(&mut engine, edit.into());
    assert_eq!(engine.rayon_data.estimate_held().needed(), before, "a constant leak takes nothing");

    for area in [third, first] {
        let edit = leak_edit(&engine.rayon_data, area, 0.0, Some(homeostat_settings()));
        run(&mut engine, edit.into());
    }
    let data = &engine.rayon_data;
    assert_eq!(data.estimate_held().needed(), before + (bytes_per_spike_train(1) * (3 + 7)) as u64);
    assert!(neuron_state(data, second, 0).is_none());
}

#[test]
fn a_forced_fire_counts_in_the_homeostat() {
    let mut engine = new_engine();
    let area = regulated_area(&mut engine, 2);
    run_burst(&mut engine);
    assert!(flags(&mut engine, area, 0).force_to_fire());
    run_burst(&mut engine);
    run_burst(&mut engine);
    assert!(in_data(&engine, area, 0).0 > 0.0);
    assert_eq!(in_data(&engine, area, 1).0, 0.0);
}

#[test]
fn a_resting_neuron_takes_its_bursts_in_like_any_other() {
    let mut engine = new_engine();
    let area = regulated_area(&mut engine, 2);
    let start = engine.rayon_data.table_cortical.cortical_lookups.get(area).unwrap().model_neuron_quant_start.quant_to_usize();
    engine.rayon_data.neuron_model_data.feagi_legacy_32_bit.store_mut()[start].internal.refractory_countdown = Period::new(100.0);
    (0..5).for_each(|_| run_burst(&mut engine));
    assert_eq!(in_data(&engine, area, 0), in_data(&engine, area, 1));
    assert!(in_data(&engine, area, 0).1 < BASE_LEAK, "neurons without input take their bursts in too");
}

#[test]
fn a_resize_starts_the_homeostat_over() {
    let mut engine = new_engine();
    let area = regulated_area(&mut engine, 2);
    (0..5).for_each(|_| run_burst(&mut engine));
    assert!(in_data(&engine, area, 0).1 < BASE_LEAK);
    let resize = ConnectomeReshapeStepCorticalAreaResize {
        areas: vec![(area, area_neurogenesis_with(3, 1.0, |properties| {
            properties.leak_coefficient = CorticalAreaNeuronPotential::new(BASE_LEAK);
            properties.homeostat = Some(homeostat_settings());
        }))],
        mappings: vec![],
        memories: ResizeMemories::Refuse,
    };
    block_on_thread(engine.run_connectome_edit(resize.into())).expect("the engine resizes the area");
    run_burst(&mut engine);
    (0..3).for_each(|neuron| assert_eq!(in_data(&engine, area, neuron), (0.0, BASE_LEAK), "neuron {neuron}"));
}

#[test]
fn a_burst_held_silent_pauses_the_homeostat_of_the_neuron() {
    let mut engine = new_engine();
    let area = regulated_area(&mut engine, 2);
    (0..3).for_each(|_| run_burst(&mut engine));
    let before = in_data(&engine, area, 0);
    flags(&mut engine, area, 0).set_scratch_is_held_silent(true);
    run_burst(&mut engine);
    let other = in_data(&engine, area, 1);
    assert_eq!(in_data(&engine, area, 0), before);
    assert_ne!(other, before);
    // One burst behind from then on
    run_burst(&mut engine);
    assert_eq!(in_data(&engine, area, 0), other);
}

//endregion
