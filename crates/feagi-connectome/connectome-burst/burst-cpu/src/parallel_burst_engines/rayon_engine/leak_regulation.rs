//! Constant, modulated and self-tuning leak. Such areas leak in phase 6 instead of phase 2, still exactly once per neuron and burst.
//! Leak modulators act with the previous burst's signals, one burst later than in the previous engine.

use super::allocator::CorticalAreaDetails;
use super::connectome::RayonConnectome;
#[cfg(feature = "allow-reshape-edits")]
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeResultantLeakRegulationSet, ConnectomeReshapeStepLeakRegulationSet,
};
#[cfg(feature = "allow-reshape-edits")]
use connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::LeakRegulationSettings;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::{LeakHomeostatSettings, LeakRegulationError, LeakTarget};
use crate::neuron_model_dynamics::feagi_legacy::leak_regulation::LeakNeuronState;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::neuron_model_dynamics::feagi_legacy::leak_regulation::{
    homeostat_burst, leak_charge, leak_homeostat, new_leak_state, restart_from_base, step_leak_homeostat, LeakRegulation,
    LeakRegulationIndex,
};
use connectome_basis::neuron_models::neuron_models::NMKind;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::modulator_dynamics::LeakModulation;
use feagi_basis::collections::quant_indexed::quant_indexed::QuantIndexedVector;
use feagi_basis::create_wrapped_quantized_unsigned_integer;
use feagi_basis::neurons::CorticalAreaNeuronPotential;
use feagi_basis::prelude::{QuantizedDecimalUnwrappedTrait, QuantizedUnsignedIntegerTrait};
use feagi_basis::quantization::quantizable::{QuantizedDecimalTrait, QuantizedUnsignedIntegerUnwrappedTrait};

create_wrapped_quantized_unsigned_integer!(
    /// Index of the homeostat of one neuron, in the one list of all areas
    HomeostatNeuronIndex
);

/// One area with a leak that is not just a fixed share
struct AreaRegulation {
    /// The engine cortical index of the area
    cortical: usize,
    regulation: LeakRegulation,
    /// What its homeostat was made from, to make it again if the base leak changes
    homeostat_settings: Option<LeakHomeostatSettings<NMFeagiLegacyQuantStandard32Bit>>,
    /// The bursts the engine had run when the homeostat was set up
    bursts_before: u64,
    /// Where its neurons are in `neurons`. Empty without a homeostat
    neurons_start: usize,
    number_neurons: usize,
}

/// What the genome set for an area
struct AreaSettings {
    cortical: usize,
    constant_leak: f32,
    homeostat: Option<LeakHomeostatSettings<NMFeagiLegacyQuantStandard32Bit>>,
}

#[derive(Default)]
pub struct RayonLeakRegulation {
    /// Entry `i` is `LeakRegulationIndex` `i + 1`
    areas: Vec<AreaRegulation>,
    /// The homeostats of all neurons that have one
    neurons: QuantIndexedVector<HomeostatNeuronIndex<u32>, LeakNeuronState<NMFeagiLegacyQuantStandard32Bit>>,
    /// Bursts the engine ran, the current one included once its neurons leak
    bursts: u64,
    /// Set by the edit of the leak settings
    settings: Vec<AreaSettings>,
    /// The areas whose list holds a modulator of the leak or of the constant leak
    modulated: Vec<usize>,
}

impl RayonLeakRegulation {
    /// Once per burst, before its neurons leak
    pub(super) fn count_burst(&mut self) {
        self.bursts += 1;
    }

    /// Leaks one neuron with regulation `index`; its homeostat first takes in whether it fired.
    /// Must be called exactly once per neuron and burst, and not for the same neuron in parallel.
    pub(super) fn leak<Q: QuantizedUnsignedIntegerUnwrappedTrait, P: QuantizedDecimalUnwrappedTrait>(
        &self,
        index: LeakRegulationIndex<Q>,
        local_neuron: usize,
        is_firing: bool,
        modulation: &LeakModulation,
        potential: &mut CorticalAreaNeuronPotential<P>,
    ) {
        let area = &self.areas[index.quant_to_usize() - 1];
        let (mut share, mut current) = (area.regulation.base_leak(), 0.0);
        if let Some(homeostat) = area.regulation.homeostat() {
            let neuron = HomeostatNeuronIndex::quant_from_usize_unchecked(area.neurons_start + local_neuron);
            // SAFETY: every neuron has its own element, and this is called once per neuron and burst
            let neuron = unsafe { self.neurons.get_mut_par(neuron) };
            let driven = step_leak_homeostat(homeostat, &homeostat_burst(homeostat, self.bursts - area.bursts_before), neuron, is_firing);
            match homeostat.target {
                LeakTarget::Coefficient => share = driven,
                LeakTarget::Current => current = driven,
            }
        }
        // Modulators act on the share and on the constant leak of the area, never on the current of a homeostat
        let constant = modulation.modulate_constant_leak(area.regulation.constant_leak()) + current;
        let charge = leak_charge(potential.quant_to_f32(), modulation.modulate_leak(share), constant, 1);
        *potential = CorticalAreaNeuronPotential::new(P::from_quantization(charge));
    }

    /// Whether the leak settings of an area, if it has any, accept `new_leak` as its leak coefficient
    pub(super) fn check_new_leak(&self, cortical: usize, new_leak: f32) -> Result<(), LeakRegulationError> {
        match self.settings.iter().find(|settings| settings.cortical == cortical) {
            Some(settings) => regulation_of(new_leak, settings.constant_leak, settings.homeostat).map(|_| ()),
            None => Ok(()),
        }
    }

    #[cfg(test)]
    pub(super) fn neuron_state(&self, cortical: usize, local_neuron: usize) -> Option<(f32, f32)> {
        let area = self.areas.iter().find(|area| area.cortical == cortical && area.regulation.homeostat().is_some())?;
        let neuron = self.neurons.get(HomeostatNeuronIndex::quant_from_usize_unchecked(area.neurons_start + local_neuron))?;
        let homeostat = area.regulation.homeostat()?;
        let burst = homeostat_burst(homeostat, self.bursts - area.bursts_before);
        Some((neuron.average, crate::neuron_model_dynamics::feagi_legacy::leak_regulation::current_leak(homeostat, &burst, neuron)))
    }
}

fn regulation_of(base_leak: f32, constant_leak: f32, homeostat: Option<LeakHomeostatSettings<NMFeagiLegacyQuantStandard32Bit>>) -> Result<LeakRegulation, LeakRegulationError> {
    let homeostat = homeostat.map(|settings| leak_homeostat(&settings, base_leak)).transpose()?;
    LeakRegulation::new(base_leak, constant_leak, homeostat)
}

/// Rebuilds the area table and tells every area where it leaks; cannot fail. Homeostat state stays if its settings stay.
/// If only an area's leak coefficient changed, its neurons' leak restarts from the new one.
fn rebuild<FIQ: FeagiIndexQuantization>(data: &mut RayonConnectome<FIQ>, areas: &[Option<CorticalAreaDetails<FIQ>>]) {
    let RayonConnectome { leak_regulation, table_cortical, cortical_model_data, .. } = data;
    let old_areas = std::mem::take(&mut leak_regulation.areas);
    let old_neurons = std::mem::take(&mut leak_regulation.neurons).into_vec();
    let mut neurons = Vec::new();

    for (cortical, (table, details)) in table_cortical.cortical_lookups.iter_mut().zip(areas).enumerate() {
        table.leak_regulation = LeakRegulationIndex::NONE;
        let Some(details) = details.as_ref().filter(|details| matches!(details.neuron_model, NMKind::FeagiLegacy(_))) else { continue };
        let model = cortical_model_data.feagi_legacy_32_bit.get_mut(table.model_cortical_quant_start).expect("every area has its cortical data");
        let settings = leak_regulation.settings.iter().find(|settings| settings.cortical == cortical);
        model.scratch.leaks_with_inputs = settings.is_some() || leak_regulation.modulated.contains(&cortical);
        if !model.scratch.leaks_with_inputs {
            continue;
        }

        let base_leak = model.properties.leak_coefficient.quant_to_f32();
        let homeostat_settings = settings.and_then(|settings| settings.homeostat);
        let regulation = regulation_of(base_leak, settings.map_or(0.0, |settings| settings.constant_leak), homeostat_settings).expect("checked when it was set");
        let (start, end) = details.occupied_phase_2_engine_neuron_slots;
        let mut area = AreaRegulation {
            cortical,
            regulation,
            homeostat_settings,
            bursts_before: leak_regulation.bursts,
            neurons_start: neurons.len(),
            number_neurons: end.quant_to_usize() - start.quant_to_usize(),
        };
        if let Some(homeostat) = area.regulation.homeostat() {
            let old = old_areas
                .iter()
                .find(|old| old.cortical == cortical && old.homeostat_settings == homeostat_settings && old.number_neurons == area.number_neurons);
            match old {
                Some(old) => {
                    area.bursts_before = old.bursts_before;
                    neurons.extend_from_slice(&old_neurons[old.neurons_start..old.neurons_start + old.number_neurons]);
                    if old.regulation.base_leak().to_bits() != base_leak.to_bits() {
                        neurons[area.neurons_start..].iter_mut().for_each(|neuron| restart_from_base(homeostat, neuron));
                    }
                }
                None => neurons.resize(neurons.len() + area.number_neurons, new_leak_state(homeostat)),
            }
        }
        leak_regulation.areas.push(area);
        table.leak_regulation = LeakRegulationIndex::quant_from_usize_unchecked(leak_regulation.areas.len());
    }
    leak_regulation.neurons = QuantIndexedVector::from_vec(neurons);
}

/// After the properties of an area were replaced, as the leak coefficient is one, and as that makes the scratch of the area anew
pub(super) fn after_property_edit<FIQ: FeagiIndexQuantization>(data: &mut RayonConnectome<FIQ>, areas: &[Option<CorticalAreaDetails<FIQ>>]) {
    if !data.leak_regulation.areas.is_empty() {
        rebuild(data, areas);
    }
}

/// Sets which areas have a modulator of their leak
#[cfg(feature = "allow-reshape-edits")]
pub(super) fn set_modulated_areas<FIQ: FeagiIndexQuantization>(
    areas: &[Option<CorticalAreaDetails<FIQ>>],
    modulated: Vec<usize>,
    data: &mut RayonConnectome<FIQ>,
) {
    data.leak_regulation.modulated = modulated;
    rebuild(data, areas);
}

/// An area was removed, and its details are already gone from `areas`. Its settings go, and the table is made again, so that nothing of it is
/// left for the next area that takes its slot. What other areas measured stays
#[cfg(feature = "allow-reshape-edits")]
pub(super) fn forget_area<FIQ: FeagiIndexQuantization>(data: &mut RayonConnectome<FIQ>, areas: &[Option<CorticalAreaDetails<FIQ>>], cortical: usize) {
    let had_settings = data.leak_regulation.settings.iter().any(|settings| settings.cortical == cortical);
    data.leak_regulation.settings.retain(|settings| settings.cortical != cortical);
    if had_settings || !data.leak_regulation.areas.is_empty() {
        rebuild(data, areas);
    }
}

/// The neurons of an area were made again, and its details are back in `areas`. Its settings stay, and its homeostat starts over for the new
/// neurons, however many there are. What other areas measured stays
#[cfg(feature = "allow-reshape-edits")]
pub(super) fn restart_area<FIQ: FeagiIndexQuantization>(data: &mut RayonConnectome<FIQ>, areas: &[Option<CorticalAreaDetails<FIQ>>], cortical: usize) {
    let had_homeostat = data.leak_regulation.areas.iter().any(|area| area.cortical == cortical);
    data.leak_regulation.areas.retain(|area| area.cortical != cortical);
    let has_settings = data.leak_regulation.settings.iter().any(|settings| settings.cortical == cortical);
    if had_homeostat || has_settings || !data.leak_regulation.areas.is_empty() {
        rebuild(data, areas);
    }
}

/// Sets the leak of an area, as the edit step says. Everything is checked first, so an error changes nothing
#[cfg(feature = "allow-reshape-edits")]
pub(super) fn set<FIQ: FeagiIndexQuantization>(
    areas: &[Option<CorticalAreaDetails<FIQ>>],
    step: ConnectomeReshapeStepLeakRegulationSet<FIQ>,
    data: &mut RayonConnectome<FIQ>,
) -> Result<ConnectomeReshapeResultantLeakRegulationSet, ConnectomeReshapeError<FIQ>> {
    let missing = ConnectomeReshapeError::InvalidCorticalAreaIndex(step.area);
    let cortical = step.area.quant_to_usize();
    let Some(Some(details)) = areas.get(cortical) else { return Err(missing) };
    if !matches!(details.neuron_model, NMKind::FeagiLegacy(_)) {
        return Err(ConnectomeReshapeError::LeakRegulationNeuronModelHasNone(step.area));
    }
    let Some(table) = data.table_cortical.cortical_lookups.get(step.area) else { return Err(missing) };
    let Some(model) = data.cortical_model_data.feagi_legacy_32_bit.get(table.model_cortical_quant_start) else { return Err(missing) };
    if let Some(LeakRegulationSettings { constant_leak, homeostat }) = step.settings {
        regulation_of(model.properties.leak_coefficient.quant_to_f32(), constant_leak, homeostat).map_err(ConnectomeReshapeError::LeakRegulationRefused)?;
    }

    let settings = &mut data.leak_regulation.settings;
    settings.retain(|settings| settings.cortical != cortical);
    settings.extend(step.settings.map(|LeakRegulationSettings { constant_leak, homeostat }| AreaSettings { cortical, constant_leak, homeostat }));
    rebuild(data, areas);
    Ok(ConnectomeReshapeResultantLeakRegulationSet)
}
