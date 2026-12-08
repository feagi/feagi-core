use crate::basis::brain_region::InnerBrainRegionID;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::cortical_area::CorticalTypedStorageOrGenerator;
use crate::genome::containers::brain_region::{BrainRegionContainer, BrainRegionHierarchyContextInner, BrainRegionHierarchyContextRoot};
use crate::genome::containers::cortical_area::CorticalAreaContainer;
use crate::genome::genomes::{Genome, GenomeInternal};
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::collections::HashMap;
use feagi_connectome::connectome_basis::neuron_model::neurogenesis::NeurogenesisMethod;
use crate::basis::connectivity_rule::{UserDefinedConnectivityRuleEnum, UserDefinedConnectivityRuleID};
use crate::genome::containers::GenomeObjectMetadata;


/// A genome that is meant to be exported and saved, and importable again. It prioritizes size over
/// speed.
pub struct GenomeStorage<FIQ: FeagiIndexQuantization, Density: sealed::GenesisDensity> {
    pub(crate) target_frequency: TargetFrequency,
    pub(crate) root_brain_region: (BrainRegionContainer<BrainRegionHierarchyContextRoot>, ()),
    pub(crate) inner_brain_regions: HashMap<InnerBrainRegionID, (BrainRegionContainer<BrainRegionHierarchyContextInner>, ())>,
    pub(crate) cortical_areas: HashMap<CorticalIdentifier, (CorticalAreaContainer<FIQ, Density::NeurogenesisType<FIQ>>, ())>,
}

impl<FIQ: FeagiIndexQuantization, Density: sealed::GenesisDensity> Genome<FIQ> for GenomeStorage<FIQ, Density> {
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

impl<FIQ: FeagiIndexQuantization, Density: sealed::GenesisDensity> GenomeInternal<FIQ> for GenomeStorage<FIQ, Density> {
    type BrainRegionContext = ();
    type CorticalAreaContext = ();
    type NeuroGenesisContext = Density::NeurogenesisType<FIQ>;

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

pub(crate) mod sealed {
    use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
    use crate::basis::cortical_area::{CorticalTypedGenerator, CorticalTypedStorageOrGenerator};
    use crate::genome::containers::cortical_area::NeuroGenesisContext;

    /// defines the types of genesis allowed
    pub trait GenesisDensity {
        type NeurogenesisType<FIQ: FeagiIndexQuantization>: NeuroGenesisContext<FIQ>;
    }
    
    /// Allows the use of storage or generator types (storage being a full replica but very large in memory)
    pub struct GenesisDensityStorageOrGenerator;
    
    impl GenesisDensity for GenesisDensityStorageOrGenerator {
        type NeurogenesisType<FIQ: FeagiIndexQuantization> = CorticalTypedStorageOrGenerator<FIQ>;
    }

    /// Allows only the use of generator representations, which recreates data from parameters but
    /// is less memory intensive
    pub struct GenesisDensityGeneratorOnly;

    impl GenesisDensity for GenesisDensityGeneratorOnly {
        type NeurogenesisType<FIQ: FeagiIndexQuantization> = CorticalTypedGenerator<FIQ>;
    }
}

