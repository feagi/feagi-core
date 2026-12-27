//! Removing one learned mapping, and giving one other settings in place, both between bursts. The settings are its plasticity settings and
//! its delay. Its links with their weights and traces, its limit, its counters, whether it is frozen and its list of modulators stay

use crate::burst_cpu::parallel_burst_engines::rayon_engine::allocator::RayonConnectomeAllocator;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::connectome::RayonConnectome;
use crate::burst_cpu::parallel_burst_engines::rayon_engine::mapping_allocator::number_neurons;
use crate::burst_basis::connectome_reshaping::{
    ConnectomeReshapeError, ConnectomeReshapeResultantLearnedMappingRemove, ConnectomeReshapeResultantLearnedMappingSettingsReplace,
    ConnectomeReshapeStep, ConnectomeReshapeStepHandler, ConnectomeReshapeStepLearnedMappingRemove,
    ConnectomeReshapeStepLearnedMappingSettingsReplace,
};
use crate::connectome_basis::modulation::ModulatorListIndex;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{plastic_generator_parameters, SMV2VPlasticQuantEnum};

impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepLearnedMappingRemove<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_reshape(
        &mut self,
        step: ConnectomeReshapeStepLearnedMappingRemove<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeReshapeStepLearnedMappingRemove<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {
        let (source, destination) = (step.source_index, step.destination_index);
        self.area_details(&source)?;
        self.area_details(&destination)?;
        let mapping = data
            .learned_mappings
            .find(source, destination)
            .ok_or(ConnectomeReshapeError::LearnedMappingMissing)?;
        if mapping.modulation != ModulatorListIndex::NONE {
            return Err(ConnectomeReshapeError::LearnedMappingHasModulatorList);
        }

        // Nothing below can fail unless the connectome is already corrupted
        self.remove_learned_mappings_where(|from, to| from == source && to == destination, data)?;
        Ok(ConnectomeReshapeResultantLearnedMappingRemove)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectomeReshapeStepHandler<FIQ, ConnectomeReshapeStepLearnedMappingSettingsReplace<FIQ>, RayonConnectome<FIQ>>
    for RayonConnectomeAllocator<FIQ>
{
    async fn handle_reshape(
        &mut self,
        step: ConnectomeReshapeStepLearnedMappingSettingsReplace<FIQ>,
        data: &mut RayonConnectome<FIQ>,
    ) -> Result<<ConnectomeReshapeStepLearnedMappingSettingsReplace<FIQ> as ConnectomeReshapeStep<FIQ>>::Resultant, ConnectomeReshapeError<FIQ>> {
        let ConnectomeReshapeStepLearnedMappingSettingsReplace {
            source_index,
            destination_index,
            properties,
            delay,
        } = step;
        let SMV2VPlasticQuantEnum::Float32(properties) = properties;

        //region Checks, which change nothing
        let ends = [source_index, destination_index];
        let neurons = [
            number_neurons(self.area_details(&source_index)?),
            number_neurons(self.area_details(&destination_index)?),
        ];
        let mapping = data
            .learned_mappings
            .find(source_index, destination_index)
            .ok_or(ConnectomeReshapeError::LearnedMappingMissing)?;
        if !properties.rule.is_associative {
            return Err(ConnectomeReshapeError::LearnedMappingNotAssociative);
        }
        let parameters = plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(properties)
            .map_err(ConnectomeReshapeError::LearnedMappingSettingsRefused)?;
        let bursts = usize::from(parameters.axon_bundle_properties.rule.window.bursts());

        // Another delay lays the destination out again, and a longer window needs longer spike trains at both ends
        let learned = if mapping.delay == delay {
            None
        } else {
            let mut learned = self.area_details(&destination_index)?.learned_incoming.clone();
            *learned.get_mut(mapping.place).ok_or(ConnectomeReshapeError::UnknownFailure)? = delay;
            Some(learned)
        };
        let grows = ends.iter().any(|end| data.firing.spike_train_bursts(end) < bursts);
        if learned.is_some() || grows {
            let mut needed = self.add_spike_train_bytes(data.estimate_held(), &ends, bursts, data)?;
            if let Some(learned) = &learned {
                let plan = self.plan_input_slots_with(&destination_index, learned, data)?;
                needed = Self::add_layout_bytes(needed, &destination_index, &plan, data);
            }
            needed.check::<FIQ>(self.most_bytes())?;
        }
        //endregion

        // Nothing below can fail unless the connectome is already corrupted
        if let Some(learned) = learned {
            self.lay_out_with_learned(&destination_index, learned, data)?;
        }
        for (area, neurons) in ends.into_iter().zip(neurons) {
            data.firing.keep_spike_trains(area, neurons, bursts);
            if let Some(memory) = data.memory_areas.find_mut(area) {
                memory.keep_pattern_fires(bursts);
            }
        }
        let mapping = data
            .learned_mappings
            .find_mut(source_index, destination_index)
            .ok_or(ConnectomeReshapeError::UnknownFailure)?;
        mapping.delay = delay;
        mapping.properties = parameters.axon_bundle_properties;
        mapping.engine_state = Default::default();
        Ok(ConnectomeReshapeResultantLearnedMappingSettingsReplace)
    }
}
