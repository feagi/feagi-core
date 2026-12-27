//! Adding learned mappings, and what removing and resizing areas do to them. Everything between bursts

use crate::burst_cpu::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::connectome::RayonConnectome;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::learned_links::{RayonLearnedMapping, DEFAULT_MOST_LEARNED_LINKS};
use crate::burst_cpu::parallel_burst_engines::rayon_engine::mapping_allocator::number_neurons;
use crate::burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeResultantLearnedMappingAdd, ConnectomeReshapeStep, ConnectomeReshapeStepHandler,
    ConnectomeReshapeStepLearnedMappingAdd,
};
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::neuron_models::neuron_models::NMKind;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{plastic_generator_parameters, SMV2VPlasticQuantEnum};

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
            links_refused,
            was_ever_full,
        } = step;
        let SMV2VPlasticQuantEnum::Float32(properties) = properties;

        //region Checks, which change nothing
        let source = self.area_details(&source_index)?;
        let destination = self.area_details(&destination_index)?;
        if !matches!(source.neuron_model, NMKind::FeagiLegacyMemory(_)) {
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
        let source_slots = data.memory_areas.find(source_index)
            .ok_or(ConnectomeReshapeError::UnknownFailure)?
            .slots;
        let destination_slots = if matches!(destination.neuron_model, NMKind::FeagiLegacyMemory(_)) {
            data.memory_areas
                .find(destination_index)
                .ok_or(ConnectomeReshapeError::UnknownFailure)?
                .slots
        } else {
            0
        };
        let destination_neurons = number_neurons(destination);
        let most_links = most_links.map_or(DEFAULT_MOST_LEARNED_LINKS, |most| most.get()).min(u32::MAX - 1);
        let window = parameters.axon_bundle_properties.rule.window;
        // What it always takes: its slots in the destination, its record, and the spike trains at both ends
        let mut learned = destination.learned_incoming.clone();
        learned.push(delay);
        let plan = self.plan_input_slots_with(&destination_index, &learned, data)?;
        let mut needed = Self::add_layout_bytes(data.estimate_held(), &destination_index, &plan, data)
            .bytes(RayonLearnedMapping::<FIQ, SMV2VPlasticFloat32Definition>::bytes_always(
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
            if let Some(memory) = data.memory_areas.find_mut(area) {
                memory.keep_pattern_fires(usize::from(window.bursts()));
            }
        }
        let mut mapping = RayonLearnedMapping::new(
            source_index,
            destination_index,
            delay,
            place,
            parameters.axon_bundle_properties,
            most_links,
            source_slots,
            destination_slots,
            destination_neurons,
        );
        (mapping.links_refused, mapping.was_ever_full) = (links_refused, was_ever_full);
        // One that was full was counted when it was removed, and is counted as a mapping again
        let mappings = &mut data.learned_mappings;
        mappings.filled_removed = mappings.filled_removed.saturating_sub(u32::from(was_ever_full));
        mappings.mappings.push(mapping);
        Ok(ConnectomeReshapeResultantLearnedMappingAdd)
    }
}

impl<FIQ: FeagiIndexQuantization> RayonConnectomeAllocator<FIQ> {
    /// Tells the memory area to count the links that leave each of its neurons again, in its next phase 1
    pub(super) fn count_again(data: &mut RayonConnectome<FIQ>, area: Area<FIQ>) {
        if let Some(memory) = data.memory_areas.find_mut(area) {
            memory.count_again = true;
        }
    }

    /// Takes every learned mapping that is picked by its source and destination. The slots they took at a destination are given back and the mappings behind them move
    /// down by one place. Their sources count their links again
    pub(super) fn remove_learned_mappings_where(
        &mut self,
        is_picked: impl Fn(Area<FIQ>, Area<FIQ>) -> bool,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<(), ConnectomeReshapeError<FIQ>> {
        let mut gone = Vec::new();
        let mappings = &mut data.learned_mappings;
        let mut place = 0;
        while place < mappings.mappings.len() {
            let mapping = &mappings.mappings[place];
            if is_picked(mapping.source, mapping.destination) {
                let mapping = mappings.mappings.remove(place);
                mappings.filled_removed += u32::from(mapping.was_ever_full);
                gone.push((mapping.source, mapping.destination, mapping.place));
            } else {
                place += 1;
            }
        }
        for (source, destination, place) in gone {
            Self::count_again(data, source);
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
        Ok(())
    }
}
