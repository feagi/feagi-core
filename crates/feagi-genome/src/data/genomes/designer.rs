use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisGeneratorTag;
use crate::data::containers::brain_region::{BrainRegionContainer, BrainRegionHierarchyContextInner, BrainRegionHierarchyContextRoot};
use crate::data::containers::cortical_area::{CorticalAreaContainer};
use crate::data::genomes::Genome;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::collections::{HashMap, HashSet};
use feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use feagi_connectome::connectome_basis::visualization::{CorticalAreaVisualizationContext, NeuronVisualizationVoxelByteIndex};
use feagi_connectome::connectome_burst::burst_basis::multi_engine::BurstEngineIndex;
use crate::basis::brain_region::BrainRegionID;
use crate::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{ConnectivityRuleContainerEnum, ConnectivityRuleIdentifier};
use crate::data::containers::ContainerWithContext;
use crate::data::genomes::storage::GenomeStorage;
use crate::data::genomes::storage::sealed::GenesisDensity;

pub(crate) struct GenomeDesigner<FIQ: FeagiIndexQuantization> {
    pub(crate) state: DesignerGenomeState,
    pub(crate) target_frequency: TargetFrequency,
    pub(crate) root_brain_region: ContainerWithContext<BrainRegionContainer<BrainRegionHierarchyContextRoot>, BrainRegionDesignerContext>,
    pub(crate) inner_brain_regions: HashMap<BrainRegionID, ContainerWithContext<BrainRegionContainer<BrainRegionHierarchyContextInner>, BrainRegionDesignerContext>>,
    pub(crate) cortical_areas: HashMap<CorticalIdentifier, ContainerWithContext<CorticalAreaContainer<FIQ, NMNeurogenesisGeneratorTag<FIQ>>, CorticalAreaDesignerContext<FIQ>>>,
    pub(crate) connectivity_rules:  HashMap<ConnectivityRuleIdentifier, (ConnectivityRuleContainerEnum<FIQ>, ConnectivityRulesDesignerContext)>
}


impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    
    pub async fn new_from_storage<Density: GenesisDensity>(storage: GenomeStorage<FIQ, Density>, ) -> Self {

        // NOTE: Assuming Genome Storage is valid

        let mut designer = Self {
            state: DesignerGenomeState::WaitingOnNPU,
            target_frequency: storage.target_frequency,
            root_brain_region: ContainerWithContext::new(
                storage.root_brain_region.base_data,
                BrainRegionDesignerContext::default()
            ),
            
            inner_brain_regions: HashMap::new(),
            cortical_areas: HashMap::new(),
            connectivity_rules: HashMap::new(),
        };

        //TODO for connectivity_rule in storage.

        for (region_id, no_context) in storage.inner_brain_regions {
            designer.insert_inner_brain_region(region_id, no_context);
        }

        for (connectivity_rule_id, source) in storage.connectivity_rules {
            designer.connectivity_rules.insert(connectivity_rule_id, (source.0, Default::default()));
        }
        
        // TODO vectorize
        for (cortical_id, no_context) in storage.cortical_areas{


            let generator = no_context.base_data.neurogenesis.copy_neurogenesis_as_generator();

            // TODO use neurogenesis on connectome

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
                ContainerWithContext {
                    base_data: CorticalAreaContainer::new(no_context.base_data.metadata, no_context.base_data.positioning, no_context.base_data.parent_region, generator),
                    context_data: context
                }
            ).await

        }

        designer
    }

    /// Whats the current state of the designer genome?
    pub fn get_current_state(&self) -> &DesignerGenomeState {
        &self.state
    }

    
    
    
    // TODO add checks
    pub(crate) fn insert_inner_brain_region(&mut self, this_id: BrainRegionID, new_region: ContainerWithContext<BrainRegionContainer<BrainRegionHierarchyContextInner>, ()>) {

        // TODO confirm no collisions

        // Is child of root region?
        if &new_region.base_data.hierarchy.parent_region == &self.root_brain_region.base_data.hierarchy.root_id {
            self.root_brain_region.context_data.contained_brain_regions.insert(this_id.clone());
            self.inner_brain_regions.insert(this_id, BrainRegionDesignerContext::from_no_context(new_region));
            return
        }

        // Is child of another region?
        if let Some(parent_region) = self.inner_brain_regions.get_mut(&new_region.base_data.hierarchy.parent_region) {
            parent_region.context_data.contained_brain_regions.insert(this_id.clone());
            self.inner_brain_regions.insert(this_id, BrainRegionDesignerContext::from_no_context(new_region));
            return
        }
        panic!("Tried to insert region with invalid parent")

    }

    // TODO add checks
    pub(crate) async fn insert_cortical_area(&mut self, this_id: CorticalIdentifier, new_area: ContainerWithContext<CorticalAreaContainer<FIQ, NMNeurogenesisGeneratorTag<FIQ>>, CorticalAreaDesignerContext<FIQ>>) {

        // TODO confirm no collisions
        let parent_region_id = new_area.base_data.parent_region.clone();
        self.cortical_areas.insert(this_id.clone(), new_area);

        if &parent_region_id == &self.root_brain_region.base_data.hierarchy.root_id {
            // TODO validity space check
            self.root_brain_region.context_data.contained_cortical_areas.insert(this_id);
            return
        }
        if let Some(parent_region) = self.inner_brain_regions.get_mut(&parent_region_id) {
            // TODO validity space check
            parent_region.context_data.contained_cortical_areas.insert(this_id.clone());
            return
        }
        panic!("Tried to insert area with invalid parent")

    }
}


impl<FIQ: FeagiIndexQuantization> Genome<FIQ> for GenomeDesigner<FIQ> {
    type BrainRegionContext = BrainRegionDesignerContext;
    type ConnectivityRuleContext = ConnectivityRulesDesignerContext;
    type CorticalAreaContext = CorticalAreaDesignerContext<FIQ>;
    type NeurogenesisTag = NMNeurogenesisGeneratorTag<FIQ>;

    fn get_root_brain_region(&self) -> &ContainerWithContext<BrainRegionContainer<BrainRegionHierarchyContextRoot>, Self::BrainRegionContext> {
        &self.root_brain_region
    }

    fn get_inner_brain_regions(&self) -> &HashMap<BrainRegionID, ContainerWithContext<BrainRegionContainer<BrainRegionHierarchyContextInner>, Self::BrainRegionContext>> {
        &self.inner_brain_regions
    }

    fn get_cortical_areas(&self) -> &HashMap<CorticalIdentifier, ContainerWithContext<CorticalAreaContainer<FIQ, Self::NeurogenesisTag>, Self::CorticalAreaContext>> {
        &self.cortical_areas
    }

    fn get_connectivity_rules(&self) -> &HashMap<ConnectivityRuleIdentifier, (ConnectivityRuleContainerEnum<FIQ>, Self::ConnectivityRuleContext)> {
        &self.connectivity_rules
    }
}


#[derive(Default)]
pub struct BrainRegionDesignerContext {
    pub contained_brain_regions: HashSet<BrainRegionID>,
    pub contained_cortical_areas: HashSet<CorticalIdentifier>,
}

impl BrainRegionDesignerContext {
    pub fn from_no_context(
        no_context: ContainerWithContext<BrainRegionContainer<BrainRegionHierarchyContextInner>, ()>
    ) -> ContainerWithContext<BrainRegionContainer<BrainRegionHierarchyContextInner>, BrainRegionDesignerContext> {
        ContainerWithContext::new(no_context.base_data, BrainRegionDesignerContext::default())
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




