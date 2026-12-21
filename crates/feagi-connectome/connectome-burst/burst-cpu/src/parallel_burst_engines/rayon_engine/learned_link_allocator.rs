//! Adding learned mappings, and what removing and resizing areas do to them. Everything between bursts

use crate::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::parallel_burst_engines::rayon_engine::connectome::RayonConnectome;
use crate::parallel_burst_engines::rayon_engine::learned_links::{RayonLearnedMapping, DEFAULT_MOST_LEARNED_LINKS};
use crate::parallel_burst_engines::rayon_engine::mapping_allocator::{bytes_of_new_rings, number_neurons};
use crate::parallel_burst_engines::rayon_engine::memory_limit::bytes_per_input_slot;
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeResultantLearnedMappingAdd, ConnectomeReshapeStep, ConnectomeReshapeStepHandler,
    ConnectomeReshapeStepLearnedMappingAdd,
};
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::neuron_models::neuron_models::NMKind;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::record_pool::NO_RECORD;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::plastic_generator_parameters;

type Area<FIQ> = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;

impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepLearnedMappingAdd<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_reshape(
        &mut self,
        step: ConnectomeReshapeStepLearnedMappingAdd<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeReshapeStepLearnedMappingAdd<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {
        let ConnectomeReshapeStepLearnedMappingAdd {
            source_index,
            destination_index,
            properties,
            delay,
            most_links,
        } = step;

        //region Checks, which change nothing
        let source = self.area_details(&source_index)?;
        let destination = self.area_details(&destination_index)?;
        if !matches!(source.neuron_model, NMKind::MemoryFireHashing(_)) {
            return Err(ConnectomeReshapeError::LearnedMappingSourceNotMemory(source_index));
        }
        if !properties.rule.is_associative {
            return Err(ConnectomeReshapeError::LearnedMappingNotAssociative);
        }
        let parameters = plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(properties)
            .map_err(ConnectomeReshapeError::LearnedMappingSettingsRefused)?;
        if data.learned_mappings.find(source_index, destination_index).is_some() {
            return Err(ConnectomeReshapeError::LearnedMappingExists);
        }
        // A replay twin is not refused: the old core only asks that a memory area's mapping to another kind of area is an associative one
        let source_slots = data
            .memory_areas
            .areas
            .iter()
            .find(|area| area.cortical_index == source_index)
            .ok_or(ConnectomeReshapeError::UnknownFailure)?
            .slots;
        let destination_slots = if matches!(destination.neuron_model, NMKind::MemoryFireHashing(_)) {
            data.memory_areas
                .areas
                .iter()
                .find(|area| area.cortical_index == destination_index)
                .ok_or(ConnectomeReshapeError::UnknownFailure)?
                .slots
        } else {
            0
        };
        let destination_neurons = number_neurons(destination);
        let most_links = most_links.map_or(DEFAULT_MOST_LEARNED_LINKS, |most| most.get()).min(NO_RECORD - 1);
        let window = parameters.axon_bundle_properties.rule.window;
        // What it always takes: its slots in the destination, its record, and the spike trains at both ends
        let mut learned = destination.learned_incoming.clone();
        learned.push(delay);
        let plan = self.plan_input_slots_with(&destination_index, None, &learned, data)?;
        let old_ring = data.delayed_inputs.ring_length_of(
            data.table_cortical
                .cortical_lookups
                .get(destination_index)
                .and_then(|area| area.delayed_inputs),
        );
        let mut needed = data
            .estimate_held()
            .items(plan.additional_slots, bytes_per_input_slot(plan.level))
            .bytes(bytes_of_new_rings(
                plan.level,
                plan.inputs_per_neuron.len(),
                plan.slots.len(),
                plan.longest_delay,
                old_ring,
            ))
            .bytes(RayonLearnedMapping::<FIQ>::bytes_always(
                source_slots,
                destination_slots,
                destination_neurons,
                most_links,
            ));
        needed = self.add_spike_train_bytes(needed, &[source_index, destination_index], usize::from(window.bursts()), data)?;
        needed.check::<FIQ>(self.most_bytes())?;
        //endregion

        // Nothing below can fail unless the connectome is already corrupted
        let place = self.add_learned_incoming(&destination_index, delay, data)?;
        for area in [source_index, destination_index] {
            let neurons = number_neurons(self.area_details(&area)?);
            data.firing.keep_spike_trains(area, neurons, usize::from(window.bursts()));
        }
        for area in [source_index, destination_index] {
            if let Some(memory) = data.memory_areas.areas.iter_mut().find(|memory| memory.cortical_index == area) {
                memory.keep_pattern_fires(usize::from(window.bursts()));
            }
        }
        data.learned_mappings.mappings.push(RayonLearnedMapping::new(
            source_index,
            destination_index,
            delay,
            place,
            parameters.axon_bundle_properties,
            parameters.axon_bundle_scratch,
            most_links,
            source_slots,
            destination_slots,
            destination_neurons,
        ));
        Ok(ConnectomeReshapeResultantLearnedMappingAdd)
    }
}

impl<FIQ: FeagiIndexQuantization> RayonConnectomeAllocator<FIQ> {
    /// Tells the memory area to count the links that leave each of its neurons again, in its next phase 1
    pub(super) fn count_again(data: &mut RayonConnectome<FIQ>, area: Area<FIQ>) {
        if let Some(memory) = data.memory_areas.areas.iter_mut().find(|memory| memory.cortical_index == area) {
            memory.count_again = true;
        }
    }

    /// If a learned mapping at either end of this area has a list of modulators
    pub(super) fn has_learned_mapping_list(&self, area: Area<FIQ>, data: &RayonConnectome<FIQ>) -> bool {
        use connectome_basis::modulation::MappingModulationIndex;
        data.learned_mappings
            .mappings
            .iter()
            .any(|mapping| (mapping.source == area || mapping.destination == area) && mapping.modulation != MappingModulationIndex::NONE)
    }

    /// Takes the learned mappings at either end of the area, which is not in the allocator any more. The slots they took at a destination that
    /// stays are given back and the mappings behind them move down by one place. Their sources that stay count their links again
    pub(super) fn remove_learned_mappings_of(&mut self, area: Area<FIQ>, data: &mut RayonConnectome<FIQ>) -> Result<(), ConnectomeReshapeError<FIQ>> {
        self.remove_learned_mappings_where(|mapping| mapping.source == area || mapping.destination == area, Some(area), data)
    }

    /// Takes every learned mapping that is picked, as [`Self::remove_learned_mappings_of`] does. `gone_area` is not in the allocator any more
    pub(super) fn remove_learned_mappings_where(
        &mut self,
        is_picked: impl Fn(&RayonLearnedMapping<FIQ>) -> bool,
        gone_area: Option<Area<FIQ>>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<(), ConnectomeReshapeError<FIQ>> {
        let mut gone = Vec::new();
        let mappings = &mut data.learned_mappings;
        let mut place = 0;
        while place < mappings.mappings.len() {
            if is_picked(&mappings.mappings[place]) {
                let mapping = mappings.mappings.remove(place);
                mappings.filled_removed += u32::from(mapping.was_ever_full);
                gone.push((mapping.source, mapping.destination, mapping.place));
            } else {
                place += 1;
            }
        }
        for (source, destination, place) in gone {
            if Some(source) != gone_area {
                Self::count_again(data, source);
            }
            if Some(destination) != gone_area {
                for other in data
                    .learned_mappings
                    .mappings
                    .iter_mut()
                    .filter(|other| other.destination == destination && other.place > place)
                {
                    other.place -= 1;
                }
                self.remove_learned_incoming(&destination, place, data)?;
            }
        }
        Ok(())
    }

    /// Empties the learned mappings that end at an ordinary area that is resized: their links name its neurons by place. Their notes are
    /// sized anew for the new number of neurons, and their sources count again
    pub(super) fn empty_learned_mappings_into(&self, area: Area<FIQ>, new_neurons: usize, data: &mut RayonConnectome<FIQ>) {
        let mut sources = Vec::new();
        for mapping in data.learned_mappings.mappings.iter_mut().filter(|mapping| mapping.destination == area) {
            let slots = mapping.source_slots;
            mapping.empty(slots, 0, new_neurons);
            sources.push(mapping.source);
        }
        for source in sources {
            Self::count_again(data, source);
        }
    }
}
