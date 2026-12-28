//! The most bytes the arrays of the engine may hold. The estimate is the length of every array times the size of what it stores, so it
//! walks no neurons. It leaves out what memory areas fill while running, which is not limited

use crate::burst_cpu::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::connectome::{
    RayonConnectome, RayonDataCorticalModelElement, RayonDataNeuronModelElement, RayonDataSynapseModelElement, RayonNeuronModel,
    RayonPhase3Visualization, RayonSynapseElement, RayonSynapseModel, RayonTableAxonBundleElement, RayonTableCorticalElement,
    RayonVisualizedAreaKind,
};
use crate::burst_cpu::parallel_burst_engines::rayon_engine::firing::RayonFiring;
use crate::burst_cpu::shared_structs::{NeuronInputSlots, PerNeuronUbiquitousFlags};
#[cfg(feature = "allow-reshape-edits")]
use super::area_resize::visualization_bytes;
#[cfg(feature = "allow-reshape-edits")]
use crate::burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeResultantCheckRoom, ConnectomeReshapeStepCheckRoom, ConnectomeReshapeStepHandler,
    RoomStep, RoomToAddAgain,
};
#[cfg(feature = "allow-reshape-edits")]
use crate::{
    burst_cpu::parallel_burst_engines::rayon_engine::{
        allocator::runs,
        area_resize::{checked_layout, properties_of},
        connectome::{with_neurogenesis, with_neuron_model, with_synapse_model},
        learned_links::RayonLearnedMapping,
        mapping_allocator::{bytes_of_new_rings, fits, number_neurons},
    },
    connectome_basis::neuron_layout::NeuronLayoutParameters,
    connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator,
    connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag,
    connectome_basis::neuron_models::neuron_models::NMEnum,
    connectome_basis::quantization_levels::MembranePotentialQuantization,
};
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, EngineNeuronIndex};
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::spike_train::BURSTS_PER_WORD as WORD_BURSTS;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::basis::collections::quant_indexed::quant_indexed::QuantIndexedVector;
use crate::basis::neurons::CorticalAreaNeuronPotential;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::quantization::quantizable::DecimalQuantizationLevel;
use half::{bf16, f16};

const BURSTS_PER_WORD: usize = WORD_BURSTS as usize;

/// A sum of bytes in checked 64 bit numbers. Once it overflows, it stays so
#[derive(Clone, Copy, Debug)]
pub(super) struct Estimate(Option<u64>);

impl Estimate {
    pub(super) fn of(bytes: u64) -> Self {
        Self(Some(bytes))
    }

    /// `count` things of `each` bytes
    pub(super) fn items(self, count: usize, each: usize) -> Self {
        let bytes = u64::try_from(count).ok().and_then(|count| count.checked_mul(u64::try_from(each).ok()?));
        Self(self.0.and_then(|sum| sum.checked_add(bytes?)))
    }

    pub(super) fn plus(self, other: Self) -> Self {
        Self(self.0.and_then(|sum| sum.checked_add(other.0?)))
    }

    pub(super) fn bytes(self, bytes: usize) -> Self {
        self.items(1, bytes)
    }

    /// Without `other`, which is a part of this sum
    #[cfg(feature = "allow-reshape-edits")]
    pub(super) fn less(self, other: Self) -> Self {
        Self(self.0.and_then(|sum| sum.checked_sub(other.0?)))
    }

    /// `u64::MAX` after an overflow
    pub(super) fn needed(&self) -> u64 {
        self.0.unwrap_or(u64::MAX)
    }

    /// If the sum is at most `most`. Never after an overflow
    pub(super) fn fits(&self, most: u64) -> bool {
        self.0.is_some_and(|needed| needed <= most)
    }

    /// Refuses a sum over `most`, and every sum that overflowed
    #[cfg(feature = "allow-reshape-edits")]
    pub(super) fn check<FIQ: FeagiIndexQuantization>(self, most: u64) -> Result<(), ConnectomeReshapeError<FIQ>> {
        if self.fits(most) {
            return Ok(());
        }
        Err(ConnectomeReshapeError::WouldExceedMemory { needed_bytes: self.needed(), most_bytes: most })
    }
}

fn vector<QI: QuantizedUnsignedIntegerTrait, D>(sum: Estimate, vector: &QuantIndexedVector<QI, D>) -> Estimate {
    sum.items(vector.len(), core::mem::size_of::<D>())
}

impl<FIQ: FeagiIndexQuantization> RayonConnectome<FIQ> {
    /// What the arrays hold now
    pub(super) fn estimate_held(&self) -> Estimate {
        let mut sum = Estimate::of(0).bytes(self.phase_3_visualization.number_bytes());
        sum = vector(sum, &self.phase_1_cortical_dynamics.cortical_indexes_dynamics);
        sum = vector(sum, &self.phase_2_neuron_dynamics.neuron_indexes_dynamics);
        sum = vector(sum, &self.phase_2_neuron_dynamics.neuron_flags);
        sum = vector(sum, &self.phase_4_axon_bundle_dynamics.axon_bundle_indexes_dynamics);
        sum = vector(sum, &self.phase_5_synapse_dynamics.synapses);
        sum = vector(sum, &self.phase_6_consolidator_dynamics.neuron_inputs);
        sum = vector(sum, &self.table_cortical.cortical_lookups);
        sum = vector(sum, &self.table_axon_bundle.axon_bundle_lookups);
        let cortical = &self.cortical_model_data;
        sum = vector(sum, &cortical.exclusive_death_float_16);
        sum = vector(sum, &cortical.exclusive_death_bfloat_16);
        sum = vector(sum, &cortical.exclusive_death_float_32);
        sum = vector(sum, &cortical.exclusive_death_float_64);
        sum = vector(sum, &cortical.exclusive_power_float_16);
        sum = vector(sum, &cortical.exclusive_power_bfloat_16);
        sum = vector(sum, &cortical.exclusive_power_float_32);
        sum = vector(sum, &cortical.exclusive_power_float_64);
        sum = vector(sum, &cortical.feagi_simple_32_bit);
        sum = vector(sum, &cortical.feagi_advanced_32_bit);
        sum = vector(sum, &cortical.feagi_legacy_32_bit);
        sum = vector(sum, &cortical.feagi_legacy_memory_32_bit);
        let neurons = &self.neuron_model_data;
        sum = vector(sum, &neurons.exclusive_death_float_16);
        sum = vector(sum, &neurons.exclusive_death_bfloat_16);
        sum = vector(sum, &neurons.exclusive_death_float_32);
        sum = vector(sum, &neurons.exclusive_death_float_64);
        sum = vector(sum, &neurons.exclusive_power_float_16);
        sum = vector(sum, &neurons.exclusive_power_bfloat_16);
        sum = vector(sum, &neurons.exclusive_power_float_32);
        sum = vector(sum, &neurons.exclusive_power_float_64);
        sum = vector(sum, &neurons.feagi_simple_32_bit);
        sum = vector(sum, &neurons.feagi_advanced_32_bit);
        sum = vector(sum, &neurons.feagi_legacy_32_bit);
        sum = vector(sum, &neurons.feagi_legacy_memory_32_bit);
        let potentials = &self.neuron_potentials;
        sum = vector(sum, &potentials.exclusive_death_float_16);
        sum = vector(sum, &potentials.exclusive_death_bfloat_16);
        sum = vector(sum, &potentials.exclusive_death_float_32);
        sum = vector(sum, &potentials.exclusive_death_float_64);
        sum = vector(sum, &potentials.exclusive_power_float_16);
        sum = vector(sum, &potentials.exclusive_power_bfloat_16);
        sum = vector(sum, &potentials.exclusive_power_float_32);
        sum = vector(sum, &potentials.exclusive_power_float_64);
        sum = vector(sum, &potentials.feagi_simple_32_bit);
        sum = vector(sum, &potentials.feagi_advanced_32_bit);
        sum = vector(sum, &potentials.feagi_legacy_32_bit);
        sum = vector(sum, &potentials.feagi_legacy_memory_32_bit);
        let slots = &self.neuron_input_slots;
        sum = vector(sum, &slots.float_16);
        sum = vector(sum, &slots.bfloat_16);
        sum = vector(sum, &slots.float_32);
        sum = vector(sum, &slots.float_64);
        let bundles = &self.axon_bundle_model_data;
        sum = vector(sum, &bundles.voxel_multiplier_float_32);
        sum = vector(sum, &bundles.voxel_plastic_float_32);
        let synapses = &self.synapse_model_data;
        sum = vector(sum, &synapses.voxel_multiplier_float_32);
        sum = vector(sum, &synapses.voxel_plastic_float_32);
        sum = vector(sum, &synapses.voxel_plastic_float_32_destination_neurons);
        sum.bytes(self.delayed_inputs.bytes_held())
            .bytes(self.firing.bytes_held())
            .bytes(self.learned_mappings.bytes_held())
            .bytes(self.areas_with_charges.charges.bytes_held())
    }
}

/// What every neuron of an area of neuron model `NM` takes in the arrays of the engine, without its spike trains and visualization
pub(super) fn bytes_per_neuron<FIQ: FeagiIndexQuantization, NM: RayonNeuronModel>() -> usize {
    core::mem::size_of::<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>>()
        + core::mem::size_of::<PerNeuronUbiquitousFlags>()
        + core::mem::size_of::<NeuronInputSlots<FIQ>>()
        + core::mem::size_of::<RayonDataNeuronModelElement<NM>>()
        + core::mem::size_of::<CorticalAreaNeuronPotential<NM::MembranePotentialQuant>>()
}

/// What every synapse of synapse model `SM` takes, without its input slot
pub(super) fn bytes_per_synapse<FIQ: FeagiIndexQuantization, SM: RayonSynapseModel>() -> usize {
    let destination = if SM::IS_TRAINABLE { core::mem::size_of::<EngineNeuronIndex<FIQ::NeuronIndexCountQuant>>() } else { 0 };
    core::mem::size_of::<RayonSynapseElement<FIQ>>() + core::mem::size_of::<RayonDataSynapseModelElement<SM>>() + destination
}

/// What an input slot takes for a membrane potential quantization
pub(super) fn bytes_per_input_slot(level: DecimalQuantizationLevel) -> usize {
    match level {
        DecimalQuantizationLevel::F16 => core::mem::size_of::<CorticalAreaNeuronPotential<f16>>(),
        DecimalQuantizationLevel::BF16 => core::mem::size_of::<CorticalAreaNeuronPotential<bf16>>(),
        DecimalQuantizationLevel::F32 => core::mem::size_of::<CorticalAreaNeuronPotential<f32>>(),
        DecimalQuantizationLevel::F64 => core::mem::size_of::<CorticalAreaNeuronPotential<f64>>(),
        DecimalQuantizationLevel::StorageF8 => 0,
    }
}

/// What a spike train reaching back `bursts` bursts takes for one neuron: whole words
pub(super) fn bytes_per_spike_train(bursts: usize) -> usize {
    bursts.div_ceil(BURSTS_PER_WORD) * core::mem::size_of::<u32>()
}

pub(super) fn bytes_of_cortical_table_element<FIQ: FeagiIndexQuantization>() -> usize {
    // And its count of neurons that fired (`firing.rs`)
    core::mem::size_of::<RayonTableCorticalElement<FIQ>>() + core::mem::size_of::<FIQ::NeuronIndexCountQuant>()
}

pub(super) fn bytes_of_bundle_table_element<FIQ: FeagiIndexQuantization>() -> usize {
    core::mem::size_of::<RayonTableAxonBundleElement<FIQ>>()
}

/// What adding an area of neuron model `NM` takes, with its places in the tables where no free one is there to reuse
pub(super) fn bytes_of_new_area<FIQ: FeagiIndexQuantization, NM: RayonNeuronModel>(
    neurons: usize,
    spike_train_bursts: usize,
    visualization_kind: RayonVisualizedAreaKind,
    has_free_area_slot: bool,
    has_free_model_area_slot: bool,
) -> Estimate {
    let mut needed = Estimate::of(0)
        .items(neurons, bytes_per_neuron::<FIQ, NM>())
        .items(neurons, bytes_per_spike_train(spike_train_bursts))
        .bytes(RayonFiring::<FIQ>::bytes_of_groups(neurons))
        .bytes(RayonPhase3Visualization::<FIQ>::bytes_of_area(neurons, visualization_kind));
    if !has_free_area_slot {
        needed = needed.bytes(bytes_of_cortical_table_element::<FIQ>());
    }
    if !has_free_model_area_slot {
        needed = needed.bytes(core::mem::size_of::<RayonDataCorticalModelElement<NM>>());
    }
    // Its place in the list of the areas that run their cortical level dynamics
    needed.bytes(core::mem::size_of::<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>>())
}

/// Answers if there is room for an edit. Changes nothing
#[cfg(feature = "allow-reshape-edits")]
impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepCheckRoom<FIQ>, RayonConnectome<FIQ>> for RayonConnectomeAllocator<FIQ> {
    async fn handle_reshape(
        &mut self,
        step: ConnectomeReshapeStepCheckRoom<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<ConnectomeReshapeResultantCheckRoom, ConnectomeReshapeError<FIQ>> {
        self.check_room(&step, data).map(|()| ConnectomeReshapeResultantCheckRoom)
    }
}

#[cfg(feature = "allow-reshape-edits")]
impl<FIQ: FeagiIndexQuantization> RayonConnectomeAllocator<FIQ> {
    /// Bounds every add of the steps: all held plus all added, nothing taken off. For what is added again it holds if only what was
    /// taken out comes back: first the learned mappings, area by area, into areas with no entries at that time, then all mapping
    /// entries in one step
    fn check_room(&self, edit: &ConnectomeReshapeStepCheckRoom<FIQ>, data: &RayonConnectome<FIQ>) -> Result<(), ConnectomeReshapeError<FIQ>> {
        let mut needed = data.estimate_held();
        let (mut new_slots, mut new_synapses) = (0usize, 0usize);
        // An add or a resize also refuses when its counts can't be indexed, an add even after it has written
        let mut indexed = IndexRoom {
            neurons: data.phase_2_neuron_dynamics.neuron_indexes_dynamics.len(),
            visualization: data.phase_3_visualization.number_bytes(),
            areas: 0,
        };
        for (step, room) in edit.steps.iter().enumerate() {
            let earlier = &edit.steps[..step];
            match room {
                RoomStep::NewArea(neurogenesis) => {
                    needed = needed.plus(self.room_of_new_area(neurogenesis, earlier)?);
                    self.index_new_area(neurogenesis, &mut indexed, data)?;
                }
                RoomStep::AddAgain(again) => {
                    new_synapses = new_synapses.saturating_add(again.new_synapses.quant_to_usize());
                    if !fits::<FIQ::SynapseIndexCountQuant>(data.phase_5_synapse_dynamics.synapses.len(), new_synapses) {
                        return Err(ConnectomeReshapeError::TooManySynapses);
                    }
                    self.index_resizes(again, earlier, &mut indexed)?;
                    needed = self.room_to_add_again(again, earlier, needed, &mut new_slots, data)?;
                }
            }
        }
        needed.check::<FIQ>(self.most_bytes())
    }

    fn index_new_area(
        &self,
        neurogenesis: &NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>,
        indexed: &mut IndexRoom,
        data: &RayonConnectome<FIQ>,
    ) -> Result<(), ConnectomeReshapeError<FIQ>> {
        let neurons = with_neurogenesis!(neurogenesis, neurogenesis, NM => {
            neurons_and_bursts::<FIQ, NM>(neurogenesis).ok_or(ConnectomeReshapeError::UnknownFailure)?.0
        });
        indexed.areas += 1;
        indexed.neurons = indexed.neurons.saturating_add(neurons);
        let kind = Self::visualization_kind(neurogenesis.kind());
        indexed.visualization = indexed.visualization.saturating_add(RayonPhase3Visualization::<FIQ>::bytes_of_area(neurons, kind));
        let new_indexes = indexed.areas.saturating_sub(self.number_free_area_slots());
        if !fits::<FIQ::CorticalAreaIndexCountQuant>(data.table_cortical.cortical_lookups.len(), new_indexes)
            || !fits::<FIQ::NeuronIndexCountQuant>(indexed.neurons, 0)
            || !RayonPhase3Visualization::<FIQ>::can_hold(indexed.visualization)
        {
            return Err(ConnectomeReshapeError::ExceedsIndexQuantization);
        }
        Ok(())
    }

    /// The old neurons of a resized area are gone before the new ones are written
    fn index_resizes(&self, again: &RoomToAddAgain<FIQ>, earlier: &[RoomStep<FIQ>], indexed: &mut IndexRoom) -> Result<(), ConnectomeReshapeError<FIQ>> {
        for room in again.areas.iter().filter(|room| room.new_neurons.quant_to_usize() > 0) {
            let details = self.area_details(&room.area)?;
            let new = room.new_neurons.quant_to_usize();
            let old = resized_to(earlier, room.area).unwrap_or_else(|| number_neurons(details));
            indexed.neurons = indexed.neurons.saturating_sub(old).saturating_add(new);
            indexed.visualization = indexed.visualization.saturating_sub(visualization_bytes::<FIQ>(old)).saturating_add(visualization_bytes::<FIQ>(new));
            if !fits::<FIQ::NeuronIndexCountQuant>(indexed.neurons, 0) || !RayonPhase3Visualization::<FIQ>::can_hold(indexed.visualization) {
                return Err(ConnectomeReshapeError::ResizeTooManyNeurons(room.area));
            }
        }
        Ok(())
    }

    /// What the add of this area takes once the earlier steps are done, which may have used the free places
    fn room_of_new_area(
        &self,
        neurogenesis: &NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>,
        earlier: &[RoomStep<FIQ>],
    ) -> Result<Estimate, ConnectomeReshapeError<FIQ>> {
        let kind = neurogenesis.kind();
        if !runs(kind) {
            return Err(ConnectomeReshapeError::NeuronModelNotRunnable);
        }
        let new_areas = |of_kind: bool| {
            earlier.iter().filter(|step| matches!(step, RoomStep::NewArea(other) if !of_kind || other.kind() == kind)).count()
        };
        let has_free_area_slot = new_areas(false) < self.number_free_area_slots();
        let has_free_model_area_slot = new_areas(true) < self.number_free_model_area_slots(kind);
        Ok(with_neurogenesis!(neurogenesis, neurogenesis, NM => {
            let (neurons, spike_train_bursts) = neurons_and_bursts::<FIQ, NM>(neurogenesis).ok_or(ConnectomeReshapeError::UnknownFailure)?;
            bytes_of_new_area::<FIQ, NM>(neurons, spike_train_bursts, Self::visualization_kind(kind), has_free_area_slot, has_free_model_area_slot)
        }))
    }

    fn room_to_add_again(
        &self,
        again: &RoomToAddAgain<FIQ>,
        earlier: &[RoomStep<FIQ>],
        mut needed: Estimate,
        new_slots: &mut usize,
        data: &RayonConnectome<FIQ>,
    ) -> Result<Estimate, ConnectomeReshapeError<FIQ>> {
        // The largest of the synapse models that enter the named areas, so of those that come back
        let mut synapse_bytes = 0;
        for room in &again.areas {
            let details = self.area_details(&room.area)?;
            let (level, neuron_bytes) = with_neuron_model!(
                details.neuron_model,
                NM => (<NM as MembranePotentialQuantization>::MEMBRANE_POTENTIAL_QUANT_LEVEL, bytes_per_neuron::<FIQ, NM>()),
                _ => return Err(ConnectomeReshapeError::UnknownFailure)
            );
            let new_neurons = room.new_neurons.quant_to_usize();
            let input_slots = room.input_slots.quant_to_usize();
            let neurons = match new_neurons {
                0 => resized_to(earlier, room.area).unwrap_or_else(|| number_neurons(details)),
                _ => new_neurons,
            };
            if new_neurons > 0 {
                needed = needed
                    .items(neurons, neuron_bytes)
                    .items(neurons, bytes_per_spike_train(data.firing.spike_train_bursts(&room.area)))
                    .bytes(RayonFiring::<FIQ>::bytes_of_groups(neurons))
                    .bytes(RayonPhase3Visualization::<FIQ>::bytes_of_area(
                        neurons,
                        Self::visualization_kind(details.neuron_model),
                    ));
                // Not a memory area, as those have no size to change
                for mapping in data.learned_mappings.mappings.iter().filter(|mapping| mapping.destination == room.area) {
                    needed = needed.bytes(RayonLearnedMapping::<FIQ, SMV2VPlasticFloat32Definition>::bytes_always(
                        mapping.source_slots,
                        0,
                        neurons,
                        mapping.most_links,
                    ));
                }
            }

            // Learned slots are laid out, and then again with the entries after other areas took the room behind them
            let grows = input_slots.saturating_add(details.learned_incoming.len().saturating_mul(neurons));
            *new_slots = new_slots.saturating_add(grows);
            let number_slots = data.neuron_input_slots.len_of(level).ok_or(ConnectomeReshapeError::UnknownFailure)?;
            if !fits::<FIQ::SynapseIndexCountQuant>(number_slots, *new_slots) {
                return Err(ConnectomeReshapeError::TooManySynapses);
            }
            // Twice, as the rings of an add before are still held while the next makes its own
            let old_ring = data
                .delayed_inputs
                .ring_length_of(data.table_cortical.cortical_lookups.get(room.area).and_then(|area| area.delayed_inputs));
            let rings = bytes_of_new_rings(level, neurons, input_slots, again.longest_delay, old_ring);
            needed = needed.items(grows, bytes_per_input_slot(level)).bytes(rings).bytes(rings);

            for bundle in &details.incoming_axon_bundles {
                let table = data
                    .table_axon_bundle
                    .axon_bundle_lookups
                    .get(*bundle)
                    .ok_or(ConnectomeReshapeError::UnknownFailure)?;
                synapse_bytes = synapse_bytes.max(with_synapse_model!(table.synapse_model_quant_identifier, SM => bytes_per_synapse::<FIQ, SM>()));
            }
        }
        Ok(needed.items(again.new_synapses.quant_to_usize(), synapse_bytes))
    }
}

/// What the steps so far take of the places that can be indexed
#[cfg(feature = "allow-reshape-edits")]
struct IndexRoom {
    neurons: usize,
    visualization: usize,
    areas: usize,
}

/// The neurons an earlier step gave the area instead of those it has now
#[cfg(feature = "allow-reshape-edits")]
fn resized_to<FIQ: FeagiIndexQuantization>(earlier: &[RoomStep<FIQ>], area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) -> Option<usize> {
    earlier.iter().rev().find_map(|step| match step {
        RoomStep::AddAgain(before) => before
            .areas
            .iter()
            .find(|other| other.area == area && other.new_neurons.quant_to_usize() > 0)
            .map(|other| other.new_neurons.quant_to_usize()),
        RoomStep::NewArea(_) => None,
    })
}

/// The neurons the area will have and how far back its neuron model looks at their fires. None if the neurogenesis is not sound
#[cfg(feature = "allow-reshape-edits")]
fn neurons_and_bursts<FIQ: FeagiIndexQuantization, NM: RayonNeuronModel>(
    neurogenesis: &NeurogenesisStorageOrGenerator<FIQ, NM>,
) -> Option<(usize, usize)> {
    let layout = checked_layout(neurogenesis)?;
    Some((layout.get_number_neurons_to_allocate_for().quant_to_usize(), NM::spike_train_bursts(properties_of(neurogenesis))))
}

#[cfg(all(test, feature = "allow-reshape-edits"))]
mod tests {
    use super::*;
    use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
    use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;

    type Error = ConnectomeReshapeError<FeagiIndexQuantizationLegacy>;

    #[test]
    fn a_legacy_neuron_takes_45_bytes_with_its_leak_state() {
        assert_eq!(bytes_per_neuron::<FeagiIndexQuantizationLegacy, NMFeagiLegacyQuantStandard32Bit>(), 45);
    }

    #[test]
    fn a_sum_that_overflows_is_refused_with_the_largest_number() {
        let sum = Estimate::of(u64::MAX - 1).items(2, 1);
        assert_eq!(sum.needed(), u64::MAX);
        // Even a limit of the largest number does not take it
        assert!(matches!(sum.check::<FeagiIndexQuantizationLegacy>(u64::MAX), Err(Error::WouldExceedMemory { needed_bytes: u64::MAX, most_bytes: u64::MAX })));
        assert!(matches!(Estimate::of(0).items(usize::MAX, usize::MAX).check::<FeagiIndexQuantizationLegacy>(10), Err(Error::WouldExceedMemory { needed_bytes: u64::MAX, .. })));
        // Once over, a smaller addition does not bring it back
        assert_eq!(sum.bytes(0).needed(), u64::MAX);
    }

    #[test]
    fn a_sum_is_taken_up_to_the_limit_and_refused_one_byte_past_it() {
        let sum = Estimate::of(10).items(3, 5);
        assert!(sum.check::<FeagiIndexQuantizationLegacy>(25).is_ok());
        assert!(matches!(sum.check::<FeagiIndexQuantizationLegacy>(24), Err(Error::WouldExceedMemory { needed_bytes: 25, most_bytes: 24 })));
    }

    use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::wrapped as memory_wrapped;
    use crate::connectome_basis::neuron_layout::linear::NeuronLayoutLinear;
    use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
    use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
    use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
    use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantEnum;
    use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::{
        NMFeagiLegacyMemoryDataCorticalInternal, NMFeagiLegacyMemoryDataCorticalProperties, NMFeagiLegacyMemoryDataCorticalVariance,
        NMFeagiLegacyMemoryDataNeuronInternal,
    };
    use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
    use crate::connectome_basis::neuron_models::neuron_models::{NMEnum, NMKind};
    use core::num::{NonZeroU16, NonZeroU32};
    use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationMini;
    use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
    use crate::basis::neurons::CorticalAreaNeuronPotential;

    #[test]
    fn new_areas_that_together_cannot_be_indexed_are_refused() {
        use crate::basis::neurons::CorticalAreaNeuronCount as Count;
        type Mini = FeagiIndexQuantizationMini;
        let allocator = RayonConnectomeAllocator::<Mini>::with_most_bytes(u64::MAX);
        let data = RayonConnectome::<Mini>::default();
        let asked = |areas: usize, neurons: usize| {
            let steps = (0..areas).map(|_| RoomStep::NewArea(mini_memory_neurogenesis(Count::quant_from_usize_unchecked(neurons)))).collect();
            allocator.check_room(&ConnectomeReshapeStepCheckRoom { steps }, &data)
        };
        assert!(asked(1, 40_000).is_ok());
        assert!(matches!(asked(2, 40_000), Err(ConnectomeReshapeError::ExceedsIndexQuantization)));
        // More areas than a byte counts
        assert!(asked(255, 1).is_ok());
        assert!(matches!(asked(300, 1), Err(ConnectomeReshapeError::ExceedsIndexQuantization)));
    }

    //region Room for an edit

    use crate::burst_cpu::parallel_burst_engines::rayon_engine::area_removal_tests::{Brain, Kind};
    use crate::burst_cpu::parallel_burst_engines::rayon_engine::combined_tests::edit;
    use crate::burst_cpu::parallel_burst_engines::rayon_engine::learned_links_tests::{props, try_learned};
    use crate::burst_basis::burst_engine::BurstEngine;
    use crate::burst_basis::connectome_editing::{ConnectomeEditEnum, ConnectomeEditError};
    use crate::connectome_basis::synapse_models::voxel_to_voxel::SynapseCount;
    use crate::basis::neurons::CorticalAreaNeuronCount;
    use crate::burst_cpu::parallel_burst_engines::rayon_engine::mapping_allocator::tests::add;
    use crate::burst_basis::connectome_reshaping::{AreaRoom, ConnectomeReshapeStepCheckRoom, RoomStep, RoomToAddAgain, ConnectomeReshapeStepLearnedMappingRemove, ConnectomeReshapeStepMemoryInputRemove};
    use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
    use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::PlasticityMode;
    use crate::basis::parallelism::block_on_thread;

    const INPUT: usize = 1;
    const RESIZED: usize = 2;
    const OTHER: usize = 3;
    const MEMORY: usize = 4;
    const TWIN: usize = 5;
    const SPARE: usize = 6;
    /// Listed, and so laid out, before the resized area
    const EARLIER: usize = 0;
    const SECOND_MEMORY: usize = 7;

    fn ask(brain: &mut Brain, question: &ConnectomeReshapeStepCheckRoom<FeagiIndexQuantizationLegacy>, most_bytes: u64) -> Result<(), Error> {
        brain.engine.connectome_allocator.set_most_bytes(most_bytes);
        let edit: ConnectomeEditEnum<FeagiIndexQuantizationLegacy> = question.clone().into();
        assert!(!edit.pauses_bursting());
        match block_on_thread(brain.engine.run_connectome_edit(edit)) {
            Ok(_) => Ok(()),
            Err(ConnectomeEditError::ConnectomeReshapingError(error)) => Err(error),
            Err(other) => panic!("another error: {other}"),
        }
    }

    /// Resizes as the genome does: everything off, the resize command for each area, everything back with the adds into one area in a
    /// row. Asks for room first, and then does it all with exactly that as the limit
    fn resize_by_steps(neurons: usize, delay: u8, has_twin: bool) {
        let delay = SynapticDelay::new(delay).unwrap();
        let learned = props(3, 1, 1, 1, PlasticityMode::CoFiring);
        let mut brain = Brain::without_chance();
        brain.add(INPUT, 3, Kind::Input, 1.0);
        brain.add(SPARE, 5, Kind::Relay, 1.0);
        brain.add(RESIZED, 4, Kind::Relay, 1.0);
        brain.add(OTHER, 6, Kind::Relay, 1.0);
        brain.add_memory(MEMORY, 2);
        brain.add_memory_input(MEMORY, RESIZED);
        if has_twin {
            brain.add_twin(TWIN, RESIZED, MEMORY);
            brain.link(TWIN, OTHER);
        }
        brain.link(INPUT, SPARE);
        brain.link(INPUT, OTHER);
        brain.link_delayed(INPUT, RESIZED, delay);
        brain.learn(RESIZED, OTHER);
        brain.link(RESIZED, RESIZED);
        brain.link(RESIZED, SPARE);
        brain.add(EARLIER, 5, Kind::Relay, 1.0);
        brain.link(EARLIER, RESIZED);
        brain.link(RESIZED, EARLIER);
        brain.add_memory(SECOND_MEMORY, 2);
        brain.add_memory_input(SECOND_MEMORY, INPUT);
        // Learned mappings into the resized area, with the delay and without one
        try_learned(&mut brain, MEMORY, RESIZED, learned.clone(), delay, None).unwrap();
        try_learned(&mut brain, SECOND_MEMORY, RESIZED, learned.clone(), SynapticDelay::SHORTEST, None).unwrap();
        // Leaves input slots and a bundle index free in front
        brain.remove_bundle_of_link(usize::from(has_twin));
        brain.run(20);

        let resized = if has_twin { vec![RESIZED, TWIN] } else { vec![RESIZED] };
        let size = |brain: &Brain, id: usize| if resized.contains(&id) { neurons } else { brain.placed(id).neurons };
        let mut detached: Vec<_> = brain
            .links
            .iter()
            .filter(|link| resized.contains(&link.from) || resized.contains(&link.to))
            .map(|link| (link.to, link.bundle, link.from, link.delay, link.plastic.is_some()))
            .collect();
        // The order they come back in: by destination, and there by index
        detached.sort_by_key(|(to, bundle, ..)| (*to, bundle.quant_to_usize()));

        let mut affected = resized.clone();
        for (to, ..) in &detached {
            if !affected.contains(to) {
                affected.push(*to);
            }
        }
        let areas: Vec<_> = affected
            .iter()
            .map(|id| {
                let area = brain.area(*id);
                let learned_into = brain.engine.connectome_allocator.area_details(&area).unwrap().learned_incoming.len();
                let synapses: usize = brain
                    .links
                    .iter()
                    .filter(|link| link.to == *id)
                    .map(|link| size(&brain, link.from) * size(&brain, *id))
                    .sum();
                AreaRoom {
                    area,
                    new_neurons: CorticalAreaNeuronCount::quant_from_usize_unchecked(if resized.contains(id) { neurons } else { 0 }),
                    input_slots: SynapseCount::quant_from_usize_unchecked(synapses + learned_into * size(&brain, *id)),
                }
            })
            .collect();
        let new_synapses = detached.iter().map(|(to, _, from, ..)| size(&brain, *from) * size(&brain, *to)).sum();
        // What the engine counts the input slot array to grow by: the slots of each area, and the learned ones of the resized area again
        let learned_again = brain.engine.connectome_allocator.area_details(&brain.area(RESIZED)).unwrap().learned_incoming.len() * neurons;
        let counted = areas.iter().map(|room| room.input_slots.quant_to_usize()).sum::<usize>() + learned_again;
        let again = RoomToAddAgain {
            areas,
            new_synapses: SynapseCount::quant_from_usize_unchecked(new_synapses),
            longest_delay: delay,
        };
        let question = ConnectomeReshapeStepCheckRoom { steps: vec![RoomStep::AddAgain(again)] };

        let before = (brain.state(), brain.lengths(), brain.engine.rayon_data.estimate_held().needed());
        let Err(Error::WouldExceedMemory { needed_bytes: answer, .. }) = ask(&mut brain, &question, 0) else {
            panic!("there is no room in 0 bytes")
        };
        assert!(matches!(ask(&mut brain, &question, answer - 1), Err(Error::WouldExceedMemory { .. })));
        assert!(ask(&mut brain, &question, answer).is_ok());
        assert_eq!(
            (brain.state(), brain.lengths(), brain.engine.rayon_data.estimate_held().needed()),
            before,
            "asking changes nothing"
        );

        for (_, bundle, ..) in detached.iter().rev() {
            brain.try_remove_bundle(*bundle).unwrap();
        }
        let slots_before = brain.engine.rayon_data.neuron_input_slots.float_32.len();
        let (memory, area) = (brain.area(MEMORY), brain.area(RESIZED));
        for source_index in [memory, brain.area(SECOND_MEMORY)] {
            edit(&mut brain.engine, ConnectomeReshapeStepLearnedMappingRemove { source_index, destination_index: area }.into());
        }
        edit(
            &mut brain.engine,
            ConnectomeReshapeStepMemoryInputRemove {
                source_index: area,
                memory_index: memory,
            }
            .into(),
        );
        for id in &resized {
            let step = brain.resize_step(*id, neurons);
            brain.try_resize_detached(step, *id, neurons).unwrap();
        }
        // Each add panics if it is refused
        brain.inputs.retain(|(_, source)| *source != RESIZED);
        brain.twins.clear();
        brain.add_memory_input(MEMORY, RESIZED);
        if has_twin {
            brain.play_back_into(TWIN, RESIZED, MEMORY);
        }
        // As the genome adds them: the learned mappings, then every mapping entry in one step
        try_learned(&mut brain, MEMORY, RESIZED, learned.clone(), delay, None).unwrap();
        try_learned(&mut brain, SECOND_MEMORY, RESIZED, learned, SynapticDelay::SHORTEST, None).unwrap();
        let entries: Vec<_> = detached.iter().map(|&(to, _, from, delay, is_plastic)| (from, to, delay.bursts(), is_plastic)).collect();
        add(&mut brain, &entries).unwrap();
        for (link, (_, bundle, ..)) in brain.links[brain.links.len() - detached.len()..].iter().zip(&detached) {
            assert_eq!(link.bundle, *bundle, "each gets its old index");
        }
        let grown = brain.engine.rayon_data.neuron_input_slots.float_32.len() - slots_before;
        assert!(grown <= counted, "the input slots grew by {grown}, {counted} counted");
        brain.check_integrity();
        let held = brain.engine.rayon_data.estimate_held().needed();
        assert!(held <= answer, "{held} bytes held, {answer} answered");
        brain.run(20);
    }

    #[test]
    fn a_resize_fits_in_what_the_engine_answers_for_it() {
        for (neurons, delay, has_twin) in [(1, 1, false), (4, 3, false), (40, 1, false), (2, 5, true), (90, 1, true), (300, 1, false), (300, 8, true)] {
            resize_by_steps(neurons, delay, has_twin);
        }
    }

    /// The limit is what the brain holds now
    fn fill(brain: &mut Brain) {
        let held = brain.engine.rayon_data.estimate_held().needed();
        brain.engine.connectome_allocator.set_most_bytes(held);
    }

    #[test]
    fn a_delayed_mapping_into_a_large_area_comes_back_after_a_shrink_at_the_limit() {
        let delay = SynapticDelay::new(8).unwrap();
        let mut brain = Brain::without_chance();
        brain.add(INPUT, 4, Kind::Relay, 1.0);
        brain.add(OTHER, 200, Kind::Relay, 1.0);
        brain.link_delayed(INPUT, OTHER, delay);
        fill(&mut brain);
        brain.try_remove_bundle(brain.links[0].bundle).unwrap();
        let step = brain.resize_step(INPUT, 3);
        brain.try_resize_detached(step, INPUT, 3).unwrap();
        add(&mut brain, &[(INPUT, OTHER, delay.bursts(), false)]).unwrap();
        brain.check_integrity();
    }

    /// Learned mappings are added one at a time, before the other mappings, so the mappings find the buffers the learned one made
    #[test]
    fn delayed_mappings_into_a_large_area_come_back_one_step_after_another_after_a_shrink_at_the_limit() {
        let delay = SynapticDelay::new(3).unwrap();
        let learned = props(3, 1, 1, 1, PlasticityMode::CoFiring);
        let mut brain = Brain::without_chance();
        brain.add(INPUT, 4, Kind::Input, 1.0);
        brain.add_memory(MEMORY, 2);
        brain.add_memory_input(MEMORY, INPUT);
        brain.add(OTHER, 200, Kind::Relay, 1.0);
        try_learned(&mut brain, MEMORY, OTHER, learned.clone(), delay, None).unwrap();
        brain.link_delayed(INPUT, OTHER, delay);
        fill(&mut brain);
        brain.try_remove_bundle(brain.links[0].bundle).unwrap();
        let (source_index, destination_index) = (brain.area(MEMORY), brain.area(OTHER));
        edit(&mut brain.engine, ConnectomeReshapeStepLearnedMappingRemove { source_index, destination_index }.into());
        let step = brain.resize_step(OTHER, 199);
        brain.try_resize_detached(step, OTHER, 199).unwrap();
        try_learned(&mut brain, MEMORY, OTHER, learned, delay, None).unwrap();
        add(&mut brain, &[(INPUT, OTHER, delay.bursts(), false)]).unwrap();
        brain.check_integrity();
    }

    fn mini_memory_neurogenesis(slots: CorticalAreaNeuronCount<u16>) -> NMEnum<NMNeurogenesisStorageOrGeneratorTag<FeagiIndexQuantizationMini>> {
        {
            let one = CorticalAreaNeuronPotential::QUANT_ONE;
            let generator = NeurogenesisGeneratorUniformDefault::<FeagiIndexQuantizationMini, NMFeagiLegacyMemoryQuantStandard32Bit> {
                universal_properties: NeuronModelUniversalCorticalProperties {
                    cortical_level_psp: one,
                    is_psp_uniform: true,
                    is_psp_using_neuron_potential: false,
                },
                neuron_layout: NeuronLayoutLinear::new(slots),
                cortical_properties: NMFeagiLegacyMemoryDataCorticalProperties::new(
                    NonZeroU16::MIN,
                    memory_wrapped::Period::new(1_000.0),
                    memory_wrapped::Period::new(1.0),
                    memory_wrapped::Period::new(2_000.0),
                    None,
                    true,
                    one,
                    one,
                    CorticalAreaNeuronPotential::QUANT_ZERO,
                    memory_wrapped::Period::new(0.0),
                    0,
                    memory_wrapped::Period::new(0.0),
                ),
                cortical_internal: NMFeagiLegacyMemoryDataCorticalInternal::default(),
                cortical_variance: NMFeagiLegacyMemoryDataCorticalVariance::new(),
                neuron_internal: NMFeagiLegacyMemoryDataNeuronInternal::default(),
            };
            NMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(generator)))
        }
    }
}
