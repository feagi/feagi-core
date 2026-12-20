use crate::genome_worker::genome_server::requests::categories::prelude::*;
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryResponder, FeagiRequestCategory};
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::data::genomes::designer::GenomeDesigner;
use crate::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierBase64};
use crate::basis::cortical_mapping::voxel_to_voxel::container::CorticalMappingVoxelToVoxelContainer;
use crate::basis::cortical_mapping::voxel_to_voxel::CorticalMappingVoxelToVoxelIdentifier;
use feagi_basis::quantization::quantizable::QuantizedDecimalTrait;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{PlasticityMode, SMV2VPlasticQuantEnum};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisGeneratorTag;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use std::collections::HashSet;

pub(crate) async fn cortical_mapping_response<FIQ: FeagiIndexQuantization>(
    responder: &FeagiCategoryResponder<CorticalMappingRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    graph: &mut GenomeDesigner<FIQ>
) -> bool {

    responder.try_process_next(
        async | request: CorticalMappingRequests | {
            match &request {
                CorticalMappingRequests::Nothing => {
                    CorticalMappingResponses::Nothing
                }
                CorticalMappingRequests::ReadMapping(m) => {
                    // The same rules as CreateMappingProperties, but untyped
                    let Some(source) = find_cortical_id(graph, &m.src_cortical_area) else {
                        return CorticalMappingResponses::ReadMapping(Err(ReadMappingFeagiRequestMessageError::CorticalAreaNotFound));
                    };
                    let connections = mapping_rules(graph, source, &m.dst_cortical_area)
                        .and_then(|rules| rules.iter().map(|rule| serde_json::to_value(rule).ok()).collect());

                    match connections {
                        Some(connections) => CorticalMappingResponses::ReadMapping(Ok(ReadMappingFeagiRequestMessageResponse { connections })),
                        None => CorticalMappingResponses::ReadMapping(Err(ReadMappingFeagiRequestMessageError::InvalidStoredRule)),
                    }
                }
                CorticalMappingRequests::ReadMappingList(_) => {
                    let mut mappings: Vec<[CorticalIdentifierBase64; 2]> = graph.get_mappings_voxel_to_voxel().keys()
                        .map(|id| [id.source.to_base_64(), id.destination.to_base_64()])
                        .collect();
                    mappings.sort_by(|a, b| a.each_ref().map(|id| id.as_str()).cmp(&b.each_ref().map(|id| id.as_str())));

                    CorticalMappingResponses::ReadMappingList(Ok(ReadMappingListFeagiRequestMessageResponse { mappings }))
                }
                CorticalMappingRequests::CreateMappingProperties(m) => {
                    // Really a read, despite being a POST
                    let Some(source) = find_cortical_id(graph, &m.src_cortical_area) else {
                        return CorticalMappingResponses::CreateMappingProperties(Err(CreateMappingPropertiesFeagiRequestMessageError::CorticalAreaNotFound));
                    };

                    match mapping_rules(graph, source, &m.dst_cortical_area) {
                        Some(rules) => CorticalMappingResponses::CreateMappingProperties(Ok(CreateMappingPropertiesFeagiRequestMessageResponse { rules })),
                        None => CorticalMappingResponses::CreateMappingProperties(Err(CreateMappingPropertiesFeagiRequestMessageError::InvalidStoredRule)),
                    }
                }
                CorticalMappingRequests::CreateAfferents(m) => {
                    let Some((_, context)) = find_cortical_id(graph, &m.cortical_area).and_then(|id| graph.get_cortical_area(&id)) else {
                        return CorticalMappingResponses::CreateAfferents(Err(CreateAfferentsFeagiRequestMessageError::CorticalAreaNotFound));
                    };

                    CorticalMappingResponses::CreateAfferents(Ok(CreateAfferentsFeagiRequestMessageResponse {
                        cortical_areas: sorted_base_64(&context.incoming_mappings),
                    }))
                }
                CorticalMappingRequests::CreateEfferents(m) => {
                    let Some((_, context)) = find_cortical_id(graph, &m.cortical_area).and_then(|id| graph.get_cortical_area(&id)) else {
                        return CorticalMappingResponses::CreateEfferents(Err(CreateEfferentsFeagiRequestMessageError::CorticalAreaNotFound));
                    };

                    CorticalMappingResponses::CreateEfferents(Ok(CreateEfferentsFeagiRequestMessageResponse {
                        cortical_areas: sorted_base_64(&context.outgoing_mappings),
                    }))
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

/// The ID of the cortical area in the genome with the given base64 text. Compares text instead of
/// parsing it, as the ID of power cannot be parsed back yet
pub(super) fn find_cortical_id<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, id: &CorticalIdentifierBase64) -> Option<CorticalIdentifier> {
    graph.get_cortical_areas().keys().find(|area_id| area_id.to_base_64() == *id).copied()
}

fn sorted_base_64(ids: &HashSet<CorticalIdentifier>) -> Vec<CorticalIdentifierBase64> {
    let mut ids: Vec<CorticalIdentifierBase64> = ids.iter().map(|id| id.to_base_64()).collect();
    ids.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    ids
}

/// Every rule mapping the source area to the destination area, sorted by name. Empty if they are
/// not mapped, and None if a mapping entry uses a connectivity rule that does not exist
fn mapping_rules<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    source: CorticalIdentifier,
    destination: &CorticalIdentifierBase64,
) -> Option<Vec<MappingRule>> {
    let Some(destination) = find_cortical_id(graph, destination) else {
        return Some(Vec::new());
    };
    let Some((mapping, _)) = graph.get_mappings_voxel_to_voxel().get(&CorticalMappingVoxelToVoxelIdentifier { source, destination }) else {
        return Some(Vec::new());
    };

    rules_of_mapping(graph, mapping)
}

/// Every rule of a mapping, sorted by name. None if a mapping entry uses a connectivity rule that
/// does not exist
pub(super) fn rules_of_mapping<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    mapping: &CorticalMappingVoxelToVoxelContainer<FIQ, SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>,
) -> Option<Vec<MappingRule>> {
    let mut rules = mapping.get_mappings().values()
        .map(|entry| {
            let (rule, _) = graph.get_connectivity_rules().get(&entry.connectivity_rule_id())?;
            Some(mapping_rule(rule.get_name().to_string(), entry.synapse_model_parameters()))
        })
        .collect::<Option<Vec<MappingRule>>>()?;
    rules.sort_by(|a, b| a.morphology_id.cmp(&b.morphology_id));
    Some(rules)
}

/// A mapping entry as BV expects it. Scaling and delays do not exist in this genome yet, so they are
/// given as having no effect
fn mapping_rule<FIQ: FeagiIndexQuantization>(
    morphology_id: String,
    synaptogenesis: &SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>,
) -> MappingRule {
    let without_plasticity = |multiplier: f32| MappingRule {
        morphology_id,
        morphology_scalar: [1, 1, 1],
        post_synaptic_current_multiplier: multiplier,
        plasticity_flag: false,
        plasticity_constant: 0,
        ltp_multiplier: 0,
        ltd_multiplier: 0,
        plasticity_window: 0,
        synaptic_delay_bursts: 1,
        plasticity_mode: None,
        eligibility_decay_bursts: None,
        reward_source_area: None,
        punishment_source_area: None,
        max_weight: None,
        plasticity_eta: None,
    };

    match synaptogenesis {
        SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator)) => {
            without_plasticity(generator.axon_bundle_properties().multiplier.quant_to_f32())
        }
        // TODO the other settings of learning. No genome can be given synapses that learn before they can be
        //  saved, which settles how they are put
        SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)) => {
            let properties = generator.axon_bundle_properties();
            MappingRule {
                plasticity_flag: properties.mode != PlasticityMode::Off,
                ..without_plasticity(if properties.is_inhibitory { -properties.start_weight } else { properties.start_weight })
            }
        }
    }
}
