use crate::genome_worker::genome_server::requests::categories::prelude::*;
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryResponder, FeagiRequestCategory};
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use std::collections::HashMap;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::connectivity_rule::ConnectivityRuleContainerEnum;
use crate::basis::connectivity_rule::voxel_to_voxel::ConnectivityRuleContainerVoxelToVoxelEnum;
use crate::data::genomes::designer::GenomeDesigner;
use crate::data::genomes::Genome;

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

                    let morphology_names: Vec<String> = graph.get_connectivity_rules().values().map(
                        |(container, context) | {
                            container.get_metadata().name.clone()
                        }
                    ).collect();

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

                    // Yes this is a bit cursed, but bv takes this in a very different context

                    let mut morphologies: HashMap<String, MorphologyDefinition> = HashMap::new();

                    for (rule, _) in graph.connectivity_rules.values() {

                        let def = match rule {
                            ConnectivityRuleContainerEnum::VoxelToVoxel(voxel) => {
                                match voxel {
                                    ConnectivityRuleContainerVoxelToVoxelEnum::AllToAll(r) => {
                                        MorphologyDefinition {
                                            name: r.get_metadata().name.clone(),
                                            morphology_type: "functions".to_string(),
                                            class: "core".to_string(),
                                            parameters: MorphologyDefinitionParameters::Functions(),
                                            source: "genome".to_string(),
                                        }
                                    }
                                    ConnectivityRuleContainerVoxelToVoxelEnum::AllToVoxel(r) => {
                                        MorphologyDefinition {
                                            name: r.get_metadata().name.clone(),
                                            morphology_type: "functions".to_string(),
                                            class: "core".to_string(),
                                            parameters: MorphologyDefinitionParameters::Functions(),
                                            source: "genome".to_string(),
                                        }
                                    }
                                    ConnectivityRuleContainerVoxelToVoxelEnum::SingleVoxel(r) => {
                                        MorphologyDefinition {
                                            name: r.get_metadata().name.clone(),
                                            morphology_type: "functions".to_string(),
                                            class: "core".to_string(),
                                            parameters: MorphologyDefinitionParameters::Functions(),
                                            source: "genome".to_string(),
                                        }
                                    }
                                    ConnectivityRuleContainerVoxelToVoxelEnum::VoxelToAll(r) => {
                                        MorphologyDefinition {
                                            name: r.get_metadata().name.clone(),
                                            morphology_type: "functions".to_string(),
                                            class: "core".to_string(),
                                            parameters: MorphologyDefinitionParameters::Functions(),
                                            source: "genome".to_string(),
                                        }
                                    }
                                }
                            }
                        };

                        morphologies.insert(def.name.clone(), def);

                    }
                    
                    MorphologyResponses::ReadMorphologies(Ok(ReadMorphologiesFeagiRequestMessageResponse {
                        morphologies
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
