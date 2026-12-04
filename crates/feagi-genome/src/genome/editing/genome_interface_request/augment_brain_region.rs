use crate::basis::brain_region::{BrainRegionAncestryID, BrainRegionID, InnerBrainRegionID};
use crate::genome::genome_object::{GenomeObjectMetadata, GenomeObjectPositioning};
use serde::{Deserialize, Serialize};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::genome::editing::genome_interface_request::{GenomeInterfaceRequest, GenomeInterfaceRequestError, GenomeInterfaceRequestImpact, GenomeInterfaceResponse};
use crate::genome::genomes::designer::GenomeDesigner;
use crate::genome::genomes::{Genome, GenomeInternal};

/// Requests adding an inner brain region under a specific region
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GenomeInterfaceRequestAugmentBrainRegion {
    parent_region_id: BrainRegionID,
    metadata: GenomeObjectMetadata,
    positioning: GenomeObjectPositioning,
    ancestry_id: Option<BrainRegionAncestryID>,
}


impl GenomeInterfaceRequestAugmentBrainRegion {

    /// Creates a request for a new brain region under a specific one with given context. The ancestry will be generated as the brain id
    pub fn new(parent_id: BrainRegionID, metadata: GenomeObjectMetadata, positioning: GenomeObjectPositioning) -> Self {
        Self {
            parent_region_id: parent_id,
            metadata,
            positioning,
            ancestry_id: None,
        }
    }

    /// Creates a request for a new brain region under a specific one with given context and a specific ancestry ID
    pub fn new_with_ancestry(parent_id: BrainRegionID, metadata: GenomeObjectMetadata, positioning: GenomeObjectPositioning, ancestry_id: BrainRegionAncestryID) -> Self {
        Self {
            parent_region_id: parent_id,
            metadata,
            positioning,
            ancestry_id: Some(ancestry_id),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> GenomeInterfaceRequest<FIQ> for GenomeInterfaceRequestAugmentBrainRegion {

    const IMPACT: GenomeInterfaceRequestImpact = GenomeInterfaceRequestImpact::GenomeEdited;

    type ValidationError = GenomeEditRequestAugmentBrainRegionValidationError;
    type Response = GenomeInterfaceResponseAugmentBrainRegion;

    fn validate(&self, genome: &impl Genome<FIQ>) -> Result<(), Self::ValidationError> {
        if genome.contains_brain_region_id(&self.parent_region_id) {
            Ok(())
        } else {
            Err(GenomeEditRequestAugmentBrainRegionValidationError::NonexistentParentRegion)
        }
    }

    fn interface_with_designer_genome(self, genome: &mut GenomeDesigner<FIQ>) -> Result<Self::Response, GenomeInterfaceRequestError<Self::ValidationError>> {
        self.validate(genome)?;

        let region_id = BrainRegionID::new_now();
        let ancestor_id = self.ancestry_id.unwrap_or(region_id.clone().into());
        let inner_region_id: InnerBrainRegionID = region_id.into();

        genome.add_new_inner_brain_region_to_genome_unchecked(
            inner_region_id,
            ancestor_id,
            self.parent_region_id,
            self.metadata,
            self.positioning
        );

        // Nothing needed for connectome

        Ok(GenomeInterfaceResponseAugmentBrainRegion{
            created_brain_region_id: inner_region_id,
            created_ancestry_region_id: ancestor_id,
        })
    }
}


/// Contains the ID details of the created brain region
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GenomeInterfaceResponseAugmentBrainRegion {
    pub created_brain_region_id: InnerBrainRegionID,
    pub created_ancestry_region_id: BrainRegionAncestryID
}

impl<FIQ: FeagiIndexQuantization> GenomeInterfaceResponse<FIQ> for GenomeInterfaceResponseAugmentBrainRegion {}


#[derive(Debug, thiserror::Error)]
pub enum GenomeEditRequestAugmentBrainRegionValidationError {
    #[error("The given parent region does not exist!")]
    NonexistentParentRegion
}

