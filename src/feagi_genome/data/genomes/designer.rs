use crate::feagi_genome::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNGSTD;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::stored_links::StoredLearnedSources;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierParseError};
use crate::feagi_genome::basis::cortical_area::{CorticalAllowedRegions, CorticalTypedSpawningRequest, CorticalTypedStorageOrGenerator};
use crate::feagi_genome::data::containers::{GenomeObjectMetadata, GenomeObjectPositioning};
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::{NMCorticalPropertiesTag, NMNeurogenesisGeneratorTag};
use crate::feagi_genome::data::containers::brain_region::{BrainRegionContainer, BrainRegionHierarchyContextInner, BrainRegionHierarchyContextRoot};
use crate::feagi_genome::data::containers::cortical_area::{CorticalAreaContainer};
use crate::basis::parallelism::feagi_channel::request_response_channel::feagi_request_response_error::FeagiRequestResponseError;
use crate::basis::target_frequency::TargetFrequency;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantEnum;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::{NMEnum, NMNeurogenesisTagType};
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use core::cell::Cell;
use core::future::{poll_fn, Future};
use core::num::NonZeroU16;
use core::pin::pin;
use core::task::Poll;
use std::collections::{HashMap, HashSet};
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::feagi_connectome::connectome_basis::visualization::{CorticalAreaVisualizationContext, VisualizationStructureChangeCounter};
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::ConnectomeReshapeStepEnum;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::{
    ConnectomeEditQueryLearnedSynapseCounts,
    ConnectomeEditEnum, ConnectomeEditCorticalAreaProperties, ConnectomeEditError, ConnectomeEditQueryLearnedMapping, ConnectomeEditResultantEnum, LearnedMappingReport, LearnedSynapseCounts,
    LEARNED_SYNAPSES_REPLY_CAPACITY,
};
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{
    ConnectomeReshapeResultantCorticalAreaAdd, ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepLearnedLinksAdd, ConnectomeReshapeStepLearnedMappingAdd, ConnectomeReshapeStepMemoryInputAdd, ConnectomeReshapeStepMemoryReplayAdd,
    ConnectomeReshapeStepMemoryTemporalDepthSet, ConnectomeReshapeStepResultantEnum, ConnectomeReshapeStepVoxelToVoxelMappingEntriesAdd,
    ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use crate::feagi_genome::basis::cortical_mapping::learned_mapping::{CorticalMappingLearnedMapping, CorticalMappingLearnedMappingIdentifier};
use crate::basis::feagi_id::feagi_id::FeagiID;
use crate::basis::feagi_warn;
use crate::basis::observability::component;
use crate::feagi_genome::basis::cortical_mapping::memory_input::{CorticalMappingMemoryInput, CorticalMappingMemoryInputIdentifier};
use crate::feagi_genome::basis::modulator::ModulatorID;
use crate::feagi_genome::data::containers::modulator::ModulatorContainer;
use crate::feagi_genome::basis::cortical_area::processing::modulator_driver::CSTProcessingModulatorDriver;
use crate::feagi_genome::basis::cortical_area::CorticalSubType;
use crate::feagi_genome::data::genomes::addition::engine_can_run;
use crate::feagi_genome::data::genomes::genome_builder::has_no_timing_of_its_own;
use crate::feagi_connectome::connectome_burst::burst_basis::multi_engine::{BurstEngineIndex, SingleEngineIndexing};
use crate::feagi_connectome::connectome_burst::worker_commands::{ConnectomeRequester, NeuralProcessingUnitRequest, NeuralProcessingUnitResultant};
use crate::feagi_genome::basis::brain_region::BrainRegionID;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{ConnectivityRuleMappingContainerEnum, ConnectivityRuleIdentifier};
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::container::{CorticalMappingEntryContainer, CorticalMappingVoxelToVoxelContainer};
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::{CorticalMappingVoxelToVoxelIdentifier, MappingEntryID};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticQuantEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::{SMVoxelToVoxelSynaptogenesisGeneratorTag, SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::EngineAxonBundleIndex;
use crate::feagi_genome::data::genomes::storage::{GenomeStorage, GenomeStorageLiteOrFull, DEFAULT_MOST_LEARNED_LINKS};
use crate::feagi_genome::data::genomes::storage::sealed::GenesisDensity;

/// Edits sent ahead of their answers, the connectome's request queue
const EDITS_AT_ONCE: usize = 8;

/// One of the requesters of `request_edits_ahead`: sends the next edit nobody has sent, until there is none or one failed
async fn send_edits<FIQ: FeagiIndexQuantization>(
    requester: &mut ConnectomeRequester<FIQ, SingleEngineIndexing>,
    count: usize,
    next: &Cell<usize>,
    has_failed: &Cell<bool>,
    edit_at: &impl Fn(usize) -> ConnectomeEditEnum<FIQ>,
) -> Vec<(usize, Result<NeuralProcessingUnitResultant<FIQ, SingleEngineIndexing>, FeagiRequestResponseError>)> {
    let mut answers = Vec::new();
    while !has_failed.get() && next.get() < count {
        let edit = next.replace(next.get() + 1);
        let answer = requester.make_request(NeuralProcessingUnitRequest::ConnectomeEdit(SingleEngineIndexing, edit_at(edit))).await;
        if !matches!(answer, Ok(NeuralProcessingUnitResultant::ConnectomeEdit(_, Ok(_)))) {
            has_failed.set(true);
        }
        answers.push((edit, answer));
    }
    answers
}

mod add_block;
mod area_reset;
mod board;
mod clone;
mod delete;
mod export;
pub(super) use export::memory_births;
pub(in crate::feagi_genome) use export::ReadOutError;
mod insert_parts;
mod fire_record;
mod learned_mapping_edit;
mod learning_edit;
mod mapping_edit;
mod memory_edit;
mod modulators;
mod memory_inspection;
mod missing_units;
mod move_groups;
mod placement;
pub(in crate::feagi_genome) mod ports;
mod regions;
mod resize;
#[cfg(all(test, feature = "std", feature = "burst-cpu"))]
mod tests;
mod units;
mod registration_apply;
mod registration_plan;
pub(in crate::feagi_genome) mod connectable;
#[cfg_attr(not(test), allow(dead_code))]
mod unit_owners;

pub(in crate::feagi_genome) use add_block::{remake_synapses, AddBlockError};
pub(in crate::feagi_genome) use board::{BoardRuleError, NamedViolation};
pub(in crate::feagi_genome) use clone::CloneCorticalAreaError;
pub(in crate::feagi_genome) use delete::DeleteCorticalAreasError;
pub(in crate::feagi_genome) use insert_parts::InsertParts;
pub(in crate::feagi_genome) use learned_mapping_edit::SetLearnedMappingError;
pub(in crate::feagi_genome) use area_reset::AreaResetError;
pub(in crate::feagi_genome) use learning_edit::LearningEditError;
pub(in crate::feagi_genome) use memory_edit::CreateMemoryInputError;
pub(in crate::feagi_genome) use modulators::{EditModulatorError, ModulatorUser};
use modulators::SentModulation;
pub(in crate::feagi_genome) use memory_inspection::{InspectMemoryError, MemoryLinksWith, MemorySourceSeen};
pub(in crate::feagi_genome) use mapping_edit::{DeleteMappingError, MappingApplied, NewMappingKind, NewMappingRule, ReplaceMappingError};
pub(in crate::feagi_genome) use move_groups::MoveGroupsError;
pub(in crate::feagi_genome) use placement::free_position;
pub(in crate::feagi_genome) use ports::{EditRegionPortsError, RegionPortView, RegionPortsEdit};
pub(in crate::feagi_genome) use regions::{DeleteBrainRegionAndMembersError, EditBrainRegionError, MemberRelocation, RegionMember};
pub(in crate::feagi_genome) use regions::MoveReport;
pub(in crate::feagi_genome) use resize::{voxel_dimensions, ForgettingMemoryArea, ResizeCorticalAreaError, ResizeMemories, ResizeNeeded, ResizedForMemories, MOST_AREAS_PER_RESIZE};
pub(in crate::feagi_genome) use registration_apply::{AppliedRegistration, FailedStep, RegistrationFailed};
pub(in crate::feagi_genome) use registration_plan::{Registration, RegistrationRefused, UnitAction};
pub(in crate::feagi_genome) use unit_owners::{owner_label, check_owner_record, NotForgotten, OwnedUnit, OwnerLabel, OwnerRecord, OwnerRecords, WrongOwnerRecord};
pub(in crate::feagi_genome) use units::{CreateCorticalUnitError, NewUnitPlace, UnitAreasMade};

use crate::feagi_io_units::agent_uuid::AgentUuidBytes;

pub(in crate::feagi_genome) struct GenomeDesigner<FIQ: FeagiIndexQuantization> {
    connectome: ConnectomeRequester<FIQ, SingleEngineIndexing>,
    pub state: DesignerGenomeState,
    /// The burst rate. Private as the connectome must be told of changes, see `set_target_frequency`
    target_frequency: TargetFrequency,
    /// Which structure of the visualization feed the read start indexes of the cortical areas are for
    visualization_change_counter: VisualizationStructureChangeCounter,
    pub root_brain_region: (BrainRegionContainer<BrainRegionHierarchyContextRoot>, BrainRegionDesignerContext),
    pub inner_brain_regions: HashMap<BrainRegionID, (BrainRegionContainer<BrainRegionHierarchyContextInner>, BrainRegionDesignerContext)>,
    pub cortical_areas: HashMap<CorticalIdentifier, (CorticalAreaContainer<FIQ, NMNeurogenesisGeneratorTag<FIQ>>, CorticalAreaDesignerContext<FIQ>)>,
    pub connectivity_rules:  HashMap<ConnectivityRuleIdentifier, (ConnectivityRuleMappingContainerEnum<FIQ>, ConnectivityRulesDesignerContext)>,
    pub mappings_voxel_to_voxel: HashMap<CorticalMappingVoxelToVoxelIdentifier, (CorticalMappingVoxelToVoxelContainer<FIQ, SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>, CorticalMappingDesignerContext<FIQ>)>,
    pub memory_inputs: HashMap<CorticalMappingMemoryInputIdentifier, CorticalMappingMemoryInput>,
    pub learned_mappings: HashMap<CorticalMappingLearnedMappingIdentifier, CorticalMappingLearnedMapping>,
    /// The synapses each learned mapping had when last asked, and its synapse limit
    learned_counts: HashMap<CorticalMappingLearnedMappingIdentifier, (FIQ::SynapseIndexCountQuant, FIQ::SynapseIndexCountQuant)>,
    learned_counts_failed: bool,
    learned_counts_read: bool,
    pub modulators: HashMap<ModulatorID, ModulatorContainer>,
    /// Where the connectome has each modulator, from when they were last sent. So that it knows which of them go on
    modulator_places: HashMap<ModulatorID, usize>,
    /// The modulators and lists the connectome has, from when they were last sent
    sent_modulation: SentModulation<FIQ>,
    /// Set once an engine edit fails with a corrupted connectome, or its reply is lost, as nobody knows what the engine holds
    /// then. Every edit and resume is refused from then on. Private, so only the one function that sends to the engine sets it
    is_engine_damaged: bool,
    /// The areas of the sensor and motor units that were found for whoever connects bodies to the brain, by the number of
    /// the question. Such an area can't be deleted or resized, as what connects the body holds its place in the engine
    areas_used_by_agents: HashMap<u32, Vec<CorticalIdentifier>>,
    /// The agent of each number above that is a registration's
    owner_sessions: std::collections::HashMap<u32, AgentUuidBytes>,
    /// Which connecting program owns which areas, also while it is away
    unit_owners: OwnerRecords,
    /// Where the owners were made. Whoever loads the brain says where that is
    owner_scope: Option<String>,
}


/// A walk over the engine's learned mappings, a range at a time, keeping the counts of each by the engine indexes of its areas
pub(in crate::feagi_genome) struct LearnedSynapseCountsWalk<FIQ: FeagiIndexQuantization> {
    /// Where the next range starts
    next: u32,
    #[allow(clippy::type_complexity)]
    counts: HashMap<
        (EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>),
        (FIQ::SynapseIndexCountQuant, FIQ::SynapseIndexCountQuant),
    >,
}

impl<FIQ: FeagiIndexQuantization> Default for LearnedSynapseCountsWalk<FIQ> {
    fn default() -> Self {
        Self { next: 0, counts: HashMap::new() }
    }
}

impl<FIQ: FeagiIndexQuantization> LearnedSynapseCountsWalk<FIQ> {
    /// The question for the next range
    pub(in crate::feagi_genome) fn query(&self) -> ConnectomeEditQueryLearnedSynapseCounts {
        ConnectomeEditQueryLearnedSynapseCounts { mappings: self.next..self.next + LEARNED_SYNAPSES_REPLY_CAPACITY as u32 }
    }

    /// Takes the reply to [`Self::query`]. False once the list has ended, as the range was not full
    pub(in crate::feagi_genome) fn take(&mut self, reply: &[LearnedSynapseCounts<FIQ>]) -> bool {
        self.counts.extend(reply.iter().map(|held| ((held.source, held.destination), (held.count, held.limit))));
        self.next += LEARNED_SYNAPSES_REPLY_CAPACITY as u32;
        reply.len() == LEARNED_SYNAPSES_REPLY_CAPACITY
    }
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    
    /// [`Self::new_from_storage`], for either kind of storage genome
    pub async fn new_from_lite_or_full(storage: GenomeStorageLiteOrFull<FIQ>, connectome: ConnectomeRequester<FIQ, SingleEngineIndexing>) -> Result<Self, LoadGenomeError<FIQ>> {
        match storage {
            GenomeStorageLiteOrFull::Lite(genome) => Self::new_from_storage(genome, connectome).await,
            GenomeStorageLiteOrFull::Full(genome) => Self::new_from_storage(genome, connectome).await,
        }
    }

    /// Adds everything the genome holds to the connectome, and stops at the first part that is refused. What was added
    /// before that stays in the connectome, which stays paused
    pub async fn new_from_storage<Density: GenesisDensity>(storage: GenomeStorage<FIQ, Density>, connectome: ConnectomeRequester<FIQ, SingleEngineIndexing>) -> Result<Self, LoadGenomeError<FIQ>> {

        // NOTE: Assuming Genome Storage is valid, as it is to be validated on all build methods
        let GenomeStorage {
            target_frequency,
            root_brain_region,
            inner_brain_regions,
            cortical_areas,
            connectivity_rules,
            mappings_voxel_to_voxel,
            memory_inputs,
            learned_mappings,
            modulators,
            unit_owners,
            owner_scope,
            learned,
        } = storage;

        let mut designer = Self {
            connectome,
            state: DesignerGenomeState::WaitingOnNPU,
            target_frequency,
            visualization_change_counter: VisualizationStructureChangeCounter(0),
            root_brain_region: (
                root_brain_region,
                BrainRegionDesignerContext::default()
            ),
            
            inner_brain_regions: HashMap::new(),
            cortical_areas: HashMap::new(),
            connectivity_rules: HashMap::new(),
            mappings_voxel_to_voxel: HashMap::new(),
            memory_inputs: HashMap::new(),
            learned_mappings: HashMap::new(),
            learned_counts: HashMap::new(),
            learned_counts_failed: false,
            learned_counts_read: false,
            modulators: HashMap::new(),
            modulator_places: HashMap::new(),
            sent_modulation: Default::default(),
            is_engine_damaged: false,
            areas_used_by_agents: HashMap::new(),
            owner_sessions: Default::default(),
            unit_owners,
            owner_scope,
        };

        // The connectome starts at a rate of its own, so set the genome's. If the connectome is gone
        // the genome still loads, and later requests that need the connectome report it
        let _ = designer.set_target_frequency(designer.target_frequency).await;

        let parts = InsertParts::<FIQ, Density> {
            inner_brain_regions,
            connectivity_rules,
            cortical_areas,
            mappings_voxel_to_voxel,
            memory_inputs,
            learned_mappings,
            modulators,
        };
        designer.insert_parts(parts).await?;
        // After the memory areas hold their memories, which the links name
        if let Some(learned) = learned {
            for (mapping, sources) in learned.links {
                designer.insert_learned_links(mapping, sources).await.map_err(LoadGenomeError::LearnedMapping)?;
            }
        }

        // Every edit above pauses the connectome. Whoever loads resumes it
        designer.refresh_ports();

        Ok(designer)
    }

    /// What the genome calls an area, or its ID if it has no such area
    fn area_name(&self, id: &CorticalIdentifier) -> String {
        self.cortical_areas.get(id).map_or_else(|| id.to_string(), |(area, _)| area.metadata.name.clone())
    }

    /// Whats the current state of the designer genome?
    pub fn get_current_state(&self) -> &DesignerGenomeState {
        &self.state
    }

    //region Dynamic Edits

    /// Sets the burst rate of the genome, then of the connectome. If the connectome doesn't
    /// confirm it, the genome goes back to its previous rate
    pub(in crate::feagi_genome) async fn set_target_frequency(&mut self, target_frequency: TargetFrequency) -> Result<(), FeagiRequestResponseError> {
        let previous = core::mem::replace(&mut self.target_frequency, target_frequency);
        let result = match self.connectome.make_request(NeuralProcessingUnitRequest::BurstRate(target_frequency)).await {
            Ok(NeuralProcessingUnitResultant::BurstRate) => {
                // The connectome answered, so it is bursting, unless an edit paused it
                if matches!(self.state, DesignerGenomeState::WaitingOnNPU) {
                    self.state = DesignerGenomeState::Running;
                }
                Ok(())
            }
            Ok(_) => Err(FeagiRequestResponseError::UnexpectedResponse),
            Err(error) => Err(error),
        };
        if result.is_err() {
            self.target_frequency = previous;
        }
        result
    }

    // TODO add checks
    pub(in crate::feagi_genome) fn insert_inner_brain_region(&mut self, this_id: BrainRegionID, new_region: BrainRegionContainer<BrainRegionHierarchyContextInner>) {

        // TODO confirm no collisions

        // Is child of root region?
        if &new_region.hierarchy.parent_region == &self.root_brain_region.0.hierarchy.root_id {
            self.root_brain_region.1.contained_brain_regions.insert(this_id.clone());
            self.inner_brain_regions.insert(this_id, BrainRegionDesignerContext::from_no_context(new_region));
            return
        }

        // Is child of another region?
        if let Some(parent_region) = self.inner_brain_regions.get_mut(&new_region.hierarchy.parent_region) {
            parent_region.1.contained_brain_regions.insert(this_id.clone());
            self.inner_brain_regions.insert(this_id, BrainRegionDesignerContext::from_no_context(new_region));
            return
        }
        panic!("Tried to insert region with invalid parent")

    }

    /// The one place a request that changes something is sent to the connectome, edits and resumes alike. An edit that changes
    /// something pauses it, so the state says so from the moment it is sent. A connectome that is damaged is not asked anything
    async fn send(
        &mut self,
        request: NeuralProcessingUnitRequest<FIQ, SingleEngineIndexing>,
    ) -> Result<NeuralProcessingUnitResultant<FIQ, SingleEngineIndexing>, GenomeConnectomeEditError<FIQ>> {
        if self.is_engine_damaged {
            return Err(GenomeConnectomeEditError::EngineDamaged);
        }
        if let NeuralProcessingUnitRequest::ConnectomeEdit(_, edit) = &request {
            if edit.pauses_bursting() {
                self.state = DesignerGenomeState::Paused;
            }
        }
        let only_reads = only_reads(&request);
        match self.connectome.make_request(request).await {
            Ok(answer) => {
                if let NeuralProcessingUnitResultant::ConnectomeEdit(_, Err(error)) = &answer {
                    if error.is_connectome_corrupted() {
                        self.is_engine_damaged = true;
                    }
                }
                Ok(answer)
            }
            Err(error) => {
                // Without its reply nobody knows if the edit happened. What only reads changes nothing either way
                self.is_engine_damaged |= !only_reads;
                Err(error.into())
            }
        }
    }

    /// Sends an edit to the connectome, and gives what it answered
    async fn request_edit(&mut self, edit: ConnectomeEditEnum<FIQ>) -> Result<ConnectomeEditResultantEnum<FIQ>, GenomeConnectomeEditError<FIQ>> {
        match self.send(NeuralProcessingUnitRequest::ConnectomeEdit(SingleEngineIndexing, edit)).await? {
            NeuralProcessingUnitResultant::ConnectomeEdit(_, result) => Ok(result?),
            _ => {
                // The answer of another request, so the channel is out of step
                self.is_engine_damaged = true;
                Err(FeagiRequestResponseError::UnexpectedResponse.into())
            }
        }
    }

    /// Sends `count` edits, up to `EDITS_AT_ONCE` ahead of their answers, and gives the answers of those sent, in order. None are sent after
    /// a failed answer. Only for edits that write values or only read, as those sent behind a failed one still run, also behind one that reports
    /// damage
    async fn request_edits_ahead(
        &mut self,
        count: usize,
        edit_at: impl Fn(usize) -> ConnectomeEditEnum<FIQ>,
    ) -> Vec<Result<ConnectomeEditResultantEnum<FIQ>, GenomeConnectomeEditError<FIQ>>> {
        if count == 0 {
            return Vec::new();
        }
        if self.is_engine_damaged {
            return vec![Err(GenomeConnectomeEditError::EngineDamaged)];
        }
        if (0..count).any(|edit| edit_at(edit).pauses_bursting()) {
            self.state = DesignerGenomeState::Paused;
        }
        let (next, has_failed) = (Cell::new(0), Cell::new(false));
        // As many requesters as the connectome queues. Each sends its next edit as soon as it has its answer, so the queue doesn't run empty
        let mut requesters: [_; EDITS_AT_ONCE] = core::array::from_fn(|_| self.connectome.clone());
        let [a, b, c, d, e, f, g, h] = &mut requesters;
        let lane = |requester| send_edits(requester, count, &next, &has_failed, &edit_at);
        let mut lanes = [pin!(lane(a)), pin!(lane(b)), pin!(lane(c)), pin!(lane(d)), pin!(lane(e)), pin!(lane(f)), pin!(lane(g)), pin!(lane(h))];
        let mut is_open = [true; EDITS_AT_ONCE];
        let mut answers = Vec::with_capacity(count);
        poll_fn(|context| {
            for (lane, is_open) in lanes.iter_mut().zip(&mut is_open) {
                if *is_open {
                    if let Poll::Ready(of_lane) = lane.as_mut().poll(context) {
                        answers.extend(of_lane);
                        *is_open = false;
                    }
                }
            }
            if is_open.contains(&true) { Poll::Pending } else { Poll::Ready(()) }
        })
        .await;
        answers.sort_unstable_by_key(|(edit, _)| *edit);
        answers
            .into_iter()
            .map(|(_, answer)| match answer {
                Ok(NeuralProcessingUnitResultant::ConnectomeEdit(_, result)) => result.map_err(|error| {
                    self.is_engine_damaged |= error.is_connectome_corrupted();
                    error.into()
                }),
                // Without its reply nobody knows if the edit happened
                Err(error) => {
                    self.is_engine_damaged = true;
                    Err(error.into())
                }
                Ok(_) => {
                    self.is_engine_damaged = true;
                    Err(FeagiRequestResponseError::UnexpectedResponse.into())
                }
            })
            .collect()
    }

    /// Has the connectome burst again. Needed after connectome edits that change something, as each of those pauses it
    pub(in crate::feagi_genome) async fn resume_connectome(&mut self) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        match self.send(NeuralProcessingUnitRequest::Resume).await? {
            NeuralProcessingUnitResultant::Resumed => {
                self.state = DesignerGenomeState::Running;
                Ok(())
            }
            _ => {
                self.is_engine_damaged = true;
                Err(FeagiRequestResponseError::UnexpectedResponse.into())
            }
        }
    }

    /// Pauses the bursts until `resume_connectome`. Edits in between leave it paused. Nothing happens if it is paused already
    pub(in crate::feagi_genome) async fn hold_connectome(&mut self) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        if matches!(self.state, DesignerGenomeState::Paused) {
            return Ok(());
        }
        match self.send(NeuralProcessingUnitRequest::Pause).await? {
            NeuralProcessingUnitResultant::Paused => {
                self.state = DesignerGenomeState::Paused;
                Ok(())
            }
            _ => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
        }
    }

    /// Whether an edit that starts now pauses the connectome, so has to resume it when done. One that was paused before stays so
    fn edit_will_pause(&self) -> bool {
        !matches!(self.state, DesignerGenomeState::Paused)
    }

    /// Ends an edit: resumes the connectome if the edit paused it. A damaged connectome stays paused
    async fn resume_after_edit(&mut self, edit_paused: bool) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        if edit_paused && !self.is_engine_damaged {
            return self.resume_connectome().await;
        }
        Ok(())
    }

    /// If the connectome can't be edited any more, as an edit failed in a way that leaves it unknown. Reading still works
    pub fn is_engine_damaged(&self) -> bool {
        self.is_engine_damaged
    }

    /// Another one after areas were added, deleted or resized
    pub(in crate::feagi_genome) fn structure_version(&self) -> VisualizationStructureChangeCounter {
        self.visualization_change_counter
    }

    /// Notes the areas found for the question of this number, for as long as they are used
    pub(in crate::feagi_genome) fn note_areas_used_by_agent(&mut self, question: u32, areas: Vec<CorticalIdentifier>) {
        self.areas_used_by_agents.insert(question, areas);
    }

    /// Drops the areas noted for the question of this number. An unknown number is ignored
    pub(in crate::feagi_genome) fn release_areas_used_by_agent(&mut self, question: u32) {
        self.areas_used_by_agents.remove(&question);
        self.owner_sessions.remove(&question);
    }

    /// Notes whose registration the question of this number is for. A new brain knows none of the old
    pub(in crate::feagi_genome) fn note_owner_session(&mut self, question: u32, owner: AgentUuidBytes) {
        self.owner_sessions.insert(question, owner);
    }

    /// Whether the owner has a registration other than those of these numbers
    pub(in crate::feagi_genome) fn has_session_besides(&self, owner: &AgentUuidBytes, ending: &[u32]) -> bool {
        self.owner_sessions.iter().any(|(question, of)| of == owner && !ending.contains(question))
    }

    /// Whether whoever connects bodies to the brain was given this area
    pub(in crate::feagi_genome) fn is_used_by_agent(&self, area: &CorticalIdentifier) -> bool {
        self.is_used_besides(area, &[])
    }

    /// Whether the area was given for a question other than those of these numbers
    fn is_used_besides(&self, area: &CorticalIdentifier, ending: &[u32]) -> bool {
        self.areas_used_by_agents.iter().any(|(question, areas)| !ending.contains(question) && areas.contains(area))
    }

    /// Creates a new cortical area in the genome and the connectome, then resumes the connectome.
    /// Everything is checked first, so an invalid area changes nothing
    pub(in crate::feagi_genome) async fn create_cortical_area(
        &mut self,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        parent_region: BrainRegionID,
        spawning_request: CorticalTypedSpawningRequest<FIQ>,
        id: Option<CorticalIdentifier>,
    ) -> Result<CorticalIdentifier, CreateCorticalAreaError<FIQ>> {
        let result = self
            .create_cortical_area_edit(metadata, positioning, parent_region, spawning_request, id)
            .await;
        self.refresh_ports();
        result
    }

    async fn create_cortical_area_edit(
        &mut self,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        parent_region: BrainRegionID,
        spawning_request: CorticalTypedSpawningRequest<FIQ>,
        id: Option<CorticalIdentifier>,
    ) -> Result<CorticalIdentifier, CreateCorticalAreaError<FIQ>> {
        if self.is_engine_damaged {
            return Err(GenomeConnectomeEditError::EngineDamaged.into());
        }
        let allowed_regions = spawning_request.get_allowed_regions();
        let is_allowed = match self.is_root_region_id(&parent_region) {
            Some(true) => allowed_regions.is_root_allowed(),
            Some(false) => allowed_regions.is_inner_allowed(),
            None => return Err(CreateCorticalAreaError::RegionNotFound(parent_region)),
        };
        if !is_allowed {
            return Err(CreateCorticalAreaError::RegionNotAllowed(allowed_regions));
        }
        let cortical_id = match id {
            Some(id) => id,
            None => spawning_request.roll_valid_cortical_identifier(&CorticalIDInnerRNGSTD)?,
        };
        if self.contains_cortical_area_id(&cortical_id) {
            return Err(CreateCorticalAreaError::CollidingCorticalID(cortical_id));
        }

        if CSTProcessingModulatorDriver::owns_cortical_identifier(&cortical_id) {
            return Err(CreateCorticalAreaError::DriverWithoutModulator(cortical_id));
        }

        let area = CorticalAreaContainer::new(metadata, positioning, parent_region, spawning_request.export_internal_neurogenesis(), None, Vec::new());
        let edit_paused = self.edit_will_pause();
        // A connectome that may be corrupted stays paused
        let inserted = self.insert_cortical_area(cortical_id, area).await;
        let resumed = self.resume_after_edit(edit_paused).await;
        inserted?;
        resumed?;
        Ok(cortical_id)
    }

    // TODO the connectome reports a layout it refuses as corruption, so it is checked here first
    /// Adds a cortical area to the connectome, then to the genome along with the index the connectome
    /// gave it. The connectome gets the neurogenesis as is (so including any stored neuron data),
    /// while the genome only keeps it as a generator
    ///
    /// This pauses the connectome, so call `resume_connectome` once done with all edits. What can be refused without the connectome
    /// is refused before it is asked
    pub(in crate::feagi_genome) async fn insert_cortical_area<NeurogenesisTag: NMNeurogenesisTagType<FIQ>>(
        &mut self,
        this_id: CorticalIdentifier,
        new_area: CorticalAreaContainer<FIQ, NeurogenesisTag>,
    ) -> Result<(), GenomeConnectomeEditError<FIQ>> {

        if self.contains_cortical_area_id(&this_id) {
            return Err(GenomeConnectomeEditError::AreaExists(this_id));
        }
        if self.is_root_region_id(&new_area.parent_region).is_none() {
            return Err(GenomeConnectomeEditError::AreaRegionMissing(new_area.parent_region));
        }
        let generator = new_area.neurogenesis.copy_neurogenesis_as_generator();
        if !engine_can_run(&generator.copy_editable_cortical_properties()) {
            return Err(GenomeConnectomeEditError::AreaNotRunnable(this_id));
        }
        let neurogenesis = new_area.neurogenesis.into_storage_or_generator();
        if !neurogenesis.stored_neurons_match_layout() {
            return Err(GenomeConnectomeEditError::AreaLayoutMismatch(this_id));
        }
        let added = self.add_cortical_area_to_connectome(neurogenesis).await?;
        self.visualization_change_counter = added.visualization_change_counter;

        let parent_region_id = new_area.parent_region.clone();
        let context = CorticalAreaDesignerContext {
            incoming_mappings: Default::default(),
            outgoing_mappings: Default::default(),
            cortical_area_index: added.new_cortical_index,
            visualization_array_read_start_index: CorticalAreaVisualizationContext::DimensionalVoxelIndex(added.visualization_start_index),
            engine_index: BurstEngineIndex(0),
        };
        self.cortical_areas.insert(
            this_id.clone(),
            {
                let mut area = CorticalAreaContainer::new(new_area.metadata, new_area.positioning, new_area.parent_region, generator, new_area.unit_area, new_area.modulators);
                area.visible = new_area.visible;
                area.sub_group = new_area.sub_group;
                (area, context)
            },
        );

        if &parent_region_id == &self.root_brain_region.0.hierarchy.root_id {
            // TODO validity space check
            self.root_brain_region.1.contained_cortical_areas.insert(this_id);
            return Ok(())
        }
        if let Some(parent_region) = self.inner_brain_regions.get_mut(&parent_region_id) {
            // TODO validity space check
            parent_region.1.contained_cortical_areas.insert(this_id.clone());
            return Ok(())
        }
        panic!("Tried to insert area with invalid parent")

    }

    /// Adds a cortical area to only the connectome, giving where it is stored there
    async fn add_cortical_area_to_connectome(
        &mut self,
        neurogenesis: CorticalTypedStorageOrGenerator<FIQ>,
    ) -> Result<ConnectomeReshapeResultantCorticalAreaAdd<FIQ>, GenomeConnectomeEditError<FIQ>> {
        let add = ConnectomeReshapeStepCorticalAreaAdd { cortical_area_neurogenesis: neurogenesis.into() };
        match self.request_edit(add.into()).await? {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaAdd(added)) => Ok(added),
            _ => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
        }
    }

    /// Copies everything that can be edited at the cortical level of a cortical area
    pub fn get_editable_cortical_properties(&self, cortical_id: &CorticalIdentifier) -> Option<NMEnum<NMCorticalPropertiesTag>> {
        Some(self.cortical_areas.get(cortical_id)?.0.neurogenesis.copy_editable_cortical_properties())
    }

    /// Replaces everything that can be edited at the cortical level of a cortical area, in the
    /// connectome then the genome, then resumes the connectome. The genome is unchanged on an error.
    ///
    /// `memories` says whether memories may be forgotten for another temporal depth. Gives the memory areas that forgot, and how many
    /// memories each held
    pub(in crate::feagi_genome) async fn set_editable_cortical_properties(
        &mut self,
        cortical_id: &CorticalIdentifier,
        properties: NMEnum<NMCorticalPropertiesTag>,
        memories: ResizeMemories,
    ) -> Result<Vec<(CorticalIdentifier, u32)>, SetCorticalPropertiesError<FIQ>> {
        if self.is_engine_damaged {
            return Err(GenomeConnectomeEditError::EngineDamaged.into());
        }
        let Some((area, context)) = self.cortical_areas.get(cortical_id) else {
            return Err(SetCorticalPropertiesError::CorticalAreaNotFound(*cortical_id));
        };
        let Some(edited_generator) = area.neurogenesis.with_editable_cortical_properties(properties.clone()) else {
            return Err(SetCorticalPropertiesError::MismatchedNeuronModel(*cortical_id));
        };
        if CSTProcessingModulatorDriver::owns_cortical_identifier(cortical_id) && !has_no_timing_of_its_own(&properties) {
            return Err(SetCorticalPropertiesError::TimingBelongsToModulator(*cortical_id));
        }

        let cortical_area_index = context.cortical_area_index;
        let now = temporal_depth(&area.neurogenesis.copy_editable_cortical_properties());
        let edit: ConnectomeEditEnum<FIQ> = if temporal_depth(&properties) != now {
            ConnectomeReshapeStepMemoryTemporalDepthSet { memory_area: cortical_area_index, new_properties: properties, may_forget: memories == ResizeMemories::Forget }.into()
        } else {
            ConnectomeEditCorticalAreaProperties { engine_cortical_index: cortical_area_index, new_properties: properties }.into()
        };
        let edit_paused = self.edit_will_pause();
        // How many memories the area itself held, which the memory areas behind it are told to forget after it
        let result = match self.request_edit(edit).await {
            Ok(ConnectomeEditResultantEnum::CorticalAreaProperties(_)) => Ok(0),
            Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::MemoryTemporalDepthSet(set))) => Ok(set.memories),
            Ok(_) => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
            Err(error) => Err(error),
        };
        if result.is_ok() {
            if let Some((area, _)) = self.cortical_areas.get_mut(cortical_id) {
                area.neurogenesis = edited_generator;
            }
        }
        let forgotten = match result {
            Ok(0) => Ok(Vec::new()),
            Ok(memories) => match self.forget_memories_behind(cortical_id).await {
                Ok(mut behind) => {
                    behind.insert(0, (*cortical_id, memories));
                    Ok(behind)
                }
                Err(error) => {
                    // The area has its new depth, and those behind it name memories that are gone
                    self.is_engine_damaged = true;
                    Err(error)
                }
            },
            Err(error) => Err(error),
        };

        // Unlike when adding areas, a failure says if the connectome is still usable. A damaged one stays paused
        let resumed = self.resume_after_edit(edit_paused).await;
        let forgotten = forgotten?;
        resumed?;
        Ok(forgotten)
    }

    // TODO add checks
    /// Adds every entry of a mapping to the connectome, then the mapping to the genome, updating the
    /// contexts of the cortical areas and connectivity rules it uses. The connectome gets the
    /// synaptogenesis as is (so including any stored synapse data), while the genome only keeps it as a
    /// generator. A refused entry takes the bundles added before it away again
    ///
    /// This pauses the connectome, so call `resume_connectome` once done with all edits
    pub(in crate::feagi_genome) async fn insert_mapping_voxel_to_voxel(
        &mut self,
        this_id: CorticalMappingVoxelToVoxelIdentifier,
        new_mapping: CorticalMappingVoxelToVoxelContainer<FIQ, SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>,
    ) -> Result<(), GenomeConnectomeEditError<FIQ>> {

        // TODO confirm no collisions

        let index_of = |id, error| self.cortical_areas.get(id).expect(error).1.cortical_area_index;
        let source_index = index_of(&this_id.source, "Tried to insert mapping with invalid source area");
        let destination_index = index_of(&this_id.destination, "Tried to insert mapping with invalid destination area");
        for entry in new_mapping.get_mappings().values() {
            assert!(self.connectivity_rules.contains_key(&entry.connectivity_rule_id()), "Tried to insert mapping with invalid connectivity rule");
        }

        let mut genome_entries = HashMap::new();
        let mut context = CorticalMappingDesignerContext { axon_bundle_indexes: HashMap::new() };
        // In the order of their IDs, for the same reason as the mappings of a genome that is loaded
        let mut new_entries: Vec<(MappingEntryID, _)> = new_mapping.into_mappings().into_iter().collect();
        new_entries.sort_by_key(|(entry_id, _)| entry_id.into_id_bytes());
        for (entry_id, entry) in new_entries {
            let connectivity_rule_id = entry.connectivity_rule_id();
            let delay = entry.delay();
            let modulators = entry.modulators().to_vec();
            let synaptogenesis = entry.into_synapse_model_parameters();
            let generator = synaptogenesis.copy_as_generator();
            let axon_bundle_index = match self.add_mapping_entry_to_connectome(source_index, destination_index, synaptogenesis, delay).await {
                Ok(index) => index,
                Err(error) => {
                    if self.remove_axon_bundles(context.axon_bundle_indexes.values().copied().collect()).await.is_err() {
                        self.is_engine_damaged = true;
                    }
                    return Err(error);
                }
            };
            context.axon_bundle_indexes.insert(entry_id.clone(), axon_bundle_index);
            genome_entries.insert(entry_id, CorticalMappingEntryContainer::new(connectivity_rule_id, generator, delay, modulators));
        }
        let new_mapping = CorticalMappingVoxelToVoxelContainer::new(genome_entries);

        for entry in new_mapping.get_mappings().values() {
            self.connectivity_rules
                .get_mut(&entry.connectivity_rule_id())
                .expect("Tried to insert mapping with invalid connectivity rule")
                .1
                .number_uses += 1;
        }

        self.cortical_areas
            .get_mut(&this_id.source)
            .expect("Tried to insert mapping with invalid source area")
            .1
            .outgoing_mappings
            .insert(this_id.destination);
        self.cortical_areas
            .get_mut(&this_id.destination)
            .expect("Tried to insert mapping with invalid destination area")
            .1
            .incoming_mappings
            .insert(this_id.source);

        self.mappings_voxel_to_voxel.insert(this_id, (new_mapping, context));
        Ok(())
    }

    /// Adds a memory input and its twin to connectome and genome; if the connectome refuses the twin, the input goes again.
    /// Pauses the connectome: call `resume_connectome` after all edits.
    pub(in crate::feagi_genome) async fn insert_memory_input(
        &mut self,
        this_id: CorticalMappingMemoryInputIdentifier,
        input: CorticalMappingMemoryInput,
    ) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        let index_of = |id: &CorticalIdentifier, error| self.cortical_areas.get(id).expect(error).1.cortical_area_index;
        let source_index = index_of(&this_id.source, "Tried to insert a memory input with an invalid source area");
        let memory_index = index_of(&this_id.memory, "Tried to insert a memory input with an invalid memory area");
        let twin_index = input.twin.map(|twin| index_of(&twin, "Tried to insert a memory input with an invalid twin area"));

        self.add_memory_input_to_connectome(this_id.source, source_index, memory_index, twin_index).await?;

        // Everything that walks connections sees the source feeding the memory area, and the memory area feeding its twin
        let mut connect = |from: &CorticalIdentifier, to: &CorticalIdentifier| {
            self.cortical_areas.get_mut(from).expect("Tried to connect an invalid area").1.outgoing_mappings.insert(*to);
            self.cortical_areas.get_mut(to).expect("Tried to connect an invalid area").1.incoming_mappings.insert(*from);
        };
        connect(&this_id.source, &this_id.memory);
        if let Some(twin) = &input.twin {
            connect(&this_id.memory, twin);
        }
        self.memory_inputs.insert(this_id, input);
        Ok(())
    }

    /// Adds a learned mapping to connectome and genome; both areas must be in the genome.
    /// Pauses the connectome: call `resume_connectome` after all edits.
    pub(in crate::feagi_genome) async fn insert_learned_mapping(
        &mut self,
        this_id: CorticalMappingLearnedMappingIdentifier,
        learned: CorticalMappingLearnedMapping,
    ) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        let index_of = |id: &CorticalIdentifier, error| self.cortical_areas.get(id).expect(error).1.cortical_area_index;
        let source_index = index_of(&this_id.source, "Tried to insert a learned mapping with an invalid source area");
        let destination_index = index_of(&this_id.destination, "Tried to insert a learned mapping with an invalid destination area");

        self.add_learned_mapping_to_connectome(source_index, destination_index, &learned, 0, false).await?;

        // Everything that walks connections sees the memory area feeding the destination
        self.cortical_areas.get_mut(&this_id.source).expect("Tried to connect an invalid area").1.outgoing_mappings.insert(this_id.destination);
        self.cortical_areas.get_mut(&this_id.destination).expect("Tried to connect an invalid area").1.incoming_mappings.insert(this_id.source);
        self.learned_mappings.insert(this_id, learned);
        Ok(())
    }

    /// Puts saved links into a learned mapping of the genome, which is in the connectome. Links of a memory that isn't there are
    /// left out. Pauses the connectome
    async fn insert_learned_links(
        &mut self,
        this_id: CorticalMappingLearnedMappingIdentifier,
        sources: StoredLearnedSources<FIQ::NeuronIndexCountQuant>,
    ) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        let index_of = |id: &CorticalIdentifier, error| self.cortical_areas.get(id).expect(error).1.cortical_area_index;
        let source_index = index_of(&this_id.source, "Tried to insert learned links with an invalid source area");
        let destination_index = index_of(&this_id.destination, "Tried to insert learned links with an invalid destination area");
        let add = ConnectomeReshapeStepLearnedLinksAdd { source_index, destination_index, sources };
        match self.request_edit(add.into()).await? {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::LearnedLinksAdd(_)) => Ok(()),
            _ => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
        }
    }

    /// Asks the connectome, without pausing it, about the learned mapping from one area to another: how many links it holds, its limit,
    /// how many it refused, and if it was ever full. `None` if the connectome has no such mapping
    pub(in crate::feagi_genome) async fn query_learned_mapping(
        &mut self,
        source: CorticalIdentifier,
        destination: CorticalIdentifier,
    ) -> Result<Option<LearnedMappingReport>, GenomeConnectomeEditError<FIQ>> {
        let (Some((_, source_context)), Some((_, destination_context))) = (self.cortical_areas.get(&source), self.cortical_areas.get(&destination)) else {
            return Ok(None);
        };
        let query = ConnectomeEditQueryLearnedMapping { source: source_context.cortical_area_index, destination: destination_context.cortical_area_index };
        let ConnectomeEditResultantEnum::QueryLearnedMapping(answer) = self.request_edit(query.into()).await? else {
            return Err(FeagiRequestResponseError::UnexpectedResponse.into());
        };
        Ok(answer.0)
    }

    /// Asks the engine how many synapses the learned mappings have, a range of them at a time. On an error the last counts stay,
    /// and the log says so once
    pub(in crate::feagi_genome) async fn refresh_learned_synapse_counts(&mut self) {
        if self.learned_mappings.is_empty() {
            self.learned_counts.clear();
            return;
        }
        let mut walk = LearnedSynapseCountsWalk::default();
        loop {
            let Ok(ConnectomeEditResultantEnum::QueryLearnedSynapseCounts(reply)) = self.request_edit(walk.query().into()).await else {
                return self.learned_synapse_counts_not_read();
            };
            if !walk.take(&reply.0) {
                break;
            }
        }
        self.keep_learned_synapse_counts(walk);
    }

    /// Takes what a walk over all ranges read as the counts from now on
    pub(in crate::feagi_genome) fn keep_learned_synapse_counts(&mut self, walk: LearnedSynapseCountsWalk<FIQ>) {
        self.learned_counts_failed = false;
        self.learned_counts_read = true;
        let index_of = |id: &CorticalIdentifier| self.cortical_areas.get(id).map(|(_, context)| context.cortical_area_index);
        self.learned_counts = self
            .learned_mappings
            .keys()
            .filter_map(|pair| Some((*pair, *walk.counts.get(&(index_of(&pair.source)?, index_of(&pair.destination)?))?)))
            .collect();
    }

    pub(in crate::feagi_genome) fn learned_synapse_counts_not_read(&mut self) {
        if !self.learned_counts_failed {
            self.learned_counts_failed = true;
            feagi_warn!(component::GENOME, "The engine did not give the learned synapse counts, so the last ones are shown");
        }
    }

    /// Whether the learned synapse counts are known: there is no learned mapping, or the engine has answered once
    pub(in crate::feagi_genome) fn knows_learned_synapse_counts(&self) -> bool {
        self.learned_mappings.is_empty() || self.learned_counts_read
    }

    /// Adds a memory input, and its twin, to only the connectome. If the connectome refuses the twin, the input goes again
    async fn add_memory_input_to_connectome(
        &mut self,
        source: CorticalIdentifier,
        source_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        memory_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        twin_index: Option<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>>,
    ) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        let source_key = u64::from_le_bytes(source.to_bytes());
        let add = ConnectomeReshapeStepMemoryInputAdd { source_index, memory_index, source_key };
        match self.request_edit(add.into()).await? {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::MemoryInputAdd(_)) => {}
            _ => return Err(FeagiRequestResponseError::UnexpectedResponse.into()),
        }
        let Some(twin_index) = twin_index else { return Ok(()) };
        let add = ConnectomeReshapeStepMemoryReplayAdd { source_index, memory_index, twin_index };
        let error = match self.request_edit(add.into()).await {
            Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::MemoryReplayAdd(_))) => return Ok(()),
            Ok(_) => FeagiRequestResponseError::UnexpectedResponse.into(),
            Err(error) => error,
        };
        // The input goes again, as nothing of the genome names it
        if !self.is_engine_damaged && self.remove_memory_input_from_connectome(source_index, memory_index).await.is_err() {
            self.is_engine_damaged = true;
        }
        Err(error)
    }

    /// Adds a learned mapping to only the connectome. `links_refused` and `was_ever_full` are what one that is added again had counted
    async fn add_learned_mapping_to_connectome(
        &mut self,
        source_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        destination_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        learned: &CorticalMappingLearnedMapping,
        links_refused: u32,
        was_ever_full: bool,
    ) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        let add = ConnectomeReshapeStepLearnedMappingAdd {
            source_index,
            destination_index,
            properties: SMV2VPlasticQuantEnum::Float32(learned.properties.clone()),
            delay: learned.delay,
            most_links: Some(learned.most_links.unwrap_or(DEFAULT_MOST_LEARNED_LINKS)),
            links_refused,
            was_ever_full,
        };
        match self.request_edit(add.into()).await? {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::LearnedMappingAdd(_)) => Ok(()),
            _ => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
        }
    }

    /// Adds a mapping entry to only the connectome, giving the axon bundle index it is stored under there
    async fn add_mapping_entry_to_connectome(
        &mut self,
        source_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        destination_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        synaptogenesis: SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>,
        delay: SynapticDelay,
    ) -> Result<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>, GenomeConnectomeEditError<FIQ>> {
        let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd { source_index, destination_index, synaptogenesis, delay };
        match self.request_edit(add.into()).await? {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::VoxelToVoxelMappingEntryAdd(added)) => Ok(added.mapping_axon_index),
            _ => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
        }
    }

    /// Adds mapping entries to only the connectome in one step, which refuses them all or none. Gives their axon bundle indexes in order
    async fn add_mapping_entries_to_connectome(
        &mut self,
        mappings: Vec<ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd<FIQ>>,
    ) -> Result<Vec<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>>, GenomeConnectomeEditError<FIQ>> {
        let number = mappings.len();
        if number == 0 {
            return Ok(Vec::new());
        }
        match self.request_edit(ConnectomeReshapeStepVoxelToVoxelMappingEntriesAdd { mappings }.into()).await? {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::VoxelToVoxelMappingEntriesAdd(added)) if added.mapping_axon_indexes.len() == number => {
                Ok(added.mapping_axon_indexes)
            }
            _ => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
        }
    }

    //endregion
}


impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// The burst rate, as last set. Doesn't ask the connectome
    pub fn get_target_frequency(&self) -> TargetFrequency {
        self.target_frequency
    }

    /// Which structure of the visualization feed the read start indexes of the cortical areas are for
    pub fn get_visualization_change_counter(&self) -> VisualizationStructureChangeCounter {
        self.visualization_change_counter
    }

    pub fn get_root_brain_region(&self) -> &(BrainRegionContainer<BrainRegionHierarchyContextRoot>, BrainRegionDesignerContext) {
        &self.root_brain_region
    }

    pub fn get_inner_brain_regions(&self) -> &HashMap<BrainRegionID, (BrainRegionContainer<BrainRegionHierarchyContextInner>, BrainRegionDesignerContext)> {
        &self.inner_brain_regions
    }

    pub fn get_cortical_areas(&self) -> &HashMap<CorticalIdentifier, (CorticalAreaContainer<FIQ, NMNeurogenesisGeneratorTag<FIQ>>, CorticalAreaDesignerContext<FIQ>)> {
        &self.cortical_areas
    }

    pub fn get_connectivity_rules(&self) -> &HashMap<ConnectivityRuleIdentifier, (ConnectivityRuleMappingContainerEnum<FIQ>, ConnectivityRulesDesignerContext)> {
        &self.connectivity_rules
    }

    pub fn get_mappings_voxel_to_voxel(&self) -> &HashMap<CorticalMappingVoxelToVoxelIdentifier, (CorticalMappingVoxelToVoxelContainer<FIQ, SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>, CorticalMappingDesignerContext<FIQ>)> {
        &self.mappings_voxel_to_voxel
    }

    pub fn get_memory_inputs(&self) -> &HashMap<CorticalMappingMemoryInputIdentifier, CorticalMappingMemoryInput> {
        &self.memory_inputs
    }

    pub fn get_learned_mappings(&self) -> &HashMap<CorticalMappingLearnedMappingIdentifier, CorticalMappingLearnedMapping> {
        &self.learned_mappings
    }

    pub fn get_modulators(&self) -> &HashMap<ModulatorID, ModulatorContainer> {
        &self.modulators
    }

    //region Defined

    /// Returns the ID of the root brain region
    pub fn get_root_brain_region_id(&self) -> &BrainRegionID {
        &self.root_brain_region.0.hierarchy.root_id
    }

    /// Returns None if the brain region is not found at all. Returns true if the id is of the
    /// root, otherwise returns false
    pub fn is_root_region_id(&self, region_id: &BrainRegionID) -> Option<bool> {
        if self.root_brain_region.0.get_root_id() == region_id {
            Some(true)
        } else if self.inner_brain_regions.contains_key(region_id) {
            Some(false)
        } else {
            None
        }
    }

    /// Returns the brain region ref for an inner region by id
    pub fn get_inner_brain_region(
        &self,
        region_id: &BrainRegionID,
    ) -> Option<&(BrainRegionContainer<BrainRegionHierarchyContextInner>, BrainRegionDesignerContext)> {
        self.inner_brain_regions.get(region_id)
    }

    // TODO redudant by is_root_region_id
    /// Returns true if the given brain region ID is contained by the genome (root or inner)
    pub fn contains_brain_region_id(&self, region_id: &BrainRegionID) -> bool {
        if self.root_brain_region.0.get_root_id() == region_id {
            true
        } else {
            self.inner_brain_regions.contains_key(region_id)
        }
    }

    /// Returns the number of brain regions, which is the number of inner regions plus the 1 root region
    pub fn total_brain_region_count(&self) -> usize { // Not quantized
        1 + self.inner_brain_regions.len()
    }

    /// Gets the cortical area by identifier if it exists
    pub fn get_cortical_area(
        &self,
        cortical_identifier: &CorticalIdentifier,
    ) -> Option<&(CorticalAreaContainer<FIQ, NMNeurogenesisGeneratorTag<FIQ>>, CorticalAreaDesignerContext<FIQ>)> {
        self.cortical_areas.get(cortical_identifier)
    }

    /// Returns true if the given cortical identifier has a cortical area
    pub fn contains_cortical_area_id(&self, cortical_identifier: &CorticalIdentifier) -> bool {
        self.cortical_areas.contains_key(cortical_identifier)
    }

    //endregion
}


/// Why a genome could not be loaded
#[derive(Debug, thiserror::Error)]
pub(in crate::feagi_genome) enum LoadGenomeError<FIQ: FeagiIndexQuantization> {
    #[error("Brain region {0} can't be reached from the root region")]
    UnreachableRegion(BrainRegionID),
    #[error("Cortical area {name} can't be added: {}", edit_error_reason(.error))]
    CorticalArea { name: String, error: GenomeConnectomeEditError<FIQ> },
    #[error("The mapping from {source_name} to {destination_name} can't be added: {}", edit_error_reason(.error))]
    Mapping { source_name: String, destination_name: String, error: GenomeConnectomeEditError<FIQ> },
    #[error("A memory input can't be added: {}", edit_error_reason(.0))]
    MemoryInput(GenomeConnectomeEditError<FIQ>),
    #[error("A learned mapping can't be added: {}", edit_error_reason(.0))]
    LearnedMapping(GenomeConnectomeEditError<FIQ>),
    #[error("The modulators can't be added: {}", edit_error_reason(.0))]
    Modulators(GenomeConnectomeEditError<FIQ>),
}

/// If the request is one a copy of the brain is read with
fn only_reads<FIQ: FeagiIndexQuantization>(request: &NeuralProcessingUnitRequest<FIQ, SingleEngineIndexing>) -> bool {
    let NeuralProcessingUnitRequest::ConnectomeEdit(_, edit) = request else { return false };
    matches!(
        edit,
        ConnectomeEditEnum::QueryLearnedMapping(_)
            | ConnectomeEditEnum::QueryMemoryArea(_)
            | ConnectomeEditEnum::EditConnectomeStep(ConnectomeReshapeStepEnum::CorticalAreaReadOut(_)
                | ConnectomeReshapeStepEnum::AxonBundleReadOut(_)
                | ConnectomeReshapeStepEnum::LearnedLinksReadOut(_))
    )
}

/// Why an edit failed, as text. The connectome's own error for a refused reshape only says that it was a reshape
fn edit_error_reason<FIQ: FeagiIndexQuantization>(error: &GenomeConnectomeEditError<FIQ>) -> String {
    match error {
        GenomeConnectomeEditError::Edit(ConnectomeEditError::ConnectomeReshapingError(refusal)) => refusal.to_string(),
        _ => error.to_string(),
    }
}

/// Why an edit did not go through to the connectome
#[derive(Debug, thiserror::Error)]
pub(in crate::feagi_genome) enum GenomeConnectomeEditError<FIQ: FeagiIndexQuantization> {
    #[error("The connectome could not be reached: {0}")]
    Request(#[from] FeagiRequestResponseError),
    #[error("The connectome failed the edit: {0}")]
    Edit(#[from] ConnectomeEditError<FIQ>),
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    #[error("The genome has more modulators, or more different lists of them, than the connectome can number")]
    TooManyModulators,
    #[error("Cortical area of ID {0} already exists")]
    AreaExists(CorticalIdentifier),
    #[error("Brain Region ID {0} is not in this genome")]
    AreaRegionMissing(BrainRegionID),
    #[error("The neural engine can't run cortical area {0}")]
    AreaNotRunnable(CorticalIdentifier),
    #[error("The neurogenesis of area {0} does not match its layout. Nothing was changed")]
    AreaLayoutMismatch(CorticalIdentifier),
}

/// How many bursts a pattern of a memory area spans. None for other areas
fn temporal_depth(properties: &NMEnum<NMCorticalPropertiesTag>) -> Option<NonZeroU16> {
    match properties {
        NMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(properties)) => Some(properties.cortical_properties.temporal_depth),
        _ => None,
    }
}

/// Why the cortical level properties of a cortical area could not be set
#[derive(Debug, thiserror::Error)]
pub(in crate::feagi_genome) enum SetCorticalPropertiesError<FIQ: FeagiIndexQuantization> {
    #[error("Cortical area of ID {0} does not exist")]
    CorticalAreaNotFound(CorticalIdentifier),
    #[error("The properties are not of the neuron model and quantization of cortical area {0}")]
    MismatchedNeuronModel(CorticalIdentifier),
    #[error("Cortical area {0} was made by a modulator to be its driver, which has no limit, pause or rest of its own: those are set on the modulator")]
    TimingBelongsToModulator(CorticalIdentifier),
    #[error(transparent)]
    Connectome(#[from] GenomeConnectomeEditError<FIQ>),
}

/// Why a new cortical area could not be created
#[derive(Debug, thiserror::Error)]
pub(in crate::feagi_genome) enum CreateCorticalAreaError<FIQ: FeagiIndexQuantization> {
    #[error("Brain Region ID {0} is not in this genome")]
    RegionNotFound(BrainRegionID),
    #[error("The cortical area can't be placed in this brain region, as its type is restricted to {0:?}")]
    RegionNotAllowed(CorticalAllowedRegions),
    #[error("Failed to create a cortical ID: {0}")]
    InvalidCorticalID(#[from] CorticalIdentifierParseError),
    #[error("Cortical area of ID {0} already exists")]
    CollidingCorticalID(CorticalIdentifier),
    #[error("Cortical area {0} would be the driver a modulator makes for itself, so it can only be made with its modulator")]
    DriverWithoutModulator(CorticalIdentifier),
    #[error(transparent)]
    Connectome(#[from] GenomeConnectomeEditError<FIQ>),
}

#[derive(Default)]
pub struct BrainRegionDesignerContext {
    pub contained_brain_regions: HashSet<BrainRegionID>,
    pub contained_cortical_areas: HashSet<CorticalIdentifier>,
}

impl BrainRegionDesignerContext {
    pub fn from_no_context(
        no_context: BrainRegionContainer<BrainRegionHierarchyContextInner>
    ) -> (BrainRegionContainer<BrainRegionHierarchyContextInner>, BrainRegionDesignerContext) {
        (no_context, BrainRegionDesignerContext::default())
    }
}

#[derive(Default)]
pub struct ConnectivityRulesDesignerContext {
    /// How many times a connectivity rule is used in the genome for a mapping entry
    pub number_uses: usize
}

pub struct CorticalMappingDesignerContext<FIQ: FeagiIndexQuantization> {
    /// What index is each mapping entry saved under within the engine
    pub axon_bundle_indexes: HashMap<MappingEntryID, EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>>,
}

pub struct CorticalAreaDesignerContext<FIQ: FeagiIndexQuantization> {
    pub incoming_mappings: HashSet<CorticalIdentifier>,
    pub outgoing_mappings: HashSet<CorticalIdentifier>,
    /// What index is the cortical area saved under within the engine
    pub cortical_area_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// Where to start reading the information in the visualization feed
    pub visualization_array_read_start_index: CorticalAreaVisualizationContext<FIQ>,
    /// What engine is the cortical area under
    pub engine_index: BurstEngineIndex,
}



/// Akin to NPU state, but we keep this local for rapid lookups and responses
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum DesignerGenomeState {
    Paused,
    WaitingOnNPU,
    Running
}
