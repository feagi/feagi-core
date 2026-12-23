//! Adding mappings to the connectome. Every synapse of an area's incoming axon bundles has an input slot
//! of its own, with those entering the same neuron next to each other. So adding a mapping moves the
//! slots of the whole destination area, and every synapse already entering it has to be pointed to its
//! new one
// TODO adding several mappings into the same area does this for each. They should be added together

use crate::parallel_burst_engines::rayon_engine::allocator::{AxonBundleDetails, CorticalAreaDetails, RayonConnectomeAllocator};
use crate::parallel_burst_engines::rayon_engine::connectome::{
    with_neuron_model, with_synaptogenesis, RayonConnectome, RayonDataAxonBundleModelElement, RayonDataSynapseModelElement, RayonNeuronModel, RayonSynapseElement, RayonSynapseModel,
    RayonTableAxonBundleElement,
};
use crate::parallel_burst_engines::rayon_engine::memory_limit::{
    bytes_of_bundle_table_element, bytes_per_input_slot, bytes_per_spike_train, bytes_per_synapse, Estimate,
};
use crate::shared_structs::{InverseOutgoingConnectionCount, NeuronInputSlotIndex, NeuronInputSlots};
use connectome_basis::modulation::ModulatorListIndex;
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeResultantVoxelToVoxelMappingEntryAdd, ConnectomeReshapeStep, ConnectomeReshapeStepHandler,
    ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, EngineNeuronIndex, NeuronModelNeuronQuantIndex};
use connectome_basis::neuron_models::neuron_models::NMKind;
use connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapperEnum;
use connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use connectome_basis::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, EngineAxonBundleIndex, EngineSynapseIndex, SynapseCount, SynapseModelAxonBundleQuantIndex, SynapseV2VModelParameter};
use core::ops::Range;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::quantization::quantizable::DecimalQuantizationLevel;

impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_reshape(
        &mut self,
        step: ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {
        let mapping_axon_index = with_synaptogenesis!(step.synaptogenesis, s, SM => self.add_mapping_entry(step.source_index, step.destination_index, s, step.delay, data))?;
        Ok(ConnectomeReshapeResultantVoxelToVoxelMappingEntryAdd { mapping_axon_index })
    }
}

/// An area an axon bundle joins, and where its neurons start in the engine
pub(super) struct Endpoint<FIQ: FeagiIndexQuantization> {
    pub(super) index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub(super) neuron_start: usize,
}

/// Where the input slots of an area will be
pub(super) struct InputSlotsPlan {
    pub(super) level: DecimalQuantizationLevel,
    /// Slots of each neuron of the area, by local index: those of learned mappings and one for every synapse entering it
    pub(super) inputs_per_neuron: Vec<usize>,
    pub(super) slots: Range<usize>,
    /// How many slots must be added for `slots` to exist
    pub(super) additional_slots: usize,
    /// The free slots of this quantization once `slots` is in use
    free_after: Vec<Range<usize>>,
    /// Of all mappings into the area, learned ones included
    pub(super) longest_delay: SynapticDelay,
    /// The delay of each learned mapping into the area. Slot `k` of every neuron is the one of entry `k`
    pub(super) learned: Vec<SynapticDelay>,
}

impl<FIQ: FeagiIndexQuantization> RayonConnectomeAllocator<FIQ> {
    /// Adds an axon bundle and its synapses. Everything that can fail is checked first, so an error
    /// that isn't corruption changed nothing
    // TODO check the layouts of the mapper are those of the areas
    fn add_mapping_entry<SM: RayonSynapseModel>(
        &mut self,
        source_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        destination_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        synaptogenesis: impl VoxelToVoxelSynaptogenesis<FIQ, SM>,
        delay: SynapticDelay,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>, ConnectomeReshapeError<FIQ>> {
        synaptogenesis.check_against_rule().map_err(|_| ConnectomeReshapeError::InvalidSynaptogenesis)?;
        // A memory area sends only through learned mappings, so the outgoing count of its neurons has one owner
        if matches!(self.area_details(&source_index)?.neuron_model, NMKind::FeagiLegacyMemory(_)) {
            return Err(ConnectomeReshapeError::MappingSourceIsMemory(source_index));
        }
        let mapper = synaptogenesis.connectivity_rule().clone();
        let source_neuron_start = self.area_details(&source_index)?.occupied_phase_2_engine_neuron_slots.0.quant_to_usize();
        let destination_neuron_start = self.area_details(&destination_index)?.occupied_phase_2_engine_neuron_slots.0.quant_to_usize();

        // The vectors per synapse model are never longer than these, so always fit too
        let synapse_start = data.phase_5_synapse_dynamics.synapses.len();
        let number_bundles = data.table_axon_bundle.axon_bundle_lookups.len();
        // A slot of a removed axon bundle is taken first
        let is_slot_reused = self.next_free_axon_bundle().is_some();
        if !fits::<FIQ::SynapseIndexCountQuant>(synapse_start, mapper.number_of_neuron_pairs().quant_to_usize())
            || (!is_slot_reused && !fits::<FIQ::AxonBundleIndexCountQuant>(number_bundles, 1))
        {
            return Err(ConnectomeReshapeError::TooManySynapses);
        }
        let input_slots_plan = self.plan_input_slots(&destination_index, Some((&mapper, delay)), data)?;

        // The limit, before the first change
        let mut needed = data
            .estimate_held()
            .items(mapper.number_of_neuron_pairs().quant_to_usize(), bytes_per_synapse::<FIQ, SM>())
            .items(input_slots_plan.additional_slots, bytes_per_input_slot(input_slots_plan.level))
            .bytes(bytes_of_new_rings(
                input_slots_plan.level,
                input_slots_plan.inputs_per_neuron.len(),
                input_slots_plan.slots.len(),
                input_slots_plan.longest_delay,
                data.delayed_inputs.ring_length_of(data.table_cortical.cortical_lookups.get(destination_index).and_then(|area| area.delayed_inputs)),
            ));
        if !is_slot_reused {
            needed = needed.bytes(bytes_of_bundle_table_element::<FIQ>());
        }
        if !self.has_free_model_bundle_slot(SM::DEFINITION) {
            needed = needed.bytes(core::mem::size_of::<RayonDataAxonBundleModelElement<SM>>());
        }
        if needs_dynamics::<SM>() {
            needed = needed.bytes(core::mem::size_of::<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>>());
        }
        let spike_train_bursts = SM::spike_train_bursts(synaptogenesis.axon_bundle_properties());
        if spike_train_bursts > 0 {
            needed = self.add_spike_train_bytes(needed, &[source_index, destination_index], spike_train_bursts, data)?;
        }
        needed.check::<FIQ>(self.most_bytes())?;

        // Nothing below can fail unless the connectome is already corrupted
        let axon_bundle = self.write_mapping(
            None,
            Endpoint { index: source_index, neuron_start: source_neuron_start },
            Endpoint { index: destination_index, neuron_start: destination_neuron_start },
            None,
            synaptogenesis,
            delay,
            data,
        )?;
        self.area_details_mut(&source_index)?.outgoing_axon_bundles.push(axon_bundle);
        // By index, so a mapping added again under its old index gets its old place among the inputs
        let incoming = &mut self.area_details_mut(&destination_index)?.incoming_axon_bundles;
        let place = incoming.partition_point(|listed| listed.quant_to_usize() < axon_bundle.quant_to_usize());
        incoming.insert(place, axon_bundle);

        self.lay_out_input_slots(&destination_index, input_slots_plan, data)?;
        self.recount_outgoing_connections(&source_index, data)?;
        if spike_train_bursts > 0 {
            for area in [source_index, destination_index] {
                let neurons = number_neurons(self.area_details(&area)?);
                data.firing.keep_spike_trains(area, neurons, spike_train_bursts);
            }
        }
        Ok(axon_bundle)
    }

    /// What keeping spike trains of `bursts` for these areas adds to `needed`, for those whose trains don't reach that far yet
    pub(super) fn add_spike_train_bytes(
        &self,
        mut needed: Estimate,
        areas: &[EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>],
        bursts: usize,
        data: &RayonConnectome<FIQ>,
    ) -> Result<Estimate, ConnectomeReshapeError<FIQ>> {
        for (place, area) in areas.iter().enumerate() {
            if areas[..place].contains(area) {
                continue;
            }
            let kept = data.firing.spike_train_bursts(area);
            if kept < bursts {
                let neurons = number_neurons(self.area_details(area)?);
                needed = needed.items(neurons, bytes_per_spike_train(bursts) - bytes_per_spike_train(kept));
            }
        }
        Ok(needed)
    }

    /// Appends an axon bundle's synapses and table data, in `slot` if given (resize) else a free or new one, and in `model_slot` if given.
    /// Changes no area list and lays out no input slots.
    pub(super) fn write_mapping<SM: RayonSynapseModel>(
        &mut self,
        slot: Option<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>>,
        source: Endpoint<FIQ>,
        destination: Endpoint<FIQ>,
        model_slot: Option<SynapseModelAxonBundleQuantIndex<FIQ::AxonBundleIndexCountQuant>>,
        synaptogenesis: impl VoxelToVoxelSynaptogenesis<FIQ, SM>,
        delay: SynapticDelay,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>, ConnectomeReshapeError<FIQ>> {
        let (source_index, destination_index) = (source.index, destination.index);
        let (source_neuron_start, destination_neuron_start) = (source.neuron_start, destination.neuron_start);
        let mapper = synaptogenesis.connectivity_rule().clone();
        let synapse_start = data.phase_5_synapse_dynamics.synapses.len();
        let number_bundles = data.table_axon_bundle.axon_bundle_lookups.len();
        let engine_synapse_start = EngineSynapseIndex::quant_from_usize_unchecked(synapse_start);
        let reused_axon_bundle = slot.or_else(|| self.take_free_axon_bundle());
        let axon_bundle = reused_axon_bundle.unwrap_or_else(|| EngineAxonBundleIndex::quant_from_usize_unchecked(number_bundles));

        let mut is_stored = true;
        mapper.for_each_synapse(|synapse| {
            let source_neuron = EngineNeuronIndex::quant_from_usize_unchecked(source_neuron_start + synapse.source_neuron_index.quant_to_usize());
            // The slot is set once the input slots are laid out
            let element = RayonSynapseElement { axon_bundle, source_neuron, output_slot: NeuronInputSlotIndex::QUANT_ZERO };
            is_stored &= data.phase_5_synapse_dynamics.synapses.push(element).is_ok();
        });
        // Counted, as a wrong number would let this axon bundle write to the synapses of another
        let number_synapses = AxonBundleLocalSynapseCount::quant_from_usize_unchecked(data.phase_5_synapse_dynamics.synapses.len() - synapse_start);

        let collections = SM::collections_mut(data);
        let model_synapse_quant_start = QuantizedUnsignedIntegerTrait::quant_from_usize_unchecked(collections.synapses.len());
        mapper.for_each_synapse(|synapse| {
            let (internal, scratch, variance) = synaptogenesis.spawn_synapse_data_at(&synapse);
            is_stored &= collections.synapses.push(RayonDataSynapseModelElement { internal, scratch, variance }).is_ok();
        });
        if let Some(destination_neurons) = collections.destination_neurons {
            mapper.for_each_synapse(|synapse| {
                let neuron = destination_neuron_start + synapse.destination_neuron_index.quant_to_usize();
                is_stored &= destination_neurons.push(EngineNeuronIndex::quant_from_usize_unchecked(neuron)).is_ok();
            });
        }
        let (properties, internal, scratch, variance) = synaptogenesis.into_axon_bundle_data();
        let model_element = RayonDataAxonBundleModelElement { properties, internal, scratch, variance };
        let model_axon_bundle_quant_start = match model_slot.or_else(|| self.take_free_model_bundle(SM::DEFINITION)) {
            Some(slot) => {
                collections.axon_bundles.set(slot, model_element).ok_or(ConnectomeReshapeError::UnknownFailure)?;
                slot
            }
            None => collections.axon_bundles.push(model_element).map_err(|_| ConnectomeReshapeError::UnknownFailure)?,
        };

        // The whole element is written, so nothing of a removed axon bundle is left in a reused slot
        let table_element = RayonTableAxonBundleElement {
            source_cortical_index: source_index,
            destination_cortical_index: destination_index,
            engine_synapse_start,
            number_synapses,
            model_synapse_quant_start,
            model_axon_bundle_quant_start,
            synapse_model_quant_identifier: SM::DEFINITION,
            modulation: ModulatorListIndex::NONE,
        };
        is_stored &= match reused_axon_bundle {
            Some(slot) => data.table_axon_bundle.axon_bundle_lookups.set(slot, table_element).is_some(),
            None => data.table_axon_bundle.axon_bundle_lookups.push(table_element).is_ok(),
        };
        // Only bundles with data to change have dynamics to run
        if needs_dynamics::<SM>() {
            is_stored &= data.phase_4_axon_bundle_dynamics.axon_bundle_indexes_dynamics.push(axon_bundle).is_ok();
        }
        if !is_stored {
            return Err(ConnectomeReshapeError::UnknownFailure);
        }

        let details = AxonBundleDetails { mapper, engine_synapse_start, delay };
        match reused_axon_bundle {
            Some(slot) => *self.axon_bundles.get_mut(slot.quant_to_usize()).ok_or(ConnectomeReshapeError::UnknownFailure)? = Some(details),
            None => self.axon_bundles.push(Some(details)),
        }
        Ok(axon_bundle)
    }

    /// Finds where the input slots of an area go once `new_mapping` enters it too, or with the mappings it has if there is none.
    /// Changes nothing
    pub(super) fn plan_input_slots(
        &self,
        destination_index: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        new_mapping: Option<(&ConnectivityRuleMapperEnum<FIQ>, SynapticDelay)>,
        data: &RayonConnectome<FIQ>,
    ) -> Result<InputSlotsPlan, ConnectomeReshapeError<FIQ>> {
        let learned = &self.area_details(destination_index)?.learned_incoming;
        self.plan_input_slots_with(destination_index, new_mapping, learned, data)
    }

    /// [`Self::plan_input_slots`] for an area that has `learned` as its learned mappings, which may differ from what it has now
    pub(super) fn plan_input_slots_with(
        &self,
        destination_index: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        new_mapping: Option<(&ConnectivityRuleMapperEnum<FIQ>, SynapticDelay)>,
        learned: &[SynapticDelay],
        data: &RayonConnectome<FIQ>,
    ) -> Result<InputSlotsPlan, ConnectomeReshapeError<FIQ>> {
        let details = self.area_details(destination_index)?;
        let level = with_neuron_model!(
            details.neuron_model,
            NM => <NM as MembranePotentialQuantization>::MEMBRANE_POTENTIAL_QUANT_LEVEL,
            _ => return Err(ConnectomeReshapeError::UnknownFailure)
        );
        let number_slots = data.neuron_input_slots.len_of(level).ok_or(ConnectomeReshapeError::UnknownFailure)?;

        let mut inputs_per_neuron = vec![learned.len(); number_neurons(details)];
        let mut count_inputs = |mapper: &ConnectivityRuleMapperEnum<FIQ>| {
            mapper.for_each_synapse(|synapse| inputs_per_neuron[synapse.destination_neuron_index.quant_to_usize()] += 1);
        };
        let mut longest_delay = new_mapping.map_or(SynapticDelay::SHORTEST, |(_, delay)| delay);
        for delay in learned {
            longest_delay = longest_delay.max(*delay);
        }
        for axon_bundle in &details.incoming_axon_bundles {
            let bundle = self.bundle_details(axon_bundle)?;
            count_inputs(&bundle.mapper);
            longest_delay = longest_delay.max(bundle.delay);
        }
        let number_places = number_neurons(details).saturating_mul(usize::from(longest_delay.bursts()));
        if longest_delay > SynapticDelay::SHORTEST && !fits::<FIQ::SynapseIndexCountQuant>(number_places, 0) {
            return Err(ConnectomeReshapeError::ExceedsIndexQuantization);
        }
        if let Some((new_mapper, _)) = new_mapping {
            count_inputs(new_mapper);
        }
        let needed: usize = inputs_per_neuron.iter().sum();

        // What a slot holds only matters within a burst, so the new slots may overlap the current ones
        let mut free_after = self.input_slots_free.iter().find(|(l, _)| *l == level).map(|(_, free)| free.clone()).unwrap_or_default();
        give_back(&mut free_after, details.occupied_input_slots.clone());
        let slots = take_first_fit_or_end(&mut free_after, needed, number_slots);
        let additional_slots = slots.end.saturating_sub(number_slots);
        if !fits::<FIQ::SynapseIndexCountQuant>(number_slots, additional_slots) {
            return Err(ConnectomeReshapeError::TooManySynapses);
        }
        Ok(InputSlotsPlan { level, inputs_per_neuron, slots, additional_slots, free_after, longest_delay, learned: learned.to_vec() })
    }

    /// Gives every neuron of an area its input slots, and every synapse entering it one of those. The slots of learned mappings come
    /// first, so slot `k` of neuron `n` is `neuron_inputs[n].start + k`, and the synapses entering the neuron follow
    pub(super) fn lay_out_input_slots(
        &mut self,
        destination_index: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        plan: InputSlotsPlan,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<(), ConnectomeReshapeError<FIQ>> {
        data.neuron_input_slots.grow(plan.level, plan.additional_slots);
        match self.input_slots_free.iter_mut().find(|(level, _)| *level == plan.level) {
            Some((_, free)) => *free = plan.free_after,
            None => self.input_slots_free.push((plan.level, plan.free_after)),
        }
        let details = self.area_details_mut(destination_index)?;
        details.occupied_input_slots = plan.slots.clone();
        details.learned_incoming = plan.learned.clone();
        let learned_slots = plan.learned.len();
        let engine_neuron_start = details.occupied_phase_2_engine_neuron_slots.0.quant_to_usize();

        // Where the next synapse entering each neuron goes
        let mut next_slots = Vec::with_capacity(plan.inputs_per_neuron.len());
        let mut start = plan.slots.start;
        for (neuron, count) in plan.inputs_per_neuron.iter().enumerate() {
            let inputs = match count {
                0 => NeuronInputSlots::NONE,
                _ => NeuronInputSlots {
                    start: NeuronInputSlotIndex::quant_from_usize_unchecked(start),
                    count: SynapseCount::quant_from_usize_unchecked(*count),
                },
            };
            data.phase_6_consolidator_dynamics
                .neuron_inputs
                .set(EngineNeuronIndex::quant_from_usize_unchecked(engine_neuron_start + neuron), inputs)
                .ok_or(ConnectomeReshapeError::UnknownFailure)?;
            next_slots.push(start + learned_slots);
            start += count;
        }

        // A learned slot starts at 0: a new layout leaves what the slot held before, and a memory destination is only written below its
        // high water mark
        if learned_slots > 0 {
            for next in &next_slots {
                let first = next - learned_slots;
                data.neuron_input_slots.zero_slots(plan.level, first..first + learned_slots);
            }
        }

        // Of the synapse writing to each slot. Only needed if any is longer than the shortest, or if one was: an area keeps its
        // rings when the mapping that needed them is gone, as something can still be on its way
        let has_rings = data.table_cortical.cortical_lookups.get(*destination_index).is_some_and(|area| area.delayed_inputs.is_some());
        let is_delayed = plan.longest_delay > SynapticDelay::SHORTEST || has_rings;
        let mut delays = vec![SynapticDelay::SHORTEST; if is_delayed { plan.slots.len() } else { 0 }];
        if is_delayed {
            for first_synapse_slot in &next_slots {
                let first_learned = first_synapse_slot - learned_slots - plan.slots.start;
                delays[first_learned..first_learned + learned_slots].copy_from_slice(&plan.learned);
            }
        }

        for axon_bundle in &self.area_details(destination_index)?.incoming_axon_bundles {
            let bundle = self.bundle_details(axon_bundle)?;
            let synapse_start = bundle.engine_synapse_start.quant_to_usize();
            let mut is_stored = true;
            bundle.mapper.for_each_synapse(|synapse| {
                let next_slot = &mut next_slots[synapse.destination_neuron_index.quant_to_usize()];
                let synapse_index = EngineSynapseIndex::quant_from_usize_unchecked(synapse_start + synapse.synapse_index.quant_to_usize());
                match data.phase_5_synapse_dynamics.synapses.get_mut(synapse_index) {
                    Some(element) => element.output_slot = NeuronInputSlotIndex::quant_from_usize_unchecked(*next_slot),
                    None => is_stored = false,
                }
                if is_delayed {
                    delays[*next_slot - plan.slots.start] = bundle.delay;
                }
                *next_slot += 1;
            });
            if !is_stored {
                return Err(ConnectomeReshapeError::UnknownFailure);
            }
        }

        if is_delayed {
            let area = data.table_cortical.cortical_lookups.get_mut(*destination_index).ok_or(ConnectomeReshapeError::UnknownFailure)?;
            let neurons = plan.inputs_per_neuron.len();
            let delayed_inputs = data
                .delayed_inputs
                .lay_out_area(area.delayed_inputs, plan.level, neurons, plan.slots.start, delays, plan.longest_delay)
                .ok_or(ConnectomeReshapeError::UnknownFailure)?;
            area.delayed_inputs = Some(delayed_inputs);
        }
        Ok(())
    }

    /// Sets how many synapses leave each neuron of an area, over all its outgoing axon bundles
    pub(super) fn recount_outgoing_connections(
        &self,
        source_index: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<(), ConnectomeReshapeError<FIQ>> {
        let details = self.area_details(source_index)?;
        let mut outputs_per_neuron = vec![0; number_neurons(details)];
        for axon_bundle in &details.outgoing_axon_bundles {
            self.bundle_details(axon_bundle)?
                .mapper
                .for_each_synapse(|synapse| outputs_per_neuron[synapse.source_neuron_index.quant_to_usize()] += 1);
        }

        let model_neuron_start = details.occupied_model_neuron_slots.0.quant_to_usize();
        with_neuron_model!(
            details.neuron_model,
            NM => set_outgoing_connections::<FIQ, NM>(model_neuron_start, &outputs_per_neuron, data),
            _ => Err(ConnectomeReshapeError::UnknownFailure)
        )
    }

    pub(super) fn area_details(
        &self,
        index: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    ) -> Result<&CorticalAreaDetails<FIQ>, ConnectomeReshapeError<FIQ>> {
        self.cortical_areas
            .get(index.quant_to_usize())
            .and_then(Option::as_ref)
            .ok_or(ConnectomeReshapeError::InvalidCorticalAreaIndex(*index))
    }

    pub(super) fn area_details_mut(
        &mut self,
        index: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    ) -> Result<&mut CorticalAreaDetails<FIQ>, ConnectomeReshapeError<FIQ>> {
        self.get_cortical_details_mut(index).ok_or(ConnectomeReshapeError::InvalidCorticalAreaIndex(*index))
    }

    /// Of an axon bundle of an existing area, so it missing means corruption
    pub(super) fn bundle_details(
        &self,
        index: &EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>,
    ) -> Result<&AxonBundleDetails<FIQ>, ConnectomeReshapeError<FIQ>> {
        self.axon_bundles.get(index.quant_to_usize()).and_then(Option::as_ref).ok_or(ConnectomeReshapeError::UnknownFailure)
    }
}

/// [`RayonConnectomeAllocator::recount_outgoing_connections`], for the neuron model of the area
fn set_outgoing_connections<FIQ: FeagiIndexQuantization, NM: RayonNeuronModel>(
    model_neuron_start: usize,
    outputs_per_neuron: &[usize],
    data: &mut RayonConnectome<FIQ>,
) -> Result<(), ConnectomeReshapeError<FIQ>> {
    let neurons = NM::collections_mut(data).neurons;
    for (neuron, count) in outputs_per_neuron.iter().enumerate() {
        neurons
            .get_mut(NeuronModelNeuronQuantIndex::quant_from_usize_unchecked(model_neuron_start + neuron))
            .ok_or(ConnectomeReshapeError::UnknownFailure)?
            .inversed_outgoing_connection_count =
            InverseOutgoingConnectionCount::new_from_count::<FIQ>(FIQ::SynapseIndexCountQuant::quant_from_usize_unchecked(*count));
    }
    Ok(())
}

/// What the rings of an area take after its input slots are laid out again, while the old ones are still there. `longest` is the longest
/// delay into the area, `old_ring` the length of its rings now. As the lay-out does, an area that has rings keeps them
pub(super) fn bytes_of_new_rings(level: DecimalQuantizationLevel, neurons: usize, slots: usize, longest: SynapticDelay, old_ring: usize) -> usize {
    let wanted = if longest > SynapticDelay::SHORTEST { usize::from(longest.bursts()) } else { 0 };
    match wanted.max(old_ring) {
        0 => 0,
        ring => crate::parallel_burst_engines::rayon_engine::delayed_inputs::bytes_of_rings(level, neurons, ring, slots),
    }
}

/// If an axon bundle of synapse model `SM` has dynamics to run in phase 4
pub(super) fn needs_dynamics<SM: RayonSynapseModel>() -> bool {
    !(<SM::AxonBundleDataInternal as SynapseV2VModelParameter<SM>>::CAN_SKIP && <SM::AxonBundleDataScratch as SynapseV2VModelParameter<SM>>::CAN_SKIP)
}

pub(super) fn number_neurons<FIQ: FeagiIndexQuantization>(details: &CorticalAreaDetails<FIQ>) -> usize {
    let (start, end) = details.occupied_phase_2_engine_neuron_slots;
    end.quant_to_usize() - start.quant_to_usize()
}

/// If a vector indexed by `Q` can grow by `additional` elements
pub(super) fn fits<Q: QuantizedUnsignedIntegerTrait>(length: usize, additional: usize) -> bool {
    length.checked_add(additional).is_some_and(|total| total <= Q::QUANT_MAX_USIZE)
}

/// Adds a range back to the free ranges, joining it with those it touches
pub(super) fn give_back(free: &mut Vec<Range<usize>>, range: Range<usize>) {
    if range.is_empty() {
        return;
    }
    let position = free.partition_point(|other| other.start < range.start);
    free.insert(position, range);
    free.dedup_by(|next, previous| {
        let touches = previous.end == next.start;
        if touches {
            previous.end = next.end;
        }
        touches
    });
}

/// Takes `count` from the first free range large enough. If there is none, the range returned is at
/// the end, so goes past `length`
pub(super) fn take_first_fit_or_end(free: &mut Vec<Range<usize>>, count: usize, length: usize) -> Range<usize> {
    if count == 0 {
        return 0..0;
    }
    if let Some(position) = free.iter().position(|range| range.len() >= count) {
        let start = free[position].start;
        free[position].start += count;
        if free[position].is_empty() {
            free.remove(position);
        }
        return start..start + count;
    }
    let start = match free.last() {
        Some(last) if last.end == length => {
            let start = last.start;
            free.pop();
            start
        }
        _ => length,
    };
    start..start + count
}

//region Tests

#[cfg(all(test, feature = "allow-reshape-edits"))]
mod tests {
    use crate::parallel_burst_engines::rayon_engine::area_removal_tests::{Brain, Kind};
    use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

    /// The input slot of every synapse, mapping by mapping in the order given
    fn input_slots(brain: &Brain, mappings: [usize; 3]) -> Vec<Vec<usize>> {
        let data = &brain.engine.rayon_data;
        mappings
            .map(|from| {
                let table = data.table_axon_bundle.axon_bundle_lookups.get(brain.bundle_of(from, 4)).unwrap();
                let start = table.engine_synapse_start.quant_to_usize();
                let synapses = &data.phase_5_synapse_dynamics.synapses.store()[start..start + table.number_synapses.quant_to_usize()];
                synapses.iter().map(|synapse| synapse.output_slot.quant_to_usize()).collect()
            })
            .into()
    }

    #[test]
    fn a_mapping_added_again_under_its_old_index_gets_its_old_place_among_the_inputs() {
        let mut brain = Brain::without_chance();
        for (id, neurons) in [(1, 2), (2, 3), (3, 4), (4, 3)] {
            brain.add(id, neurons, Kind::Relay, 1.0);
        }
        let sources = [1, 2, 3];
        for from in sources {
            brain.link(from, 4);
        }
        let listed = |brain: &Brain| {
            brain
                .engine
                .connectome_allocator
                .area_details(&brain.area(4))
                .unwrap()
                .incoming_axon_bundles
                .clone()
        };
        let before = (listed(&brain), input_slots(&brain, sources));
        for from in sources {
            let bundle = brain.bundle_of(from, 4);
            brain.try_remove_bundle(bundle).unwrap();
            brain.link(from, 4);
            assert_eq!(brain.bundle_of(from, 4), bundle);
            assert_eq!((listed(&brain), input_slots(&brain, sources)), before, "from area {from}");
        }
    }
}
