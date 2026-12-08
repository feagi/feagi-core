use crate::basis::brain_region::InnerBrainRegionID;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::cortical_area::CorticalTypedGenerator;
use crate::genome::containers::brain_region::{BrainRegionContainer, BrainRegionContextDesigner, BrainRegionHierarchyContextInner, BrainRegionHierarchyContextRoot};
use crate::genome::containers::cortical_area::{CorticalAreaContainer, GenomeCorticalAreaContextDesigner};
use crate::genome::genomes::{Genome, GenomeInternal};
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::collections::HashMap;
use crate::basis::connectivity_rule::{UserDefinedConnectivityRuleEnum, UserDefinedConnectivityRuleID};
use crate::genome::containers::GenomeObjectMetadata;

pub(crate) struct GenomeDesigner<FIQ: FeagiIndexQuantization> {
    pub(crate) state: DesignerGenomeState,
    pub(crate) target_frequency: TargetFrequency,
    pub(crate) root_brain_region: (BrainRegionContainer<BrainRegionHierarchyContextRoot>, BrainRegionContextDesigner),
    pub(crate) inner_brain_regions: HashMap<InnerBrainRegionID, (BrainRegionContainer<BrainRegionHierarchyContextInner>, BrainRegionContextDesigner)>,
    pub(crate) cortical_areas: HashMap<CorticalIdentifier, (CorticalAreaContainer<FIQ, CorticalTypedGenerator<FIQ>>, GenomeCorticalAreaContextDesigner<FIQ>)>,
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    
    /// Whats the current state of the designer genome?
    pub fn get_current_state(&self) -> &DesignerGenomeState {
        &self.state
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




