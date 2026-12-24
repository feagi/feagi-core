use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::genome_worker::genome_server::requests::categories::prelude::*;
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryResponder, FeagiRequestCategory};
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::data::genomes::designer::{DeleteMappingError, GenomeDesigner, MappingApplied, NewMappingKind, NewMappingRule, ReplaceMappingError};
use crate::data::genomes::legacy_plastic_bridge::{plastic_properties_from_legacy_numbers, LegacyPlasticNumbers, LegacyPlasticNumbersError};
use feagi_connectome::connectome_basis::synapse_models::plasticity::{OneSidedFiring, PlasticityWindow};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticDataAxonBundleProperties;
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
use crate::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::basis::cortical_area::CorticalSubType;
use super::cortical_area::modulators_without_driver;
use super::recording::{record_mapping, rules_now};
use crate::genome_worker::genome_server::change_log::ChangeLog;
use super::legacy_rule_names;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_connectome::connectome_basis::neuron_layout::CorticalLayoutContextEnum;
use super::learning::{mapping_frozen, reset_mapping_weights, set_mapping_frozen};
use super::learned_rule::{edit_learned_mapping, is_learned_edit, learned_pairs, learned_rule, settings_error};
use super::memory_rule::{create_memory_input, memory_input_pairs, memory_input_rule, MEMORY_INPUT_RULE};
use std::collections::{BTreeMap, HashSet};
use crate::basis::modulator::ModulatorID;
use crate::data::containers::modulator::ModulatorListError;

pub(crate) async fn cortical_mapping_response<FIQ: FeagiIndexQuantization>(
    responder: &FeagiCategoryResponder<CorticalMappingRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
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
                        .map(|id| (id.source, id.destination))
                        .chain(memory_input_pairs(graph))
                        .chain(learned_pairs(graph))
                        .map(|(source, destination)| [source.to_base_64(), destination.to_base_64()])
                        .collect();
                    mappings.sort_by(|a, b| a.each_ref().map(|id| id.as_str()).cmp(&b.each_ref().map(|id| id.as_str())));
                    // Two areas can have both a memory input or its playback and a learned mapping
                    mappings.dedup();

                    CorticalMappingResponses::ReadMappingList(Ok(ReadMappingListFeagiRequestMessageResponse { mappings }))
                }
                CorticalMappingRequests::ReadRuleSchema(_) => {
                    CorticalMappingResponses::ReadRuleSchema(Ok(ReadRuleSchemaFeagiRequestMessageResponse { fields: rule_schema() }))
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
                    CorticalMappingResponses::CreateBatchUpdate(Ok(CreateBatchUpdateFeagiRequestMessageResponse { message: "Batch update not yet implemented".to_string(), updated_count: 0 }))
                }
                CorticalMappingRequests::CreateMapping(_) => {
                    CorticalMappingResponses::CreateMapping(Ok(CreateMappingFeagiRequestMessageResponse { message: "Not yet implemented".to_string() }))
                }
                CorticalMappingRequests::EditMappingProperties(m) => {
                    CorticalMappingResponses::EditMappingProperties(edit_and_record(graph, changes, m, None).await)
                }
                CorticalMappingRequests::EditMapping(_) => {
                    CorticalMappingResponses::EditMapping(Ok(EditMappingFeagiRequestMessageResponse { message: "Not yet implemented".to_string() }))
                }
                CorticalMappingRequests::ReadPlasticityFrozen(m) => CorticalMappingResponses::ReadPlasticityFrozen(mapping_frozen(graph, m).await),
                CorticalMappingRequests::EditPlasticityFrozen(m) => CorticalMappingResponses::EditPlasticityFrozen(set_mapping_frozen(graph, m).await),
                CorticalMappingRequests::EditResetMappingWeights(m) => CorticalMappingResponses::EditResetMappingWeights(reset_mapping_weights(graph, m).await),
                CorticalMappingRequests::DeleteMapping(m) => {
                    CorticalMappingResponses::DeleteMapping(delete_and_record(graph, changes, m).await)
                }
            }
        }
    ).await.is_ok()
}

pub(super) async fn edit_and_record<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    request: &EditMappingPropertiesFeagiRequestMessage,
    twin: Option<CorticalIdentifier>,
) -> Result<EditMappingPropertiesFeagiRequestMessageResponse, EditMappingPropertiesFeagiRequestMessageError> {
    let pair = find_cortical_id(graph, &request.src_cortical_area).zip(find_cortical_id(graph, &request.dst_cortical_area));
    let before = pair.map(|(source, destination)| rules_now(graph, source, destination)).unwrap_or_default();
    let result = edit_mapping_properties(graph, request, twin).await;
    if let Some((source, destination)) = pair {
        // A call that fails half way, as when the connectome stops, may have changed the rules
        if result.is_ok() || rules_now(graph, source, destination) != before {
            record_mapping(graph, changes, None, source, destination, before);
        }
    }
    result
}

pub(super) async fn delete_and_record<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    request: &DeleteMappingFeagiRequestMessage,
) -> Result<DeleteMappingFeagiRequestMessageResponse, DeleteMappingFeagiRequestMessageError> {
    let pair = find_cortical_id(graph, &request.src_cortical_area).zip(find_cortical_id(graph, &request.dst_cortical_area));
    let before = pair.map(|(source, destination)| rules_now(graph, source, destination)).unwrap_or_default();
    let result = delete_mapping(graph, request).await;
    if let Some((source, destination)) = pair {
        // A call that fails half way, as when the connectome stops, may have changed the rules
        if result.is_ok() || rules_now(graph, source, destination) != before {
            record_mapping(graph, changes, None, source, destination, before);
        }
    }
    result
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
    let watching = graph.modulators_with_a_driver();
    // The only conflict this call declares. A playback, a twin in use, a connectome that refuses and one that is damaged all stop the deletion
    graph.delete_mapping(source, destination).await.map_err(|error| match error {
        DeleteMappingError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
        DeleteMappingError::MemoryInputNotEditable { .. }
        | DeleteMappingError::TwinUsedByAgent(_)
        | DeleteMappingError::TwinRefusedRemoval(_)
        | DeleteMappingError::EngineRefusedRemoval { .. }
        | DeleteMappingError::EngineDamaged
        | DeleteMappingError::Connectome(_) => Error::MappingConflict,
    })?;
    Ok(DeleteMappingFeagiRequestMessageResponse {
        message: format!("Cortical mapping deleted from {} to {}", request.src_cortical_area.as_str(), request.dst_cortical_area.as_str()),
        src_cortical_area: request.src_cortical_area,
        dst_cortical_area: request.dst_cortical_area,
        synapse_count: 0,
        modulators_without_driver: modulators_without_driver(graph, &graph.without_driver_among(&watching)),
    })
}

/// Replaces the rules from one area to another. What the genome can't hold yet is refused with an error that names the field, and the
/// values BV sends by default are accepted: the plasticity numbers beside `plasticity_flag: false` have no effect and are not kept
async fn edit_mapping_properties<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    request: &EditMappingPropertiesFeagiRequestMessage,
    twin: Option<CorticalIdentifier>,
) -> Result<EditMappingPropertiesFeagiRequestMessageResponse, EditMappingPropertiesFeagiRequestMessageError> {
    use EditMappingPropertiesFeagiRequestMessageError as Error;
    let source = find_cortical_id(graph, &request.src_cortical_area).ok_or(Error::CorticalAreaNotFound)?;
    let destination = find_cortical_id(graph, &request.dst_cortical_area).ok_or(Error::CorticalAreaNotFound)?;
    if is_learned_edit(graph, source, destination, &request.mapping_string) {
        let applied = edit_learned_mapping(graph, source, destination, &request.mapping_string).await?;
        return Ok(edited_mapping(graph, request, source, destination, applied));
    }
    // A memory area takes no other rule here
    if CSTProcessingMemory::owns_cortical_identifier(&destination) && request.mapping_string.iter().any(|rule| rule.morphology_id == MEMORY_INPUT_RULE) {
        let applied = create_memory_input(graph, source, destination, &request.mapping_string, twin).await?;
        return Ok(edited_mapping(graph, request, source, destination, applied));
    }
    let rules = request.mapping_string.iter().map(|rule| new_mapping_rule(graph, source, destination, rule)).collect::<Result<Vec<NewMappingRule>, Error>>()?;
    let applied = graph.replace_mapping(source, destination, &rules).await.map_err(|error| match error {
        ReplaceMappingError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
        // A connection that is no mapping, and the rest can't be made from the rules asked
        ReplaceMappingError::MemoryInputNotEditable { .. }
        | ReplaceMappingError::NotVoxelArea(_)
        | ReplaceMappingError::UnknownRule(_)
        | ReplaceMappingError::RuleCannotSpawnMapper(_)
        | ReplaceMappingError::TooManySynapses(_)
        | ReplaceMappingError::MultiplierNotFinite => Error::InvalidMapping,
        ReplaceMappingError::PlasticSettings(error) => settings_error(error),
        ReplaceMappingError::Modulators(error) => modulator_list_error(error),
        ReplaceMappingError::LearningIntoRewardDriver(_) => Error::LearningIntoRewardDriver,
        ReplaceMappingError::EngineRefusedRemoval { .. }
        | ReplaceMappingError::TwinUsedByAgent(_)
        | ReplaceMappingError::TwinRefusedRemoval(_)
        | ReplaceMappingError::EngineDamaged
        | ReplaceMappingError::AddRefused(_)
        | ReplaceMappingError::Connectome(_) => Error::MappingConflict,
        ReplaceMappingError::BoardRule(refused) => Error::BoardRule(refused.0),
    })?;
    Ok(edited_mapping(graph, request, source, destination, applied))
}

fn edited_mapping<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    request: &EditMappingPropertiesFeagiRequestMessage,
    source: CorticalIdentifier,
    destination: CorticalIdentifier,
    applied: MappingApplied,
) -> EditMappingPropertiesFeagiRequestMessageResponse {
    EditMappingPropertiesFeagiRequestMessageResponse {
        message: format!(
            "Cortical mapping properties updated successfully from {} to {}",
            request.src_cortical_area.as_str(),
            request.dst_cortical_area.as_str()
        ),
        synapse_count: graph.mapping_synapse_count(source, destination),
        apply_mode: match applied {
            MappingApplied::InPlace => MappingApplyMode::InPlace,
            MappingApplied::Rebuilt => MappingApplyMode::Rebuilt,
        },
        src_region: None,
        dst_region: None,
    }
}

/// The one place that decides whether a synaptic delay is accepted: from 1, the shortest, to the longest a `SynapticDelay` holds
fn check_synaptic_delay(delay_bursts: u64) -> Result<SynapticDelay, EditMappingPropertiesFeagiRequestMessageError> {
    u8::try_from(delay_bursts)
        .ok()
        .and_then(|bursts| SynapticDelay::new(bursts).ok())
        .ok_or(EditMappingPropertiesFeagiRequestMessageError::UnsupportedSynapticDelay)
}

/// The four numbers of a rule that learns, as asked or kept
struct AskedPlasticityNumbers {
    constant: PlasticityNumber,
    ltp_multiplier: PlasticityNumber,
    ltd_multiplier: PlasticityNumber,
    window: PlasticityNumber,
}

/// The one place deciding left out constant, LTP and LTD multipliers and window: taken from the pair's stored settings, else refused.
fn plasticity_numbers_of(
    rule: &MappingRule,
    stored: Option<&SMV2VPlasticDataAxonBundleProperties>,
) -> Result<AskedPlasticityNumbers, EditMappingPropertiesFeagiRequestMessageError> {
    use EditMappingPropertiesFeagiRequestMessageError as Error;
    let kept = |asked: Option<PlasticityNumber>, from_stored: fn(&SMV2VPlasticDataAxonBundleProperties) -> i64, missing: Error| match asked {
        Some(number) => Ok(number),
        None => stored.map(|properties| PlasticityNumber::Whole(from_stored(properties))).ok_or(missing),
    };
    Ok(AskedPlasticityNumbers {
        constant: kept(rule.plasticity_constant, |properties| properties.rule.constant, Error::MissingPlasticityConstant)?,
        ltp_multiplier: kept(rule.ltp_multiplier, |properties| i64::from(properties.rule.ltp_multiplier), Error::MissingLtpMultiplier)?,
        ltd_multiplier: kept(rule.ltd_multiplier, |properties| i64::from(properties.rule.ltd_multiplier), Error::MissingLtdMultiplier)?,
        window: kept(rule.plasticity_window, |properties| i64::from(properties.rule.window.bursts()), Error::MissingPlasticityWindow)?,
    })
}

/// A request rule as the genome holds it; unsupported fields are refused by name. `plasticity_flag` decides learning: `off` learns nothing.
fn new_mapping_rule<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    source: CorticalIdentifier,
    destination: CorticalIdentifier,
    rule: &MappingRule,
) -> Result<NewMappingRule, EditMappingPropertiesFeagiRequestMessageError> {
    use EditMappingPropertiesFeagiRequestMessageError as Error;
    let (delay, mode) = asked_settings(rule)?;
    let modulators = asked_modulators(graph, rule)?;
    // The inverse of what the read does: the name of the rule is the morphology_id
    let named = graph.get_connectivity_rules().iter().find(|(_, (container, _))| container.get_name() == rule.morphology_id).map(|(id, _)| *id);
    let identifier: ConnectivityRuleIdentifier = named.or_else(|| rule_of_old_name(graph, source, destination, &rule.morphology_id)).ok_or(Error::InvalidMapping)?;
    if !rule.plasticity_flag {
        // The numbers beside a false flag have no effect and are ignored
        return Ok(NewMappingRule { modulators, ..NewMappingRule::fixed(identifier, rule.post_synaptic_current_multiplier, delay) });
    }
    let stored = graph.stored_plasticity_of_rule(source, destination, identifier);
    let properties = asked_properties(rule, mode, stored.as_ref())?;
    Ok(NewMappingRule { rule: identifier, kind: NewMappingKind::Learning(properties), delay, modulators })
}

/// The built in rule the old core had under this name, if it connects these two areas as the old one did
fn rule_of_old_name<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    source: CorticalIdentifier,
    destination: CorticalIdentifier,
    old_name: &str,
) -> Option<ConnectivityRuleIdentifier> {
    let rule = legacy_rule_names::built_in_of(old_name)?;
    let size = |area: CorticalIdentifier| match graph.cortical_areas.get(&area)?.0.neurogenesis.get_layout_cortical_context::<FIQ>() {
        CorticalLayoutContextEnum::Voxel(size) => Some(core::array::from_fn(|axis| size.as_slice()[axis].quant_to_u32_unchecked())),
        CorticalLayoutContextEnum::Linear(_) => None,
    };
    legacy_rule_names::connects_as_before::<FIQ>(rule, size(source)?, size(destination)?).then_some(rule)
}

/// The modulators a rule names. If it names none, it asks for none
pub(super) fn asked_modulators<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    rule: &MappingRule,
) -> Result<Vec<ModulatorID>, EditMappingPropertiesFeagiRequestMessageError> {
    graph.modulators_named(rule.modulators.as_deref().unwrap_or(&[])).ok_or(EditMappingPropertiesFeagiRequestMessageError::UnknownModulator)
}

/// Why a list of modulators is refused
pub(super) fn modulator_list_error(error: ModulatorListError) -> EditMappingPropertiesFeagiRequestMessageError {
    match error {
        ModulatorListError::Unknown(_) => EditMappingPropertiesFeagiRequestMessageError::UnknownModulator,
        ModulatorListError::ListedTwice(_) | ModulatorListError::WrongTarget(_) => EditMappingPropertiesFeagiRequestMessageError::InvalidModulators,
    }
}

/// The delay and the mode of learning a rule asks for, once nothing in it is known to be unsupported
pub(super) fn asked_settings(rule: &MappingRule) -> Result<(SynapticDelay, PlasticityMode), EditMappingPropertiesFeagiRequestMessageError> {
    use EditMappingPropertiesFeagiRequestMessageError as Error;
    let delay = check_synaptic_delay(rule.synaptic_delay_bursts)?;
    if rule.morphology_scalar != [1, 1, 1] {
        return Err(Error::UnsupportedMorphologyScalar);
    }
    if rule.reward_source_area.is_some() || rule.punishment_source_area.is_some() || rule.classifier_instance_reward.is_some() {
        return Err(Error::UnsupportedRewardSource);
    }
    let mode = rule.plasticity_mode.as_deref().map(str::to_ascii_lowercase);
    let mode = match mode.as_deref() {
        None => PlasticityMode::CoFiring,
        Some("stdp") => PlasticityMode::CoFiring,
        Some("off") => PlasticityMode::Off,
        Some("rstdp") | Some("r-stdp") => return Err(Error::UnsupportedRewardGatedPlasticity),
        Some(_) => return Err(Error::UnsupportedPlasticity),
    };
    if !rule.post_synaptic_current_multiplier.is_finite() {
        return Err(Error::InvalidMapping);
    }
    Ok((delay, mode))
}

/// The settings a rule that learns asks for. A number that was left out is taken from `stored`
pub(super) fn asked_properties(
    rule: &MappingRule,
    mode: PlasticityMode,
    stored: Option<&SMV2VPlasticDataAxonBundleProperties>,
) -> Result<SMV2VPlasticDataAxonBundleProperties, EditMappingPropertiesFeagiRequestMessageError> {
    use EditMappingPropertiesFeagiRequestMessageError as Error;
    let numbers = plasticity_numbers_of(rule, stored)?;
    let constant = numbers.constant.whole().ok_or(Error::InvalidPlasticityConstant)?;
    let [ltp_multiplier, ltd_multiplier] = [numbers.ltp_multiplier, numbers.ltd_multiplier]
        .map(|number| number.whole().and_then(|whole| i8::try_from(whole).ok()));
    let (Some(ltp_multiplier), Some(ltd_multiplier)) = (ltp_multiplier, ltd_multiplier) else {
        return Err(Error::InvalidLtpLtdMultiplier);
    };
    let window = numbers.window.whole().and_then(|whole| u32::try_from(whole).ok()).ok_or(Error::InvalidPlasticityWindow)?;
    // The mode of this request is stdp or off, neither of which has an eligibility trace
    if rule.eligibility_decay_bursts.is_some_and(|decay| decay != 0) {
        return Err(Error::InvalidEligibilityDecay);
    }
    let one_sided_firing = match rule.one_sided_firing.as_deref().map(str::to_ascii_lowercase).as_deref() {
        None => OneSidedFiring::Weakens,
        Some("decrement") => OneSidedFiring::Weakens,
        Some("ignore") => OneSidedFiring::IsIgnored,
        Some(_) => return Err(Error::InvalidOneSidedFiring),
    };
    plastic_properties_from_legacy_numbers(&LegacyPlasticNumbers {
        mode,
        multiplier: rule.post_synaptic_current_multiplier,
        window,
        constant,
        ltp_multiplier,
        ltd_multiplier,
        eligibility_decay_bursts: 0,
        eta: rule.plasticity_eta.map_or(1.0, |eta| eta as f32),
        max_weight: rule.max_weight.map(|limit| limit as f32),
        one_sided_firing,
    })
    .map_err(|error| match error {
        LegacyPlasticNumbersError::InvalidMultiplier(_) => Error::InvalidMapping,
        LegacyPlasticNumbersError::InvalidWindow(_) => Error::InvalidPlasticityWindow,
        LegacyPlasticNumbersError::InvalidEta(_) => Error::InvalidPlasticityEta,
        LegacyPlasticNumbersError::InvalidMaxWeight(_) => Error::InvalidMaxWeight,
    })
}

/// What each field of a rule accepts. The same limits [`new_mapping_rule`] checks, so a change there is made here too. Fields the genome can't
/// hold yet are left out: the reward sources
fn rule_schema() -> BTreeMap<String, MappingRuleField> {
    use MappingRuleFieldDefault as Default;
    use MappingRuleFieldType as Type;
    // Changing one of these makes the synapses afresh
    let structural = |field_type: Type| MappingRuleField {
        field_type,
        min: None,
        min_exclusive: false,
        max: None,
        default: None,
        possible_texts: None,
        plasticity_only: false,
    };
    let learning = |field_type: Type| MappingRuleField { plasticity_only: true, ..structural(field_type) };
    let texts = |texts: [&str; 2]| Some(texts.map(str::to_string).to_vec());
    let multiplier = MappingRuleField { min: Some(f64::from(i8::MIN)), max: Some(f64::from(i8::MAX)), ..learning(Type::Integer) };
    let above_zero = MappingRuleField { min: Some(0.0), min_exclusive: true, max: Some(f64::from(f32::MAX)), ..learning(Type::Number) };
    [
        ("morphology_id", structural(Type::String)),
        ("morphology_scalar", structural(Type::Array)),
        // The names of modulators, which are set in place
        ("modulators", structural(Type::Array)),
        ("postSynapticCurrent_multiplier", structural(Type::Number)),
        (
            "synaptic_delay_bursts",
            MappingRuleField {
                min: Some(f64::from(SynapticDelay::SHORTEST.bursts())),
                max: Some(f64::from(u8::MAX)),
                default: Some(Default::Whole(i64::from(SynapticDelay::SHORTEST.bursts()))),
                ..structural(Type::Integer)
            },
        ),
        ("plasticity_flag", MappingRuleField { default: Some(Default::Flag(false)), ..learning(Type::Boolean) }),
        (
            "plasticity_mode",
            MappingRuleField { default: Some(Default::Text("stdp".to_string())), possible_texts: texts(["off", "stdp"]), ..learning(Type::String) },
        ),
        ("plasticity_constant", learning(Type::Integer)),
        ("ltp_multiplier", multiplier.clone()),
        ("ltd_multiplier", multiplier),
        ("plasticity_window", MappingRuleField { min: Some(1.0), max: Some(f64::from(PlasticityWindow::MAX_BURSTS)), ..learning(Type::Integer) }),
        // It needs reward gated learning, so nothing but 0 is accepted yet
        ("eligibility_decay_bursts", MappingRuleField { min: Some(0.0), max: Some(0.0), default: Some(Default::Whole(0)), ..learning(Type::Integer) }),
        ("plasticity_eta", MappingRuleField { default: Some(Default::Decimal(1.0)), ..above_zero.clone() }),
        ("max_weight", above_zero),
        (
            "one_sided_firing",
            MappingRuleField { default: Some(Default::Text("decrement".to_string())), possible_texts: texts(["decrement", "ignore"]), ..learning(Type::String) },
        ),
    ]
    .into_iter()
    .map(|(name, field)| (name.to_string(), field))
    .collect()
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
    rules_between(graph, source, destination)
}

/// Every rule from one area to another, sorted by name: those of their mapping, or that of a memory input or its playback and that of a learned mapping. Empty if they are
/// not connected, and None if a mapping entry uses a connectivity rule that does not exist
pub(super) fn rules_between<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    source: CorticalIdentifier,
    destination: CorticalIdentifier,
) -> Option<Vec<MappingRule>> {
    match graph.get_mappings_voxel_to_voxel().get(&CorticalMappingVoxelToVoxelIdentifier { source, destination }) {
        Some((mapping, _)) => rules_of_mapping(graph, mapping),
        None => {
            let is_input = memory_input_pairs(graph).any(|pair| pair == (source, destination));
            Some(learned_rule(graph, source, destination).into_iter().chain(is_input.then(memory_input_rule)).collect())
        }
    }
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
            Some(mapping_rule(rule.get_name().to_string(), entry.synapse_model_parameters(), entry.delay(), graph.modulator_names(entry.modulators())))
        })
        .collect::<Option<Vec<MappingRule>>>()?;
    rules.sort_by(|a, b| a.morphology_id.cmp(&b.morphology_id));
    Some(rules)
}

/// The 64 bit number whose shortest decimal is the same as that of the 32 bit number: 0.1 for the 32 bit 0.1
pub(super) fn shortest_decimal(number: f32) -> f64 {
    number.to_string().parse().unwrap_or(f64::from(number))
}

/// A rule that learns nothing
pub(super) fn fixed_rule(morphology_id: String, multiplier: f32, delay: SynapticDelay) -> MappingRule {
    MappingRule {
        morphology_id,
        morphology_scalar: [1, 1, 1],
        post_synaptic_current_multiplier: multiplier,
        plasticity_flag: false,
        plasticity_constant: Some(PlasticityNumber::Whole(0)),
        ltp_multiplier: Some(PlasticityNumber::Whole(0)),
        ltd_multiplier: Some(PlasticityNumber::Whole(0)),
        plasticity_window: Some(PlasticityNumber::Whole(0)),
        synaptic_delay_bursts: u64::from(delay.bursts()),
        modulators: None,
        plasticity_mode: None,
        eligibility_decay_bursts: None,
        reward_source_area: None,
        punishment_source_area: None,
        classifier_instance_reward: None,
        max_weight: None,
        plasticity_eta: None,
        one_sided_firing: None,
    }
}

/// A rule that learns, or has learning switched off
pub(super) fn plastic_rule(morphology_id: String, properties: &SMV2VPlasticDataAxonBundleProperties, delay: SynapticDelay) -> MappingRule {
    let rule = &properties.rule;
    MappingRule {
        plasticity_flag: properties.mode != PlasticityMode::Off,
        plasticity_mode: Some(
            match properties.mode {
                PlasticityMode::Off => "off",
                PlasticityMode::CoFiring => "stdp",
                PlasticityMode::RewardGated => "rstdp",
            }
            .to_string(),
        ),
        plasticity_constant: Some(PlasticityNumber::Whole(rule.constant)),
        ltp_multiplier: Some(PlasticityNumber::Whole(i64::from(rule.ltp_multiplier))),
        ltd_multiplier: Some(PlasticityNumber::Whole(i64::from(rule.ltd_multiplier))),
        plasticity_window: Some(PlasticityNumber::Whole(i64::from(rule.window.bursts()))),
        eligibility_decay_bursts: Some(u64::from(rule.trace_decay_bursts)),
        plasticity_eta: Some(shortest_decimal(rule.learning_rate)),
        max_weight: rule.max_weight.map(shortest_decimal),
        one_sided_firing: Some(
            match rule.one_sided_firing {
                OneSidedFiring::Weakens => "decrement",
                OneSidedFiring::IsIgnored => "ignore",
            }
            .to_string(),
        ),
        ..fixed_rule(morphology_id, if properties.is_inhibitory { -properties.start_weight } else { properties.start_weight }, delay)
    }
}

/// A mapping entry as BV expects it. Scaling does not exist in this genome yet, so it is given as
/// having no effect
fn mapping_rule<FIQ: FeagiIndexQuantization>(
    morphology_id: String,
    synaptogenesis: &SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>,
    delay: SynapticDelay,
    modulators: Vec<String>,
) -> MappingRule {
    let rule = match synaptogenesis {
        SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator)) => {
            fixed_rule(morphology_id, generator.axon_bundle_properties().multiplier.quant_to_f32(), delay)
        }
        SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)) => {
            plastic_rule(morphology_id, generator.axon_bundle_properties(), delay)
        }
    };
    with_modulators(rule, modulators)
}

/// The rule with the names of its modulators. Without any it says nothing about them
pub(super) fn with_modulators(rule: MappingRule, modulators: Vec<String>) -> MappingRule {
    MappingRule { modulators: (!modulators.is_empty()).then_some(modulators), ..rule }
}
