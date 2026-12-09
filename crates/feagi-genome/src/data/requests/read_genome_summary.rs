use serde::{Deserialize, Serialize};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::brain_region::BrainRegionID;
use crate::data::containers::{ContainerWithContext, GenomeObjectMetadata};
use crate::data::containers::brain_region::{BrainRegionContainer, BrainRegionHierarchyContextInner};
use crate::data::genomes::designer::GenomeDesigner;
use crate::data::genomes::Genome;
use crate::data::requests::{GenomeInterfaceRequest, GenomeInterfaceRequestError, GenomeInterfaceRequestImpact, GenomeInterfaceResponse};

/// A request that returns a general overview of the genome // TODO this will be used to init the client cache genome
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GenomeInterfaceRequestReadGenomeSummary;

impl<FIQ: FeagiIndexQuantization> GenomeInterfaceRequest<FIQ> for GenomeInterfaceRequestReadGenomeSummary {
    const IMPACT: GenomeInterfaceRequestImpact = GenomeInterfaceRequestImpact::GenomeRead;
    type ValidationError = GenomeInterfaceRequestReadGenomeSummaryValidationError;
    type Response = GenomeInterfaceResponseReadGenomeSummary<FIQ>;

    fn validate(&self, genome: &impl Genome<FIQ>) -> Result<(), Self::ValidationError> {
        Ok(())
    }

    async fn interface_with_designer_genome(self, genome: &mut GenomeDesigner<FIQ>) -> Result<Self::Response, GenomeInterfaceRequestError<Self::ValidationError>> {
        todo!()
    }
}


#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct GenomeInterfaceResponseReadGenomeSummary<FIQ: FeagiIndexQuantization> {
    root_region_id: BrainRegionID,
    root_region_metadata: GenomeObjectMetadata,
    inner_brain_regions: Vec<()>,
    cortical_areas: Vec<()>
}

impl<FIQ: FeagiIndexQuantization> GenomeInterfaceResponse<FIQ> for GenomeInterfaceResponseReadGenomeSummary<FIQ> {

}



/// It should be never possible to get this
#[derive(Debug, thiserror::Error)]
pub enum GenomeInterfaceRequestReadGenomeSummaryValidationError {
    #[error(transparent)]
    Infallible(#[from] core::convert::Infallible),
}





