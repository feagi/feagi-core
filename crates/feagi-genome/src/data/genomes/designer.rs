use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use crate::data::containers::brain_region::{BrainRegionContainer, BrainRegionHierarchyContextInner, BrainRegionHierarchyContextRoot};
use crate::data::containers::cortical_area::{CorticalAreaContainer};
use feagi_basis::parallelism::feagi_channel::request_response_channel::feagi_request_response_error::FeagiRequestResponseError;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::collections::{HashMap, HashSet};
use feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use feagi_connectome::connectome_basis::visualization::{CorticalAreaVisualizationContext, NeuronVisualizationVoxelByteIndex};
use feagi_connectome::connectome_burst::burst_basis::multi_engine::{BurstEngineIndex, SingleEngineIndexing};
use feagi_connectome::connectome_burst::worker_commands::{ConnectomeRequester, NeuralProcessingUnitRequest, NeuralProcessingUnitResultant};
use crate::basis::brain_region::BrainRegionID;
use crate::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{ConnectivityRuleMappingContainerEnum, ConnectivityRuleIdentifier};
use crate::basis::cortical_mapping::voxel_to_voxel::container::CorticalMappingVoxelToVoxelContainer;
use crate::basis::cortical_mapping::voxel_to_voxel::CorticalMappingVoxelToVoxelIdentifier;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisGeneratorTag;
use crate::data::genomes::storage::{GenomeStorage, GenomeStorageLiteOrFull};
use crate::data::genomes::storage::sealed::GenesisDensity;

pub(crate) struct GenomeDesigner<FIQ: FeagiIndexQuantization> {
    connectome: ConnectomeRequester<FIQ, SingleEngineIndexing>,
    pub state: DesignerGenomeState,
    /// The burst rate. Private as the connectome must be told of changes, see `set_target_frequency`
    target_frequency: TargetFrequency,
    pub root_brain_region: (BrainRegionContainer<BrainRegionHierarchyContextRoot>, BrainRegionDesignerContext),
    pub inner_brain_regions: HashMap<BrainRegionID, (BrainRegionContainer<BrainRegionHierarchyContextInner>, BrainRegionDesignerContext)>,
    pub cortical_areas: HashMap<CorticalIdentifier, (CorticalAreaContainer<FIQ, NMNeurogenesisGeneratorTag<FIQ>>, CorticalAreaDesignerContext<FIQ>)>,
    pub connectivity_rules:  HashMap<ConnectivityRuleIdentifier, (ConnectivityRuleMappingContainerEnum<FIQ>, ConnectivityRulesDesignerContext)>,
    pub mappings_voxel_to_voxel: HashMap<CorticalMappingVoxelToVoxelIdentifier, CorticalMappingVoxelToVoxelContainer<FIQ, SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>>,
}


impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    
    /// [`Self::new_from_storage`], for either kind of storage genome
    pub async fn new_from_lite_or_full(storage: GenomeStorageLiteOrFull<FIQ>, connectome: ConnectomeRequester<FIQ, SingleEngineIndexing>) -> Self {
        match storage {
            GenomeStorageLiteOrFull::Lite(genome) => Self::new_from_storage(genome, connectome).await,
            GenomeStorageLiteOrFull::Full(genome) => Self::new_from_storage(genome, connectome).await,
        }
    }

    pub async fn new_from_storage<Density: GenesisDensity>(storage: GenomeStorage<FIQ, Density>, connectome: ConnectomeRequester<FIQ, SingleEngineIndexing>) -> Self {

        // NOTE: Assuming Genome Storage is valid, as it is to be validated on all build methods

        let mut designer = Self {
            connectome,
            state: DesignerGenomeState::WaitingOnNPU,
            target_frequency: storage.target_frequency,
            root_brain_region: (
                storage.root_brain_region,
                BrainRegionDesignerContext::default()
            ),
            
            inner_brain_regions: HashMap::new(),
            cortical_areas: HashMap::new(),
            connectivity_rules: HashMap::new(),
            mappings_voxel_to_voxel: HashMap::new(),
        };

        // The connectome starts at a rate of its own, so set the genome's. If the connectome is gone
        // the genome still loads, and later requests that need the connectome report it
        let _ = designer.set_target_frequency(designer.target_frequency).await;

        //TODO for connectivity_rule in storage.

        for (region_id, region) in storage.inner_brain_regions {
            designer.insert_inner_brain_region(region_id, region);
        }

        for (connectivity_rule_id, rule) in storage.connectivity_rules {
            designer.connectivity_rules.insert(connectivity_rule_id, (rule, Default::default()));
        }
        
        // TODO vectorize
        for (cortical_id, area) in storage.cortical_areas {


            let generator = area.neurogenesis.copy_neurogenesis_as_generator();

            // TODO use neurogenesis on connectome. Until then, any stored per neuron data (from a
            // full storage genome) is lost here, as the designer only keeps the generator

            // TODO proper index retrieval (get data from connectome)
            let context = CorticalAreaDesignerContext {
                incoming_mappings: Default::default(),
                outgoing_mappings: Default::default(),
                cortical_area_index: EngineCorticalIndex::QUANT_ZERO,
                visualization_array_read_start_index: CorticalAreaVisualizationContext::<FIQ>::DimensionalVoxelIndex(NeuronVisualizationVoxelByteIndex::QUANT_ZERO),
                engine_index: BurstEngineIndex(0),
            };

            designer.insert_cortical_area(
                cortical_id,
                (
                    CorticalAreaContainer::new(area.metadata, area.positioning, area.parent_region, generator),
                    context
                )
            ).await

        }

        // Must be after the cortical areas and connectivity rules, as mappings refer to them
        for (mapping_id, mapping) in storage.mappings_voxel_to_voxel {
            // TODO use synaptogenesis on connectome. Until then, any stored per synapse data (from a
            // full storage genome) is lost here, as the designer only keeps the generator
            let mapping = mapping.convert_synaptogenesis(Density::synaptogenesis_into_generator);
            designer.insert_mapping_voxel_to_voxel(mapping_id, mapping);
        }

        designer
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
            Ok(NeuralProcessingUnitResultant::BurstRate) => Ok(()),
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

    // TODO add checks
    pub(crate) async fn insert_cortical_area(&mut self, this_id: CorticalIdentifier, new_area: (CorticalAreaContainer<FIQ, NMNeurogenesisGeneratorTag<FIQ>>, CorticalAreaDesignerContext<FIQ>)) {

        // TODO confirm no collisions
        let parent_region_id = new_area.0.parent_region.clone();
        self.cortical_areas.insert(this_id.clone(), new_area);

        if &parent_region_id == &self.root_brain_region.0.hierarchy.root_id {
            // TODO validity space check
            self.root_brain_region.1.contained_cortical_areas.insert(this_id);
            return
        }
        if let Some(parent_region) = self.inner_brain_regions.get_mut(&parent_region_id) {
            // TODO validity space check
            parent_region.1.contained_cortical_areas.insert(this_id.clone());
            return
        }
        panic!("Tried to insert area with invalid parent")

    }

    // TODO add checks
    /// Inserts a mapping, updating the contexts of the cortical areas and connectivity rules it uses
    pub(crate) fn insert_mapping_voxel_to_voxel(
        &mut self,
        this_id: CorticalMappingVoxelToVoxelIdentifier,
        new_mapping: CorticalMappingVoxelToVoxelContainer<FIQ, SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>,
    ) {

        // TODO confirm no collisions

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

        self.mappings_voxel_to_voxel.insert(this_id, new_mapping);
    }

    //endregion
}


impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// The burst rate, as last set. Doesn't ask the connectome
    pub fn get_target_frequency(&self) -> TargetFrequency {
        self.target_frequency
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

    pub fn get_mappings_voxel_to_voxel(&self) -> &HashMap<CorticalMappingVoxelToVoxelIdentifier, CorticalMappingVoxelToVoxelContainer<FIQ, SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>> {
        &self.mappings_voxel_to_voxel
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
