use crate::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNGSTD;
use crate::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierParseError};
use crate::basis::cortical_area::{CorticalAllowedRegions, CorticalTypedSpawningRequest, CorticalTypedStorageOrGenerator};
use crate::data::containers::{GenomeObjectMetadata, GenomeObjectPositioning};
use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::{NMCorticalPropertiesTag, NMNeurogenesisGeneratorTag};
use crate::data::containers::brain_region::{BrainRegionContainer, BrainRegionHierarchyContextInner, BrainRegionHierarchyContextRoot};
use crate::data::containers::cortical_area::{CorticalAreaContainer};
use feagi_basis::parallelism::feagi_channel::request_response_channel::feagi_request_response_error::FeagiRequestResponseError;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantEnum;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::{NMEnum, NMNeurogenesisTagType};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use core::num::NonZeroU16;
use std::collections::{HashMap, HashSet};
use feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use feagi_connectome::connectome_basis::visualization::{CorticalAreaVisualizationContext, VisualizationStructureChangeCounter};
use feagi_connectome::connectome_burst::burst_basis::connectome_editing::{
    ConnectomeEditQueryLearnedSynapseCounts,
    ConnectomeEditEnum, ConnectomeEditCorticalAreaProperties, ConnectomeEditError, ConnectomeEditQueryLearnedMapping, ConnectomeEditResultantEnum, LearnedMappingReport, LearnedSynapseCounts,
    LEARNED_SYNAPSES_REPLY_CAPACITY,
};
use feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{
    ConnectomeReshapeResultantCorticalAreaAdd, ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepLeakRegulationSet, ConnectomeReshapeStepLearnedMappingAdd, ConnectomeReshapeStepMemoryInputAdd, ConnectomeReshapeStepMemoryReplayAdd,
    ConnectomeReshapeStepMemoryTemporalDepthSet, ConnectomeReshapeStepResultantEnum, ConnectomeReshapeStepVoxelToVoxelMappingEntriesAdd,
    ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use crate::basis::cortical_mapping::learned_mapping::{CorticalMappingLearnedMapping, CorticalMappingLearnedMappingIdentifier};
use feagi_basis::feagi_id::feagi_id::FeagiID;
use feagi_basis::feagi_warn;
use feagi_basis::observability::component;
use crate::basis::cortical_mapping::memory_input::{CorticalMappingMemoryInput, CorticalMappingMemoryInputIdentifier};
use crate::basis::modulator::ModulatorID;
use crate::data::containers::modulator::ModulatorContainer;
use crate::basis::cortical_area::processing::modulator_driver::CSTProcessingModulatorDriver;
use crate::basis::cortical_area::CorticalSubType;
use crate::data::genomes::genome_builder::has_no_timing_of_its_own;
use feagi_connectome::connectome_burst::burst_basis::multi_engine::{BurstEngineIndex, SingleEngineIndexing};
use feagi_connectome::connectome_burst::worker_commands::{ConnectomeRequester, NeuralProcessingUnitRequest, NeuralProcessingUnitResultant};
use crate::basis::brain_region::BrainRegionID;
use crate::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{ConnectivityRuleMappingContainerEnum, ConnectivityRuleIdentifier};
use crate::basis::cortical_mapping::voxel_to_voxel::container::{CorticalMappingEntryContainer, CorticalMappingVoxelToVoxelContainer};
use crate::basis::cortical_mapping::voxel_to_voxel::{CorticalMappingVoxelToVoxelIdentifier, MappingEntryID};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use feagi_connectome::connectome_basis::leak_regulation::LeakRegulationSettings;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::{SMVoxelToVoxelSynaptogenesisGeneratorTag, SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::EngineAxonBundleIndex;
use crate::data::genomes::storage::{GenomeStorage, GenomeStorageLiteOrFull};
use crate::data::genomes::storage::sealed::GenesisDensity;

mod board;
mod clone;
mod delete;
mod learned_mapping_edit;
mod learning_edit;
mod mapping_edit;
mod memory_edit;
mod modulators;
mod memory_inspection;
mod move_groups;
mod placement;
mod ports;
mod regions;
mod resize;
#[cfg(all(test, feature = "std"))]
mod tests;
mod units;

pub(crate) use board::{BoardRuleError, NamedViolation};
pub(crate) use clone::CloneCorticalAreaError;
pub(crate) use delete::DeleteCorticalAreasError;
pub(crate) use learned_mapping_edit::SetLearnedMappingError;
pub(crate) use learning_edit::LearningEditError;
pub(crate) use memory_edit::CreateMemoryInputError;
pub(crate) use modulators::{EditModulatorError, ModulatorUser};
pub(crate) use memory_inspection::{InspectMemoryError, LinkedTo, MemoryLinksWith, MemorySourceSeen};
pub(crate) use mapping_edit::{DeleteMappingError, MappingApplied, NewMappingKind, NewMappingRule, ReplaceMappingError};
pub(crate) use move_groups::MoveGroupsError;
pub(crate) use placement::free_position;
pub(crate) use ports::{EditRegionPortsError, RegionPortView, RegionPortsEdit};
pub(crate) use regions::{DeleteBrainRegionAndMembersError, EditBrainRegionError, MemberRelocation, RegionMember};
pub(crate) use regions::MoveReport;
pub(crate) use resize::{voxel_dimensions, ForgettingMemoryArea, ResizeCorticalAreaError, ResizeMemories, ResizeNeeded, ResizedForMemories, MOST_AREAS_PER_RESIZE};
pub(crate) use units::{CreateCorticalUnitError, NewUnitPlace, UnitAreasMade};

pub(crate) struct GenomeDesigner<FIQ: FeagiIndexQuantization> {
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
    /// Set once an engine edit fails with a corrupted connectome, or its reply is lost, as nobody knows what the engine holds
    /// then. Every edit and resume is refused from then on. Private, so only the one function that sends to the engine sets it
    is_engine_damaged: bool,
    /// The areas of the sensor and motor units that were found for whoever connects bodies to the brain, by the number of
    /// the question. Such an area can't be deleted or resized, as what connects the body holds its place in the engine
    areas_used_by_agents: HashMap<u32, Vec<CorticalIdentifier>>,
}


/// A walk over the engine's learned mappings, a range at a time, keeping the counts of each by the engine indexes of its areas
pub(crate) struct LearnedSynapseCountsWalk<FIQ: FeagiIndexQuantization> {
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
    pub(crate) fn query(&self) -> ConnectomeEditQueryLearnedSynapseCounts {
        ConnectomeEditQueryLearnedSynapseCounts { mappings: self.next..self.next + LEARNED_SYNAPSES_REPLY_CAPACITY as u32 }
    }

    /// Takes the reply to [`Self::query`]. False once the list has ended, as the range was not full
    pub(crate) fn take(&mut self, reply: &[LearnedSynapseCounts<FIQ>]) -> bool {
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
            modulators,
            modulator_places: HashMap::new(),
            is_engine_damaged: false,
            areas_used_by_agents: HashMap::new(),
        };

        // The connectome starts at a rate of its own, so set the genome's. If the connectome is gone
        // the genome still loads, and later requests that need the connectome report it
        let _ = designer.set_target_frequency(designer.target_frequency).await;

        //TODO for connectivity_rule in storage.

        // Parents first, as a region can only be added below a region that is already there
        let root_id = &designer.root_brain_region.0.hierarchy.root_id;
        let listed = inner_brain_regions.iter().map(|(id, region)| ((), id, region)).collect();
        let places: HashMap<BrainRegionID, usize> = match GenomeStorage::<FIQ, Density>::inner_regions_parents_first(root_id, listed) {
            Ok(ordered) => ordered.into_iter().enumerate().map(|(place, (_, id, _))| (*id, place)).collect(),
            Err(region_id) => return Err(LoadGenomeError::UnreachableRegion(region_id)),
        };
        let mut regions: Vec<(BrainRegionID, _)> = inner_brain_regions.into_iter().collect();
        regions.sort_by_key(|(region_id, _)| places[region_id]);
        for (region_id, region) in regions {
            designer.insert_inner_brain_region(region_id, region);
        }

        for (connectivity_rule_id, rule) in connectivity_rules {
            designer.connectivity_rules.insert(connectivity_rule_id, (rule, Default::default()));
        }
        
        // TODO vectorize
        let adds_cortical_areas = !cortical_areas.is_empty();
        // In the order of their IDs, so that the neurons of a genome are numbered the same way at every start. Which of
        // them fire by chance depends on that number
        let mut cortical_areas: Vec<(CorticalIdentifier, _)> = cortical_areas.into_iter().collect();
        cortical_areas.sort_by_key(|(cortical_id, _)| cortical_id.to_bytes());
        for (cortical_id, area) in cortical_areas {
            // A genome missing areas isn't usable, as mappings refer to them
            let name = area.metadata.name.clone();
            designer.insert_cortical_area(cortical_id, area).await.map_err(|error| LoadGenomeError::CorticalArea { name, error })?;
        }
        // Must be after the cortical areas and connectivity rules, as mappings refer to them. In the order of their IDs, as
        // a neuron adds up its inputs in the order its axon bundles were added, and the order of a sum of floats changes it
        let mut mappings_voxel_to_voxel: Vec<(CorticalMappingVoxelToVoxelIdentifier, _)> = mappings_voxel_to_voxel.into_iter().collect();
        mappings_voxel_to_voxel.sort_by_key(|(mapping_id, _)| (mapping_id.source.to_bytes(), mapping_id.destination.to_bytes()));
        for (mapping_id, mapping) in mappings_voxel_to_voxel {
            let mapping = mapping.convert_synaptogenesis(Density::synaptogenesis_into_storage_or_generator);
            let (source_name, destination_name) = (designer.area_name(&mapping_id.source), designer.area_name(&mapping_id.destination));
            designer.insert_mapping_voxel_to_voxel(mapping_id, mapping).await.map_err(|error| LoadGenomeError::Mapping { source_name, destination_name, error })?;
        }

        // After the cortical areas they name. In the order of their encoded IDs, which is the order of
        // the file, so a loaded brain always numbers its twins the same way
        let mut memory_inputs: Vec<(Vec<u8>, CorticalMappingMemoryInputIdentifier, CorticalMappingMemoryInput)> = memory_inputs
            .into_iter()
            .map(|(id, input)| (id.sort_key().expect("Two cortical IDs can always be encoded"), id, input))
            .collect();
        memory_inputs.sort_by(|left, right| left.0.cmp(&right.0));
        for (_, input_id, input) in memory_inputs {
            designer.insert_memory_input(input_id, input).await.map_err(LoadGenomeError::MemoryInput)?;
        }

        // After the memory inputs, in the order of the file. A learned mapping needs its two areas, and its source is a memory area
        let mut learned_mappings: Vec<(Vec<u8>, CorticalMappingLearnedMappingIdentifier, CorticalMappingLearnedMapping)> = learned_mappings
            .into_iter()
            .map(|(id, learned)| (id.sort_key().expect("Two cortical IDs can always be encoded"), id, learned))
            .collect();
        learned_mappings.sort_by(|left, right| left.0.cmp(&right.0));
        for (_, learned_id, learned) in learned_mappings {
            designer.insert_learned_mapping(learned_id, learned).await.map_err(LoadGenomeError::LearnedMapping)?;
        }

        // After everything that can list one, and before the first burst, so that a gate is closed from the start
        if !designer.modulators.is_empty() {
            designer.send_modulators().await.map_err(LoadGenomeError::Modulators)?;
        }

        // Every edit above pauses the connectome. Without areas there are no mappings either
        if adds_cortical_areas {
            designer.resume_connectome().await.map_err(LoadGenomeError::Resume)?;
        }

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
    pub(crate) async fn set_target_frequency(&mut self, target_frequency: TargetFrequency) -> Result<(), FeagiRequestResponseError> {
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
    pub(crate) fn insert_inner_brain_region(&mut self, this_id: BrainRegionID, new_region: BrainRegionContainer<BrainRegionHierarchyContextInner>) {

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
                // Without its reply nobody knows if the edit happened
                self.is_engine_damaged = true;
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

    /// Has the connectome burst again. Needed after connectome edits that change something, as each of those pauses it
    pub(crate) async fn resume_connectome(&mut self) -> Result<(), GenomeConnectomeEditError<FIQ>> {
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
    pub(crate) async fn hold_connectome(&mut self) -> Result<(), GenomeConnectomeEditError<FIQ>> {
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
    #[cfg(test)]
    pub fn is_engine_damaged(&self) -> bool {
        self.is_engine_damaged
    }

    /// Notes the areas found for the question of this number, for as long as they are used
    pub(crate) fn note_areas_used_by_agent(&mut self, question: u32, areas: Vec<CorticalIdentifier>) {
        self.areas_used_by_agents.insert(question, areas);
    }

    /// Drops the areas noted for the question of this number. An unknown number is ignored
    pub(crate) fn release_areas_used_by_agent(&mut self, question: u32) {
        self.areas_used_by_agents.remove(&question);
    }

    /// Whether whoever connects bodies to the brain was given this area
    pub(crate) fn is_used_by_agent(&self, area: &CorticalIdentifier) -> bool {
        self.areas_used_by_agents.values().any(|areas| areas.contains(area))
    }

    /// Creates a new cortical area in the genome and the connectome, then resumes the connectome.
    /// Everything is checked first, so an invalid area changes nothing
    pub(crate) async fn create_cortical_area(
        &mut self,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        parent_region: BrainRegionID,
        spawning_request: CorticalTypedSpawningRequest<FIQ>,
    ) -> Result<CorticalIdentifier, CreateCorticalAreaError<FIQ>> {
        let result = self
            .create_cortical_area_edit(metadata, positioning, parent_region, spawning_request)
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
        let cortical_id = spawning_request.roll_valid_cortical_identifier(&CorticalIDInnerRNGSTD)?;
        if self.contains_cortical_area_id(&cortical_id) {
            return Err(CreateCorticalAreaError::CollidingCorticalID(cortical_id));
        }

        if CSTProcessingModulatorDriver::owns_cortical_identifier(&cortical_id) {
            return Err(CreateCorticalAreaError::DriverWithoutModulator(cortical_id));
        }

        let area = CorticalAreaContainer::new(metadata, positioning, parent_region, spawning_request.export_internal_neurogenesis(), None, None, Vec::new());
        let edit_paused = self.edit_will_pause();
        // A connectome that may be corrupted stays paused
        let inserted = self.insert_cortical_area(cortical_id, area).await;
        let resumed = self.resume_after_edit(edit_paused).await;
        inserted?;
        resumed?;
        Ok(cortical_id)
    }

    // TODO add checks
    // TODO check everything (ID collisions, the parent region) before editing the connectome.
    //  Currently the connectome is edited first and the area is stored before its parent is checked,
    //  so a panic over an invalid parent leaves both the connectome and the genome with the area
    // TODO the connectome reports every failure to add an area as corruption, even ones that changed
    //  nothing such as an invalid layout. It must tell these apart before we can know if it is safe
    //  to resume after a failure
    // TODO missing neuron model support. Exclusive Power in any quantization but Float32, and all of
    //  Exclusive Death, are added without error but panic the burst engine on its next burst. They
    //  should be rejected here or by the engine until supported. Memory is already rejected by the
    //  engine
    /// Adds a cortical area to the connectome, then to the genome along with the index the connectome
    /// gave it. The connectome gets the neurogenesis as is (so including any stored neuron data),
    /// while the genome only keeps it as a generator
    ///
    /// This pauses the connectome, so call `resume_connectome` once done with all edits
    pub(crate) async fn insert_cortical_area<NeurogenesisTag: NMNeurogenesisTagType<FIQ>>(
        &mut self,
        this_id: CorticalIdentifier,
        new_area: CorticalAreaContainer<FIQ, NeurogenesisTag>,
    ) -> Result<(), GenomeConnectomeEditError<FIQ>> {

        let generator = new_area.neurogenesis.copy_neurogenesis_as_generator();
        let added = self.add_cortical_area_to_connectome(new_area.neurogenesis.into_storage_or_generator()).await?;
        self.visualization_change_counter = added.visualization_change_counter;
        // Reported once the area is in the genome, which the connectome has it in by now
        let leak_set = match new_area.leak {
            Some(settings) => self.set_leak_in_connectome(added.new_cortical_index, settings).await,
            None => Ok(()),
        };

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
                let mut area = CorticalAreaContainer::new(new_area.metadata, new_area.positioning, new_area.parent_region, generator, new_area.unit_area, new_area.leak, new_area.modulators);
                area.visible = new_area.visible;
                area.sub_group = new_area.sub_group;
                (area, context)
            },
        );

        if &parent_region_id == &self.root_brain_region.0.hierarchy.root_id {
            // TODO validity space check
            self.root_brain_region.1.contained_cortical_areas.insert(this_id);
            return leak_set
        }
        if let Some(parent_region) = self.inner_brain_regions.get_mut(&parent_region_id) {
            // TODO validity space check
            parent_region.1.contained_cortical_areas.insert(this_id.clone());
            return leak_set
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

    /// Sets the leak of an area in only the connectome
    async fn set_leak_in_connectome(
        &mut self,
        area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        settings: LeakRegulationSettings,
    ) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        let set = ConnectomeReshapeStepLeakRegulationSet { area, settings: Some(settings) };
        match self.request_edit(set.into()).await? {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::LeakRegulationSet(_)) => Ok(()),
            _ => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
        }
    }

    /// Sets or takes away the leak of an area besides its leak share, in the connectome then the genome, then resumes the
    /// connectome. The caller has checked the settings. The genome is unchanged on an error
    pub(crate) async fn set_editable_leak(
        &mut self,
        cortical_id: &CorticalIdentifier,
        leak: Option<LeakRegulationSettings>,
    ) -> Result<(), SetCorticalPropertiesError<FIQ>> {
        if self.is_engine_damaged {
            return Err(GenomeConnectomeEditError::EngineDamaged.into());
        }
        let Some((_, context)) = self.cortical_areas.get(cortical_id) else {
            return Err(SetCorticalPropertiesError::CorticalAreaNotFound(*cortical_id));
        };
        let set = ConnectomeReshapeStepLeakRegulationSet { area: context.cortical_area_index, settings: leak };
        let edit_paused = self.edit_will_pause();
        let result = match self.request_edit(set.into()).await {
            Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::LeakRegulationSet(_))) => Ok(()),
            Ok(_) => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
            Err(error) => Err(error),
        };
        if result.is_ok() {
            if let Some((area, _)) = self.cortical_areas.get_mut(cortical_id) {
                area.leak = leak;
            }
        }
        let resumed = self.resume_after_edit(edit_paused).await;
        result.map_err(GenomeConnectomeEditError::from)?;
        resumed.map_err(GenomeConnectomeEditError::from)?;
        Ok(())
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
    pub(crate) async fn set_editable_cortical_properties(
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
    // TODO if the connectome fails an entry, those before it stay in the connectome but not in the
    //  genome. It can't remove mappings yet
    /// Adds every entry of a mapping to the connectome, then the mapping to the genome, updating the
    /// contexts of the cortical areas and connectivity rules it uses. The connectome gets the
    /// synaptogenesis as is (so including any stored synapse data), while the genome only keeps it as a
    /// generator
    ///
    /// This pauses the connectome, so call `resume_connectome` once done with all edits
    pub(crate) async fn insert_mapping_voxel_to_voxel(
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
            let axon_bundle_index = self.add_mapping_entry_to_connectome(source_index, destination_index, synaptogenesis, delay).await?;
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
    pub(crate) async fn insert_memory_input(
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
    pub(crate) async fn insert_learned_mapping(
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

    /// Asks the connectome, without pausing it, about the learned mapping from one area to another: how many links it holds, its limit,
    /// how many it refused, and if it was ever full. `None` if the connectome has no such mapping
    pub(crate) async fn query_learned_mapping(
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
    pub(crate) async fn refresh_learned_synapse_counts(&mut self) {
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
    pub(crate) fn keep_learned_synapse_counts(&mut self, walk: LearnedSynapseCountsWalk<FIQ>) {
        self.learned_counts_failed = false;
        self.learned_counts_read = true;
        let index_of = |id: &CorticalIdentifier| self.cortical_areas.get(id).map(|(_, context)| context.cortical_area_index);
        self.learned_counts = self
            .learned_mappings
            .keys()
            .filter_map(|pair| Some((*pair, *walk.counts.get(&(index_of(&pair.source)?, index_of(&pair.destination)?))?)))
            .collect();
    }

    pub(crate) fn learned_synapse_counts_not_read(&mut self) {
        if !self.learned_counts_failed {
            self.learned_counts_failed = true;
            feagi_warn!(component::GENOME, "The engine did not give the learned synapse counts, so the last ones are shown");
        }
    }

    /// Whether the learned synapse counts are known: there is no learned mapping, or the engine has answered once
    pub(crate) fn knows_learned_synapse_counts(&self) -> bool {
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
            properties: learned.properties.clone(),
            delay: learned.delay,
            most_links: learned.most_links,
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
pub(crate) enum LoadGenomeError<FIQ: FeagiIndexQuantization> {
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
    #[error("The connectome does not run after loading: {0}")]
    Resume(GenomeConnectomeEditError<FIQ>),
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
pub(crate) enum GenomeConnectomeEditError<FIQ: FeagiIndexQuantization> {
    #[error("The connectome could not be reached: {0}")]
    Request(#[from] FeagiRequestResponseError),
    #[error("The connectome failed the edit: {0}")]
    Edit(#[from] ConnectomeEditError<FIQ>),
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    #[error("The genome has more modulators, or more different lists of them, than the connectome can number")]
    TooManyModulators,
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
pub(crate) enum SetCorticalPropertiesError<FIQ: FeagiIndexQuantization> {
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
pub(crate) enum CreateCorticalAreaError<FIQ: FeagiIndexQuantization> {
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
#[repr(u8)]
pub enum DesignerGenomeState {
    Paused,
    WaitingOnNPU,
    Running
}
