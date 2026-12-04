use std::collections::HashMap;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::brain_region::{BrainRegionAncestryID, BrainRegionID, InnerBrainRegionID};
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::cortical_area::CorticalTypedGenerator;
use crate::genome::genome_object::{GenomeObjectMetadata, GenomeObjectPositioning};
use crate::genome::genomes::brain_region::{BrainRegionContainer, BrainRegionContainerUniversalMut, BrainRegionContextDesigner, BrainRegionGenomeContext, BrainRegionHierarchyContextInner, BrainRegionHierarchyContextRoot};
use crate::genome::genomes::cortical_area::{CorticalAreaContainer, GenomeCorticalAreaContextDesigner};
use crate::genome::genomes::{Genome, GenomeInternal};

pub(crate) struct GenomeDesigner<FIQ: FeagiIndexQuantization>  {
    pub(crate) state: DesignerGenomeState,
    pub(crate) target_frequency: TargetFrequency,
    pub(crate) root_brain_region: BrainRegionContainer<BrainRegionContextDesigner, BrainRegionHierarchyContextRoot>,
    pub(crate) inner_brain_regions: HashMap<InnerBrainRegionID, BrainRegionContainer<BrainRegionContextDesigner, BrainRegionHierarchyContextInner>>,
    pub(crate) cortical_areas: HashMap<CorticalIdentifier, CorticalAreaContainer<FIQ, GenomeCorticalAreaContextDesigner<FIQ>, CorticalTypedGenerator<FIQ>>>,
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    
    /// Whats the current state of the designer genome?
    pub fn get_current_state(&self) -> &DesignerGenomeState {
        &self.state
    }
    
}



impl<FIQ: FeagiIndexQuantization> Genome<FIQ> for GenomeDesigner<FIQ> {

    
    fn get_root_brain_region(&self) -> &BrainRegionContainer<Self::BrainRegionContext, BrainRegionHierarchyContextRoot> {
        &self.root_brain_region
    }

    fn get_inner_brain_regions(&self) -> &HashMap<InnerBrainRegionID, BrainRegionContainer<Self::BrainRegionContext, BrainRegionHierarchyContextInner>> {
        &self.inner_brain_regions
    }

    fn get_cortical_areas(&self) -> &HashMap<CorticalIdentifier, CorticalAreaContainer<FIQ, Self::CorticalAreaContext, Self::NeuroGenesisContext>> {
        &self.cortical_areas
    }
}

impl<FIQ: FeagiIndexQuantization> GenomeInternal<FIQ> for GenomeDesigner<FIQ> {
    type BrainRegionContext = BrainRegionContextDesigner;
    type CorticalAreaContext = GenomeCorticalAreaContextDesigner<FIQ>;
    type NeuroGenesisContext = CorticalTypedGenerator<FIQ>;

    fn get_root_brain_region_mut(&mut self) -> &mut BrainRegionContainer<Self::BrainRegionContext, BrainRegionHierarchyContextRoot> {
        &mut self.root_brain_region
    }

    fn get_inner_brain_regions_mut(&mut self) -> &mut HashMap<InnerBrainRegionID, BrainRegionContainer<Self::BrainRegionContext, BrainRegionHierarchyContextInner>> {
        &mut self.inner_brain_regions
    }

    fn get_cortical_areas_mut(&mut self) -> &mut HashMap<CorticalIdentifier, CorticalAreaContainer<FIQ, Self::CorticalAreaContext, Self::NeuroGenesisContext>> {
        &mut self.cortical_areas
    }
}


/// Akin to NPU state, but we keep this local for rapid lookups and responses
#[repr(u8)]
pub enum DesignerGenomeState {
    Paused,
    WaitingOnNPU,
    Running
}




