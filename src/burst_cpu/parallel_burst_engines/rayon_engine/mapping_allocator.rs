//! Adding mappings to the connectome. Every synapse of an area's incoming axon bundles has an input slot
//! of its own, with those entering the same neuron next to each other. So adding a mapping moves the
//! slots of the whole destination area, and every synapse already entering it has to be pointed to its
//! new one. Mappings added together move them once

use crate::connectome_basis::neuron_layout::NeuronLayoutParameters;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::allocator::{AxonBundleDetails, CorticalAreaDetails, RayonConnectomeAllocator};
use crate::burst_cpu::parallel_burst_engines::rayon_engine::connectome::{
    with_neuron_model, with_synaptogenesis, RayonConnectome, RayonDataAxonBundleModelElement, RayonDataSynapseModelElement, RayonNeuronModel, RayonSynapseElement, RayonSynapseModel,
    RayonTableAxonBundleElement,
};
use crate::burst_cpu::parallel_burst_engines::rayon_engine::memory_limit::{
    bytes_of_bundle_table_element, bytes_per_spike_train, bytes_per_synapse, Estimate,
};
use crate::burst_cpu::shared_structs::{InverseOutgoingConnectionCount, NeuronInputSlotIndex, NeuronInputSlots};
use crate::connectome_basis::modulation::ModulatorListIndex;
use crate::burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeResultantVoxelToVoxelMappingEntriesAdd, ConnectomeReshapeResultantVoxelToVoxelMappingEntryAdd, ConnectomeReshapeStep,
    ConnectomeReshapeStepHandler, ConnectomeReshapeStepVoxelToVoxelMappingEntriesAdd, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, EngineNeuronIndex, NeuronModelNeuronQuantIndex};
use crate::connectome_basis::neuron_models::neuron_models::NMKind;
use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapperEnum;
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::{SMV2VData, SMV2VDefinition};
use crate::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag;
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::connectome_basis::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, EngineAxonBundleIndex, EngineSynapseIndex, SynapseCount, SynapseModelAxonBundleQuantIndex, SynapseV2VModelParameter};
use core::ops::Range;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::quantization::quantizable::DecimalQuantizationLevel;

impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_reshape(
        &mut self,
        step: ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {
        let mapping_axon_index = self.add_mapping_entries(vec![step], data)?[0];
        Ok(ConnectomeReshapeResultantVoxelToVoxelMappingEntryAdd { mapping_axon_index })
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepVoxelToVoxelMappingEntriesAdd<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_reshape(
        &mut self,
        step: ConnectomeReshapeStepVoxelToVoxelMappingEntriesAdd<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeReshapeStepVoxelToVoxelMappingEntriesAdd<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {
        let mapping_axon_indexes = self.add_mapping_entries(step.mappings, data)?;
        Ok(ConnectomeReshapeResultantVoxelToVoxelMappingEntriesAdd { mapping_axon_indexes })
    }
}

/// An area an axon bundle joins, and where its neurons start in the engine
pub(super) struct Endpoint<FIQ: FeagiIndexQuantization> {
    pub(super) index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub(super) neuron_start: usize,
}

/// What the mappings of one step take, as far as they are checked
struct Adding<FIQ: FeagiIndexQuantization> {
    synapses: usize,
    needed: Estimate,
    /// Of each mapping
    definitions: Vec<SMV2VDefinition>,
    /// The areas that need spike trains, and how long
    trains: Vec<(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, usize)>,
}

fn mapper_of<FIQ: FeagiIndexQuantization>(synaptogenesis: &SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>) -> &ConnectivityRuleMapperEnum<FIQ> {
    with_synaptogenesis!(synaptogenesis, s, SM => VoxelToVoxelSynaptogenesis::<FIQ, SM>::connectivity_rule(s))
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
    /// Adds axon bundles and their synapses, then lays out each destination once. Everything that can fail is checked first, so an
    /// error that isn't corruption changed nothing
    fn add_mapping_entries(
        &mut self,
        mappings: Vec<ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd<FIQ>>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<Vec<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>>, ConnectomeReshapeError<FIQ>> {
        let mut adding = Adding { synapses: data.phase_5_synapse_dynamics.synapses.len(), needed: data.estimate_held(), definitions: Vec::new(), trains: Vec::new() };
        for mapping in &mappings {
            with_synaptogenesis!(&mapping.synaptogenesis, s, SM => self.check_mapping::<SM>(mapping, s, &mut adding, data))?;
        }
        // Each destination once, in the order they are first listed, which is the order in which they are laid out
        let mut plans: Vec<(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, InputSlotsPlan)> = Vec::new();
        let mut needed = adding.needed;
        for mapping in &mappings {
            let destination = mapping.destination_index;
            if plans.iter().any(|(planned, _)| *planned == destination) {
                continue;
            }
            let into = mappings.iter().filter(|other| other.destination_index == destination);
            let new: Vec<_> = into.map(|other| (mapper_of(&other.synaptogenesis), other.delay)).collect();
            let plan = self.plan_input_slots_after(&destination, &new, &self.area_details(&destination)?.learned_incoming, &plans, data)?;
            needed = Self::add_layout_bytes(needed, &destination, &plan, data);
            plans.push((destination, plan));
        }
        for (area, bursts) in &adding.trains {
            needed = self.add_spike_train_bytes(needed, &[*area], *bursts, data)?;
        }
        // The limit, before the first change
        needed.check::<FIQ>(self.most_bytes())?;

        // Nothing below can fail unless the connectome is already corrupted
        let mut axon_bundles = Vec::with_capacity(mappings.len());
        let mut sources = Vec::new();
        for ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd { source_index, destination_index, synaptogenesis, delay } in mappings {
            let source = Endpoint { index: source_index, neuron_start: self.area_details(&source_index)?.occupied_phase_2_engine_neuron_slots.0.quant_to_usize() };
            let neuron_start = self.area_details(&destination_index)?.occupied_phase_2_engine_neuron_slots.0.quant_to_usize();
            let destination = Endpoint { index: destination_index, neuron_start };
            let axon_bundle = with_synaptogenesis!(synaptogenesis, s, SM => self.write_mapping(None, source, destination, None, s, delay, data))?;
            self.area_details_mut(&source_index)?.outgoing_axon_bundles.push(axon_bundle);
            // By index, so a mapping added again under its old index gets its old place among the inputs
            let incoming = &mut self.area_details_mut(&destination_index)?.incoming_axon_bundles;
            let place = incoming.partition_point(|listed| listed.quant_to_usize() < axon_bundle.quant_to_usize());
            incoming.insert(place, axon_bundle);
            if !sources.contains(&source_index) {
                sources.push(source_index);
            }
            axon_bundles.push(axon_bundle);
        }
        for (destination, plan) in plans {
            self.lay_out_input_slots(&destination, plan, data)?;
        }
        for source in sources {
            self.recount_outgoing_connections(&source, data)?;
        }
        for (area, bursts) in adding.trains {
            let neurons = number_neurons(self.area_details(&area)?);
            data.firing.keep_spike_trains(area, neurons, bursts);
        }
        Ok(axon_bundles)
    }

    /// Checks one mapping of those being added, and adds what it takes to `adding`. Changes nothing
    fn check_mapping<SM: RayonSynapseModel>(
        &self,
        mapping: &ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd<FIQ>,
        synaptogenesis: &impl VoxelToVoxelSynaptogenesis<FIQ, SM>,
        adding: &mut Adding<FIQ>,
        data: &RayonConnectome<FIQ>,
    ) -> Result<(), ConnectomeReshapeError<FIQ>> {
        let (source_index, destination_index) = (mapping.source_index, mapping.destination_index);
        synaptogenesis.check_against_rule().map_err(|_| ConnectomeReshapeError::InvalidSynaptogenesis)?;
        // A memory area sends only through learned mappings, so the outgoing count of its neurons has one owner
        if matches!(self.area_details(&source_index)?.neuron_model, NMKind::FeagiLegacyMemory(_)) {
            return Err(ConnectomeReshapeError::MappingSourceIsMemory(source_index));
        }
        // A rule made for other sizes would name neurons that the areas don't have
        let rule = synaptogenesis.connectivity_rule();
        if rule.source_layout().get_number_neurons_to_allocate_for().quant_to_usize() != number_neurons(self.area_details(&source_index)?)
            || rule.destination_layout().get_number_neurons_to_allocate_for().quant_to_usize() != number_neurons(self.area_details(&destination_index)?)
        {
            return Err(ConnectomeReshapeError::InvalidSynaptogenesis);
        }

        // The vectors per synapse model are never longer than these, so always fit too
        let number_synapses = rule.number_of_neuron_pairs().quant_to_usize();
        // Slots of removed axon bundles are taken first
        let earlier = adding.definitions.len();
        let is_slot_reused = earlier < self.number_free_axon_bundles();
        if !fits::<FIQ::SynapseIndexCountQuant>(adding.synapses, number_synapses)
            || (!is_slot_reused && !fits::<FIQ::AxonBundleIndexCountQuant>(data.table_axon_bundle.axon_bundle_lookups.len(), earlier + 1 - self.number_free_axon_bundles()))
        {
            return Err(ConnectomeReshapeError::TooManySynapses);
        }
        adding.synapses += number_synapses;

        let mut needed = adding.needed.items(number_synapses, bytes_per_synapse::<FIQ, SM>());
        if !is_slot_reused {
            needed = needed.bytes(bytes_of_bundle_table_element::<FIQ>());
        }
        if adding.definitions.iter().filter(|definition| **definition == SM::DEFINITION).count() >= self.number_free_model_bundle_slots(SM::DEFINITION) {
            needed = needed.bytes(core::mem::size_of::<RayonDataAxonBundleModelElement<SM>>());
        }
        if needs_dynamics::<SM>() {
            needed = needed.bytes(core::mem::size_of::<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>>());
        }
        adding.needed = needed;
        adding.definitions.push(SM::DEFINITION);
        let bursts = SM::spike_train_bursts(synaptogenesis.axon_bundle_properties());
        if bursts > 0 {
            for area in [source_index, destination_index] {
                match adding.trains.iter_mut().find(|(known, _)| *known == area) {
                    Some((_, longest)) => *longest = bursts.max(*longest),
                    None => adding.trains.push((area, bursts)),
                }
            }
        }
        Ok(())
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
        let model_element = RayonDataAxonBundleModelElement { properties, internal, scratch, variance, engine_state: Default::default() };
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

    /// Finds where the input slots of an area go with the mappings it has. Changes nothing
    pub(super) fn plan_input_slots(
        &self,
        destination_index: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        data: &RayonConnectome<FIQ>,
    ) -> Result<InputSlotsPlan, ConnectomeReshapeError<FIQ>> {
        let learned = &self.area_details(destination_index)?.learned_incoming;
        self.plan_input_slots_with(destination_index, learned, data)
    }

    /// [`Self::plan_input_slots`] for an area that has `learned` as its learned mappings, which may differ from what it has now
    pub(super) fn plan_input_slots_with(
        &self,
        destination_index: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        learned: &[SynapticDelay],
        data: &RayonConnectome<FIQ>,
    ) -> Result<InputSlotsPlan, ConnectomeReshapeError<FIQ>> {
        self.plan_input_slots_after(destination_index, &[], learned, &[], data)
    }

    /// As [`Self::plan_input_slots_with`], once the `new` mappings enter the area too and the `planned` other areas are laid out
    fn plan_input_slots_after(
        &self,
        destination_index: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        new: &[(&ConnectivityRuleMapperEnum<FIQ>, SynapticDelay)],
        learned: &[SynapticDelay],
        planned: &[(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, InputSlotsPlan)],
        data: &RayonConnectome<FIQ>,
    ) -> Result<InputSlotsPlan, ConnectomeReshapeError<FIQ>> {
        let details = self.area_details(destination_index)?;
        let level = with_neuron_model!(
            details.neuron_model,
            NM => <NM as MembranePotentialQuantization>::MEMBRANE_POTENTIAL_QUANT_LEVEL,
            _ => return Err(ConnectomeReshapeError::UnknownFailure)
        );
        let of_level = || planned.iter().filter(|(_, plan)| plan.level == level).map(|(_, plan)| plan);
        let number_slots = data.neuron_input_slots.len_of(level).ok_or(ConnectomeReshapeError::UnknownFailure)?;
        let number_slots = number_slots + of_level().map(|plan| plan.additional_slots).sum::<usize>();

        let mut inputs_per_neuron = vec![learned.len(); number_neurons(details)];
        let mut count_inputs = |mapper: &ConnectivityRuleMapperEnum<FIQ>| {
            mapper.for_each_synapse(|synapse| inputs_per_neuron[synapse.destination_neuron_index.quant_to_usize()] += 1);
        };
        let mut longest_delay = SynapticDelay::SHORTEST;
        for delay in learned.iter().chain(new.iter().map(|(_, delay)| delay)) {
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
        new.iter().for_each(|(mapper, _)| count_inputs(mapper));
        let needed: usize = inputs_per_neuron.iter().sum();

        // What a slot holds only matters within a burst, so the new slots may overlap the current ones
        let free_now = self.input_slots_free.iter().find(|(l, _)| *l == level).map(|(_, free)| free);
        let mut free_after = of_level().last().map(|plan| &plan.free_after).or(free_now).cloned().unwrap_or_default();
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
        ring => crate::burst_cpu::parallel_burst_engines::rayon_engine::delayed_inputs::bytes_of_rings(level, neurons, ring, slots),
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
pub(super) mod tests {
    use crate::burst_cpu::parallel_burst_engines::rayon_engine::area_removal_tests::{Brain, Kind, Link};
    use crate::burst_cpu::parallel_burst_engines::rayon_engine::combined_tests::{connect_data, learns};
    use crate::burst_cpu::parallel_burst_engines::rayon_engine::plastic_synapses_tests::{all_to_all, plastic_mapping_data, Fiq, PlasticMapping};
    use crate::burst_basis::burst_engine::BurstEngine;
    use crate::burst_basis::connectome_editing::{ConnectomeEditError, ConnectomeEditResultantEnum};
    use crate::burst_basis::connectome_reshaping::{
        ConnectomeReshapeError, ConnectomeReshapeStepResultantEnum, ConnectomeReshapeStepVoxelToVoxelMappingEntriesAdd,
        ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
    };
    use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
    use crate::basis::parallelism::block_on_thread;
    use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

    /// (source, destination, delay, whether it learns) of mappings added together, those into one area next to each other
    const TOGETHER: [(usize, usize, u8, bool); 6] = [(1, 3, 3, false), (2, 3, 1, true), (1, 4, 1, false), (2, 4, 5, true), (4, 4, 1, false), (1, 5, 2, false)];

    /// Five areas and two mappings, one of which was removed again, so a bundle index and input slots are free
    fn brain_with_room_in_it() -> Brain {
        let mut brain = Brain::without_chance();
        for (id, neurons, kind) in [(1, 3, Kind::Input), (2, 4, Kind::Input), (3, 5, Kind::Relay), (4, 4, Kind::Relay), (5, 3, Kind::Relay)] {
            brain.add(id, neurons, kind, 40.0);
        }
        brain.link(1, 5);
        brain.link_delayed(2, 3, SynapticDelay::new(4).unwrap());
        brain.remove_bundle_of_link(0);
        assert_eq!(brain.engine.connectome_allocator.number_free_axon_bundles(), 1);
        brain
    }

    /// Adds the mappings in one step
    pub(in super::super) fn add(brain: &mut Brain, mappings: &[(usize, usize, u8, bool)]) -> Result<(), ConnectomeReshapeError<Fiq>> {
        add_by(brain, mappings, true)
    }

    /// Adds the mappings with one step for all of them, or with one step for each
    fn add_by(brain: &mut Brain, mappings: &[(usize, usize, u8, bool)], together: bool) -> Result<(), ConnectomeReshapeError<Fiq>> {
        let mut places = Vec::new();
        let entries = mappings
            .iter()
            .map(|&(from, to, delay, is_plastic)| {
                let (sources, destinations) = (brain.placed(from).neurons, brain.placed(to).neurons);
                let (synaptogenesis, place_of_synapse) = match is_plastic {
                    true => {
                        let (data, places) = plastic_mapping_data(destinations, all_to_all(sources, destinations), learns(), |place| 90.0 + place as f32);
                        (data, Some(places))
                    }
                    false => (connect_data(sources, destinations), None),
                };
                places.push(place_of_synapse);
                let delay = SynapticDelay::new(delay).unwrap();
                ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd { source_index: brain.area(from), destination_index: brain.area(to), synaptogenesis, delay }
            })
            .collect();
        let mut run = |step| match block_on_thread(brain.engine.run_connectome_edit(step)) {
            Ok(ConnectomeEditResultantEnum::EditConnectomeStep(resultant)) => Ok(resultant),
            Err(ConnectomeEditError::ConnectomeReshapingError(error)) => Err(error),
            _ => panic!("the engine answered with something else"),
        };
        let bundles = if together {
            match run(ConnectomeReshapeStepVoxelToVoxelMappingEntriesAdd { mappings: entries }.into())? {
                ConnectomeReshapeStepResultantEnum::VoxelToVoxelMappingEntriesAdd(added) => added.mapping_axon_indexes,
                _ => panic!("the engine answered with something else"),
            }
        } else {
            let one_by_one = entries.into_iter().map(|step| match run(step.into())? {
                ConnectomeReshapeStepResultantEnum::VoxelToVoxelMappingEntryAdd(added) => Ok(added.mapping_axon_index),
                _ => panic!("the engine answered with something else"),
            });
            one_by_one.collect::<Result<Vec<_>, ConnectomeReshapeError<Fiq>>>()?
        };
        for ((&(from, to, delay, _), axon_bundle), places) in mappings.iter().zip(bundles).zip(places) {
            let plastic = places.map(|place_of_synapse| PlasticMapping { axon_bundle, place_of_synapse });
            brain.links.push(Link { from, to, bundle: axon_bundle, plastic, delay: SynapticDelay::new(delay).unwrap() });
        }
        Ok(())
    }

    /// Every array an add of mappings writes, as text
    fn arrays(brain: &Brain) -> String {
        let (data, allocator) = (&brain.engine.rayon_data, &brain.engine.connectome_allocator);
        let tables: Vec<_> = data.table_axon_bundle.axon_bundle_lookups.store().iter().map(|table| {
            let areas = (table.source_cortical_index, table.destination_cortical_index);
            let starts = (table.engine_synapse_start, table.number_synapses, table.model_synapse_quant_start, table.model_axon_bundle_quant_start);
            (areas, starts, table.synapse_model_quant_identifier, table.modulation)
        }).collect();
        let bundles: Vec<_> = allocator.axon_bundles.iter().map(|bundle| bundle.as_ref().map(|bundle| (bundle.engine_synapse_start, bundle.delay))).collect();
        let areas: Vec<_> = allocator.cortical_areas.iter().flatten().map(|area| {
            (&area.incoming_axon_bundles, &area.outgoing_axon_bundles, &area.occupied_input_slots, &area.learned_incoming)
        }).collect();
        let (synapses, models, bundle_models) = (&data.phase_5_synapse_dynamics.synapses, &data.synapse_model_data, &data.axon_bundle_model_data);
        format!(
            "{:?}\n{tables:?}\n{bundles:?}\n{areas:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}",
            synapses.store(),
            models.voxel_multiplier_float_32.store(),
            models.voxel_plastic_float_32.store(),
            models.voxel_plastic_float_32_destination_neurons.store(),
            bundle_models.voxel_multiplier_float_32.store(),
            bundle_models.voxel_plastic_float_32.store(),
            data.phase_4_axon_bundle_dynamics.axon_bundle_indexes_dynamics.store(),
            data.phase_6_consolidator_dynamics.neuron_inputs.store(),
            data.neuron_input_slots,
            data.delayed_inputs,
            allocator.input_slots_free,
        )
    }

    #[test]
    fn mappings_added_together_give_the_connectome_that_adding_them_one_by_one_gives() {
        let (mut together, mut single) = (brain_with_room_in_it(), brain_with_room_in_it());
        add(&mut together, &TOGETHER).unwrap();
        add_by(&mut single, &TOGETHER, false).unwrap();
        assert_eq!(arrays(&together), arrays(&single));
        assert_eq!((together.state(), together.lengths()), (single.state(), single.lengths()));
        together.check_integrity();
        let fires = together.run(20);
        assert_eq!(fires, single.run(20));
        assert!(fires.iter().flatten().any(|(id, neurons)| *id == 4 && !neurons.is_empty()), "what was added passes something on");
        assert_eq!(arrays(&together), arrays(&single));
        assert_eq!(together.state(), single.state());
    }

    #[test]
    fn mappings_refused_together_change_nothing() {
        let mut brain = brain_with_room_in_it();
        brain.add_memory(6, 1);
        let before = |brain: &Brain| (arrays(brain), brain.state(), brain.lengths(), brain.engine.rayon_data.estimate_held().needed());
        let unchanged = before(&brain);
        // The last one of a list, so all others are checked first
        let mut from_memory = TOGETHER.to_vec();
        from_memory.push((6, 5, 1, false));
        assert!(matches!(add(&mut brain, &from_memory), Err(ConnectomeReshapeError::MappingSourceIsMemory(_))));
        assert_eq!(before(&brain), unchanged);

        brain.engine.connectome_allocator.set_most_bytes(0);
        let Err(ConnectomeReshapeError::WouldExceedMemory { needed_bytes, .. }) = add(&mut brain, &TOGETHER) else {
            panic!("there is no room in 0 bytes")
        };
        brain.engine.connectome_allocator.set_most_bytes(needed_bytes - 1);
        assert!(matches!(add(&mut brain, &TOGETHER), Err(ConnectomeReshapeError::WouldExceedMemory { .. })));
        assert_eq!(before(&brain), unchanged);
        brain.engine.connectome_allocator.set_most_bytes(needed_bytes);
        add(&mut brain, &TOGETHER).unwrap();
        assert!(brain.engine.rayon_data.estimate_held().needed() <= needed_bytes);
        brain.check_integrity();
    }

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
