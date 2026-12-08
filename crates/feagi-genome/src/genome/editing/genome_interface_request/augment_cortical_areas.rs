use crate::basis::brain_region::BrainRegionID;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::cortical_area::{CorticalTypedGenerator, CorticalTypedStorageOrGenerator};
use crate::genome::containers::cortical_area::{CorticalAreaContainer, GenomeCorticalAreaContextDesigner};
use crate::genome::containers::{GenomeObjectMetadata, GenomeObjectPositioning};
use crate::genome::editing::genome_interface_request::{GenomeInterfaceRequest, GenomeInterfaceRequestError, GenomeInterfaceRequestImpact, GenomeInterfaceResponse};
use crate::genome::genomes::designer::GenomeDesigner;
use crate::genome::genomes::Genome;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::ConnectomeReshapeStepCorticalAreaAdd;
use crate::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNGSTD;
use crate::basis::cortical_area::spawning::{CorticalTypeSpawningRequest, CorticalTypedSpawningRequest};

/// Request adding  cortical areas via augment (supported by interconnect cortical areas)
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct GenomeInterfaceRequestAugmentCorticalAreas<FIQ: FeagiIndexQuantization> {
    areas_to_add: Vec<GenomeInterfaceRequestAugmentCorticalArea<FIQ>>,
}

impl<FIQ: FeagiIndexQuantization> GenomeInterfaceRequestAugmentCorticalAreas<FIQ> {
    pub fn new(areas_to_add: Vec<GenomeInterfaceRequestAugmentCorticalArea<FIQ>>) -> Self {
        Self { areas_to_add }
    }
}

impl<FIQ: FeagiIndexQuantization> Default for GenomeInterfaceRequestAugmentCorticalAreas<FIQ> {
    fn default() -> Self {
        Self { areas_to_add: vec![] }
    }
}

impl<FIQ: FeagiIndexQuantization> GenomeInterfaceRequest<FIQ> for GenomeInterfaceRequestAugmentCorticalAreas<FIQ> {
    const IMPACT: GenomeInterfaceRequestImpact = GenomeInterfaceRequestImpact::ConnectomeReallocating;
    type ValidationError = GenomeEditRequestAugmentCorticalAreasValidationError;
    type Response = GenomeInterfaceResponseAugmentCorticalAreas;
    
    fn validate(&self, genome: &impl Genome<FIQ>) -> Result<(), Self::ValidationError> {
        for area in &self.areas_to_add {
            if !genome.contains_brain_region_id(&area.parent_region_id) {
                return Err(GenomeEditRequestAugmentCorticalAreasValidationError::NonexistentParentRegion)
            }

            // TODO anything unique about cortical ID handling?
            
            // TODO Check spawn location!
        };

        

        Ok(())
    }

    async fn interface_with_designer_genome(self, genome: &mut GenomeDesigner<FIQ>) -> Result<Self::Response, GenomeInterfaceRequestError<Self::ValidationError>> {
        self.validate(genome)?;

        let adding_genome_areas: HashMap<CorticalIdentifier, (CorticalAreaContainer<FIQ, CorticalTypedGenerator<FIQ>>, GenomeCorticalAreaContextDesigner<FIQ>)> = HashMap::new();
        let mut connectome_commands = Vec::with_capacity(self.areas_to_add.len()); // batch requests for better allocation performance

        // Build commands for connectome, prepare data to merge with genome
        for area in self.areas_to_add {
            
            // TODO smarter cortical ID handling
            let rng = CorticalIDInnerRNGSTD;
            let cortical_id = loop {
                let res = area.typed_request.roll_valid_cortical_identifier(&rng).unwrap(); // TODO Error Handling
                if !genome.contains_cortical_area_id(&res) && adding_genome_areas.contains_key(&res) {
                    break res
                } // TODO max count
            };
            
            let genome_cortical_generator = area.typed_request.copy_neurogenesis_as_generator();
            
            let connectome_command = ConnectomeReshapeStepCorticalAreaAdd {
                cortical_area_neurogenesis: area.typed_request.export_internal_neurogenesis().into()
            };
            
            adding_genome_areas.insert(cortical_id, genome_cortical_generator);
            connectome_commands.push(connectome_command);
        };
        
        // TODO send to connectome and await, get back index if good
        
        

        // add to genome


    }

}


#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct GenomeInterfaceResponseAugmentCorticalAreas {
    areas_added: Vec<CorticalIdentifier> // In the same order
}

impl<FIQ: FeagiIndexQuantization> GenomeInterfaceResponse<FIQ> for GenomeInterfaceResponseAugmentCorticalAreas {

}



/// Parameters to add a single cortical area of a specific type
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct GenomeInterfaceRequestAugmentCorticalArea<FIQ: FeagiIndexQuantization> {
    parent_region_id: BrainRegionID,
    metadata: GenomeObjectMetadata,
    positioning: GenomeObjectPositioning,
    typed_request: CorticalTypedSpawningRequest<FIQ>,
}

impl<FIQ: FeagiIndexQuantization> GenomeInterfaceRequestAugmentCorticalArea<FIQ> {
    pub fn new(
        parent_region_id: BrainRegionID,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        typed_request: CorticalTypedSpawningRequest<FIQ>,
    ) -> Self {
        Self {
            parent_region_id,
            metadata,
            positioning,
            typed_request,
        }
    }
}


#[derive(Debug, thiserror::Error)]
pub enum GenomeEditRequestAugmentCorticalAreasValidationError {
    #[error("Empty array of adding cortical areas received!")]
    Empty,
    #[error("The given parent region does not exist!")]
    NonexistentParentRegion,
    #[error("The given cortical area type may not be added under the root region directly!")]
    AreaCannotBeAddedToRootRegion,
    #[error("The given cortical area type must be added to the root region directly!")]
    AreaCannotBeAddedToNonRootRegion,
}
