//! Deleting cortical areas from the genome and the connectome together

use super::unit_owners::Locks;
use super::{GenomeConnectomeEditError, GenomeDesigner};
use super::modulators::{LeftOut, ModulatorUser};
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::cortical_area::processing::modulator_driver::CSTProcessingModulatorDriver;
use crate::feagi_genome::basis::cortical_area::CorticalSubType;
use crate::feagi_genome::basis::modulator::ModulatorID;
use crate::feagi_genome::basis::cortical_mapping::learned_mapping::CorticalMappingLearnedMappingIdentifier;
use crate::feagi_genome::basis::cortical_mapping::memory_input::CorticalMappingMemoryInputIdentifier;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::CorticalMappingVoxelToVoxelIdentifier;
use crate::basis::parallelism::feagi_channel::request_response_channel::feagi_request_response_error::FeagiRequestResponseError;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_basis::visualization::{CorticalAreaVisualizationContext, NeuronVisualizationVoxelByteIndex, VisualizationStructureChangeCounter};
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{ConnectomeReshapeResultantVisualizationMoved, ConnectomeReshapeStepCorticalAreaRemove, ConnectomeReshapeStepResultantEnum};
use std::collections::HashSet;

/// Why cortical areas could not be deleted. Each, except `Connectome`, is found before anything is changed
#[derive(Debug, thiserror::Error)]
pub(in crate::feagi_genome) enum DeleteCorticalAreasError<FIQ: FeagiIndexQuantization> {
    #[error("No cortical area was given")]
    EmptyList,
    #[error("Cortical area of ID {0} does not exist")]
    CorticalAreaNotFound(CorticalIdentifier),
    #[error("Cortical area {0} is a core area")]
    CoreAreaNotDeletable(CorticalIdentifier),
    #[error("Cortical area {0} plays back a memory area that is not deleted with it")]
    TwinBelongsToMemory(CorticalIdentifier),
    /// The area goes with its modulator
    #[error("Cortical area {area} was made by modulator {modulator} to be its driver, so delete that")]
    AreaBelongsToModulator { area: CorticalIdentifier, modulator: ModulatorID },
    /// The area is in a region that is deleted. `users_of_modulator` gives them all
    #[error("Cortical area {area} was made by a modulator to be its driver, and {users} others that are not deleted with it use that modulator")]
    ModulatorUsedElsewhere { area: CorticalIdentifier, users: usize },
    #[error("Cortical area {0} is used by something connected to the brain")]
    AreaUsedByAgent(CorticalIdentifier),
    #[error("Cortical area {0} has an owner, which has to be forgotten first")]
    AreaOwned(CorticalIdentifier),
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    /// The connectome failed after some of the areas were deleted. Those are gone from the genome as well
    #[error(transparent)]
    Connectome(GenomeConnectomeEditError<FIQ>),
}

impl<FIQ: FeagiIndexQuantization> From<GenomeConnectomeEditError<FIQ>> for DeleteCorticalAreasError<FIQ> {
    fn from(error: GenomeConnectomeEditError<FIQ>) -> Self {
        match error {
            GenomeConnectomeEditError::EngineDamaged => Self::EngineDamaged,
            other => Self::Connectome(other),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Deletes areas with their connections, memory inputs and twins, in one pause; a refusal changes nothing, duplicates count once.
    /// Modulators that watched them stay without a driver, so their gates stay closed; the result names them.
    pub(in crate::feagi_genome) async fn delete_cortical_areas(&mut self, requested: &[CorticalIdentifier]) -> Result<Vec<ModulatorID>, DeleteCorticalAreasError<FIQ>> {
        let result = self.delete_cortical_areas_edit(requested).await;
        self.refresh_ports();
        result
    }

    async fn delete_cortical_areas_edit(&mut self, requested: &[CorticalIdentifier]) -> Result<Vec<ModulatorID>, DeleteCorticalAreasError<FIQ>> {
        let own_drivers = requested.iter().filter(|id| CSTProcessingModulatorDriver::owns_cortical_identifier(id));
        for area in own_drivers {
            if let Some(modulator) = self.modulators_watching(&[*area]).first() {
                return Err(DeleteCorticalAreasError::AreaBelongsToModulator { area: *area, modulator: *modulator });
            }
        }
        self.delete_areas_and_modulators(requested).await
    }

    /// [`Self::delete_cortical_areas`], also for areas that a modulator made to be its driver. Their modulators go with them, which is refused if
    /// anything that stays uses one
    pub(super) async fn delete_areas_and_modulators(&mut self, requested: &[CorticalIdentifier]) -> Result<Vec<ModulatorID>, DeleteCorticalAreasError<FIQ>> {
        let (order, own_modulators) = self.check_delete(requested, Locks::BY_HAND)?;
        self.delete_checked(&order, &own_modulators).await
    }

    /// Deletes what [`Self::check_delete`] gave, in one pause
    pub(super) async fn delete_checked(
        &mut self,
        order: &[CorticalIdentifier],
        own_modulators: &[ModulatorID],
    ) -> Result<Vec<ModulatorID>, DeleteCorticalAreasError<FIQ>> {
        let edit_paused = self.edit_will_pause();
        let mut without_driver = self.modulators_watching(order);
        without_driver.retain(|modulator| !own_modulators.contains(modulator));
        let mut result = self.leave_out_modulators(LeftOut::Areas(order)).await;
        if result.is_ok() {
            result = self.delete_areas_without_modulators(order).await;
            if result.is_err() {
                let _ = self.restore_modulators().await;
            } else if !own_modulators.is_empty() {
                self.modulators.retain(|modulator, _| !own_modulators.contains(modulator));
                result = self.restore_modulators().await;
            }
        }
        let resumed = self.resume_after_edit(edit_paused).await;
        result?;
        resumed?;
        Ok(without_driver)
    }

    /// Checks a delete for whoever `locks` says is asking, without a change. Gives all the areas that go, in the order they
    /// are deleted in, and the modulators that go with them
    pub(super) fn check_delete(
        &self,
        requested: &[CorticalIdentifier],
        locks: Locks,
    ) -> Result<(Vec<CorticalIdentifier>, Vec<ModulatorID>), DeleteCorticalAreasError<FIQ>> {
        if self.is_engine_damaged {
            return Err(DeleteCorticalAreasError::EngineDamaged);
        }
        if requested.is_empty() {
            return Err(DeleteCorticalAreasError::EmptyList);
        }
        let mut asked: Vec<CorticalIdentifier> = Vec::with_capacity(requested.len());
        for id in requested {
            if !asked.contains(id) {
                asked.push(*id);
            }
        }

        for id in &asked {
            if !self.cortical_areas.contains_key(id) {
                return Err(DeleteCorticalAreasError::CorticalAreaNotFound(*id));
            }
        }
        for id in &asked {
            if matches!(id, CorticalIdentifier::Foundation(_)) {
                return Err(DeleteCorticalAreasError::CoreAreaNotDeletable(*id));
            }
        }
        // A twin goes with its memory area or its source, and only with them
        for id in &asked {
            if let Some((source, memory)) = self.owners_of_twin(id) {
                if !asked.contains(&source) && !asked.contains(&memory) {
                    return Err(DeleteCorticalAreasError::TwinBelongsToMemory(*id));
                }
            }
        }

        // Owners first, as the connectome refuses a twin that is still in use. The twins that go along with an owner come last
        let mut order: Vec<CorticalIdentifier> = asked.iter().copied().filter(|id| self.owners_of_twin(id).is_none()).collect();
        order.extend(asked.iter().copied().filter(|id| self.owners_of_twin(id).is_some()));
        self.add_twins_that_go_along(&mut order);

        let mut own_modulators: Vec<ModulatorID> = Vec::new();
        for id in order.iter().filter(|id| CSTProcessingModulatorDriver::owns_cortical_identifier(id)) {
            for modulator in self.modulators_watching(&[*id]) {
                let is_gone = |user: &ModulatorUser| match user {
                    ModulatorUser::Area(area) => order.contains(area),
                    ModulatorUser::Mapping { source, destination } | ModulatorUser::LearnedMapping { source, destination } => {
                        order.contains(source) || order.contains(destination)
                    }
                };
                let users = self.users_of_modulator(&modulator).iter().filter(|user| !is_gone(user)).count();
                if users > 0 {
                    return Err(DeleteCorticalAreasError::ModulatorUsedElsewhere { area: *id, users });
                }
                own_modulators.push(modulator);
            }
        }

        for id in &order {
            if self.is_used_besides(id, locks.ending) {
                return Err(DeleteCorticalAreasError::AreaUsedByAgent(*id));
            }
            if self.is_owned_by_another(id, locks.owner) {
                return Err(DeleteCorticalAreasError::AreaOwned(*id));
            }
        }

        Ok((order, own_modulators))
    }

    /// Adds the twins of these areas that are not among them. They go with their memory area or their source, after it, as the connectome
    /// refuses to remove a twin that is in use
    pub(super) fn add_twins_that_go_along(&self, areas: &mut Vec<CorticalIdentifier>) {
        for place in 0..areas.len() {
            let owner = areas[place];
            for twin in self.memory_inputs.iter().filter(|(input, _)| input.source == owner || input.memory == owner).filter_map(|(_, input)| input.twin) {
                if !areas.contains(&twin) {
                    areas.push(twin);
                }
            }
        }
    }

    /// Deletes areas that are checked, in this order, once the connectome knows of no modulator that has to do with them. Stops at an error,
    /// with what is gone by then gone from the genome too
    pub(super) async fn delete_areas_without_modulators(&mut self, areas: &[CorticalIdentifier]) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        let mut has_changed = false;
        for id in areas {
            if let Err(error) = self.detach_and_remove(id, &mut has_changed).await {
                // Nothing puts back what is gone, so a delete that stops half way leaves a brain nobody asked for
                self.is_engine_damaged |= has_changed;
                return Err(error);
            }
        }
        Ok(())
    }

    /// The source and the memory area of the memory input this area is the twin of, if it is one
    fn owners_of_twin(&self, area: &CorticalIdentifier) -> Option<(CorticalIdentifier, CorticalIdentifier)> {
        self.memory_inputs.iter().find(|(_, input)| input.twin == Some(*area)).map(|(id, _)| (id.source, id.memory))
    }

    /// Detaches and removes one area, as [`Self::delete_areas_without_modulators`] does
    pub(super) async fn delete_one_cortical_area(&mut self, id: &CorticalIdentifier) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        self.delete_areas_without_modulators(core::slice::from_ref(id)).await
    }

    /// Takes all that is attached to the area out of connectome and genome, then the area, as the connectome removes no other.
    /// `has_changed` is set once a step has changed the connectome
    async fn detach_and_remove(&mut self, id: &CorticalIdentifier, has_changed: &mut bool) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        let mut mappings: Vec<(CorticalMappingVoxelToVoxelIdentifier, Vec<_>)> = self
            .mappings_voxel_to_voxel
            .iter()
            .filter(|(pair, _)| pair.source == *id || pair.destination == *id)
            .map(|(pair, (_, context))| (*pair, context.axon_bundle_indexes.values().copied().collect()))
            .collect();
        // In the same order every time, as the connectome hands out freed places again
        mappings.sort_by_key(|(pair, _)| (pair.source.to_bytes(), pair.destination.to_bytes()));
        let mut all_bundles = Vec::new();
        for (_, bundles) in &mut mappings {
            bundles.sort_by_key(|bundle| bundle.quant_to_usize());
            all_bundles.extend_from_slice(bundles);
        }
        // In one step, as each step moves every synapse behind what it cuts
        let has_bundles = !all_bundles.is_empty();
        self.remove_axon_bundles(all_bundles).await?;
        *has_changed |= has_bundles;
        for (pair, _) in mappings {
            self.forget_mapping(&pair);
        }

        let mut learned: Vec<CorticalMappingLearnedMappingIdentifier> =
            self.learned_mappings.keys().filter(|pair| pair.source == *id || pair.destination == *id).copied().collect();
        learned.sort_by_key(|pair| (pair.source.to_bytes(), pair.destination.to_bytes()));
        for pair in learned {
            let (source, destination) = (self.cortical_areas[&pair.source].1.cortical_area_index, self.cortical_areas[&pair.destination].1.cortical_area_index);
            self.remove_learned_mapping_from_connectome(source, destination).await?;
            *has_changed = true;
            self.learned_mappings.remove(&pair);
            self.forget_connection(&pair.source, &pair.destination);
        }

        // Also the input the area is the twin of, as a twin of a twin can come before what it plays back
        let mut inputs: Vec<(CorticalMappingMemoryInputIdentifier, Option<CorticalIdentifier>)> = self
            .memory_inputs
            .iter()
            .filter(|(input_id, input)| input_id.source == *id || input_id.memory == *id || input.twin == Some(*id))
            .map(|(input_id, input)| (*input_id, input.twin))
            .collect();
        inputs.sort_by_key(|(input_id, _)| (input_id.source.to_bytes(), input_id.memory.to_bytes()));
        for (input_id, twin) in inputs {
            let (source, memory) = (self.cortical_areas[&input_id.source].1.cortical_area_index, self.cortical_areas[&input_id.memory].1.cortical_area_index);
            self.remove_memory_input_from_connectome(source, memory).await?;
            *has_changed = true;
            self.memory_inputs.remove(&input_id);
            self.forget_connection(&input_id.source, &input_id.memory);
            if let Some(twin) = twin {
                self.forget_connection(&input_id.memory, &twin);
            }
        }

        let area = self.cortical_areas[id].1.cortical_area_index;
        let moved = match self.request_edit(ConnectomeReshapeStepCorticalAreaRemove { area }.into()).await? {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaRemove(moved)) => moved,
            _ => return Err(FeagiRequestResponseError::UnexpectedResponse.into()),
        };
        *has_changed = true;
        self.forget_cortical_area(id, &moved);
        Ok(())
    }

    /// Changes the genome as the connectome removed the area, with nothing attached any more: the area, its place in a region, what watched
    /// it, the connections noted on areas that were connected to it, and the places of the areas behind it in the visualization
    fn forget_cortical_area(&mut self, id: &CorticalIdentifier, moved: &ConnectomeReshapeResultantVisualizationMoved<FIQ>) {
        for modulator in self.modulators_watching(&[*id]) {
            self.set_driver(&modulator, None);
        }
        self.root_brain_region.0.ports.forget_area(id);
        for (region, _) in self.inner_brain_regions.values_mut() {
            region.ports.forget_area(id);
        }

        let Some((area, context)) = self.cortical_areas.remove(id) else { return };
        if area.parent_region == self.root_brain_region.0.hierarchy.root_id {
            self.root_brain_region.1.contained_cortical_areas.remove(id);
        } else if let Some(region) = self.inner_brain_regions.get_mut(&area.parent_region) {
            region.1.contained_cortical_areas.remove(id);
        }

        // Shared by mappings and memory inputs, so an entry only goes once nothing connects the two any more
        let neighbors: HashSet<CorticalIdentifier> = context.incoming_mappings.union(&context.outgoing_mappings).copied().collect();
        for neighbor in neighbors {
            let Some((_, neighbor_context)) = self.cortical_areas.get(&neighbor) else { continue };
            let incoming: HashSet<CorticalIdentifier> = neighbor_context.incoming_mappings.iter().copied().filter(|from| self.is_connected(from, &neighbor)).collect();
            let outgoing: HashSet<CorticalIdentifier> = neighbor_context.outgoing_mappings.iter().copied().filter(|to| self.is_connected(&neighbor, to)).collect();
            if let Some((_, neighbor_context)) = self.cortical_areas.get_mut(&neighbor) {
                neighbor_context.incoming_mappings = incoming;
                neighbor_context.outgoing_mappings = outgoing;
            }
        }

        self.move_visualization_starts(moved.freed_start, moved.freed_bytes, moved.visualization_change_counter, &[]);
    }

    /// Whether a mapping, a learned mapping, a memory input or the playback of a twin leads from one area to the other
    pub(super) fn is_connected(&self, from: &CorticalIdentifier, to: &CorticalIdentifier) -> bool {
        self.mappings_voxel_to_voxel.contains_key(&CorticalMappingVoxelToVoxelIdentifier { source: *from, destination: *to })
            || self.learned_mappings.contains_key(&CorticalMappingLearnedMappingIdentifier { source: *from, destination: *to })
            || self.memory_inputs.iter().any(|(input_id, input)| (input_id.source == *from && input_id.memory == *to) || (input_id.memory == *from && input.twin == Some(*to)))
    }

    /// The areas that started behind the freed bytes start that many bytes earlier. `except` are areas that are placed by other means
    pub(super) fn move_visualization_starts(
        &mut self,
        freed_start: NeuronVisualizationVoxelByteIndex<FIQ::NeuronIndexCountQuant>,
        freed_bytes: NeuronVisualizationVoxelByteIndex<FIQ::NeuronIndexCountQuant>,
        change_counter: VisualizationStructureChangeCounter,
        except: &[CorticalIdentifier],
    ) {
        let (freed_start, freed_bytes) = (freed_start.quant_to_usize(), freed_bytes.quant_to_usize());
        for (id, (_, context)) in self.cortical_areas.iter_mut() {
            if except.contains(id) {
                continue;
            }
            let CorticalAreaVisualizationContext::DimensionalVoxelIndex(start) = &mut context.visualization_array_read_start_index;
            if start.quant_to_usize() > freed_start {
                *start = NeuronVisualizationVoxelByteIndex::quant_from_usize_unchecked(start.quant_to_usize() - freed_bytes);
            }
        }
        self.visualization_change_counter = change_counter;
    }
}
