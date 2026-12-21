//! The modulators of the CPU engine: the phase that works out their signals, the gate and gain of synapses, and what drivers are told
//! to do
//!
//! Everything that reads the signals reads the ones the phase wrote last. Only [`RayonModulation::step`] and the edit that replaces the
//! modulators write them, between bursts or between the synapses and the consolidation. No locks, no atomics and no allocation per
//! burst: every buffer is made when the modulators are replaced.

#[cfg(feature = "allow-reshape-edits")]
use super::connectome::RayonConnectome;
use super::connectome::{with_neuron_model, RayonNeuronModel};
use crate::modulator_dynamics::{ModulationLevels, ModulatorSignal};
use crate::shared_structs::PerNeuronUbiquitousFlags;
#[cfg(feature = "allow-reshape-edits")]
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeResultantModulationReplace, ConnectomeReshapeStepModulationReplace,
};
#[cfg(feature = "allow-reshape-edits")]
use connectome_basis::modulation::{ModulatorKind, ModulatorTarget, ModulatorTiming};
use connectome_basis::modulation::{
    step_modulator, DriverCommand, DriverFiring, ModulatedStrength, ModulatorIndex, ModulatorListIndex, ModulatorSettings, ModulatorState,
    ModulatorStrength,
};
#[cfg(feature = "allow-reshape-edits")]
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::NeuronModelNeuronQuantIndex;
use connectome_basis::neuron_models::neuron_models::NMKind;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_basis::neurons::CorticalAreaNeuronPotential;
use feagi_basis::prelude::{QuantizedDecimalUnwrappedTrait, QuantizedUnsignedIntegerTrait};
use feagi_basis::quantization::quantizable::{QuantizedDecimalTrait, QuantizedUnsignedIntegerUnwrappedTrait};

/// An area that is the driver of at least one modulator. Each such area is looked at once per burst
///
/// It keeps positions of neurons (`engine_start`, `model_start`). Any step that moves, resizes or removes an area must
/// rebuild this table, or refuse while the area is a driver. Removing an area lowers the places of those behind it
struct DriverArea {
    /// Of its first neuron, among all neurons of the engine
    engine_start: usize,
    number_neurons: usize,
    kind: NMKind,
    /// Of its first neuron, among the neurons of its neuron model
    model_start: usize,
    /// Where its charges start in `charges`, if a graded modulator has it as a driver
    charges_start: Option<usize>,
    /// The lowest neuron that fired in this burst, set by the phase
    first_fired: Option<usize>,
}

/// The modulators of a connectome with their signals, and who is on which list. Everything else reads it through `levels`
pub struct RayonModulation {
    modulators: Vec<ModulatorSettings>,
    states: Vec<ModulatorState>,
    /// Per modulator, the index in `driver_areas` of its driver
    drivers: Vec<usize>,
    driver_areas: Vec<DriverArea>,
    /// The charge, as it enters the neuron step, of every neuron of the driver areas of graded modulators
    charges: Vec<f32>,
    /// What the phase writes and targets read, one per modulator
    signals: Vec<ModulatorSignal>,
    /// List `i` is `entries[list_starts[i]..list_starts[i + 1]]`. List 0 is empty and stands for no modulators
    list_starts: Vec<u32>,
    entries: Vec<ModulatorIndex<u32>>,
}

/// The table of lists while there are none, apart from list 0
const NO_LISTS: [u32; 2] = [0, 0];

impl Default for RayonModulation {
    fn default() -> Self {
        Self {
            modulators: Vec::new(),
            states: Vec::new(),
            drivers: Vec::new(),
            driver_areas: Vec::new(),
            charges: Vec::new(),
            signals: Vec::new(),
            list_starts: NO_LISTS.to_vec(),
            entries: Vec::new(),
        }
    }
}

impl RayonModulation {
    /// Where each driver area starts, and how many neurons it has
    #[cfg(test)]
    pub(super) fn driver_places(&self) -> Vec<(usize, usize)> {
        self.driver_areas.iter().map(|area| (area.engine_start, area.number_neurons)).collect()
    }

    /// If an area is the driver of a modulator, by where its neurons are
    #[cfg(feature = "allow-reshape-edits")]
    pub(super) fn drives(&self, engine_start: usize, number_neurons: usize) -> bool {
        self.driver_areas.iter().any(|area| area.engine_start == engine_start && area.number_neurons == number_neurons)
    }

    /// After an area of `kind` with `number_neurons` neurons was removed from `engine_start` on, and from `model_start` among the neurons of
    /// its model: the places of the areas behind it go down. The removed area was no driver, so the tables stay
    #[cfg(feature = "allow-reshape-edits")]
    pub(super) fn after_area_removed(&mut self, engine_start: usize, model_start: usize, kind: NMKind, number_neurons: usize) {
        for area in &mut self.driver_areas {
            if area.engine_start >= engine_start + number_neurons {
                area.engine_start -= number_neurons;
            }
            if area.kind == kind && area.model_start >= model_start + number_neurons {
                area.model_start -= number_neurons;
            }
        }
    }

    /// What every target gets from its list
    pub fn levels(&self) -> ModulationLevels<'_> {
        ModulationLevels::new(&self.signals, &self.list_starts, &self.entries)
    }

    /// Whether the connectome has no modulators at all, in which case their phase has nothing to do
    pub fn is_empty(&self) -> bool {
        self.modulators.is_empty()
    }

    /// What a mapping entry passes on in this burst. One comparison for an entry without a list
    pub fn transmission<Q: QuantizedUnsignedIntegerUnwrappedTrait>(&self, list: ModulatorListIndex<Q>) -> ModulatedStrength {
        if list == ModulatorListIndex::NONE {
            return ModulatedStrength::Open;
        }
        self.levels().mapping(list).transmission()
    }

    /// Phase 1, for graded modulators only: keeps the charge their driver neurons enter the neuron step with, as
    /// a neuron fires with that. After the neuron step it holds its outgoing potential instead
    pub fn copy_graded_charges<FIQ: FeagiIndexQuantization>(
        &mut self,
        potentials: &super::connectome::RayonDataNeuronMembranePotentialsCollection<FIQ>,
    ) {
        if self.charges.is_empty() {
            return;
        }
        for area in &self.driver_areas {
            let Some(start) = area.charges_start else { continue };
            let charges = &mut self.charges[start..start + area.number_neurons];
            with_neuron_model!(
                area.kind,
                NM => {
                    let potentials = NM::potentials(potentials);
                    for (local, charge) in charges.iter_mut().enumerate() {
                        let index = NeuronModelNeuronQuantIndex::<FIQ::NeuronIndexCountQuant>::quant_from_usize_unchecked(area.model_start + local);
                        *charge = potentials.get(index).unwrap().quant_to_f32();
                    }
                },
                _ => {}
            );
        }
    }

    /// The phase: what the driver of each modulator did in this burst becomes its signal, and drivers with a timing of their own are
    /// told what to do. `flags` are those of all neurons of the engine
    pub(super) fn step(&mut self, flags: &mut [PerNeuronUbiquitousFlags]) {
        // Each driver area is looked at once, however many modulators it drives
        for area in &mut self.driver_areas {
            area.first_fired = flags[area.engine_start..area.engine_start + area.number_neurons]
                .iter()
                .position(PerNeuronUbiquitousFlags::scratch_is_firing);
        }
        for (((settings, state), &driver), signal) in self.modulators.iter().zip(&mut self.states).zip(&self.drivers).zip(&mut self.signals) {
            let area = &self.driver_areas[driver];
            let firing = match (area.first_fired, settings.strength(), area.charges_start) {
                (None, _, _) => DriverFiring::SILENT,
                (Some(local), ModulatorStrength::Graded { .. }, Some(start)) => DriverFiring {
                    fired: true,
                    potential: self.charges[start + local],
                },
                (Some(_), _, _) => DriverFiring { fired: true, potential: 0.0 },
            };
            let command;
            (signal.signal, command) = step_modulator(settings, state, &firing);
            // Only drivers with a timing of their own are ever told anything, and they have one neuron
            let flags = &mut flags[area.engine_start];
            match command {
                DriverCommand::Free => {}
                DriverCommand::Fire => flags.set_scratch_is_forced_to_fire(true),
                DriverCommand::Rest => flags.set_scratch_is_held_silent(true),
            }
        }
    }
}

/// Scales what a synapse passes on, after its model ran. The destination's own quantization rounds it
pub fn scale_output<Q: QuantizedDecimalUnwrappedTrait>(output: &mut CorticalAreaNeuronPotential<Q>, strength: ModulatedStrength) {
    *output = CorticalAreaNeuronPotential::new(Q::from_quantization(strength.apply(output.quant_to_f32())));
}

/// Replaces all modulators, as the edit step says. Everything is checked first, so an error changes nothing
#[cfg(feature = "allow-reshape-edits")]
pub(super) fn replace<FIQ: FeagiIndexQuantization>(
    areas: &[Option<super::allocator::CorticalAreaDetails<FIQ>>],
    bundles: &[Option<super::allocator::AxonBundleDetails<FIQ>>],
    step: ConnectomeReshapeStepModulationReplace<FIQ>,
    data: &mut RayonConnectome<FIQ>,
) -> Result<ConnectomeReshapeResultantModulationReplace, ConnectomeReshapeError<FIQ>> {
    let area_of = |index: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>| {
        areas
            .get(index.quant_to_usize())
            .and_then(Option::as_ref)
            .ok_or(ConnectomeReshapeError::InvalidCorticalAreaIndex(*index))
    };
    let old = &data.modulation;

    //region Checks
    // Where each modulator was must exist, and must not be claimed twice
    let mut claimed = vec![false; old.modulators.len()];
    // Two timings of their own on one driver would give it contradicting commands
    let mut timed_drivers: Vec<usize> = Vec::new();
    for placement in &step.modulators {
        let driver = area_of(&placement.driver)?;
        if matches!(placement.settings.timing(), ModulatorTiming::Own { .. }) {
            if timed_drivers.contains(&placement.driver.quant_to_usize()) {
                return Err(ConnectomeReshapeError::ModulationDriverHasTwoTimings(placement.driver));
            }
            timed_drivers.push(placement.driver.quant_to_usize());
        }
        let (start, end) = driver.occupied_phase_2_engine_neuron_slots;
        if matches!(placement.settings.timing(), ModulatorTiming::Own { .. }) && end.quant_to_usize() - start.quant_to_usize() != 1 {
            return Err(ConnectomeReshapeError::ModulationDriverNeedsOneNeuron(placement.driver));
        }
        if let Some(previous) = placement.previous {
            match claimed.get_mut(previous.quant_to_usize()) {
                None => return Err(ConnectomeReshapeError::ModulationUnknownPrevious(previous)),
                Some(true) => return Err(ConnectomeReshapeError::ModulationPreviousNamedTwice(previous)),
                Some(claim) => *claim = true,
            }
        }
    }

    if let Some(unknown) = step.lists.iter().flatten().find(|modulator| modulator.quant_to_usize() >= step.modulators.len()) {
        return Err(ConnectomeReshapeError::ModulationListUnknownModulator(*unknown));
    }
    // A list without any modulator that acts on its target would leave the target as if it had none, such as a gated mapping open
    let check_list = |target: ModulatorTarget, list: usize| -> Result<(), ConnectomeReshapeError<FIQ>> {
        let Some(place) = list.checked_sub(1) else {
            return Err(ConnectomeReshapeError::ModulationTargetListIsNone);
        };
        let acts_on_target = |modulator: &ModulatorIndex<_>| step.modulators[modulator.quant_to_usize()].settings.kind().target() == target;
        match step.lists.get(place) {
            Some(list) if list.iter().any(acts_on_target) => Ok(()),
            _ => Err(ConnectomeReshapeError::ModulationTargetListDoesNotFit),
        }
    };
    for (area, list) in &step.areas {
        let target = match area_of(area)?.neuron_model {
            NMKind::FeagiLegacy(_) => ModulatorTarget::NeuronArea,
            NMKind::MemoryFireHashing(_) => ModulatorTarget::MemoryArea,
            _ => return Err(ConnectomeReshapeError::ModulationNeuronModelHasNone(*area)),
        };
        check_list(target, list.quant_to_usize())?;
    }
    for (mapping, list) in &step.mappings {
        // The allocator knows which slots hold an axon bundle. The table keeps what a removed one left in its slot
        if bundles.get(mapping.quant_to_usize()).and_then(Option::as_ref).is_none() {
            return Err(ConnectomeReshapeError::ModulationUnknownMapping(*mapping));
        }
        check_list(ModulatorTarget::Mapping, list.quant_to_usize())?;
    }
    // A target with two lists would leave it to the order which one counts
    if has_duplicates(step.areas.iter().map(|(area, _)| area.quant_to_usize()))
        || has_duplicates(step.mappings.iter().map(|(mapping, _)| mapping.quant_to_usize()))
    {
        return Err(ConnectomeReshapeError::ModulationTargetNamedTwice);
    }
    let mut list_starts = NO_LISTS.to_vec();
    let mut entries = Vec::new();
    for list in &step.lists {
        entries.extend(list.iter().map(|modulator| ModulatorIndex::quant_from_usize_unchecked(modulator.quant_to_usize())));
        list_starts.push(u32::try_from(entries.len()).map_err(|_| ConnectomeReshapeError::ExceedsIndexQuantization)?);
    }
    //endregion

    //region Changes. Nothing below can fail
    let mut driver_areas: Vec<DriverArea> = Vec::new();
    let mut area_positions: Vec<(usize, usize)> = Vec::new(); // (engine area index, position in driver_areas)
    let mut drivers = Vec::with_capacity(step.modulators.len());
    let mut charges = 0;
    for placement in &step.modulators {
        let index = placement.driver.quant_to_usize();
        let position = match area_positions.iter().find(|(area, _)| *area == index) {
            Some((_, position)) => *position,
            None => {
                let details = areas[index].as_ref().unwrap();
                let (start, end) = details.occupied_phase_2_engine_neuron_slots;
                driver_areas.push(DriverArea {
                    engine_start: start.quant_to_usize(),
                    number_neurons: end.quant_to_usize() - start.quant_to_usize(),
                    kind: details.neuron_model,
                    model_start: details.occupied_model_neuron_slots.0.quant_to_usize(),
                    charges_start: None,
                    first_fired: None,
                });
                area_positions.push((index, driver_areas.len() - 1));
                driver_areas.len() - 1
            }
        };
        if matches!(placement.settings.strength(), ModulatorStrength::Graded { .. }) {
            let area = &mut driver_areas[position];
            if area.charges_start.is_none() {
                area.charges_start = Some(charges);
                charges += area.number_neurons;
            }
        }
        drivers.push(position);
    }

    // What was running goes on, with the signal it had, as phases 1, 4 and 5 of the next burst still read that one. A new one is silent,
    // so a new gate is closed from the start
    let (states, signals) = step
        .modulators
        .iter()
        .map(|placement| {
            let kind = placement.settings.kind();
            match placement.previous.map(|previous| previous.quant_to_usize()) {
                Some(previous) => (old.states[previous], ModulatorSignal { kind, signal: old.signals[previous].signal }),
                None => (ModulatorState::IDLE, ModulatorSignal { kind, signal: 0.0 }),
            }
        })
        .unzip();
    // An area whose list holds a modulator of its leak leaks like one with leak settings
    let changes_leak = |list: usize| {
        step.lists[list - 1]
            .iter()
            .map(|modulator| step.modulators[modulator.quant_to_usize()].settings.kind())
            .any(|kind| matches!(kind, ModulatorKind::Leak | ModulatorKind::ConstantLeak))
    };
    let leaks_modulated = step
        .areas
        .iter()
        .filter(|(area, list)| matches!(areas[area.quant_to_usize()].as_ref().unwrap().neuron_model, NMKind::FeagiLegacy(_)) && changes_leak(list.quant_to_usize()))
        .map(|(area, _)| area.quant_to_usize())
        .collect();

    data.modulation = RayonModulation {
        modulators: step.modulators.iter().map(|placement| placement.settings).collect(),
        states,
        drivers,
        driver_areas,
        charges: vec![0.0; charges],
        signals,
        list_starts,
        entries,
    };
    // Every target goes back to no list, then gets the one named
    for area in data.table_cortical.cortical_lookups.iter_mut() {
        area.modulation = ModulatorListIndex::NONE;
    }
    for mapping in data.table_axon_bundle.axon_bundle_lookups.iter_mut() {
        mapping.modulation = ModulatorListIndex::NONE;
    }
    for (area, list) in &step.areas {
        data.table_cortical.cortical_lookups.get_mut(*area).unwrap().modulation = *list;
    }
    for (mapping, list) in &step.mappings {
        data.table_axon_bundle.axon_bundle_lookups.get_mut(*mapping).unwrap().modulation = *list;
    }
    super::leak_regulation::set_modulated_areas(areas, leaks_modulated, data);
    //endregion
    Ok(ConnectomeReshapeResultantModulationReplace)
}

/// Whether any number is in the list twice
#[cfg(feature = "allow-reshape-edits")]
fn has_duplicates(numbers: impl Iterator<Item = usize>) -> bool {
    let mut numbers: Vec<usize> = numbers.collect();
    numbers.sort_unstable();
    numbers.windows(2).any(|pair| pair[0] == pair[1])
}

#[cfg(test)]
impl RayonModulation {
    /// Sets the lists by hand, from list 1 on, with what each modulator on them says, for testing what reads them. The phase leaves
    /// this alone, as there are no modulators
    pub(super) fn set_lists_for_tests(&mut self, lists: &[&[(ModulatorKind, f32)]]) {
        *self = Self::default();
        for list in lists {
            for &(kind, signal) in *list {
                self.entries.push(ModulatorIndex::quant_from_usize_unchecked(self.signals.len()));
                self.signals.push(ModulatorSignal { kind, signal });
            }
            self.list_starts.push(self.entries.len() as u32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modulator_dynamics::{MappingModulation, MemoryModulation, NeuronModulation};

    #[test]
    fn list_zero_is_no_modulators() {
        let modulation = RayonModulation::default();
        let levels = modulation.levels();
        assert_eq!(levels.mapping(ModulatorListIndex::<u32>::NONE), MappingModulation::NONE);
        assert_eq!(levels.neuron(ModulatorListIndex::<u32>::NONE), NeuronModulation::NONE);
        assert_eq!(levels.memory(ModulatorListIndex::<u32>::NONE), MemoryModulation::NONE);
    }

    #[test]
    fn a_mapping_without_a_list_is_open_and_without_modulators_there_is_nothing_to_do() {
        let modulation = RayonModulation::default();
        assert!(modulation.is_empty());
        assert_eq!(modulation.transmission(ModulatorListIndex::<u16>::NONE), ModulatedStrength::Open);
    }

    #[test]
    fn scaling_rounds_in_the_quantization_of_the_destination() {
        let mut output = CorticalAreaNeuronPotential::new(0.5f32);
        scale_output(&mut output, ModulatedStrength::Scaled(1.5));
        assert_eq!(output.deref().to_bits(), 0.75f32.to_bits());
        let mut output = CorticalAreaNeuronPotential::new(half::f16::from_f32(3.0));
        scale_output(&mut output, ModulatedStrength::Scaled(0.5));
        assert_eq!(output.deref(), half::f16::from_f32(1.5));
    }
}

#[cfg(all(test, feature = "allow-reshape-edits"))]
mod engine_tests;
