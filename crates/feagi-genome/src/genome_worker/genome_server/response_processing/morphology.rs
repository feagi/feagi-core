use crate::genome_worker::genome_server::requests::categories::prelude::*;
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryResponder, FeagiRequestCategory};
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use std::collections::HashMap;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::ConnectivityRuleContainerEnum;
use crate::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::ConnectivityRuleContainerVoxelToVoxelEnum;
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

                    let mut morphology_names: Vec<String> = graph.get_connectivity_rules().values().map(
                        |(container, context) | {
                            container.get_metadata().name.clone()
                        }
                    ).collect();
                    morphology_names.sort(); // Expected in alphabetical order

                    MorphologyResponses::ReadMorphologyList(Ok(
                        ReadMorphologyListFeagiRequestMessageResponse {
                            morphology_list: morphology_names,
                        }
                    ))
                }
                MorphologyRequests::ReadMorphologyTypes(_) => {

                    // The legacy morphology types, this is constant
                    MorphologyResponses::ReadMorphologyTypes(Ok(ReadMorphologyTypesFeagiRequestMessageResponse {
                        types: vec![
                            "vectors".to_string(),
                            "patterns".to_string(),
                            "functions".to_string(),
                            "composite".to_string()
                        ],
                    }))
                }
                MorphologyRequests::ReadListTypes(_) => {

                    let mut types: HashMap<String, Vec<String>> = HashMap::new();
                    for (rule, _) in graph.connectivity_rules.values() {
                        let def = morphology_definition(rule);
                        types.entry(def.morphology_type).or_default().push(def.name);
                    }
                    for names in types.values_mut() {
                        names.sort();
                    }

                    MorphologyResponses::ReadListTypes(Ok(ReadListTypesFeagiRequestMessageResponse {
                        types,
                    }))
                }
                MorphologyRequests::ReadMorphologies(_) => {

                    // Yes this is a bit cursed, but bv takes this in a very different context

                    let mut morphologies: HashMap<String, MorphologyDefinition> = HashMap::new();

                    for (rule, _) in graph.connectivity_rules.values() {

                        let def = morphology_definition(rule);

                        morphologies.insert(def.name.clone(), def);

                    }
                    
                    MorphologyResponses::ReadMorphologies(Ok(ReadMorphologiesFeagiRequestMessageResponse {
                        morphologies
                    }))

                }
                MorphologyRequests::ReadInfo(m) => {

                    match find_morphology_definition(graph, &m.morphology_id) {
                        Some(def) => MorphologyResponses::ReadInfo(Ok(ReadInfoFeagiRequestMessageResponse {
                            morphology_name: def.name,
                            r#type: def.morphology_type,
                            class: def.class,
                            parameters: serde_json::to_value(&def.parameters).unwrap_or(serde_json::Value::Null),
                            source: def.source,
                        })),
                        None => MorphologyResponses::ReadInfo(Err(ReadInfoFeagiRequestMessageError::MorphologyNotFound)),
                    }
                }
                MorphologyRequests::CreateMorphology(_) => {
                    MorphologyRequestCategory::not_implemented_response(&request)
                }
                MorphologyRequests::CreateMorphologyProperties(m) => {

                    // Same as ReadInfo, but the name comes in the payload
                    match find_morphology_definition(graph, &m.morphology_name) {
                        Some(def) => MorphologyResponses::CreateMorphologyProperties(Ok(CreateMorphologyPropertiesFeagiRequestMessageResponse {
                            morphology_name: def.name,
                            r#type: def.morphology_type,
                            class: def.class,
                            parameters: serde_json::to_value(&def.parameters).unwrap_or(serde_json::Value::Null),
                            source: def.source,
                        })),
                        None => MorphologyResponses::CreateMorphologyProperties(Err(CreateMorphologyPropertiesFeagiRequestMessageError::MorphologyNotFound)),
                    }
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

/// How BV sees a connectivity rule, as one of its morphologies
fn morphology_definition<FIQ: FeagiIndexQuantization>(rule: &ConnectivityRuleContainerEnum<FIQ>) -> MorphologyDefinition {
    match rule {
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
                ConnectivityRuleContainerVoxelToVoxelEnum::Vector(r) => {
                    MorphologyDefinition {
                        name: r.get_metadata().name.clone(),
                        morphology_type: "vector".to_string(),
                        class: "core".to_string(),
                        parameters: MorphologyDefinitionParameters::Functions(),
                        source: "genome".to_string(),
                    }
                }
                ConnectivityRuleContainerVoxelToVoxelEnum::Pattern(r) => {
                    MorphologyDefinition {
                        name: r.get_metadata().name.clone(),
                        morphology_type: "pattern".to_string(),
                        class: "core".to_string(),
                        parameters: MorphologyDefinitionParameters::Functions(),
                        source: "genome".to_string(),
                    }
                }
                ConnectivityRuleContainerVoxelToVoxelEnum::KnownList(r) => {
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
    }
}

/// The definition of the morphology of the given name, if there is one
fn find_morphology_definition<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, morphology_name: &str) -> Option<MorphologyDefinition> {
    graph.connectivity_rules.values()
        .find(|(rule, _)| rule.get_metadata().name == morphology_name)
        .map(|(rule, _)| morphology_definition(rule))
}
