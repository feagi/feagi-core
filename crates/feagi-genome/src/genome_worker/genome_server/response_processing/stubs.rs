//! Answers the calls of the old interface that did nothing. One module for each category, as their messages share names

pub(crate) mod neuroplasticity {
    use crate::genome_worker::genome_server::requests::categories::neuroplasticity::*;
    use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryResponder, FeagiRequestCategory};
    use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend as Channels;

    pub(crate) async fn neuroplasticity_response(responder: &FeagiCategoryResponder<NeuroplasticityRequestCategory, Channels>) -> bool {
        responder
            .try_process_next(async |request: NeuroplasticityRequests| NeuroplasticityRequestCategory::not_implemented_response(&request))
            .await
            .is_ok()
    }
}

pub(crate) mod feagi_genome {
    use crate::genome_worker::genome_server::requests::categories::genome::{
        CreateAppendFeagiRequestMessageResponse, FeagiGenomeRequestCategory, FeagiGenomeRequests, FeagiGenomeResponses,
    };
    use crate::genome_worker::genome_server::requests::categories::stub_errors::LegacyStubError;
    use feagi_basis::feagi_message::request::feagi_request_message_category::FeagiCategoryResponder;
    use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend as Channels;

    pub(crate) async fn feagi_genome_response(responder: &FeagiCategoryResponder<FeagiGenomeRequestCategory, Channels>) -> bool {
        responder
            .try_process_next(async |request: FeagiGenomeRequests| match &request {
                FeagiGenomeRequests::Nothing => FeagiGenomeResponses::Nothing,
                FeagiGenomeRequests::CreateAppend(_) => {
                    FeagiGenomeResponses::CreateAppend(Err::<CreateAppendFeagiRequestMessageResponse, _>(LegacyStubError::NotYetImplemented))
                }
            })
            .await
            .is_ok()
    }
}
