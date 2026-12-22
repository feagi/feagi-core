//! Deleting cortical areas from the genome and the connectome together

use super::{GenomeConnectomeEditError, GenomeDesigner};
use super::modulators::{LeftOut, ModulatorUser};
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::cortical_area::processing::modulator_driver::CSTProcessingModulatorDriver;
use crate::basis::cortical_area::CorticalSubType;
use crate::basis::modulator::ModulatorID;
use crate::basis::cortical_mapping::learned_mapping::CorticalMappingLearnedMappingIdentifier;
use crate::basis::cortical_mapping::voxel_to_voxel::CorticalMappingVoxelToVoxelIdentifier;
use feagi_basis::parallelism::feagi_channel::request_response_channel::feagi_request_response_error::FeagiRequestResponseError;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_basis::visualization::{CorticalAreaVisualizationContext, NeuronVisualizationVoxelByteIndex, VisualizationStructureChangeCounter};
use feagi_connectome::connectome_burst::burst_basis::connectome_editing::{ConnectomeEditCheckRemovals, ConnectomeEditResultantEnum};
use feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{ConnectomeReshapeResultantVisualizationMoved, ConnectomeReshapeStepCorticalAreaRemove, ConnectomeReshapeStepResultantEnum};
use feagi_connectome::connectome_burst::burst_basis::connectome_editing::CorticalAreaRemovalRefusal;
use std::collections::HashSet;

/// Why cortical areas could not be deleted. Each, except `Connectome`, is found before anything is changed
#[derive(Debug, thiserror::Error)]
pub(crate) enum DeleteCorticalAreasError<FIQ: FeagiIndexQuantization> {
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
    #[error("The connectome refuses to remove cortical area {0}")]
    EngineRefusedRemoval(CorticalIdentifier),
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
    /// Deletes cortical areas, with their connections, memory inputs and the twins that go with them. Everything is checked first, so
    /// a refusal changes nothing. The connectome is paused for the whole list, and resumed once at the end. The same area
    /// twice counts once.
    ///
    /// A modulator that watched one of them stays, but nothing starts it any more until it gets another area to watch, so a gate of it stays
    /// closed. The result names these modulators
    pub(crate) async fn delete_cortical_areas(&mut self, requested: &[CorticalIdentifier]) -> Result<Vec<ModulatorID>, DeleteCorticalAreasError<FIQ>> {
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
            if self.is_used_by_agent(id) {
                return Err(DeleteCorticalAreasError::AreaUsedByAgent(*id));
            }
        }

        // Asked of the connectome without pausing it. A twin is free if what it plays back goes too, and the modulators are taken off first
        for id in &order {
            let area = self.cortical_areas[id].1.cortical_area_index;
            let refusal = match self.request_edit(ConnectomeEditCheckRemovals { area }.into()).await? {
                ConnectomeEditResultantEnum::CheckRemovals(answer) => answer.0,
                _ => return Err(GenomeConnectomeEditError::from(FeagiRequestResponseError::UnexpectedResponse).into()),
            };
            match refusal {
                None => {}
                Some(CorticalAreaRemovalRefusal::AreaIsTwin) if self.owners_of_twin(id).is_some_and(|(source, memory)| order.contains(&source) || order.contains(&memory)) => {}
                Some(CorticalAreaRemovalRefusal::AreaDrivesModulator | CorticalAreaRemovalRefusal::AreaHasModulatorList | CorticalAreaRemovalRefusal::BundleHasMappingList)
                    if self.has_modulators(LeftOut::Areas(&[*id])) => {}
                Some(_) => return Err(DeleteCorticalAreasError::EngineRefusedRemoval(*id)),
            }
        }

        let edit_paused = self.edit_will_pause();
        let mut without_driver = self.modulators_watching(&order);
        without_driver.retain(|modulator| !own_modulators.contains(modulator));
        let mut result = self.leave_out_modulators(LeftOut::Areas(&order)).await;
        if result.is_ok() {
            result = self.delete_areas_without_modulators(&order).await;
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
    /// with those before it gone from the genome too
    pub(super) async fn delete_areas_without_modulators(&mut self, areas: &[CorticalIdentifier]) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        for id in areas {
            self.delete_one_cortical_area(id).await?;
        }
        Ok(())
    }

    /// The source and the memory area of the memory input this area is the twin of, if it is one
    fn owners_of_twin(&self, area: &CorticalIdentifier) -> Option<(CorticalIdentifier, CorticalIdentifier)> {
        self.memory_inputs.iter().find(|(_, input)| input.twin == Some(*area)).map(|(id, _)| (id.source, id.memory))
    }

    /// Removes the area from the connectome, then everything of the genome that names it. The connectome is checked first, so
    /// only a damaged one fails
    pub(super) async fn delete_one_cortical_area(&mut self, id: &CorticalIdentifier) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        let area = self.cortical_areas[id].1.cortical_area_index;
        let moved = match self.request_edit(ConnectomeReshapeStepCorticalAreaRemove { area }.into()).await? {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaRemove(moved)) => moved,
            _ => return Err(FeagiRequestResponseError::UnexpectedResponse.into()),
        };
        self.forget_cortical_area(id, &moved);
        Ok(())
    }

    /// Changes the genome as the connectome removed the area: the area, its mappings and memory inputs, its place in a region, what watched it,
    /// the connections noted on the areas that were connected to it, and the places of the areas behind it in the visualization
    fn forget_cortical_area(&mut self, id: &CorticalIdentifier, moved: &ConnectomeReshapeResultantVisualizationMoved<FIQ>) {
        let mapping_ids: Vec<CorticalMappingVoxelToVoxelIdentifier> =
            self.mappings_voxel_to_voxel.keys().filter(|mapping| mapping.source == *id || mapping.destination == *id).copied().collect();
        for mapping_id in mapping_ids {
            let Some((mapping, _)) = self.mappings_voxel_to_voxel.remove(&mapping_id) else { continue };
            for entry in mapping.get_mappings().values() {
                if let Some((_, rule)) = self.connectivity_rules.get_mut(&entry.connectivity_rule_id()) {
                    rule.number_uses = rule.number_uses.saturating_sub(1);
                }
            }
        }
        self.memory_inputs.retain(|input_id, _| input_id.source != *id && input_id.memory != *id);
        // The engine drops the learned mappings of an area with it
        self.learned_mappings.retain(|learned_id, _| learned_id.source != *id && learned_id.destination != *id);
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
