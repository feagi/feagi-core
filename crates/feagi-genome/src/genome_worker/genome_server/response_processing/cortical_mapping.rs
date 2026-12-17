use crate::genome_worker::genome_server::requests::categories::prelude::*;
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryResponder, FeagiRequestCategory};
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::data::genomes::designer::GenomeDesigner;

pub(crate) async fn cortical_mapping_response<FIQ: FeagiIndexQuantization>(
    responder: &FeagiCategoryResponder<CorticalMappingRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    _graph: &mut GenomeDesigner<FIQ>
) -> bool {

    responder.try_process_next(
        async | request: CorticalMappingRequests | {
            match &request {
                CorticalMappingRequests::Nothing => {
                    CorticalMappingResponses::Nothing
                }
                CorticalMappingRequests::ReadMapping(_) => {
                    CorticalMappingRequestCategory::not_implemented_response(&request)
                }
                CorticalMappingRequests::ReadMappingList(_) => {
                    CorticalMappingRequestCategory::not_implemented_response(&request)
                }
                CorticalMappingRequests::CreateMappingProperties(_) => {
                    CorticalMappingRequestCategory::not_implemented_response(&request)
                }
                CorticalMappingRequests::CreateAfferents(_) => {
                    CorticalMappingRequestCategory::not_implemented_response(&request)
                }
                CorticalMappingRequests::CreateEfferents(_) => {
                    CorticalMappingRequestCategory::not_implemented_response(&request)
                }
                CorticalMappingRequests::CreateBatchUpdate(_) => {
                    CorticalMappingRequestCategory::not_implemented_response(&request)
                }
                CorticalMappingRequests::CreateMapping(_) => {
                    CorticalMappingRequestCategory::not_implemented_response(&request)
                }
                CorticalMappingRequests::EditMappingProperties(_) => {
                    CorticalMappingRequestCategory::not_implemented_response(&request)
                }
                CorticalMappingRequests::EditMapping(_) => {
                    CorticalMappingRequestCategory::not_implemented_response(&request)
                }
                CorticalMappingRequests::DeleteMapping(_) => {
                    CorticalMappingRequestCategory::not_implemented_response(&request)
                }
            }
        }
    ).await.is_ok()
}
