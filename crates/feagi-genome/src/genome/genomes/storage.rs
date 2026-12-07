use std::collections::HashMap;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::brain_region::InnerBrainRegionID;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::cortical_area::{CorticalTypedGenerator, CorticalTypedStorageOrGenerator};
use crate::genome::genomes::brain_region::{BrainRegionContainer, BrainRegionHierarchyContextInner, BrainRegionHierarchyContextRoot};
use crate::genome::genomes::cortical_area::CorticalAreaContainer;
use crate::genome::genomes::{Genome, GenomeInternal};

pub(crate) struct GenomeStorage<FIQ: FeagiIndexQuantization> {
    pub(crate) target_frequency: TargetFrequency,
    pub(crate) root_brain_region: (BrainRegionContainer<BrainRegionHierarchyContextRoot>, ()),
    pub(crate) inner_brain_regions: HashMap<InnerBrainRegionID, (BrainRegionContainer<BrainRegionHierarchyContextInner>, ())>,
    pub(crate) cortical_areas: HashMap<CorticalIdentifier, (CorticalTypedStorageOrGenerator<FIQ>, ())>,
}

impl<FIQ: FeagiIndexQuantization> GenomeInternal<FIQ> for GenomeStorage<FIQ> {
    type BrainRegionContext = ();
    type CorticalAreaContext = ();
    type NeuroGenesisContext = CorticalTypedStorageOrGenerator<FIQ>;

    fn get_root_brain_region_mut(&mut self) -> &mut (BrainRegionContainer<BrainRegionHierarchyContextRoot>, Self::BrainRegionContext) {
        &mut self.root_brain_region
    }

    fn get_inner_brain_regions_mut(&mut self) -> &mut HashMap<InnerBrainRegionID, (BrainRegionContainer<BrainRegionHierarchyContextInner>, Self::BrainRegionContext)> {
        &mut self.inner_brain_regions
    }

    fn get_cortical_areas_mut(&mut self) -> &mut HashMap<CorticalIdentifier, (CorticalAreaContainer<FIQ, Self::NeuroGenesisContext>, Self::CorticalAreaContext)> {
        &mut self.cortical_areas
    }
}

impl<FIQ: FeagiIndexQuantization> Genome<FIQ> for GenomeStorage<FIQ> {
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
