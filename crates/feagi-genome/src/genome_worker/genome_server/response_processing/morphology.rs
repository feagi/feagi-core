use crate::genome_worker::genome_server::requests::categories::prelude::*;
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryResponder, FeagiRequestCategory};
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use std::collections::HashMap;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::connectivity_rule::{ConnectivityRuleEnum, InnateConnectivityRuleType};
use crate::basis::connectivity_rule::voxel_to_voxel::all_to_all::ConnectivityRuleVoxelAllToAll;
use crate::basis::connectivity_rule::voxel_to_voxel::ConnectivityRuleVoxelToVoxelEnum;
use crate::data::genomes::designer::GenomeDesigner;

pub(crate) async fn morphology_response<FIQ: FeagiIndexQuantization>(
    responder: &FeagiCategoryResponder<MorphologyRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    graph:  &mut GenomeDesigner<FIQ>
) -> bool {

    responder.try_process_next(
        async | request: MorphologyRequests | {
           match &request {
                MorphologyRequests::Nothing => {
                    MorphologyResponses::Nothing
                }
                MorphologyRequests::ReadMorphologyList(_) => {

                    //let morphology_names = graph.

                    // BV has no concept of innate connectivity rules, so we need to define them explicitly
                    let morphology_names: Vec<String> = vec![
                        ConnectivityRuleVoxelAllToAll::get_metadata().name,
                    ];

                    MorphologyResponses::ReadMorphologyList(Ok(
                        ReadMorphologyListFeagiRequestMessageResponse {
                            morphology_list: morphology_names,
                        }
                    ))
                }
                MorphologyRequests::ReadMorphologyTypes(_) => {
                    MorphologyRequestCategory::not_implemented_response(&request)
                }
                MorphologyRequests::ReadListTypes(_) => {
                    MorphologyRequestCategory::not_implemented_response(&request)
                }
                MorphologyRequests::ReadMorphologies(_) => {

                    MorphologyResponses::ReadMorphologies(Ok(ReadMorphologiesFeagiRequestMessageResponse {
                        morphologies: HashMap::new(),
                    }))



                }
                MorphologyRequests::ReadInfo(_) => {
                    MorphologyRequestCategory::not_implemented_response(&request)
                }
                MorphologyRequests::CreateMorphology(_) => {
                    MorphologyRequestCategory::not_implemented_response(&request)
                }
                MorphologyRequests::CreateMorphologyProperties(_) => {
                    MorphologyRequestCategory::not_implemented_response(&request)
                }
                MorphologyRequests::CreateMorphologyUsage(_) => {
                    MorphologyRequestCategory::not_implemented_response(&request)
                }
                MorphologyRequests::EditMorphology(_) => {
                    MorphologyRequestCategory::not_implemented_response(&request)
                }
                MorphologyRequests::EditRename(_) => {
                    MorphologyRequestCategory::not_implemented_response(&request)
                }
                MorphologyRequests::DeleteMorphology(_) => {
                    MorphologyRequestCategory::not_implemented_response(&request)
                }
                MorphologyRequests::DeleteDelete(_) => {
                    MorphologyRequestCategory::not_implemented_response(&request)
                }
            }
        }
    ).await.is_ok()
}
