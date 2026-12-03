use std::collections::HashMap;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::brain_region::BrainRegionID;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::cortical_area::CorticalTypedGenerator;
use crate::genome::genomes::brain_region::{BrainRegionContainer, BrainRegionContextDesigner, BrainRegionHierarchyContextInner, BrainRegionHierarchyContextRoot};
use crate::genome::genomes::cortical_area::{CorticalAreaContainer, GenomeCorticalAreaContextDesigner};
use crate::genome::genomes::{GenomeInternalInterface, GenomePublicInterface};

pub struct GenomeDesigner<FIQ: FeagiIndexQuantization>  {
    state: DesignerGenomeState,
    root_brain_region: BrainRegionContainer<BrainRegionContextDesigner, BrainRegionHierarchyContextRoot>,
    inner_brain_regions: HashMap<BrainRegionID, BrainRegionContainer<BrainRegionContextDesigner, BrainRegionHierarchyContextInner>>,
    cortical_areas: HashMap<CorticalIdentifier, CorticalAreaContainer<FIQ, GenomeCorticalAreaContextDesigner<FIQ>, CorticalTypedGenerator<FIQ>>>,
    //neural_processor_ref: () // TODO??? maybe this shouldnt be here
}

impl<FIQ: FeagiIndexQuantization> GenomePublicInterface<FIQ> for GenomeDesigner<FIQ> {
    fn get_root_brain_region(&self) -> &BrainRegionContainer<Self::BrainRegionContext, BrainRegionHierarchyContextRoot> {
        &self.root_brain_region
    }

    fn get_inner_brain_regions(&self) -> &HashMap<BrainRegionID, BrainRegionContainer<Self::BrainRegionContext, BrainRegionHierarchyContextInner>> {
        &self.inner_brain_regions
    }

    fn get_cortical_areas(&self) -> &HashMap<CorticalIdentifier, CorticalAreaContainer<FIQ, Self::CorticalAreaContext, Self::NeuroGenesisContext>> {
        &self.cortical_areas
    }
}


impl<FIQ: FeagiIndexQuantization> GenomeInternalInterface<FIQ> for GenomeDesigner<FIQ> {
    type BrainRegionContext = BrainRegionContextDesigner;
    type CorticalAreaContext = GenomeCorticalAreaContextDesigner<FIQ>;
    type NeuroGenesisContext = CorticalTypedGenerator<FIQ>; // Designer Genome only keeps the generators, never the neuron data

    fn get_root_brain_region_mut(&mut self) -> &mut BrainRegionContainer<Self::BrainRegionContext, BrainRegionHierarchyContextRoot> {
        &mut self.root_brain_region
    }

    fn get_inner_brain_regions_mut(&mut self) -> &mut HashMap<BrainRegionID, BrainRegionContainer<Self::BrainRegionContext, BrainRegionHierarchyContextInner>> {
        &mut self.inner_brain_regions
    }

    fn get_cortical_areas_mut(&mut self) -> &mut HashMap<CorticalIdentifier, CorticalAreaContainer<FIQ, Self::CorticalAreaContext, Self::NeuroGenesisContext>> {
        &mut self.cortical_areas
    }
}







/// Akin to NPU state, but we keep this local for rapid lookups and responses
pub enum DesignerGenomeState {
    Paused,
    WaitingOnNPU,
    Running(TargetFrequency)
}




