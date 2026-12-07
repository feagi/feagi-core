use crate::basis::connectivity_rule::{ConnectivityRuleIdentifierEnum, UserDefinedConnectivityRuleEnum};
use crate::genome::containers::GenomeObjectMetadata;
use crate::genome::editing::genome_interface_request::{GenomeInterfaceRequest, GenomeInterfaceRequestError, GenomeInterfaceRequestImpact, GenomeInterfaceResponse};
use crate::genome::genomes::designer::GenomeDesigner;
use crate::genome::genomes::Genome;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct GenomeInterfaceRequestAugmentConnectivityRule<FIQ: FeagiIndexQuantization> {
    metadata: GenomeObjectMetadata,
    user_defined_rule: UserDefinedConnectivityRuleEnum<FIQ>,
}

impl<FIQ: FeagiIndexQuantization> GenomeInterfaceRequestAugmentConnectivityRule<FIQ> {
    pub fn new(metadata: GenomeObjectMetadata, user_defined_rule: UserDefinedConnectivityRuleEnum<FIQ>) -> Self {
        Self { metadata, user_defined_rule }
    }
}

impl<FIQ: FeagiIndexQuantization> GenomeInterfaceRequest<FIQ> for GenomeInterfaceRequestAugmentConnectivityRule<FIQ> {
    const IMPACT: GenomeInterfaceRequestImpact = GenomeInterfaceRequestImpact::GenomeEdited;
    type ValidationError = GenomeEditRequestAugmentConnectivityRuleValidationError;
    type Response = GenomeInterfaceResponseAugmentConnectivityRule;

    fn validate(&self, genome: &impl Genome<FIQ>) -> Result<(), Self::ValidationError> {
        todo!()
    }

    fn interface_with_designer_genome(
        self,
        genome: &mut GenomeDesigner<FIQ>,
    ) -> Result<Self::Response, GenomeInterfaceRequestError<Self::ValidationError>> {
        todo!()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GenomeInterfaceResponseAugmentConnectivityRule {
    rule_id: ConnectivityRuleIdentifierEnum,
}

impl<FIQ: FeagiIndexQuantization> GenomeInterfaceResponse<FIQ> for GenomeInterfaceResponseAugmentConnectivityRule {}

#[derive(thiserror::Error, Debug)]
pub enum GenomeEditRequestAugmentConnectivityRuleValidationError {
    #[error("Given Parameters are invalid!")]
    InvalidParameters,
    // TODO Duplicate Parameters (prevent the creation of multiple connectivity rules with the same params),
    #[error("Connectivity rule with this name already exists!")] // To maintain compact with previous things for now
    ConflictingName, // TODO remove this error
}
