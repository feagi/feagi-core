//! CPU modulators: the signal phase, and synapse gate and gain. Only `RayonModulation::step` and the modulator replace edit write, between
//! bursts or as a burst's last phase. No locks, atomics or per burst allocation.

#[cfg(feature = "allow-reshape-edits")]
use super::connectome::RayonConnectome;
use super::connectome::{RayonDataNeuronMembranePotentialsCollection, RayonTableCorticalCollection};
use super::firing::RayonFiring;
use super::kept_charges::KeptCharges;
use crate::modulator_dynamics::{modulator_signal, step_modulator, ModulatedStrength, ModulationLevels, ModulatorSignal};
#[cfg(feature = "allow-reshape-edits")]
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeResultantModulationReplace, ConnectomeReshapeStepModulationReplace, LearnedMappingModulation,
    ModulatorPlacement,
};
#[cfg(feature = "allow-reshape-edits")]
use connectome_basis::modulation::{ModulatorKind, ModulatorTarget};
#[cfg(feature = "allow-reshape-edits")]
use connectome_basis::neuron_models::neuron_models::{feagi_legacy, feagi_legacy_memory};
#[cfg(feature = "allow-reshape-edits")]
use crate::neuron_model_dynamics::{CPUParallelNeuronDynamics, NeuronCPUParallelDynamics};
#[cfg(feature = "allow-reshape-edits")]
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
#[cfg(feature = "allow-reshape-edits")]
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantKind;
use connectome_basis::modulation::{ModulatorIndex, ModulatorListIndex, ModulatorSettings, ModulatorState, ModulatorStrength};
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
#[cfg(feature = "allow-reshape-edits")]
use connectome_basis::neuron_models::neuron_models::NMKind;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
#[cfg(feature = "allow-reshape-edits")]
use feagi_basis::collections::quant_indexed::quant_indexed::QuantIndexedVector;
use feagi_basis::neurons::CorticalAreaNeuronPotential;
use feagi_basis::prelude::{QuantizedDecimalUnwrappedTrait, QuantizedUnsignedIntegerTrait};
use feagi_basis::quantization::quantizable::{QuantizedDecimalTrait, QuantizedUnsignedIntegerUnwrappedTrait};

/// One modulator: what it is, what it watches, and where it is in its effect
#[derive(Debug)]
struct Modulator {
    settings: ModulatorSettings,
    state: ModulatorState,
    /// The driver by engine index; None: nothing starts it. A watched area can't be removed, as its index would go to the next new area.
    driver: Option<EngineCorticalIndex<u32>>,
    /// Where the neurons of its driver start in `graded`, if it is graded
    graded_start: Option<usize>,
}

/// The modulators of a connectome with their signals, and who is on which list. Everything else reads it through `levels`
pub struct RayonModulation {
    /// The loop of the phase
    modulators: Vec<Modulator>,
    /// What the phase writes and targets read, one per modulator
    signals: Vec<ModulatorSignal>,
    /// List `i` is `entries[list_starts[i]..list_starts[i + 1]]`. List 0 is empty and stands for no modulators
    list_starts: Vec<u32>,
    entries: Vec<ModulatorIndex<u32>>,
    /// All neurons of the drivers of graded modulators
    graded: KeptCharges,
}

/// The table of lists while there are none, apart from list 0
const NO_LISTS: [u32; 2] = [0, 0];

impl Default for RayonModulation {
    fn default() -> Self {
        Self {
            modulators: Vec::new(),
            signals: Vec::new(),
            list_starts: NO_LISTS.to_vec(),
            entries: Vec::new(),
            graded: KeptCharges::default(),
        }
    }
}

impl RayonModulation {
    /// If a modulator watches this area
    #[cfg(feature = "allow-reshape-edits")]
    pub(super) fn drives<Q: QuantizedUnsignedIntegerUnwrappedTrait>(&self, area: EngineCorticalIndex<Q>) -> bool {
        let drivers = self.modulators.iter().filter_map(|modulator| modulator.driver);
        drivers.into_iter().any(|driver| driver.quant_to_usize() == area.quant_to_usize())
    }

    /// What every target gets from its list
    pub fn levels(&self) -> ModulationLevels<'_> {
        ModulationLevels::new(&self.signals, &self.list_starts, &self.entries)
    }

    /// What each modulator says, by its position in the edit that set them
    pub fn signals(&self) -> &[ModulatorSignal] {
        &self.signals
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

    /// Keeps the charge the neurons of the drivers of graded modulators enter the neuron step with, as that is what they fire with
    pub(super) fn keep_graded_charges<FIQ: FeagiIndexQuantization>(
        &mut self,
        table_cortical: &RayonTableCorticalCollection<FIQ>,
        potentials: &RayonDataNeuronMembranePotentialsCollection<FIQ>,
    ) {
        self.graded.keep(table_cortical, potentials);
    }

    /// The phase: what the driver of each modulator did in this burst becomes its signal. One without a driver stays silent
    pub(super) fn step<FIQ: FeagiIndexQuantization>(&mut self, table_cortical: &RayonTableCorticalCollection<FIQ>, firing: &RayonFiring<FIQ>) {
        for (modulator, signal) in self.modulators.iter_mut().zip(&mut self.signals) {
            let Some(driver) = modulator.driver else { continue };
            let area = table_cortical.area(driver);
            let fired = firing.first_fired(area.first_group, area.number_neurons());
            // The charge only matters if it is graded
            let fired_with = fired.map(|neuron| modulator.graded_start.map_or(0.0, |start| self.graded.charge(start + neuron)));
            let is_in_effect = step_modulator(&mut modulator.state, modulator.settings.timing(), fired_with);
            signal.signal = modulator_signal(&modulator.settings, is_in_effect, modulator.state.held_potential);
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
    for placement in &step.modulators {
        if let Some(driver) = &placement.driver {
            area_of(driver)?;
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
    let check_list = |takes: fn(ModulatorKind) -> bool, list: usize| -> Result<(), ConnectomeReshapeError<FIQ>> {
        let Some(place) = list.checked_sub(1) else {
            return Err(ConnectomeReshapeError::ModulationTargetListIsNone);
        };
        let acts_on_target = |modulator: &ModulatorIndex<_>| takes(step.modulators[modulator.quant_to_usize()].settings.kind());
        match step.lists.get(place) {
            Some(list) if list.iter().any(acts_on_target) => Ok(()),
            _ => Err(ConnectomeReshapeError::ModulationTargetListDoesNotFit),
        }
    };
    let acts_on_mappings: fn(ModulatorKind) -> bool = |kind| kind.target() == ModulatorTarget::Mapping;
    for (area, list) in &step.areas {
        let takes: fn(ModulatorKind) -> bool = match area_of(area)?.neuron_model {
            NMKind::FeagiLegacy(_) => |kind| feagi_legacy::MODULATOR_KINDS.contains(&kind),
            NMKind::FeagiLegacyMemory(_) => |kind| feagi_legacy_memory::MODULATOR_KINDS.contains(&kind),
            _ => return Err(ConnectomeReshapeError::ModulationNeuronModelHasNone(*area)),
        };
        check_list(takes, list.quant_to_usize())?;
    }
    for (mapping, list) in &step.mappings {
        // The allocator knows which slots hold an axon bundle. The table keeps what a removed one left in its slot
        if bundles.get(mapping.quant_to_usize()).and_then(Option::as_ref).is_none() {
            return Err(ConnectomeReshapeError::ModulationUnknownMapping(*mapping));
        }
        check_list(acts_on_mappings, list.quant_to_usize())?;
    }
    let mut learned_places = Vec::with_capacity(step.learned_mappings.len());
    for LearnedMappingModulation { source, destination, list } in &step.learned_mappings {
        let mut mappings = data.learned_mappings.mappings.iter();
        let place = mappings.position(|mapping| mapping.source == *source && mapping.destination == *destination);
        learned_places.push(place.ok_or(ConnectomeReshapeError::ModulationUnknownLearnedMapping(*source, *destination))?);
        check_list(acts_on_mappings, list.quant_to_usize())?;
    }
    // A target with two lists would leave it to the order which one counts
    if has_duplicates(step.areas.iter().map(|(area, _)| area.quant_to_usize()))
        || has_duplicates(step.mappings.iter().map(|(mapping, _)| mapping.quant_to_usize()))
        || has_duplicates(learned_places.iter().copied())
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
    let mut modulators = Vec::with_capacity(step.modulators.len());
    let mut signals = Vec::with_capacity(step.modulators.len());
    let mut graded = KeptCharges::default();
    for ModulatorPlacement { settings, driver, previous } in &step.modulators {
        let driver = driver.map(|driver| EngineCorticalIndex::quant_from_usize_unchecked(driver.quant_to_usize()));
        // What was running goes on, with the signal it had, as phases 1, 4 and 5 of the next burst still read that one. A new one is silent,
        // so a new gate is closed from the start. One that watches something else now, or nothing any more, starts over
        let running = previous
            .map(|previous| (&old.modulators[previous.quant_to_usize()], old.signals[previous.quant_to_usize()].signal))
            .filter(|(old, _)| old.driver.is_some() && old.driver == driver);
        let (state, signal) = running.map_or((ModulatorState::IDLE, 0.0), |(old, signal)| (old.state, signal));
        let graded_start = match (settings.strength(), driver) {
            (ModulatorStrength::Graded { .. }, Some(driver)) => {
                Some(graded.add_area(driver, data.table_cortical.area(driver).number_neurons()))
            }
            _ => None,
        };
        modulators.push(Modulator { settings: *settings, state, driver, graded_start });
        signals.push(ModulatorSignal { kind: settings.kind(), signal });
    }
    // The areas of the legacy neuron model that list one of these kinds
    let areas_that_list = |kinds: [ModulatorKind; 2]| -> Vec<usize> {
        let is_one = |modulator: &ModulatorIndex<_>| kinds.contains(&step.modulators[modulator.quant_to_usize()].settings.kind());
        let is_legacy = |area: usize| matches!(areas[area].as_ref().unwrap().neuron_model, NMKind::FeagiLegacy(_));
        let targets = step.areas.iter().map(|(area, list)| (area.quant_to_usize(), &step.lists[list.quant_to_usize() - 1]));
        targets.filter(|(area, list)| is_legacy(*area) && list.iter().any(is_one)).map(|(area, _)| area).collect()
    };
    // Those leak like an area with leak settings, and those have their factors worked out once per burst
    let leaks_modulated = areas_that_list([ModulatorKind::Leak, ModulatorKind::ConstantLeak]);
    let firing_modulated = areas_that_list([ModulatorKind::FiringThreshold, ModulatorKind::FiringProbability]);

    data.modulation = RayonModulation {
        modulators,
        signals,
        list_starts,
        entries,
        graded,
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
    for mapping in &mut data.learned_mappings.mappings {
        mapping.modulation = ModulatorListIndex::NONE;
    }
    for (place, target) in learned_places.into_iter().zip(&step.learned_mappings) {
        data.learned_mappings.mappings[place].modulation = target.list;
    }
    super::leak_regulation::set_modulated_areas(areas, leaks_modulated, data);
    // Back to their own threshold and chance. Phase 1d then writes those of the areas that list modulators of them
    for area in data.cortical_model_data.feagi_legacy_32_bit.iter_mut() {
        <CPUParallelNeuronDynamics<FIQ, NMFeagiLegacyQuantKind> as NeuronCPUParallelDynamics<FIQ, NMFeagiLegacyQuantStandard32Bit>>::process_model_cortical_area_properties(
            &area.properties,
            &mut area.scratch,
        );
    }
    let firing_modulated = firing_modulated.into_iter().map(EngineCorticalIndex::quant_from_usize_unchecked).collect();
    data.phase_1_cortical_dynamics.cortical_indexes_dynamics = QuantIndexedVector::from_vec(firing_modulated);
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

#[cfg(all(test, feature = "allow-reshape-edits"))]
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
    use crate::modulator_dynamics::{LeakModulation, MappingModulation};

    #[test]
    fn list_zero_is_no_modulators() {
        let modulation = RayonModulation::default();
        let levels = modulation.levels();
        assert_eq!(levels.mapping(ModulatorListIndex::<u32>::NONE), MappingModulation::NONE);
        assert_eq!(levels.leak(ModulatorListIndex::<u32>::NONE), LeakModulation::NONE);
        assert_eq!(levels.list(ModulatorListIndex::<u32>::NONE).signals().count(), 0);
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
