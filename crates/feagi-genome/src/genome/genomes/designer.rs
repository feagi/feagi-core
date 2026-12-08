use crate::basis::brain_region::{BrainRegionAncestryID, BrainRegionID, InnerBrainRegionID};
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::cortical_area::CorticalTypedGenerator;
use crate::genome::containers::brain_region::{BrainRegionContainer, BrainRegionContextDesigner, BrainRegionHierarchyContextInner, BrainRegionHierarchyContextRoot};
use crate::genome::containers::cortical_area::{CorticalAreaContainer, GenomeCorticalAreaContextDesigner};
use crate::genome::genomes::{Genome, GenomeInternal};
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::collections::HashMap;
use crate::basis::connectivity_rule::{UserDefinedConnectivityRuleEnum, UserDefinedConnectivityRuleID};
use crate::genome::containers::{GenomeObjectMetadata, GenomeObjectPositioning};
use crate::genome::genomes::storage::GenomeStorage;
use crate::genome::genomes::storage::sealed::GenesisDensity;

pub(crate) struct GenomeDesigner<FIQ: FeagiIndexQuantization> {
    pub(crate) state: DesignerGenomeState,
    pub(crate) target_frequency: TargetFrequency,
    pub(crate) root_brain_region: (BrainRegionContainer<BrainRegionHierarchyContextRoot>, BrainRegionContextDesigner),
    pub(crate) inner_brain_regions: HashMap<InnerBrainRegionID, (BrainRegionContainer<BrainRegionHierarchyContextInner>, BrainRegionContextDesigner)>,
    pub(crate) cortical_areas: HashMap<CorticalIdentifier, (CorticalAreaContainer<FIQ, CorticalTypedGenerator<FIQ>>, GenomeCorticalAreaContextDesigner<FIQ>)>,
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    
    pub async fn new_from_storage<Density: GenesisDensity>(storage: GenomeStorage<FIQ, Density>, ) -> Self {
        let mut designer = Self {
            state: DesignerGenomeState::WaitingOnNPU,
            target_frequency: storage.target_frequency.clone(),
            root_brain_region: (
                storage.root_brain_region.0.clone(),
                BrainRegionContextDesigner::default()
            ),
            inner_brain_regions: HashMap::new(),
            cortical_areas: HashMap::new()
        };

        designer.load_genome_from_fresh_state(storage).await;

        designer
    }

    /// Whats the current state of the designer genome?
    pub fn get_current_state(&self) -> &DesignerGenomeState {
        &self.state
    }


    // TODO instead of this, have seperate functions for loading the bulk of the data, that can be used in init or update contexts
    async fn load_genome_from_fresh_state<Density: GenesisDensity>(&mut self, storage: GenomeStorage<FIQ, Density>) {
        // TODO connectome communication
        // TODO corrruption checks (or maybe not, if storage checks itself)

        self.target_frequency = storage.target_frequency;

        self.root_brain_region = (
            storage.root_brain_region.0,
            BrainRegionContextDesigner::default()
        );

        for (incoming_id, (region_container, ())) in storage.inner_brain_regions {

            let BrainRegionContainer {
                ancestor_id,
                metadata,
                hierarchy,
            } = region_container;

            let BrainRegionHierarchyContextInner {
                parent_region,
                positioning
            } = hierarchy;

            self.add_new_inner_brain_region_to_genome_unchecked(
                incoming_id,
                ancestor_id,
                parent_region,
                metadata,
                positioning
            );
        }

        // TODO other stuff



    }

}



impl<FIQ: FeagiIndexQuantization> Genome<FIQ> for GenomeDesigner<FIQ> {

    
    fn get_root_brain_region(&self) -> &(BrainRegionContainer<BrainRegionHierarchyContextRoot>, Self::BrainRegionContext) {
        &self.root_brain_region
    }

    fn get_inner_brain_regions(&self) -> &HashMap<InnerBrainRegionID, (BrainRegionContainer<BrainRegionHierarchyContextInner>, Self::BrainRegionContext)> {
        &self.inner_brain_regions
    }

    fn get_cortical_areas(&self) -> &HashMap<CorticalIdentifier, (CorticalAreaContainer<FIQ, Self::NeuroGenesisContext>, Self::CorticalAreaContext)> {
        &self.cortical_areas
    }
}

impl<FIQ: FeagiIndexQuantization> GenomeInternal<FIQ> for GenomeDesigner<FIQ> {
    type BrainRegionContext = BrainRegionContextDesigner;
    type CorticalAreaContext = GenomeCorticalAreaContextDesigner<FIQ>;
    type NeuroGenesisContext = CorticalTypedGenerator<FIQ>;

    fn get_root_brain_region_mut(&mut self) -> &mut (BrainRegionContainer<BrainRegionHierarchyContextRoot>, Self::BrainRegionContext) {
        &mut self.root_brain_region
    }

    fn get_inner_brain_regions_mut(&mut self) -> &mut HashMap<InnerBrainRegionID, (BrainRegionContainer<BrainRegionHierarchyContextInner>, Self::BrainRegionContext)> {
        &mut self.inner_brain_regions
    }

    fn get_cortical_areas_mut(&mut self) -> &mut HashMap<CorticalIdentifier, (CorticalAreaContainer<FIQ, Self::NeuroGenesisContext>, Self::CorticalAreaContext)> {
        &mut self.cortical_areas
    }

    fn get_user_defined_connectivity_rules(&self) -> &HashMap<UserDefinedConnectivityRuleID, (GenomeObjectMetadata, UserDefinedConnectivityRuleEnum<FIQ>)> {
        todo!()
    }
}


/// Akin to NPU state, but we keep this local for rapid lookups and responses
#[repr(u8)]
pub enum DesignerGenomeState {
    Paused,
    WaitingOnNPU,
    Running
}




