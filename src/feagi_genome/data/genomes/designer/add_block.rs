//! Adding a block, a stored genome, to the running genome and connectome

use super::mapping_edit::{NewMappingKind, NewMappingRule};
use super::modulators::{most_lists, reward_driver_among, LeftOut};
use super::{EditModulatorError, GenomeConnectomeEditError, GenomeDesigner, InsertParts, LoadGenomeError};
use crate::feagi_genome::basis::brain_region::BrainRegionID;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{ConnectivityRuleIdentifier, ConnectivityRuleMappingContainerEnum};
use crate::feagi_genome::basis::modulator::ModulatorID;
use crate::feagi_genome::data::containers::modulator::ModulatorContainer;
use crate::feagi_genome::data::genomes::addition::{prepare_addition, AdditionError, AdditionReport, AdditionRequest, RunningArea, RunningGenome};
use crate::feagi_genome::data::genomes::storage::sealed::GenesisDensityGeneratorOnly;
use crate::feagi_genome::data::genomes::storage::GenomeStorageLite;
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::quantization::quantizable::QuantizedDecimalTrait;
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_layout::CorticalLayoutContextEnum;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticQuantEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisGeneratorTag;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use std::collections::HashMap;

/// Why a block was not added. Only `Partly`, or a damaged engine, leaves something changed
#[derive(Debug, thiserror::Error)]
pub(in crate::feagi_genome) enum AddBlockError<FIQ: FeagiIndexQuantization> {
    #[error(transparent)]
    Block(#[from] AdditionError),
    #[error(transparent)]
    Driver(EditModulatorError<FIQ>),
    #[error("Something would learn into cortical area {0}, which gives a reward to something that learns")]
    LearningIntoRewardDriver(CorticalIdentifier),
    /// The engine refused the block halfway, and what was added is taken out again
    #[error("The block was not added, and the brain is as it was before. {0}")]
    Undone(LoadGenomeError<FIQ>),
    #[error("The block was only partly added. Added regions: {}. Added areas: {}. These stay in the brain. {error}", .regions.join(", "), .areas.join(", "))]
    Partly {
        regions: Vec<String>,
        areas: Vec<String>,
        error: LoadGenomeError<FIQ>,
    },
    #[error(transparent)]
    Connectome(#[from] GenomeConnectomeEditError<FIQ>),
    /// The block is in the brain, but the engine did not go on with its bursts
    #[error(transparent)]
    NotResumed(GenomeConnectomeEditError<FIQ>),
}

/// What an addition puts into the brain, to take it out again
struct AddedParts {
    regions: Vec<(BrainRegionID, String)>,
    areas: Vec<(CorticalIdentifier, String)>,
    rules: Vec<ConnectivityRuleIdentifier>,
}

/// The stored synapses of a rule made again for two layouts, by another rule or size. None if the rule can't make them
pub(in crate::feagi_genome) fn remake_synapses<FIQ: FeagiIndexQuantization>(
    source: &CorticalLayoutContextEnum<FIQ>,
    destination: &CorticalLayoutContextEnum<FIQ>,
    rule_id: ConnectivityRuleIdentifier,
    rule: &ConnectivityRuleMappingContainerEnum<FIQ>,
    stored: &SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>,
) -> Option<SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>> {
    let layout = |context: &CorticalLayoutContextEnum<FIQ>| match context {
        CorticalLayoutContextEnum::Voxel(dimensions) => Some(NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(*dimensions)),
        CorticalLayoutContextEnum::Linear(_) => None,
    };
    let (kind, is_frozen) = match stored {
        SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator)) => {
            let multiplier = generator.axon_bundle_properties().multiplier.quant_to_f32();
            (NewMappingKind::Fixed { multiplier }, false)
        }
        SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)) => (
            NewMappingKind::Learning(generator.copy_properties()),
            generator.axon_bundle_internal().is_frozen,
        ),
    };
    // The delay and modulators stay with the entry
    let new = NewMappingRule {
        rule: rule_id,
        kind,
        delay: SynapticDelay::SHORTEST,
        modulators: Vec::new(),
    };
    let data = GenomeDesigner::<FIQ>::rule_synapse_data(&layout(source)?, &layout(destination)?, rule, &new, is_frozen).ok()?;
    Some(data.copy_as_generator())
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Adds the block in a new region, then resumes. All is checked first; what was added before an engine refusal is taken out again
    pub(in crate::feagi_genome) async fn add_block(&mut self, block: GenomeStorageLite<FIQ>, request: &AdditionRequest) -> Result<AdditionReport, AddBlockError<FIQ>> {
        if self.is_engine_damaged {
            return Err(GenomeConnectomeEditError::EngineDamaged.into());
        }
        let (parts, report) = prepare_addition(block, &self.running_genome(), request)?;
        self.check_addition(&parts)?;

        let added = AddedParts {
            regions: parts
                .inner_brain_regions
                .iter()
                .map(|(id, region)| (*id, region.metadata.name.clone()))
                .collect(),
            areas: parts.cortical_areas.iter().map(|(id, area)| (*id, area.metadata.name.clone())).collect(),
            rules: parts.connectivity_rules.keys().copied().collect(),
        };
        let modulators = parts.modulators.clone();
        let edit_paused = self.edit_will_pause();
        let result = match self.insert_parts(parts).await {
            Ok(()) => self.resume_after_edit(edit_paused).await.map_err(AddBlockError::NotResumed),
            Err(error) => {
                let is_undone = if self.is_engine_damaged {
                    self.keep_modulators_of_partial_addition(modulators);
                    false
                } else {
                    self.take_out_block(&added, modulators.into_keys().collect(), &error).await.is_ok()
                };
                // A connectome that may be corrupted stays paused, and the first error is the one to report
                if !is_undone && !self.is_engine_damaged && !self.modulators.is_empty() {
                    let _ = self.restore_modulators().await;
                }
                let _ = self.resume_after_edit(edit_paused).await;
                Err(if is_undone {
                    AddBlockError::Undone(error)
                } else {
                    let (regions, areas) = (added.regions.into_iter(), added.areas.into_iter());
                    AddBlockError::Partly {
                        regions: regions
                            .filter(|(id, _)| self.inner_brain_regions.contains_key(id))
                            .map(|(_, name)| name)
                            .collect(),
                        areas: areas
                            .filter(|(id, _)| self.cortical_areas.contains_key(id))
                            .map(|(_, name)| name)
                            .collect(),
                        error,
                    }
                })
            }
        };
        self.refresh_ports();
        result.map(|()| report)
    }

    pub(super) fn running_genome(&self) -> RunningGenome<'_, FIQ> {
        RunningGenome {
            root: *self.get_root_brain_region_id(),
            inner_regions: self.inner_brain_regions.keys().copied().collect(),
            areas: self
                .cortical_areas
                .iter()
                .map(|(id, (area, _))| {
                    let layout = area.neurogenesis.get_layout_cortical_context::<FIQ>();
                    (
                        *id,
                        RunningArea {
                            unit_area: area.unit_area,
                            layout,
                        },
                    )
                })
                .collect(),
            rules: self.connectivity_rules.iter().map(|(id, (rule, _))| (*id, rule)).collect(),
            modulators: &self.modulators,
            taken_positions: self.taken_positions(),
        }
    }

    /// The checks of the parts that need the designer: drivers, the numbers of modulators and lists, and rewards
    fn check_addition(&self, parts: &InsertParts<FIQ, GenesisDensityGeneratorOnly>) -> Result<(), AddBlockError<FIQ>> {
        for driver in parts.modulators.values().filter_map(|modulator| modulator.driver) {
            if self.cortical_areas.contains_key(&driver) {
                self.check_new_driver(&driver).map_err(AddBlockError::Driver)?;
            }
        }
        if self.modulators.len() + parts.modulators.len() > most_lists::<FIQ>() {
            return Err(GenomeConnectomeEditError::TooManyModulators.into());
        }
        let entries = || {
            parts
                .mappings_voxel_to_voxel
                .iter()
                .flat_map(|(id, mapping)| mapping.get_mappings().values().map(move |entry| (id, entry)))
        };
        let lists = parts.cortical_areas.values().filter(|area| !area.modulators.is_empty()).count()
            + entries().filter(|(_, entry)| !entry.modulators().is_empty()).count()
            + parts.learned_mappings.values().filter(|learned| !learned.modulators.is_empty()).count();
        self.check_lists_fit(lists)?;

        let mut learners = self.learners(None);
        learners.extend(
            parts
                .learned_mappings
                .iter()
                .map(|(id, learned)| (id.destination, &learned.modulators[..])),
        );
        let learning = entries().filter(|(_, entry)| matches!(entry.synapse_model_parameters(), SMV2VData::Plastic(_)));
        learners.extend(learning.map(|(id, entry)| (id.destination, entry.modulators())));
        match reward_driver_among(&learners, |id| self.modulators.get(id).or_else(|| parts.modulators.get(id))) {
            Some(area) => Err(AddBlockError::LearningIntoRewardDriver(area)),
            None => Ok(()),
        }
    }

    /// Takes out what of a block got in: its modulators, its areas with all that connects them, its regions and its rules
    async fn take_out_block(
        &mut self,
        added: &AddedParts,
        modulators: Vec<ModulatorID>,
        error: &LoadGenomeError<FIQ>,
    ) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        self.modulators.retain(|id, _| !modulators.contains(id));
        self.take_off_lists(&modulators);
        // Twins last, as the connectome refuses to remove one that is still in use
        let is_twin = |area: &CorticalIdentifier| self.memory_inputs.values().any(|input| input.twin == Some(*area));
        let present = added.areas.iter().map(|(id, _)| *id).filter(|id| self.cortical_areas.contains_key(id));
        let (twins, mut areas): (Vec<_>, Vec<_>) = present.partition(is_twin);
        areas.extend(twins);
        // Only a refused send may have told the connectome of the block's modulators
        if matches!(error, LoadGenomeError::Modulators(_)) {
            self.send_modulators_without(LeftOut::Areas(&areas)).await?;
        }
        self.delete_areas_without_modulators(&areas).await?;

        // The deepest first, so that none is left without the region it is in
        let mut regions: Vec<BrainRegionID> = added.regions.iter().map(|(id, _)| *id).collect();
        let parent = |id: &BrainRegionID| self.inner_brain_regions.get(id).map(|(region, _)| region.hierarchy.parent_region);
        regions.sort_by_cached_key(|id| std::cmp::Reverse(std::iter::successors(parent(id), parent).count()));
        for region in &regions {
            self.forget_brain_region(region);
        }
        for rule in &added.rules {
            self.connectivity_rules.remove(rule);
        }
        Ok(())
    }

    /// Takes the new modulators into a partly added genome, so that no list names one it lacks. One whose own driver is not there is
    /// taken off every list instead
    fn keep_modulators_of_partial_addition(&mut self, new: HashMap<ModulatorID, ModulatorContainer>) {
        let mut unlisted = Vec::new();
        for (id, mut modulator) in new {
            if modulator.driver.is_some_and(|driver| !self.cortical_areas.contains_key(&driver)) {
                if modulator.get_own_driver().is_some() {
                    self.modulators.remove(&id);
                    unlisted.push(id);
                    continue;
                }
                modulator.driver = None;
            }
            self.modulators.insert(id, modulator);
        }
        self.take_off_lists(&unlisted);
    }

    /// Takes these modulators off every list
    fn take_off_lists(&mut self, unlisted: &[ModulatorID]) {
        if unlisted.is_empty() {
            return;
        }
        let is_listed = |id: &ModulatorID| !unlisted.contains(id);
        for (area, _) in self.cortical_areas.values_mut() {
            area.modulators.retain(is_listed);
        }
        for (mapping, _) in self.mappings_voxel_to_voxel.values_mut() {
            for entry in mapping.get_mappings_mut().values_mut() {
                let list = entry.modulators().iter().copied().filter(|id| is_listed(id)).collect();
                entry.set_modulators(list);
            }
        }
        for learned in self.learned_mappings.values_mut() {
            learned.modulators.retain(is_listed);
        }
    }
}
