//! The state of the self-tuning leak of the areas that have one, and what the burst and the edits do with it. The settings are properties
//! of the neuron model, which does the maths: a neuron reads its state in its own step, and the state takes that burst in before the next

use super::connectome::RayonConnectome;
use super::firing::NEURONS_PER_GROUP;
use crate::neuron_model_dynamics::feagi_legacy::leak_regulation::{new_leak_state, step_area_leak};
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::neuron_model_dynamics::feagi_legacy::leak_regulation::LeakNeuronState;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::NMKind;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

/// The legacy model is the only one with such a leak
pub(super) type LeakState = LeakNeuronState<NMFeagiLegacyQuantStandard32Bit>;

/// The states of all areas with a homeostat, area after area without gaps
pub struct RayonLeakRegulation<FIQ: FeagiIndexQuantization> {
    states: Vec<LeakState>,
    /// By engine cortical index: where the states of an area start and how many they are. None for areas without
    places: Vec<Option<(FIQ::NeuronIndexCountQuant, FIQ::NeuronIndexCountQuant)>>,
}

impl<FIQ: FeagiIndexQuantization> Default for RayonLeakRegulation<FIQ> {
    fn default() -> Self {
        Self { states: Vec::new(), places: Vec::new() }
    }
}

impl<FIQ: FeagiIndexQuantization> RayonLeakRegulation<FIQ> {
    /// The state of one neuron, or nothing if its area has none
    #[inline]
    pub(super) fn state_of(&self, area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, neuron: CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>) -> &[LeakState] {
        match self.places.get(area.quant_to_usize()) {
            Some(Some((start, _))) => core::slice::from_ref(&self.states[start.quant_to_usize() + neuron.quant_to_usize()]),
            _ => &[],
        }
    }

    pub(super) fn has_states(&self, area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) -> bool {
        self.places.get(area.quant_to_usize()).is_some_and(Option::is_some)
    }

    /// Gives an area that many states like the one given, or takes its states away with None. Those of other areas stay as they are
    pub(super) fn set(&mut self, area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, like: Option<(FIQ::NeuronIndexCountQuant, LeakState)>) {
        if like.is_none() && !self.has_states(area) {
            return;
        }
        let cortical = area.quant_to_usize();
        if self.places.len() <= cortical {
            self.places.resize(cortical + 1, None);
        }
        let number = |value: usize| FIQ::NeuronIndexCountQuant::quant_from_usize_unchecked(value);
        let mut states = Vec::new();
        for (index, place) in self.places.iter_mut().enumerate() {
            let first = states.len();
            if index == cortical {
                let Some((neurons, state)) = like else {
                    *place = None;
                    continue;
                };
                states.resize(first + neurons.quant_to_usize(), state);
            } else if let Some((start, neurons)) = *place {
                states.extend_from_slice(&self.states[start.quant_to_usize()..][..neurons.quant_to_usize()]);
            } else {
                continue;
            }
            *place = Some((number(first), number(states.len() - first)));
        }
        self.states = states;
    }

    /// What the states and their places take
    pub(super) fn held_bytes(&self) -> usize {
        core::mem::size_of_val(self.states.as_slice()) + core::mem::size_of_val(self.places.as_slice())
    }
}

/// Starts the leak of a legacy area over, with a state for each of its `neurons` if it has a homeostat and with none else. Areas of
/// other neuron models are left alone
pub(super) fn start_area<FIQ: FeagiIndexQuantization>(
    data: &mut RayonConnectome<FIQ>,
    area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    neurons: FIQ::NeuronIndexCountQuant,
) {
    let RayonConnectome { leak_regulation, table_cortical, cortical_model_data, .. } = data;
    let Some(table) = table_cortical.cortical_lookups.get(area) else { return };
    if !matches!(table.neuron_model_quant_identifier, NMKind::FeagiLegacy(_)) {
        return;
    }
    let Some(model) = cortical_model_data.feagi_legacy_32_bit.get_mut(table.model_cortical_quant_start) else { return };
    model.internal.leak_bursts = 0;
    model.internal.restart_leak = false;
    let state = model.scratch.homeostat.as_ref().map(new_leak_state);
    leak_regulation.set(area, state.map(|state| (neurons, state)));
}

/// Once per burst, before its neurons: every area with a homeostat takes in what its neurons did in the burst before
pub(super) fn step_areas<FIQ: FeagiIndexQuantization>(data: &mut RayonConnectome<FIQ>) {
    let RayonConnectome { leak_regulation, table_cortical, cortical_model_data, firing, .. } = data;
    let fired = firing.fired().store().as_slice();
    for (cortical, place) in leak_regulation.places.iter().enumerate() {
        let Some((start, neurons)) = *place else { continue };
        let area = EngineCorticalIndex::quant_from_usize_unchecked(cortical);
        // An area with states is in both tables, as the edits that move it move its states
        let Some(table) = table_cortical.cortical_lookups.get(area) else { continue };
        let Some(model) = cortical_model_data.feagi_legacy_32_bit.get_mut(table.model_cortical_quant_start) else { continue };
        let neurons = neurons.quant_to_usize();
        let first_word = table.first_group.quant_to_usize();
        step_area_leak::<NMFeagiLegacyQuantStandard32Bit>(
            &mut model.scratch,
            &mut model.internal,
            &fired[first_word..first_word + neurons.div_ceil(NEURONS_PER_GROUP)],
            &mut leak_regulation.states[start.quant_to_usize()..][..neurons],
        );
    }
}

//region Tests

#[cfg(all(test, feature = "allow-reshape-edits"))]
pub(in crate::parallel_burst_engines::rayon_engine) mod tests {
    use super::*;
    use super::super::plastic_synapses_tests::{add_area_with, new_engine};
    use burst_basis::burst_engine::BurstEngine;
    use burst_basis::connectome_editing::{ConnectomeEditCorticalAreaProperties, ConnectomeEditEnum};
    use connectome_basis::neuron_models::model_basis::model_data::{NeuronModelEditableCorticalProperties, NeuronModelUniversalCorticalProperties};
    use connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::{
        LeakHomeostatSettings, LeakRule, LeakSetPoint, LeakTarget, SilentNeurons,
    };
    use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
    use connectome_basis::neuron_models::neuron_models::NMEnum;
    use crate::neuron_model_dynamics::feagi_legacy::leak_regulation::{current_leak, homeostat_burst, step_leak_homeostat};
    use feagi_basis::neurons::CorticalAreaNeuronPotential;
    use feagi_basis::parallelism::block_on_thread;

    type Area<FIQ> = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;

    /// The edit that gives an area of the legacy model this constant leak and homeostat, and leaves the rest of it as it is
    pub(in crate::parallel_burst_engines::rayon_engine) fn leak_edit<FIQ: FeagiIndexQuantization>(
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

    /// As `neuron_state`, with the last burst taken in as the engine does it before the next one
    pub(in crate::parallel_burst_engines::rayon_engine) fn state_after_last_burst<FIQ: FeagiIndexQuantization>(
        data: &RayonConnectome<FIQ>,
        area: Area<FIQ>,
        neuron: usize,
    ) -> Option<(f32, f32)> {
        let local = CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron);
        let mut state = [*data.leak_regulation.state_of(area, local).first()?];
        let table = data.table_cortical.cortical_lookups.get(area)?;
        let element = data.cortical_model_data.feagi_legacy_32_bit.get(table.model_cortical_quant_start)?;
        let homeostat = element.scratch.homeostat.as_ref()?;
        let mut burst = element.internal.leak_bursts;
        let mut leak = None;
        if burst > 0 {
            let word = table.first_group.quant_to_usize() + neuron / NEURONS_PER_GROUP;
            let fired = data.firing.fired().store()[word] >> (neuron % NEURONS_PER_GROUP) & 1 == 1;
            leak = Some(step_leak_homeostat::<NMFeagiLegacyQuantStandard32Bit>(homeostat, &element.scratch.homeostat_burst, &mut state[0], fired));
        } else {
            burst = 1;
        }
        let leak = leak.unwrap_or_else(|| current_leak::<NMFeagiLegacyQuantStandard32Bit>(homeostat, &homeostat_burst(homeostat, burst - 1), &state[0]));
        Some((state[0].average, leak))
    }

    /// The firing average and the driven leak of one neuron, as of the burst before the last: its state takes a burst in before the next
    pub(in crate::parallel_burst_engines::rayon_engine) fn neuron_state<FIQ: FeagiIndexQuantization>(
        data: &RayonConnectome<FIQ>,
        area: Area<FIQ>,
        neuron: usize,
    ) -> Option<(f32, f32)> {
        let local = CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron);
        let state = data.leak_regulation.state_of(area, local).first()?;
        let table = data.table_cortical.cortical_lookups.get(area)?;
        let element = data.cortical_model_data.feagi_legacy_32_bit.get(table.model_cortical_quant_start)?;
        let homeostat = element.scratch.homeostat.as_ref()?;
        let burst = homeostat_burst(homeostat, element.internal.leak_bursts.saturating_sub(1));
        Some((state.average, current_leak::<NMFeagiLegacyQuantStandard32Bit>(homeostat, &burst, state)))
    }

    #[test]
    fn a_homeostat_takes_16_bytes_per_neuron_and_an_area_without_one_takes_none() {
        let homeostat = LeakHomeostatSettings {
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
        };
        let mut engine = new_engine();
        let [first, second, third] = [3, 5, 7].map(|neurons| add_area_with(&mut engine, neurons, 1.0, |_| {}));
        let run = |engine: &mut super::super::plastic_synapses_tests::Engine, edit: ConnectomeEditEnum<_>| {
            block_on_thread(engine.run_connectome_edit(edit)).expect("the engine takes the edit")
        };
        let before = engine.rayon_data.estimate_held().needed();
        let edit = leak_edit(&engine.rayon_data, third, 0.5, None);
        run(&mut engine, edit.into());
        assert_eq!(engine.rayon_data.estimate_held().needed(), before, "a constant leak takes nothing");

        for (area, homeostat) in [(third, Some(homeostat)), (first, Some(homeostat))] {
            let edit = leak_edit(&engine.rayon_data, area, 0.0, homeostat);
            run(&mut engine, edit.into());
        }
        let data = &engine.rayon_data;
        let place = data.leak_regulation.held_bytes() - 16 * data.leak_regulation.states.len();
        assert_eq!(data.leak_regulation.states.len(), 3 + 7);
        assert_eq!(data.estimate_held().needed(), before + (16 * (3 + 7) + place) as u64);
        assert!(neuron_state(data, second, 0).is_none());

        // Taking the first away moves the states of the third up
        engine.rayon_data.leak_regulation.states[3].silent_bursts = 9.0;
        let edit = leak_edit(&engine.rayon_data, first, 0.0, None);
        run(&mut engine, edit.into());
        let states = &engine.rayon_data.leak_regulation;
        assert_eq!(states.states.len(), 7);
        assert_eq!(states.state_of(third, CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(0))[0].silent_bursts, 9.0);
    }
}

//endregion
