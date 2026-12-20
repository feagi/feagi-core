//! The modulators of the CPU engine: the level step, the gate and gain of synapses, and what drivers are told to do
//!
//! Everything that reads the levels reads the ones the last level step made. Only [`RayonModulation::step`] and an
//! edit of the plan write them, between bursts or between the synapses and the consolidation. No locks, no atomics
//! and no allocation per burst: every buffer is made when the plan is replaced.

#[cfg(feature = "allow-reshape-edits")]
use super::connectome::RayonConnectome;
use super::connectome::{with_neuron_model, RayonNeuronModel};
use crate::shared_structs::PerNeuronUbiquitousFlags;
#[cfg(feature = "allow-reshape-edits")]
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeResultantModulationReplace, ConnectomeReshapeStepModulationReplace,
};
#[cfg(feature = "allow-reshape-edits")]
use connectome_basis::modulation::{
    check_subscriptions, refresh_levels, MemoryModulationIndex, ModulatorIndex, ModulatorKind, ModulatorTarget, ModulatorTiming, NeuronModulationIndex,
};
use connectome_basis::modulation::{
    step_modulators, DriverCommand, DriverFiring, LevelsMut, MappingModulation, MappingModulationIndex, MemoryModulation, ModulatedStrength,
    ModulationLevels, ModulatorSettings, ModulatorState, ModulatorStrength, NeuronModulation, Subscription,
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
    /// The lowest neuron that fired in this burst, set by the level step
    first_fired: Option<usize>,
}

/// The modulators of a connectome, and what they make of their targets in this burst. Written only by the
/// level step, between the synapses and the consolidation. Everything else reads `levels`
pub struct RayonModulation {
    mapping_levels: Vec<MappingModulation>,
    neuron_levels: Vec<NeuronModulation>,
    memory_levels: Vec<MemoryModulation>,
    modulators: Vec<ModulatorSettings>,
    states: Vec<ModulatorState>,
    subscriptions: Vec<Subscription<u32>>,
    /// Per modulator, the index in `driver_areas` of its driver
    drivers: Vec<usize>,
    driver_areas: Vec<DriverArea>,
    /// What the level step hands over, per modulator
    firing: Vec<DriverFiring>,
    commands: Vec<DriverCommand>,
    /// The charge, as it enters the neuron step, of every neuron of the driver areas of graded modulators
    charges: Vec<f32>,
}

impl Default for RayonModulation {
    /// Each table has one entry, `NONE`, at index 0
    fn default() -> Self {
        Self {
            mapping_levels: vec![MappingModulation::NONE],
            neuron_levels: vec![NeuronModulation::NONE],
            memory_levels: vec![MemoryModulation::NONE],
            modulators: Vec::new(),
            states: Vec::new(),
            subscriptions: Vec::new(),
            drivers: Vec::new(),
            driver_areas: Vec::new(),
            firing: Vec::new(),
            commands: Vec::new(),
            charges: Vec::new(),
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

    /// The levels of the three tables, for reading
    pub fn levels(&self) -> ModulationLevels<'_> {
        ModulationLevels::new(&self.mapping_levels, &self.neuron_levels, &self.memory_levels)
    }

    /// Whether the connectome has no modulators at all, in which case the level step has nothing to do
    pub fn is_empty(&self) -> bool {
        self.modulators.is_empty()
    }

    /// What a mapping entry passes on in this burst. One comparison for an entry without a list
    pub fn transmission<Q: QuantizedUnsignedIntegerUnwrappedTrait>(&self, list: MappingModulationIndex<Q>) -> ModulatedStrength {
        if list == MappingModulationIndex::NONE {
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

    /// The level step: what the drivers did in this burst becomes the levels of the next one, and drivers with a
    /// timing of their own are told what to do. `flags` are those of all neurons of the engine
    pub(super) fn step(&mut self, flags: &mut [PerNeuronUbiquitousFlags]) {
        // Each driver area is looked at once, however many modulators it drives
        for area in &mut self.driver_areas {
            area.first_fired = flags[area.engine_start..area.engine_start + area.number_neurons]
                .iter()
                .position(PerNeuronUbiquitousFlags::scratch_is_firing);
        }
        for ((firing, &driver), settings) in self.firing.iter_mut().zip(&self.drivers).zip(&self.modulators) {
            let area = &self.driver_areas[driver];
            *firing = match (area.first_fired, settings.strength(), area.charges_start) {
                (None, _, _) => DriverFiring::SILENT,
                (Some(local), ModulatorStrength::Graded { .. }, Some(start)) => DriverFiring {
                    fired: true,
                    potential: self.charges[start + local],
                },
                (Some(_), _, _) => DriverFiring { fired: true, potential: 0.0 },
            };
        }
        step_modulators(
            &self.modulators,
            &mut self.states,
            &self.firing,
            &self.subscriptions,
            LevelsMut::new(&mut self.mapping_levels, &mut self.neuron_levels, &mut self.memory_levels),
            &mut self.commands,
        );
        for (&command, &driver) in self.commands.iter().zip(&self.drivers) {
            // Only drivers with a timing of their own are ever told anything, and they have one neuron
            let flags = &mut flags[self.driver_areas[driver].engine_start];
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

    // One table of levels per kind of target, as long as the highest list that has a subscription. List 0 is `NONE`
    let (mut mapping_length, mut neuron_length, mut memory_length) = (1usize, 1usize, 1usize);
    for subscription in &step.subscriptions {
        let Some(placement) = step.modulators.get(subscription.modulator.quant_to_usize()) else {
            continue; // `check_subscriptions` refuses it
        };
        let length = match placement.settings.kind().target() {
            ModulatorTarget::Mapping => &mut mapping_length,
            ModulatorTarget::NeuronArea => &mut neuron_length,
            ModulatorTarget::MemoryArea => &mut memory_length,
        };
        *length = (*length).max(subscription.list.quant_to_usize() + 1);
    }
    // Which lists have a subscription, by kind of target. A target on any other would silently be open
    let mut subscribed = [vec![false; mapping_length], vec![false; neuron_length], vec![false; memory_length]];
    for subscription in &step.subscriptions {
        if let Some(placement) = step.modulators.get(subscription.modulator.quant_to_usize()) {
            let table = match placement.settings.kind().target() {
                ModulatorTarget::Mapping => 0,
                ModulatorTarget::NeuronArea => 1,
                ModulatorTarget::MemoryArea => 2,
            };
            subscribed[table][subscription.list.quant_to_usize()] = true;
        }
    }
    let check_list = |table: usize, list: usize| -> Result<(), ConnectomeReshapeError<FIQ>> {
        if list == 0 {
            return Err(ConnectomeReshapeError::ModulationTargetListIsNone);
        }
        if !subscribed[table].get(list).copied().unwrap_or(false) {
            return Err(ConnectomeReshapeError::ModulationTargetListHasNoSubscription);
        }
        Ok(())
    };
    for (area, list) in &step.neuron_areas {
        let details = area_of(area)?;
        if !matches!(details.neuron_model, NMKind::FeagiLegacy(_)) {
            return Err(ConnectomeReshapeError::ModulationNeuronModelHasNone(*area));
        }
        check_list(1, list.quant_to_usize())?;
    }
    for (area, list) in &step.memory_areas {
        let details = area_of(area)?;
        if !matches!(details.neuron_model, NMKind::MemoryFireHashing(_)) {
            return Err(ConnectomeReshapeError::ModulationNeuronModelHasNone(*area));
        }
        check_list(2, list.quant_to_usize())?;
    }
    for (mapping, list) in &step.mappings {
        // The allocator knows which slots hold an axon bundle. The table keeps what a removed one left in its slot
        if bundles.get(mapping.quant_to_usize()).and_then(Option::as_ref).is_none() {
            return Err(ConnectomeReshapeError::ModulationUnknownMapping(*mapping));
        }
        check_list(0, list.quant_to_usize())?;
    }
    let settings: Vec<ModulatorSettings> = step.modulators.iter().map(|placement| placement.settings).collect();
    check_subscriptions(&settings, &step.subscriptions, mapping_length, neuron_length, memory_length)
        .map_err(ConnectomeReshapeError::ModulationSubscriptionRefused)?;
    // A target with two lists would leave it to the order which one counts
    if has_duplicates(step.neuron_areas.iter().map(|(area, _)| area.quant_to_usize()))
        || has_duplicates(step.memory_areas.iter().map(|(area, _)| area.quant_to_usize()))
        || has_duplicates(step.mappings.iter().map(|(mapping, _)| mapping.quant_to_usize()))
    {
        return Err(ConnectomeReshapeError::ModulationTargetNamedTwice);
    }
    let subscriptions = step
        .subscriptions
        .iter()
        .map(|subscription| {
            let to_u32 = |value: usize| u32::try_from(value).map_err(|_| ConnectomeReshapeError::ExceedsIndexQuantization);
            Ok(Subscription {
                list: to_u32(subscription.list.quant_to_usize())?,
                modulator: ModulatorIndex::new(to_u32(subscription.modulator.quant_to_usize())?),
            })
        })
        .collect::<Result<Vec<_>, ConnectomeReshapeError<FIQ>>>()?;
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

    let states: Vec<ModulatorState> = step
        .modulators
        .iter()
        .map(|placement| {
            placement
                .previous
                .map_or(ModulatorState::IDLE, |previous| old.states[previous.quant_to_usize()])
        })
        .collect();

    // Every target goes back to no list, then gets the one named
    for area in data.table_cortical.cortical_lookups.iter_mut() {
        area.neuron_modulation = NeuronModulationIndex::NONE;
        area.memory_modulation = MemoryModulationIndex::NONE;
    }
    for mapping in data.table_axon_bundle.axon_bundle_lookups.iter_mut() {
        mapping.modulation = MappingModulationIndex::NONE;
    }
    for (area, list) in &step.neuron_areas {
        data.table_cortical.cortical_lookups.get_mut(*area).unwrap().neuron_modulation = *list;
    }
    for (area, list) in &step.memory_areas {
        data.table_cortical.cortical_lookups.get_mut(*area).unwrap().memory_modulation = *list;
    }
    for (mapping, list) in &step.mappings {
        data.table_axon_bundle.axon_bundle_lookups.get_mut(*mapping).unwrap().modulation = *list;
    }

    let number_modulators = settings.len();
    let modulation = &mut data.modulation;
    modulation.mapping_levels.clear();
    modulation.mapping_levels.resize(mapping_length, MappingModulation::NONE);
    modulation.neuron_levels.clear();
    modulation.neuron_levels.resize(neuron_length, NeuronModulation::NONE);
    modulation.memory_levels.clear();
    modulation.memory_levels.resize(memory_length, MemoryModulation::NONE);
    modulation.modulators = settings;
    modulation.states = states;
    modulation.subscriptions = subscriptions;
    modulation.drivers = drivers;
    modulation.driver_areas = driver_areas;
    modulation.firing = vec![DriverFiring::SILENT; number_modulators];
    modulation.commands = vec![DriverCommand::Free; number_modulators];
    modulation.charges = vec![0.0; charges];
    // From the signals that were kept, so a new gate is closed from the start
    refresh_levels(
        &modulation.modulators,
        &modulation.states,
        &modulation.subscriptions,
        LevelsMut::new(
            &mut modulation.mapping_levels,
            &mut modulation.neuron_levels,
            &mut modulation.memory_levels,
        ),
    );

    // An area whose list holds a modulator of its leak leaks like one with leak settings
    let changes_leak = |list: usize| {
        step.subscriptions.iter().any(|subscription| {
            let kind = step.modulators[subscription.modulator.quant_to_usize()].settings.kind();
            subscription.list.quant_to_usize() == list && matches!(kind, ModulatorKind::Leak | ModulatorKind::ConstantLeak)
        })
    };
    let modulated = step.neuron_areas.iter().filter(|(_, list)| changes_leak(list.quant_to_usize())).map(|(area, _)| area.quant_to_usize()).collect();
    super::leak_regulation::set_modulated_areas(areas, modulated, data);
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
    /// Sets the levels of every list of mappings by hand, for testing what reads them
    pub(super) fn set_mapping_levels(&mut self, levels: Vec<MappingModulation>) {
        self.mapping_levels = levels;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use connectome_basis::modulation::{MappingModulationIndex, MemoryModulationIndex, NeuronModulationIndex};

    #[test]
    fn default_levels_hold_none_at_index_zero() {
        let modulation = RayonModulation::default();
        let levels = modulation.levels();
        assert_eq!(levels.mapping(MappingModulationIndex::<u32>::NONE), MappingModulation::NONE);
        assert_eq!(levels.neuron(NeuronModulationIndex::<u32>::NONE), NeuronModulation::NONE);
        assert_eq!(levels.memory(MemoryModulationIndex::<u32>::NONE), MemoryModulation::NONE);
    }

    #[test]
    fn a_mapping_without_a_list_is_open_and_an_empty_plan_has_nothing_to_do() {
        let modulation = RayonModulation::default();
        assert!(modulation.is_empty());
        assert_eq!(modulation.transmission(MappingModulationIndex::<u16>::NONE), ModulatedStrength::Open);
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
