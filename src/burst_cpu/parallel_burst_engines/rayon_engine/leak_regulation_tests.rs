//! The self-tuning leak of the legacy model in the engine: what each neuron keeps of it is in the neuron's scratch data

use super::area_removal_tests::{Brain, Kind, Placed};
use super::connectome::RayonConnectome;
use super::firing::NEURONS_PER_GROUP;
use super::memory_limit::bytes_per_spike_train;
use super::plastic_synapses_tests::{add_area_with, area_neurogenesis_with, new_engine, run_burst, Engine};
use crate::burst_cpu::neuron_model_dynamics::feagi_legacy::leak_regulation::{
    current_leak, homeostat_burst, leak_homeostat, new_leak_state, step_leak_homeostat, LeakHomeostat,
};
use crate::burst_cpu::shared_structs::PerNeuronUbiquitousFlags;
use crate::burst_basis::burst_engine::BurstEngine;
use crate::burst_basis::connectome_editing::{ConnectomeEditCorticalAreaProperties, ConnectomeEditEnum};
use crate::burst_basis::connectome_reshaping::ConnectomeReshapeStepCorticalAreaResize;
use crate::connectome_basis::neuron_models::model_basis::model_data::{NeuronModelEditableCorticalProperties, NeuronModelUniversalCorticalProperties};
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, EngineNeuronIndex};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::{
    LeakHomeostatSettings, LeakNeuronState, LeakRule, LeakSetPoint, LeakTarget, SilentNeurons,
};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::NMFeagiLegacyDataCorticalProperties;
use crate::connectome_basis::neuron_models::neuron_models::{NMEnum, NMKind};
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::neurons::CorticalAreaNeuronPotential;
use crate::basis::parallelism::block_on_thread;
use crate::basis::prelude::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};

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
    let state = data.neuron_model_data.feagi_legacy_32_bit.store()[index].scratch.leak_state;
    let bursts = u64::from(element.engine_state.kept.leak_bursts);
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
        area,
        cortical_area_neurogenesis: area_neurogenesis_with(3, 1.0, |properties| {
            properties.leak_coefficient = CorticalAreaNeuronPotential::new(BASE_LEAK);
            properties.homeostat = Some(homeostat_settings());
        }),
    };
    block_on_thread(engine.run_connectome_edit(resize.into())).expect("the engine resizes the area");
    run_burst(&mut engine);
    (0..3).for_each(|neuron| assert_eq!(in_data(&engine, area, neuron), (0.0, BASE_LEAK), "neuron {neuron}"));
}

/// The leak share, the average and the bursts a homeostat has had, of the first neuron of an area
fn progress(engine: &Engine, area: Area<super::plastic_synapses_tests::Fiq>) -> (f32, f32, u64) {
    let (_, state, bursts) = kept(&engine.rayon_data, area, 0).unwrap();
    (state.average.deref(), state.drive.deref(), bursts)
}

#[test]
fn a_homeostat_switched_off_and_on_starts_over() {
    let mut engine = new_engine();
    let area = regulated_area(&mut engine, 2);
    (0..30).for_each(|_| run_burst(&mut engine));
    assert!(in_data(&engine, area, 0).1 < BASE_LEAK);
    for homeostat in [None, Some(homeostat_settings())] {
        let edit = leak_edit(&engine.rayon_data, area, 0.0, homeostat);
        block_on_thread(engine.run_connectome_edit(edit.into())).expect("the engine takes the edit");
        run_burst(&mut engine);
    }
    assert_eq!(progress(&engine, area), (0.0, BASE_LEAK, 1));
}

/// Arming takes 20 bursts. The threshold these neurons never reach by themselves is edited after 5 of them
#[test]
fn a_threshold_edit_while_arming_leaves_the_homeostat_as_it_is() {
    let [untouched, edited] = [false, true].map(|is_edited| {
        let mut engine = new_engine();
        let area = regulated_area(&mut engine, 1);
        for burst in 0..40 {
            if is_edited && burst == 5 {
                let mut edit = leak_edit(&engine.rayon_data, area, 0.0, Some(homeostat_settings()));
                let NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties)) = &mut edit.new_properties else {
                    panic!("an area of the legacy model")
                };
                properties.cortical_properties.firing_threshold = CorticalAreaNeuronPotential::new(2.5);
                block_on_thread(engine.run_connectome_edit(edit.into())).expect("the engine takes the edit");
            }
            if burst % 3 == 0 {
                assert!(flags(&mut engine, area, 0).force_to_fire());
            }
            run_burst(&mut engine);
        }
        progress(&engine, area)
    });
    assert_eq!(edited, untouched);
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

//region Edits

/// FNV-1a of the text of a value, in which two decimals only look the same if their bits are
fn add_to(fingerprint: &mut u64, value: &impl core::fmt::Debug) {
    // `PhantomData` puts its type's path into the text, which now starts with the one crate's name
    for byte in format!("{value:?}").replace("feagi_core::connectome_basis::", "connectome_basis::").bytes() {
        *fingerprint = (*fingerprint ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }
}

/// An input area and two areas with a homeostat behind it, each with its own set point
fn edited_brain() -> Brain {
    let mut brain = Brain::without_chance();
    brain.add(1, 4, Kind::Input, 1.0);
    for (id, set_point) in [(2, LeakSetPoint::Area), (3, LeakSetPoint::PerNeuron)] {
        brain.add_leaking(id, 64, Kind::Relay, 1.0, 0.1);
        brain.link(1, id);
        change_properties(&mut brain, id, |properties| properties.homeostat = Some(LeakHomeostatSettings { set_point, ..homeostat_settings() }));
    }
    brain
}

/// An edit of the area that changes only what `change` does
fn change_properties(brain: &mut Brain, id: usize, change: impl Fn(&mut NMFeagiLegacyDataCorticalProperties<Model>)) {
    let area = brain.area(id);
    let data = &brain.engine.rayon_data;
    let table = data.table_cortical.cortical_lookups.get(area).unwrap();
    let element = data.cortical_model_data.feagi_legacy_32_bit.get(table.model_cortical_quant_start).unwrap();
    let mut edit = leak_edit(data, area, element.properties.constant_leak.deref(), element.properties.homeostat);
    let NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties)) = &mut edit.new_properties else { panic!("an area of the legacy model") };
    change(&mut properties.cortical_properties);
    block_on_thread(brain.engine.run_connectome_edit(edit.into())).expect("the engine takes the edit");
}

/// The numbers below were written down while a neuron's leak state was part of its internal data, so the text of a neuron is put
/// back in that order before it is hashed
fn as_written_down(neuron: &mut String) {
    if let Some(start) = neuron.find(", leak_state: LeakNeuronState {") {
        let end = start + neuron[start..].find(" }").expect("the state has an end") + 2;
        let leak_state: String = neuron.drain(start..end).collect();
        let internal_end = neuron.find(" }, NMFeagiLegacyDataNeuronScratch").expect("the internal data has an end");
        neuron.insert_str(internal_end, &leak_state);
    }
}

/// Of every fire and of all the areas with a homeostat hold, in each of the bursts
fn record(brain: &mut Brain, bursts: usize, fingerprint: &mut u64) -> usize {
    let mut fired = 0;
    for _ in 0..bursts {
        let fires = brain.run(1);
        fired += fires[0].iter().filter(|(area, _)| *area != 1).map(|(_, neurons)| neurons.len()).sum::<usize>();
        add_to(fingerprint, &fires);
        let mut state = brain.state();
        state.areas.iter_mut().flat_map(|(_, area)| &mut area.neurons).for_each(as_written_down);
        add_to(fingerprint, &state.areas);
    }
    fired
}

/// The fingerprint of the bursts after what `edits` does to a brain that ran, the same on 1 and 4 threads
fn after_edit(edits: impl Fn(&mut Brain) + Sync) -> u64 {
    let [one, four] = [1, 4].map(|threads| {
        let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
        pool.install(|| {
            let mut brain = edited_brain();
            brain.run(60);
            edits(&mut brain);
            let mut fingerprint = 0xcbf2_9ce4_8422_2325;
            let fired = record(&mut brain, 80, &mut fingerprint);
            assert!(fired > 100, "the circuit does something: {fired} fires");
            fingerprint
        })
    });
    assert_eq!(one, four, "1 and 4 threads");
    one
}

// The numbers were written down while an edit of the settings started the neurons over from the engine's edit code

#[test]
fn an_edit_of_the_homeostat_gives_what_it_gave_before() {
    let found = after_edit(|brain| {
        for id in [2, 3] {
            change_properties(brain, id, |properties| properties.homeostat.as_mut().unwrap().gain = 0.1);
        }
    });
    assert_eq!(found, 0xed1c_8ea4_0811_910d, "{found:#018x}");
}

#[test]
fn a_homeostat_taken_away_and_given_back_gives_what_it_gave_before() {
    let found = after_edit(|brain| {
        let settings = [2, 3].map(|id| {
            let area = brain.area(id);
            let data = &brain.engine.rayon_data;
            let table = data.table_cortical.cortical_lookups.get(area).unwrap();
            let settings = data.cortical_model_data.feagi_legacy_32_bit.get(table.model_cortical_quant_start).unwrap().properties.homeostat;
            change_properties(brain, id, |properties| properties.homeostat = None);
            settings
        });
        brain.run(10);
        for (id, settings) in [2, 3].into_iter().zip(settings) {
            change_properties(brain, id, |properties| properties.homeostat = settings);
        }
    });
    assert_eq!(found, 0xd495_d930_f00f_1e77, "{found:#018x}");
}

#[test]
fn an_edit_of_the_leak_share_gives_what_it_gave_before() {
    let found = after_edit(|brain| {
        for id in [2, 3] {
            change_properties(brain, id, |properties| properties.leak_coefficient = CorticalAreaNeuronPotential::new(0.3));
        }
    });
    assert_eq!(found, 0x7c69_7759_bda6_6a95, "{found:#018x}");
}

#[test]
fn an_edit_of_another_property_gives_what_it_gave_before() {
    let found = after_edit(|brain| {
        for id in [2, 3] {
            change_properties(brain, id, |properties| properties.firing_threshold = CorticalAreaNeuronPotential::new(2.5));
        }
    });
    assert_eq!(found, 0x23fc_8c9c_3493_4d35, "{found:#018x}");
}

//endregion

//region Bad settings

// The engine takes the leak settings unchecked, as it takes every other property of the model. The genome builder refuses bad ones

/// The names of the numbers of a homeostat, with a way to set each
const NUMBERS: [(&str, fn(&mut LeakHomeostatSettings<Model>, f32)); 11] = [
    ("target_firing_per_burst", |settings, value| settings.target_firing_per_burst = value),
    ("rate_ema_tau_bursts", |settings, value| settings.rate_ema_tau_bursts = value),
    ("gain", |settings, value| settings.gain = value),
    ("min", |settings, value| settings.min = value),
    ("max", |settings, value| settings.max = value),
    ("update_every_n_bursts", |settings, value| settings.update_every_n_bursts = value),
    ("arm_bursts", |settings, value| settings.arm_bursts = value),
    ("arm_tau_bursts", |settings, value| settings.arm_tau_bursts = Some(value)),
    ("min_target_firing_per_burst", |settings, value| settings.min_target_firing_per_burst = value),
    ("leak_levels", |settings, value| settings.leak_levels = value),
    ("counter_timeout_bursts", |settings, value| settings.counter_timeout_bursts = value),
];
const BAD: [f32; 4] = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0];

/// The leak of an area: its share, its constant leak and its homeostat
type Leak = (f32, f32, Option<LeakHomeostatSettings<Model>>);

/// Every bad share and constant leak, and every bad number in a homeostat of each rule
fn bad_leak_settings() -> Vec<(String, Leak)> {
    let mut all = Vec::new();
    for value in BAD {
        all.push((format!("constant_leak {value}"), (BASE_LEAK, value, None)));
        all.push((format!("share {value}"), (value, 0.0, None)));
        all.push((format!("share {value}, constant leak"), (value, 0.01, None)));
        for target in [LeakTarget::Coefficient, LeakTarget::Current] {
            all.push((format!("share {value}, {target:?} homeostat"), (value, 0.0, Some(LeakHomeostatSettings { target, ..homeostat_settings() }))));
        }
    }
    for rule in [LeakRule::Proportional, LeakRule::Counter] {
        for (name, set) in NUMBERS {
            for value in BAD {
                let mut settings = LeakHomeostatSettings { rule, set_point: LeakSetPoint::PerNeuron, ..homeostat_settings() };
                set(&mut settings, value);
                all.push((format!("{rule:?} {name} {value}"), (BASE_LEAK, 0.0, Some(settings))));
            }
        }
    }
    all
}

/// An input area and an accumulating area behind it with these leak settings from the start
fn brain_with_leak(leak: Leak) -> Brain {
    let mut brain = Brain::without_chance();
    brain.add(1, 4, Kind::Input, 1.0);
    brain.add_leaking(2, 8, Kind::Relay, 1.0, 0.1);
    brain.link(1, 2);
    set_leak_of(&mut brain, leak);
    brain
}

fn set_leak_of(brain: &mut Brain, (share, constant_leak, homeostat): Leak) {
    change_properties(brain, 2, |properties| {
        properties.leak_coefficient = CorticalAreaNeuronPotential::new(share);
        properties.constant_leak = CorticalAreaNeuronPotential::new(constant_leak);
        properties.homeostat = homeostat;
    });
}

fn assert_charges_are_numbers(brain: &mut Brain, what: &str) {
    for burst in 0..30 {
        brain.run(1);
        let state = brain.state();
        for (id, area) in &state.areas {
            assert!(area.charges.iter().all(|bits| !f32::from_bits(*bits).is_nan()), "{what}: area {id}, burst {burst}");
        }
    }
}

#[test]
fn bad_leak_settings_set_by_an_edit_give_no_panic_and_no_charge_that_is_not_a_number() {
    for (what, leak) in bad_leak_settings() {
        // From a brain that never ran, and in one that did with good settings
        assert_charges_are_numbers(&mut brain_with_leak(leak), &what);
        let mut brain = brain_with_leak((BASE_LEAK, 0.0, Some(homeostat_settings())));
        brain.run(30);
        set_leak_of(&mut brain, leak);
        assert_charges_are_numbers(&mut brain, &what);
    }
}

#[test]
fn bad_leak_settings_of_a_new_or_resized_area_give_no_panic_and_no_charge_that_is_not_a_number() {
    let mut charged = 0;
    for (what, (share, constant_leak, homeostat)) in bad_leak_settings() {
        let bad = |properties: &mut NMFeagiLegacyDataCorticalProperties<Model>| {
            properties.is_accumulating_charge = true;
            properties.leak_coefficient = CorticalAreaNeuronPotential::new(share);
            properties.constant_leak = CorticalAreaNeuronPotential::new(constant_leak);
            properties.homeostat = homeostat;
        };
        // An area that never fires and keeps its charge, behind an input area
        let mut brain = Brain::without_chance();
        brain.add(1, 4, Kind::Input, 1.0);
        let area = add_area_with(&mut brain.engine, 4, 1.0, bad);
        brain.areas.push(Placed { id: 2, area, neurons: 4, kind: Kind::Relay, psp: 1.0, leak: share, homeostat: None });
        brain.link(1, 2);
        charged += assert_charges_of_area_are_numbers(&mut brain, &format!("{what}, new"));
        let is_resized = |id: usize| id == 2;
        let detached = brain.detach_for_resize(is_resized);
        let mut resize = brain.resize_step(2, 6);
        resize.cortical_area_neurogenesis = area_neurogenesis_with(6, 1.0, bad);
        brain.try_resize_detached(resize, 2, 6).unwrap_or_else(|error| panic!("{what}: {error}"));
        brain.attach_after_resize(detached, is_resized, |link| link.delay).unwrap_or_else(|error| panic!("{what}: {error}"));
        charged += assert_charges_of_area_are_numbers(&mut brain, &format!("{what}, resized"));
    }
    assert!(charged > 1000, "the areas get input and keep charge: {charged}");
}

/// Runs the brain and looks at the charges of area 2 after each burst. How many of them held a charge
fn assert_charges_of_area_are_numbers(brain: &mut Brain, what: &str) -> usize {
    let mut charged = 0;
    for burst in 0..30 {
        brain.run(1);
        let charges = brain.area_state(brain.placed(2)).charges;
        assert!(charges.iter().all(|bits| !f32::from_bits(*bits).is_nan()), "{what}: burst {burst}");
        charged += charges.iter().filter(|bits| f32::from_bits(**bits) != 0.0).count();
    }
    charged
}

#[test]
fn a_setting_that_is_not_a_number_does_not_start_the_homeostat_over_in_every_burst() {
    // Levels are only read by the counter rule, so a proportional homeostat runs with any
    let mut brain = brain_with_leak((BASE_LEAK, 0.0, Some(LeakHomeostatSettings { leak_levels: f32::NAN, ..homeostat_settings() })));
    brain.run(30);
    let data = &brain.engine.rayon_data;
    let table = data.table_cortical.cortical_lookups.get(brain.area(2)).unwrap();
    assert_eq!(data.cortical_model_data.feagi_legacy_32_bit.get(table.model_cortical_quant_start).unwrap().engine_state.kept.leak_bursts, 30);
}

//endregion
