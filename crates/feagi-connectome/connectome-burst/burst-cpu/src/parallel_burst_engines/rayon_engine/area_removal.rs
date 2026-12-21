//! Removing a cortical area. Everything behind what is cut out moves up, so the burst loop never meets a hole. The slots of areas, of
//! their data in a neuron model and of axon bundles are not moved: the next one added takes them.
//!
//! Anything that holds the place of a neuron or of a synapse has to be moved here, or it points to the wrong one afterwards.
//! `area_removal_tests` compares a brain after a removal with what it was before, so it fails for a place that was forgotten

use crate::parallel_burst_engines::rayon_engine::allocator::{CorticalAreaDetails, RayonConnectomeAllocator};
use crate::parallel_burst_engines::rayon_engine::connectome::{
    with_neuron_model, RayonConnectome, RayonNeuronModel, RayonSynapseModel, };
use crate::parallel_burst_engines::rayon_engine::mapping_allocator::give_back;
use burst_basis::connectome_editing::CorticalAreaRemovalRefusal;
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeResultantVisualizationMoved, ConnectomeReshapeStep, ConnectomeReshapeStepCorticalAreaRemove,
    ConnectomeReshapeStepHandler,
};
use connectome_basis::modulation::{MappingModulationIndex, MemoryModulationIndex, NeuronModulationIndex};
use connectome_basis::neuron_models::model_basis::wrapped_indexing::{EngineCorticalIndex, EngineNeuronIndex, NeuronModelNeuronQuantIndex};
use connectome_basis::neuron_models::neuron_models::NMKind;
use connectome_basis::quantization_levels::{FeagiIndexQuantization, MembranePotentialQuantization};
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VDefinition;
use connectome_basis::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, EngineAxonBundleIndex, EngineSynapseIndex, SynapseModelAxonBundleQuantIndex, SynapseModelSynapseQuantIndex};
use core::ops::Range;
use connectome_basis::visualization::NeuronVisualizationVoxelByteIndex;
use crate::parallel_burst_engines::rayon_engine::firing::{NeuronGroupIndex, NEURONS_PER_GROUP};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepCorticalAreaRemove<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_reshape(
        &mut self,
        step: ConnectomeReshapeStepCorticalAreaRemove<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeReshapeStepCorticalAreaRemove<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {
        // Before the first change
        if let Some(refusal) = self.removal_refusal(&step.area, data) {
            return Err(ConnectomeReshapeError::from_removal_refusal(step.area, refusal));
        }
        self.remove_area(step.area, data)
    }
}

impl<FIQ: FeagiIndexQuantization> RayonConnectomeAllocator<FIQ> {
    /// Why the area can't be removed, if it can't. Changes nothing. The check for a whole list of areas asks this for each of them
    pub(super) fn removal_refusal(
        &self,
        index: &EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        data: &RayonConnectome<FIQ>,
    ) -> Option<CorticalAreaRemovalRefusal> {
        let Some(details) = self.cortical_areas.get(index.quant_to_usize()).and_then(Option::as_ref) else {
            return Some(CorticalAreaRemovalRefusal::AreaMissing);
        };
        let (start, end) = details.occupied_phase_2_engine_neuron_slots;
        if data.modulation.drives(start.quant_to_usize(), end.quant_to_usize() - start.quant_to_usize()) {
            return Some(CorticalAreaRemovalRefusal::AreaDrivesModulator);
        }
        let Some(table) = data.table_cortical.cortical_lookups.get(*index) else {
            return Some(CorticalAreaRemovalRefusal::AreaMissing);
        };
        if table.neuron_modulation != NeuronModulationIndex::NONE || table.memory_modulation != MemoryModulationIndex::NONE {
            return Some(CorticalAreaRemovalRefusal::AreaHasModulatorList);
        }
        let has_list = |bundle: &EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>| {
            data.table_axon_bundle
                .axon_bundle_lookups
                .get(*bundle)
                .is_some_and(|table| table.modulation != MappingModulationIndex::NONE)
        };
        if details.incoming_axon_bundles.iter().chain(&details.outgoing_axon_bundles).any(has_list) || self.has_learned_mapping_list(*index, data) {
            return Some(CorticalAreaRemovalRefusal::BundleHasMappingList);
        }
        // Last, as a twin whose memory input goes first is no twin any more, and then only the reasons above would be left
        if data.memory_areas.is_twin(*index) {
            return Some(CorticalAreaRemovalRefusal::AreaIsTwin);
        }
        None
    }

    /// Everything was checked, so only a damaged connectome fails from here on
    fn remove_area(
        &mut self,
        area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<ConnectomeReshapeResultantVisualizationMoved<FIQ>, ConnectomeReshapeError<FIQ>> {
        // The area leaves the allocator first, so everything below that goes over the areas finds the ones that stay
        let details = self
            .cortical_areas
            .get_mut(area.quant_to_usize())
            .and_then(Option::take)
            .ok_or(ConnectomeReshapeError::UnknownFailure)?;
        let kind = details.neuron_model;
        let model_slot = details.neuron_model_cortical_level_data_index.ok_or(ConnectomeReshapeError::UnknownFailure)?;

        // An axon bundle that connects the area to itself is in both lists, and goes once
        let mut bundles = details.incoming_axon_bundles.clone();
        for bundle in &details.outgoing_axon_bundles {
            if !bundles.contains(bundle) {
                bundles.push(*bundle);
            }
        }

        //region Axon bundles: the synapses are cut out of every array in one pass, the slots are freed
        let mut lost_input = Vec::new();
        let mut lost_output = Vec::new();
        for bundle in &bundles {
            let table = data.table_axon_bundle.axon_bundle_lookups.get(*bundle).ok_or(ConnectomeReshapeError::UnknownFailure)?;
            let (source, destination) = (table.source_cortical_index, table.destination_cortical_index);
            if destination != area && !lost_input.contains(&destination) {
                lost_input.push(destination);
            }
            if source != area && !lost_output.contains(&source) {
                lost_output.push(source);
            }
        }
        let cuts = self.cut_synapses(&bundles, data)?;
        self.free_bundles(&cuts, data)?;
        //endregion

        data.memory_areas.remove_area(area);
        let (freed_start, freed_bytes) = self.cut_neurons(area, &details, data)?;

        //region The area's own places
        crate::parallel_burst_engines::rayon_engine::leak_regulation::forget_area(data, &self.cortical_areas, area.quant_to_usize());
        let level = with_neuron_model!(
            kind,
            NM => <NM as MembranePotentialQuantization>::MEMBRANE_POTENTIAL_QUANT_LEVEL,
            _ => return Err(ConnectomeReshapeError::UnknownFailure)
        );
        match self.input_slots_free.iter_mut().find(|(known, _)| *known == level) {
            Some((_, free)) => give_back(free, details.occupied_input_slots),
            None => {
                let mut free = Vec::new();
                give_back(&mut free, details.occupied_input_slots);
                self.input_slots_free.push((level, free));
            }
        }
        // What was on its way to the area goes with it, and the areas behind it in that list move up
        data.drop_delayed_inputs_of(area);
        self.give_free_area(area, kind, model_slot);
        //endregion

        // Its learned mappings go with it. Those into areas that stay give back their slots there, and the sources count again
        self.remove_learned_mappings_of(area, data)?;

        // Areas that lost an input have their input slots laid out again, and those that lost an output count theirs again
        for destination in &lost_input {
            let plan = self.plan_input_slots(destination, None, data)?;
            self.lay_out_input_slots(destination, plan, data)?;
        }
        for source in &lost_output {
            self.recount_outgoing_connections(source, data)?;
        }

        Ok(ConnectomeReshapeResultantVisualizationMoved {
            freed_start: NeuronVisualizationVoxelByteIndex::quant_from_usize_unchecked(freed_start),
            freed_bytes: NeuronVisualizationVoxelByteIndex::quant_from_usize_unchecked(freed_bytes),
            new_start: None,
            visualization_change_counter: data.phase_3_visualization.change_counter(),
        })
    }

    /// Cuts the synapses of these axon bundles out of every array in one pass over each, and has the axon bundles behind start earlier.
    /// What an axon bundle holds of its own, such as its slots and its place in lists, stays. Its table holds no range afterwards, as
    /// phase 5 visits every slot
    pub(super) fn cut_synapses(
        &mut self,
        bundles: &[EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>],
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<Vec<CutBundle<FIQ>>, ConnectomeReshapeError<FIQ>> {
        let mut cuts = Vec::with_capacity(bundles.len());
        for bundle in bundles {
            let table = data.table_axon_bundle.axon_bundle_lookups.get(*bundle).ok_or(ConnectomeReshapeError::UnknownFailure)?;
            cuts.push(CutBundle {
                bundle: *bundle,
                count: table.number_synapses.quant_to_usize(),
                start: table.engine_synapse_start.quant_to_usize(),
                model_start: table.model_synapse_quant_start.quant_to_usize(),
                definition: table.synapse_model_quant_identifier,
                model_bundle: table.model_axon_bundle_quant_start,
                source: table.source_cortical_index,
                destination: table.destination_cortical_index,
            });
        }

        // What goes, by where it is. The ranges of axon bundles never overlap
        let engine = Ranges::of(cuts.iter().map(|cut| cut.start..cut.start + cut.count));
        let multiplier = Ranges::of(cuts.iter().filter(|cut| matches!(cut.definition, SMV2VDefinition::Multiplier(_))).map(|cut| cut.model_start..cut.model_start + cut.count));
        let plastic = Ranges::of(cuts.iter().filter(|cut| matches!(cut.definition, SMV2VDefinition::Plastic(_))).map(|cut| cut.model_start..cut.model_start + cut.count));
        remove_ranges(data.phase_5_synapse_dynamics.synapses.store_mut(), &engine.ranges);
        cut_model_synapses::<FIQ, SMV2VMultiplierFloat32Definition>(data, &multiplier.ranges);
        cut_model_synapses::<FIQ, SMV2VPlasticFloat32Definition>(data, &plastic.ranges);

        // The axon bundles that stay start earlier by what was cut before them. One walk over all of them
        let mut cut_places: Vec<usize> = bundles.iter().map(|bundle| bundle.quant_to_usize()).collect();
        cut_places.sort_unstable();
        for (place, details) in self.axon_bundles.iter_mut().enumerate() {
            let Some(details) = details else { continue };
            if cut_places.binary_search(&place).is_ok() {
                continue;
            }
            let other = data
                .table_axon_bundle
                .axon_bundle_lookups
                .get_mut(EngineAxonBundleIndex::quant_from_usize_unchecked(place))
                .ok_or(ConnectomeReshapeError::UnknownFailure)?;
            other.engine_synapse_start = EngineSynapseIndex::quant_from_usize_unchecked(engine.lowered(other.engine_synapse_start.quant_to_usize()));
            details.engine_synapse_start = other.engine_synapse_start;
            let model = match other.synapse_model_quant_identifier {
                SMV2VDefinition::Multiplier(_) => &multiplier,
                SMV2VDefinition::Plastic(_) => &plastic,
            };
            other.model_synapse_quant_start = SynapseModelSynapseQuantIndex::quant_from_usize_unchecked(model.lowered(other.model_synapse_quant_start.quant_to_usize()));
        }

        // Phase 5 visits every slot, so a slot without synapses must not hold a range
        for cut in &cuts {
            let table = data.table_axon_bundle.axon_bundle_lookups.get_mut(cut.bundle).ok_or(ConnectomeReshapeError::UnknownFailure)?;
            table.engine_synapse_start = EngineSynapseIndex::quant_from_usize_unchecked(0);
            table.number_synapses = AxonBundleLocalSynapseCount::quant_from_usize_unchecked(0);
            table.model_synapse_quant_start = SynapseModelSynapseQuantIndex::quant_from_usize_unchecked(0);
        }
        Ok(cuts)
    }

    /// Frees axon bundles whose synapses were cut: their slots, their dynamics, and their place in the lists of their areas
    pub(super) fn free_bundles(&mut self, cuts: &[CutBundle<FIQ>], data: &mut RayonConnectome<FIQ>) -> Result<(), ConnectomeReshapeError<FIQ>> {
        let mut places: Vec<usize> = cuts.iter().map(|cut| cut.bundle.quant_to_usize()).collect();
        places.sort_unstable();
        data.phase_4_axon_bundle_dynamics
            .axon_bundle_indexes_dynamics
            .store_mut()
            .retain(|listed| places.binary_search(&listed.quant_to_usize()).is_err());
        for cut in cuts {
            *self.axon_bundles.get_mut(cut.bundle.quant_to_usize()).ok_or(ConnectomeReshapeError::UnknownFailure)? = None;
            self.give_free_axon_bundle(cut.bundle);
            self.give_free_model_bundle(cut.definition, cut.model_bundle);
            for area in [cut.source, cut.destination] {
                // The area being removed is not in the allocator any more
                if let Some(details) = self.cortical_areas.get_mut(area.quant_to_usize()).and_then(Option::as_mut) {
                    details.incoming_axon_bundles.retain(|listed| *listed != cut.bundle);
                    details.outgoing_axon_bundles.retain(|listed| *listed != cut.bundle);
                }
            }
        }
        Ok(())
    }

    /// Cuts the neurons of an area out of every array, and moves up everything behind them: the areas, the synapses that start or end at
    /// them, the firing phase, memory, modulators and the visualization. `details` are those of the area, which is not in the allocator. Its
    /// axon bundles have been cut already. Gives where the visualization lost its bytes, and how many
    pub(super) fn cut_neurons(
        &mut self,
        area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        details: &CorticalAreaDetails<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<(usize, usize), ConnectomeReshapeError<FIQ>> {
        let (engine_start, engine_end) = (details.occupied_phase_2_engine_neuron_slots.0.quant_to_usize(), details.occupied_phase_2_engine_neuron_slots.1.quant_to_usize());
        let (model_start, model_end) = (details.occupied_model_neuron_slots.0.quant_to_usize(), details.occupied_model_neuron_slots.1.quant_to_usize());
        let number_neurons = engine_end - engine_start;
        let kind = details.neuron_model;
        data.phase_2_neuron_dynamics.neuron_indexes_dynamics.store_mut().drain(engine_start..engine_end);
        data.phase_2_neuron_dynamics.neuron_flags.store_mut().drain(engine_start..engine_end);
        data.phase_6_consolidator_dynamics.neuron_inputs.store_mut().drain(engine_start..engine_end);
        with_neuron_model!(
            kind,
            NM => cut_model_neurons::<FIQ, NM>(data, model_start, model_end),
            _ => return Err(ConnectomeReshapeError::UnknownFailure)
        );

        // The areas behind it start earlier, in the engine and among the neurons of their model
        for (place, other) in self.cortical_areas.iter_mut().enumerate() {
            let Some(other) = other else { continue };
            if other.occupied_phase_2_engine_neuron_slots.0.quant_to_usize() >= engine_end {
                let (start, end) = other.occupied_phase_2_engine_neuron_slots;
                other.occupied_phase_2_engine_neuron_slots = (
                    EngineNeuronIndex::quant_from_usize_unchecked(start.quant_to_usize() - number_neurons),
                    EngineNeuronIndex::quant_from_usize_unchecked(end.quant_to_usize() - number_neurons),
                );
            }
            if other.neuron_model == kind && other.occupied_model_neuron_slots.0.quant_to_usize() >= model_end {
                let (start, end) = other.occupied_model_neuron_slots;
                other.occupied_model_neuron_slots = (
                    NeuronModelNeuronQuantIndex::quant_from_usize_unchecked(start.quant_to_usize() - number_neurons),
                    NeuronModelNeuronQuantIndex::quant_from_usize_unchecked(end.quant_to_usize() - number_neurons),
                );
            }
            let table = data
                .table_cortical
                .cortical_lookups
                .get_mut(EngineCorticalIndex::quant_from_usize_unchecked(place))
                .ok_or(ConnectomeReshapeError::UnknownFailure)?;
            table.engine_neuron_start = other.occupied_phase_2_engine_neuron_slots.0;
            table.model_neuron_quant_start = other.occupied_model_neuron_slots.0;
        }

        // Synapses of the areas that stay start at neurons that may have moved
        for synapse in data.phase_5_synapse_dynamics.synapses.iter_mut() {
            synapse.source_neuron = lower_index(synapse.source_neuron, engine_end, number_neurons);
        }
        for neuron in data.synapse_model_data.voxel_plastic_float_32_destination_neurons.iter_mut() {
            *neuron = lower_index(*neuron, engine_end, number_neurons);
        }

        //region Everything else that keeps a place of the neurons
        let model_range = matches!(kind, NMKind::MemoryFireHashing(_)).then_some(model_start..model_end);
        data.memory_areas.move_places(engine_start..engine_end, model_range);
        data.modulation.after_area_removed(engine_start, model_start, kind, number_neurons);
        let first_group = data.table_cortical.cortical_lookups.get(area).ok_or(ConnectomeReshapeError::UnknownFailure)?.first_group;
        let number_groups = number_neurons.div_ceil(NEURONS_PER_GROUP);
        data.firing.remove_area(area, first_group, number_groups, engine_end, number_neurons);
        let (freed_start, freed_bytes) = data
            .phase_3_visualization
            .remove_area(area, number_groups)
            .ok_or(ConnectomeReshapeError::UnknownFailure)?;
        for (place, other) in self.cortical_areas.iter().enumerate() {
            if other.is_none() || place == area.quant_to_usize() {
                continue;
            }
            let table = data
                .table_cortical
                .cortical_lookups
                .get_mut(EngineCorticalIndex::quant_from_usize_unchecked(place))
                .ok_or(ConnectomeReshapeError::UnknownFailure)?;
            if table.first_group.quant_to_usize() > first_group.quant_to_usize() {
                table.first_group = NeuronGroupIndex::quant_from_usize_unchecked(table.first_group.quant_to_usize() - number_groups);
            }
            if let Some(start) = table.visualization_start.as_mut().filter(|start| start.quant_to_usize() > freed_start) {
                *start = NeuronVisualizationVoxelByteIndex::quant_from_usize_unchecked(start.quant_to_usize() - freed_bytes);
            }
        }
        //endregion

        Ok((freed_start, freed_bytes))
    }
}

/// An axon bundle that was cut out of the synapse arrays, as it was before
pub(super) struct CutBundle<FIQ: FeagiIndexQuantization> {
    pub(super) bundle: EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>,
    pub(super) count: usize,
    pub(super) start: usize,
    pub(super) model_start: usize,
    pub(super) definition: SMV2VDefinition,
    pub(super) model_bundle: SynapseModelAxonBundleQuantIndex<FIQ::AxonBundleIndexCountQuant>,
    pub(super) source: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub(super) destination: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
}

/// Disjoint ranges in order, and how much lies before each
struct Ranges {
    ranges: Vec<Range<usize>>,
    /// Entry `i` is the length of the first `i` ranges
    before: Vec<usize>,
}

impl Ranges {
    /// Without the empty ones
    fn of(ranges: impl Iterator<Item = Range<usize>>) -> Self {
        let mut ranges: Vec<_> = ranges.filter(|range| !range.is_empty()).collect();
        ranges.sort_by_key(|range| range.start);
        let mut before = vec![0];
        for range in &ranges {
            before.push(before.last().copied().unwrap_or(0) + range.len());
        }
        Self { ranges, before }
    }

    /// Where `place` is once the ranges are cut out. `place` is not in one
    fn lowered(&self, place: usize) -> usize {
        place - self.before[self.ranges.partition_point(|range| range.end <= place)]
    }
}

/// Takes the ranges out of the vector, moving what is between them down once
fn remove_ranges<T>(items: &mut Vec<T>, ranges: &[Range<usize>]) {
    if ranges.is_empty() {
        return;
    }
    let (mut write, mut read) = (0, 0);
    let end = items.len();
    for range in ranges.iter().cloned().chain(core::iter::once(end..end)) {
        if write != read {
            for place in read..range.start {
                items.swap(write + place - read, place);
            }
        }
        write += range.start - read;
        read = range.end;
    }
    items.truncate(write);
}

impl<FIQ: FeagiIndexQuantization> RayonConnectome<FIQ> {
    /// Cuts the rings of an area out of the list of areas with delayed inputs, and has the areas behind it start earlier. What the area
    /// sent before still arrives, as it is in the rings of the areas it sent it to
    pub(super) fn drop_delayed_inputs_of(&mut self, area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) {
        let Some(removed) = self.table_cortical.cortical_lookups.get_mut(area).and_then(|table| table.delayed_inputs.take()) else {
            return;
        };
        self.delayed_inputs.remove_area(removed);
        for table in self.table_cortical.cortical_lookups.iter_mut() {
            table.delayed_inputs = table.delayed_inputs.map(|index| lower_index(index, removed.quant_to_usize() + 1, 1));
        }
    }
}

/// The index of something after `count` of them before `end` were cut out
fn lower_index<Q: QuantizedUnsignedIntegerTrait>(neuron: Q, end: usize, count: usize) -> Q {
    let place = neuron.quant_to_usize();
    if place >= end {
        Q::quant_from_usize_unchecked(place - count)
    } else {
        neuron
    }
}


/// The neurons and their charges of the neuron model, from `start` to `end`
pub(super) fn cut_model_neurons<FIQ: FeagiIndexQuantization, NM: RayonNeuronModel>(data: &mut RayonConnectome<FIQ>, start: usize, end: usize) {
    let collections = NM::collections_mut(data);
    collections.neurons.store_mut().drain(start..end);
    collections.potentials.store_mut().drain(start..end);
}

/// The synapses of the synapse model, and the neurons they end at if it keeps those
fn cut_model_synapses<FIQ: FeagiIndexQuantization, SM: RayonSynapseModel>(data: &mut RayonConnectome<FIQ>, ranges: &[Range<usize>]) {
    let collections = SM::collections_mut(data);
    remove_ranges(collections.synapses.store_mut(), ranges);
    if let Some(destination_neurons) = collections.destination_neurons {
        remove_ranges(destination_neurons.store_mut(), ranges);
    }
}
