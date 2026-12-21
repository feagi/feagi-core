use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::genome_worker::genome_server::requests::categories::prelude::*;
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryResponder, FeagiRequestCategory};
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::data::genomes::designer::{DeleteMappingError, GenomeDesigner, NewMappingRule, ReplaceMappingError};
use crate::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::ConnectivityRuleIdentifier;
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
                CorticalMappingRequests::EditMappingProperties(m) => {
                    CorticalMappingResponses::EditMappingProperties(edit_mapping_properties(graph, m).await)
                }
                CorticalMappingRequests::EditMapping(_) => {
                    CorticalMappingRequestCategory::not_implemented_response(&request)
                }
                CorticalMappingRequests::DeleteMapping(m) => {
                    CorticalMappingResponses::DeleteMapping(delete_mapping(graph, m).await)
                }
            }
        }
    ).await.is_ok()
}

/// Deletes the mapping from one area to another. A pair with no mapping is answered as a deleted one, as the old core does: it
/// replaced the rules of the pair with none, and an equal list changed nothing
async fn delete_mapping<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    request: &DeleteMappingFeagiRequestMessage,
) -> Result<DeleteMappingFeagiRequestMessageResponse, DeleteMappingFeagiRequestMessageError> {
    use DeleteMappingFeagiRequestMessageError as Error;
    let source = find_cortical_id(graph, &request.src_cortical_area).ok_or(Error::CorticalAreaNotFound)?;
    let destination = find_cortical_id(graph, &request.dst_cortical_area).ok_or(Error::CorticalAreaNotFound)?;
    // The only conflict this call declares. A memory input, a connectome that refuses and one that is damaged all stop the deletion
    graph.delete_mapping(source, destination).await.map_err(|error| match error {
        DeleteMappingError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
        DeleteMappingError::MemoryInputNotEditable { .. }
        | DeleteMappingError::EngineRefusedRemoval { .. }
        | DeleteMappingError::EngineDamaged
        | DeleteMappingError::Connectome(_) => Error::MappingConflict,
    })?;
    Ok(DeleteMappingFeagiRequestMessageResponse {
        message: format!("Cortical mapping deleted from {} to {}", request.src_cortical_area.as_str(), request.dst_cortical_area.as_str()),
        src_cortical_area: request.src_cortical_area,
        dst_cortical_area: request.dst_cortical_area,
        synapse_count: 0,
    })
}

/// Replaces the rules from one area to another. What the genome can't hold yet is refused with an error that names the field, and the
/// values BV sends by default are accepted: the plasticity numbers beside `plasticity_flag: false` have no effect and are not kept
async fn edit_mapping_properties<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    request: &EditMappingPropertiesFeagiRequestMessage,
) -> Result<EditMappingPropertiesFeagiRequestMessageResponse, EditMappingPropertiesFeagiRequestMessageError> {
    use EditMappingPropertiesFeagiRequestMessageError as Error;
    let source = find_cortical_id(graph, &request.src_cortical_area).ok_or(Error::CorticalAreaNotFound)?;
    let destination = find_cortical_id(graph, &request.dst_cortical_area).ok_or(Error::CorticalAreaNotFound)?;
    let rules = request.mapping_string.iter().map(|rule| new_mapping_rule(graph, rule)).collect::<Result<Vec<NewMappingRule>, Error>>()?;
    graph.replace_mapping(source, destination, &rules).await.map_err(|error| match error {
        ReplaceMappingError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
        // Memory inputs can't be edited yet, and the rest can't be made from the rules asked
        ReplaceMappingError::MemoryInputNotEditable { .. }
        | ReplaceMappingError::NotVoxelArea(_)
        | ReplaceMappingError::UnknownRule(_)
        | ReplaceMappingError::RuleCannotSpawnMapper(_)
        | ReplaceMappingError::TooManySynapses(_)
        | ReplaceMappingError::MultiplierNotFinite => Error::InvalidMapping,
        ReplaceMappingError::StoredConnectionLearns { .. } => Error::UnsupportedPlasticity,
        ReplaceMappingError::EngineRefusedRemoval { .. }
        | ReplaceMappingError::EngineDamaged
        | ReplaceMappingError::AddRefused(_)
        | ReplaceMappingError::Connectome(_) => Error::MappingConflict,
    })?;
    Ok(EditMappingPropertiesFeagiRequestMessageResponse {
        message: format!(
            "Cortical mapping properties updated successfully from {} to {}",
            request.src_cortical_area.as_str(),
            request.dst_cortical_area.as_str()
        ),
        synapse_count: graph.mapping_synapse_count(source, destination),
        src_region: None,
        dst_region: None,
    })
}

/// The one place that decides whether a synaptic delay is accepted: from 1, the shortest, to the longest a `SynapticDelay` holds
fn check_synaptic_delay(delay_bursts: u64) -> Result<SynapticDelay, EditMappingPropertiesFeagiRequestMessageError> {
    u8::try_from(delay_bursts)
        .ok()
        .and_then(|bursts| SynapticDelay::new(bursts).ok())
        .ok_or(EditMappingPropertiesFeagiRequestMessageError::UnsupportedSynapticDelay)
}

/// A rule of the request as the genome holds it: the connectivity rule named by `morphology_id`, and the multiplier with its sign. Each
/// field the genome can't hold is refused by name, the more exact reason of learning first
fn new_mapping_rule<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    rule: &MappingRule,
) -> Result<NewMappingRule, EditMappingPropertiesFeagiRequestMessageError> {
    use EditMappingPropertiesFeagiRequestMessageError as Error;
    let delay = check_synaptic_delay(rule.synaptic_delay_bursts)?;
    if rule.modulators.as_ref().is_some_and(|modulators| !modulators.is_empty()) {
        return Err(Error::UnsupportedModulators);
    }
    if rule.morphology_scalar != [1, 1, 1] {
        return Err(Error::UnsupportedMorphologyScalar);
    }
    if rule.reward_source_area.is_some() || rule.punishment_source_area.is_some() {
        return Err(Error::UnsupportedRewardSource);
    }
    let mode = rule.plasticity_mode.as_deref().map(str::to_ascii_lowercase);
    if mode.as_deref() == Some("rstdp") {
        return Err(Error::UnsupportedRewardGatedPlasticity);
    }
    if rule.plasticity_flag || mode.as_deref().is_some_and(|mode| mode != "off") {
        return Err(Error::UnsupportedPlasticity);
    }
    if !rule.post_synaptic_current_multiplier.is_finite() {
        return Err(Error::InvalidMapping);
    }
    // The inverse of what the read does: the name of the rule is the morphology_id
    let identifier: ConnectivityRuleIdentifier =
        graph.get_connectivity_rules().iter().find(|(_, (container, _))| container.get_name() == rule.morphology_id).map(|(id, _)| *id).ok_or(Error::InvalidMapping)?;
    Ok(NewMappingRule { rule: identifier, multiplier: rule.post_synaptic_current_multiplier, delay })
}

/// The ID of the cortical area in the genome with the given base64 text
pub(super) fn find_cortical_id<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, id: &CorticalIdentifierBase64) -> Option<CorticalIdentifier> {
    let id = CorticalIdentifier::from(*id);
    graph.get_cortical_areas().contains_key(&id).then_some(id)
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
            Some(mapping_rule(rule.get_name().to_string(), entry.synapse_model_parameters(), entry.delay()))
        })
        .collect::<Option<Vec<MappingRule>>>()?;
    rules.sort_by(|a, b| a.morphology_id.cmp(&b.morphology_id));
    Some(rules)
}

/// A mapping entry as BV expects it. Scaling does not exist in this genome yet, so it is given as
/// having no effect
fn mapping_rule<FIQ: FeagiIndexQuantization>(
    morphology_id: String,
    synaptogenesis: &SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>,
    delay: SynapticDelay,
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
        synaptic_delay_bursts: u64::from(delay.bursts()),
        modulators: None,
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
