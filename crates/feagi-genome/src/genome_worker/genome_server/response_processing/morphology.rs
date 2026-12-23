use crate::genome_worker::genome_server::requests::categories::prelude::*;
use super::legacy_rule_names::built_in_of;
use crate::genome_worker::genome_server::change_log::{ChangeLog, ChangeSnapshot, GenomeChangeOperation, RecordedRule};
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryResponder, FeagiRequestCategory};
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use std::collections::HashMap;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{ConnectivityRuleMappingContainerEnum, ConnectivityRuleIdentifier, ConnectivityRuleMappingUserContainer, UserDefinedConnectivityRuleID};
use crate::genome_worker::genome_server::requests::pattern_text::PatternTexts;
use crate::data::containers::GenomeObjectMetadata;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::voxels::CorticalAreaVoxelLinearIndex;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::pattern::ConnectivityRulePatternParameters;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::randomizer::ConnectivityRuleRandomizerParameters;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::vector::{ConnectivityRuleVectorElement, ConnectivityRuleVectorParameters};
use crate::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierBase64};
use super::learned_rule::{learned_morphology, learned_pairs, LEARNED_RULE};
use super::memory_rule::{memory_input_morphology, memory_input_pairs, MEMORY_INPUT_RULE};
use crate::data::genomes::designer::{GenomeDesigner, ReplaceMappingError};

pub(crate) async fn morphology_response<FIQ: FeagiIndexQuantization>(
    responder: &FeagiCategoryResponder<MorphologyRequestCategory, FeagiRequestResponseChannelsAllocBackend>,
    graph:  &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
) -> bool {

    responder.try_process_next(
        async | request: MorphologyRequests | {
           match &request {
                MorphologyRequests::Nothing => {
                    MorphologyResponses::Nothing
                }
                MorphologyRequests::ReadMorphologyList(_) => {

                    let mut morphology_names: Vec<String> = morphology_definitions(graph).map(|definition| definition.name).collect();
                    morphology_names.sort(); // Expected in alphabetical order

                    MorphologyResponses::ReadMorphologyList(Ok(
                        ReadMorphologyListFeagiRequestMessageResponse {
                            morphology_list: morphology_names,
                        }
                    ))
                }
                MorphologyRequests::ReadMorphologyTypes(_) => {

                    // The legacy morphology types, and those added since. This is constant
                    MorphologyResponses::ReadMorphologyTypes(Ok(ReadMorphologyTypesFeagiRequestMessageResponse {
                        types: vec![
                            "vectors".to_string(),
                            "patterns".to_string(),
                            "functions".to_string(),
                            "composite".to_string(),
                            "randomizer".to_string()
                        ],
                    }))
                }
                MorphologyRequests::ReadListTypes(_) => {

                    let mut types: HashMap<String, Vec<String>> = HashMap::new();
                    for def in morphology_definitions(graph) {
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

                    for def in morphology_definitions(graph) {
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
                            parameters: def.parameters,
                            source: def.source,
                        })),
                        None => MorphologyResponses::ReadInfo(Err(ReadInfoFeagiRequestMessageError::MorphologyNotFound)),
                    }
                }
                MorphologyRequests::CreateMorphology(m) => MorphologyResponses::CreateMorphology(create_and_record(graph, changes, m)),
                MorphologyRequests::CreateMorphologyProperties(m) => {

                    // Same as ReadInfo, but the name comes in the payload
                    match find_morphology_definition(graph, &m.morphology_name) {
                        Some(def) => MorphologyResponses::CreateMorphologyProperties(Ok(CreateMorphologyPropertiesFeagiRequestMessageResponse {
                            morphology_name: def.name,
                            r#type: def.morphology_type,
                            class: def.class,
                            parameters: def.parameters,
                            source: def.source,
                        })),
                        None => MorphologyResponses::CreateMorphologyProperties(Err(CreateMorphologyPropertiesFeagiRequestMessageError::MorphologyNotFound)),
                    }
                }
                MorphologyRequests::CreateMorphologyUsage(m) => {
                    let usage = match find_rule(graph, &m.morphology_name) {
                        Some(rule) => usage_of(graph, rule),
                        None if m.morphology_name == MEMORY_INPUT_RULE => sorted_pairs(memory_input_pairs(graph)),
                        None if m.morphology_name == LEARNED_RULE => sorted_pairs(learned_pairs(graph)),
                        None => Vec::new(),
                    };
                    MorphologyResponses::CreateMorphologyUsage(Ok(CreateMorphologyUsageFeagiRequestMessageResponse { usage }))
                }
                MorphologyRequests::EditMorphology(m) => MorphologyResponses::EditMorphology(edit_morphology(graph, changes, m).await),
                MorphologyRequests::EditRename(m) => MorphologyResponses::EditRename(rename_and_record(graph, changes, m)),
                MorphologyRequests::DeleteMorphology(m) => MorphologyResponses::DeleteMorphology(delete_and_record(graph, changes, m)),
                MorphologyRequests::DeleteDelete(m) => MorphologyResponses::DeleteDelete(Ok(DeleteDeleteFeagiRequestMessageResponse {
                    message: format!("Morphology {} deletion not yet implemented", m.morphology_id),
                })),
                MorphologyRequests::CreateCreate(_) => MorphologyResponses::CreateCreate(Ok(CreateCreateFeagiRequestMessageResponse {
                    message: "Morphology creation not yet implemented".to_string(),
                })),
                MorphologyRequests::EditUpdate(_) => MorphologyResponses::EditUpdate(Ok(EditUpdateFeagiRequestMessageResponse {
                    message: "Morphology update not yet implemented".to_string(),
                })),
            }
        }
    ).await.is_ok()
}

pub(super) fn create_and_record<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    request: &CreateMorphologyFeagiRequestMessage,
) -> Result<CreateMorphologyFeagiRequestMessageResponse, CreateMorphologyFeagiRequestMessageError> {
    if find_morphology_definition(graph, &request.morphology_name).is_some() {
        return Err(CreateMorphologyFeagiRequestMessageError::MorphologyNameTaken);
    }
    let (variant, container) = rule_from_request(&request.morphology_type, &request.morphology_parameters, metadata_of(&request.morphology_name))?;
    let identifier = new_unused_identifier(graph, variant);
    graph.connectivity_rules.insert(identifier, (container, Default::default()));
    if let Some((morphology, after)) = recorded_rule(graph, &request.morphology_name) {
        let operation = GenomeChangeOperation::CreateMorphology { morphology_id: request.morphology_name.clone(), morphology };
        changes.record(request.change_agent_id.as_ref(), None, operation, None, Some(ChangeSnapshot::Morphology(after)));
    }
    Ok(CreateMorphologyFeagiRequestMessageResponse { status: SUCCESS.to_string() })
}

pub(super) fn rename_and_record<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    request: &EditRenameFeagiRequestMessage,
) -> Result<EditRenameFeagiRequestMessageResponse, EditRenameFeagiRequestMessageError> {
    let before = find_morphology_definition(graph, &request.old_morphology_id).map(ChangeSnapshot::Morphology);
    let renamed = rename_morphology(graph, request)?;
    let after = find_morphology_definition(graph, &renamed.new_morphology_id).map(ChangeSnapshot::Morphology);
    let operation =
        GenomeChangeOperation::RenameMorphology { old_id: renamed.old_morphology_id.clone(), new_id: renamed.new_morphology_id.clone() };
    changes.record(request.change_agent_id.as_ref(), None, operation, before, after);
    Ok(renamed)
}

pub(super) fn delete_and_record<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    request: &DeleteMorphologyFeagiRequestMessage,
) -> Result<DeleteMorphologyFeagiRequestMessageResponse, DeleteMorphologyFeagiRequestMessageError> {
    let before = find_morphology_definition(graph, &request.morphology_name).map(ChangeSnapshot::Morphology);
    let deleted = delete_morphology(graph, &request.morphology_name)?;
    let operation = GenomeChangeOperation::DeleteMorphology { morphology_id: request.morphology_name.clone() };
    changes.record(request.change_agent_id.as_ref(), None, operation, before, None);
    Ok(deleted)
}

/// The rule of that name as it was made, and as reading it gives it. None for a kind that can't be made
fn recorded_rule<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, name: &str) -> Option<(RecordedRule, MorphologyDefinition)> {
    let (rule, _) = graph.connectivity_rules.get(&find_rule(graph, name)?)?;
    let recorded = match rule {
        ConnectivityRuleMappingContainerEnum::Vector(rule) => {
            RecordedRule::Vectors(rule.get_parameters().0.iter().map(vector_element_to_legacy::<FIQ>).collect())
        }
        ConnectivityRuleMappingContainerEnum::Pattern(rule) => RecordedRule::Patterns(PatternTexts::from(rule.get_parameters())),
        ConnectivityRuleMappingContainerEnum::Randomizer(rule) => RecordedRule::Randomizer { seed: rule.get_parameters().seed },
        _ => return None,
    };
    Some((recorded, morphology_definition(rule)))
}

/// What the calls that change morphologies answer as status, as in the old core
const SUCCESS: &str = "success";

/// The identifier of a new rule, once it has an ID
type RuleVariant = fn(UserDefinedConnectivityRuleID) -> ConnectivityRuleIdentifier;

/// Reads the type and the parameters of a user defined connectivity rule
fn rule_from_request<FIQ: FeagiIndexQuantization>(
    morphology_type: &str,
    parameters: &MorphologyParameters,
    metadata: GenomeObjectMetadata,
) -> Result<(RuleVariant, ConnectivityRuleMappingContainerEnum<FIQ>), CreateMorphologyFeagiRequestMessageError> {
    use CreateMorphologyFeagiRequestMessageError as Error;
    use MorphologyParameters as Given;
    match morphology_type {
        "vectors" => {
            let (Given::Vectors { vectors, .. } | Given::BareVectors(vectors)) = parameters else {
                return Err(Error::InvalidParameters);
            };
            let parameters = vector_parameters::<FIQ>(vectors).ok_or(Error::InvalidParameters)?;
            Ok((ConnectivityRuleIdentifier::Vector, ConnectivityRuleMappingContainerEnum::Vector(ConnectivityRuleMappingUserContainer::new(parameters, metadata))))
        }
        "patterns" => {
            let parameters = match parameters {
                Given::Patterns(PatternsOnly::Patterns(patterns)) => {
                    ConnectivityRulePatternParameters::try_from(patterns).map_err(Error::UnreadablePattern)?
                }
                // The parameters of another type, and not only a wrong way to write patterns
                Given::Vectors { vectors, patterns, others }
                    if others.0.is_empty() && (patterns.is_some() || vectors.iter().flatten().all(|&offset| i32::try_from(offset).is_ok())) =>
                {
                    return Err(Error::InvalidParameters)
                }
                _ => return Err(Error::PatternsWrongShape),
            };
            Ok((ConnectivityRuleIdentifier::Pattern, ConnectivityRuleMappingContainerEnum::Pattern(ConnectivityRuleMappingUserContainer::new(parameters, metadata))))
        }
        "randomizer" => {
            let Given::Randomizer(RandomizerParameters { seed }) = parameters else {
                return Err(Error::InvalidParameters);
            };
            let parameters = ConnectivityRuleRandomizerParameters { seed: seed.unwrap_or_else(new_seed) };
            Ok((ConnectivityRuleIdentifier::Randomizer, ConnectivityRuleMappingContainerEnum::Randomizer(ConnectivityRuleMappingUserContainer::new(parameters, metadata))))
        }
        // TODO composite
        "composite" => Err(Error::NotImplemented),
        // Functions are innate and cannot be created
        _ => Err(Error::UnknownMorphologyType),
    }
}

/// The source and destination of every mapping entry that uses the rule, in the order of their IDs
fn usage_of<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, rule: ConnectivityRuleIdentifier) -> Vec<[CorticalIdentifierBase64; 2]> {
    sorted_pairs(graph.mappings_voxel_to_voxel.iter().flat_map(|(pair, (mapping, _))| {
        let uses = mapping.get_mappings().values().filter(|entry| entry.connectivity_rule_id() == rule).count();
        std::iter::repeat_n((pair.source, pair.destination), uses)
    }))
}

fn sorted_pairs(pairs: impl Iterator<Item = (CorticalIdentifier, CorticalIdentifier)>) -> Vec<[CorticalIdentifierBase64; 2]> {
    let mut usage: Vec<[CorticalIdentifierBase64; 2]> = pairs.map(|(from, to)| [from.to_base_64(), to.to_base_64()]).collect();
    usage.sort_by(|[a, b], [c, d]| (a.as_str(), b.as_str()).cmp(&(c.as_str(), d.as_str())));
    usage
}

/// Gives the rule of that name another definition, and makes the mappings that use it anew
pub(super) async fn edit_morphology<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    changes: &mut ChangeLog,
    request: &EditMorphologyFeagiRequestMessage,
) -> Result<EditMorphologyFeagiRequestMessageResponse, EditMorphologyFeagiRequestMessageError> {
    use EditMorphologyFeagiRequestMessageError as Error;
    let old_id = find_rule(graph, &request.morphology_name).ok_or(missing(&request.morphology_name, Error::MorphologyBuiltIn, Error::MorphologyNotFound))?;
    let user_defined = user_defined_id(&old_id).ok_or(Error::MorphologyBuiltIn)?;
    let old = &graph.connectivity_rules[&old_id].0;
    let before = Some(ChangeSnapshot::Morphology(morphology_definition(old)));
    let metadata = GenomeObjectMetadata { name: old.get_name().to_string(), description: old.get_description().to_string() };
    let (variant, definition) = rule_from_request(&request.morphology_type, &request.morphology_parameters, metadata).map_err(|error| match error {
        CreateMorphologyFeagiRequestMessageError::UnknownMorphologyType => Error::UnknownMorphologyType,
        CreateMorphologyFeagiRequestMessageError::UnreadablePattern(error) => Error::UnreadablePattern(error),
        CreateMorphologyFeagiRequestMessageError::PatternsWrongShape => Error::PatternsWrongShape,
        CreateMorphologyFeagiRequestMessageError::NotImplemented => Error::NotImplemented,
        // The name is that of the morphology itself, so it can't be taken
        CreateMorphologyFeagiRequestMessageError::InvalidParameters | CreateMorphologyFeagiRequestMessageError::MorphologyNameTaken => Error::InvalidParameters,
    })?;
    graph.redefine_connectivity_rule(old_id, variant(user_defined), definition).await.map_err(|error| match error {
        ReplaceMappingError::RuleCannotSpawnMapper(_)
        | ReplaceMappingError::TooManySynapses(_)
        | ReplaceMappingError::NotVoxelArea(_)
        | ReplaceMappingError::MemoryInputNotEditable { .. }
        | ReplaceMappingError::TwinUsedByAgent(_)
        | ReplaceMappingError::TwinRefusedRemoval(_)
        | ReplaceMappingError::MultiplierNotFinite
        | ReplaceMappingError::PlasticSettings(_) => Error::DoesNotFitMapping,
        ReplaceMappingError::UnknownRule(_) => Error::MorphologyNotFound,
        ReplaceMappingError::CorticalAreaNotFound(_)
        // The mappings keep the modulators they have
        | ReplaceMappingError::Modulators(_)
        | ReplaceMappingError::LearningIntoRewardDriver(_)
        | ReplaceMappingError::EngineRefusedRemoval { .. }
        | ReplaceMappingError::EngineDamaged
        | ReplaceMappingError::AddRefused(_)
        | ReplaceMappingError::Connectome(_) => Error::MappingConflict,
        ReplaceMappingError::BoardRule(refused) => Error::BoardRule(refused.0),
    })?;
    if let Some((morphology, after)) = recorded_rule(graph, &request.morphology_name) {
        let operation = GenomeChangeOperation::UpdateMorphology { morphology_id: request.morphology_name.clone(), morphology };
        changes.record(request.change_agent_id.as_ref(), None, operation, before, Some(ChangeSnapshot::Morphology(after)));
    }
    Ok(EditMorphologyFeagiRequestMessageResponse { status: SUCCESS.to_string() })
}

/// Mappings name their rules by ID, so only the name changes
fn rename_morphology<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    request: &EditRenameFeagiRequestMessage,
) -> Result<EditRenameFeagiRequestMessageResponse, EditRenameFeagiRequestMessageError> {
    use EditRenameFeagiRequestMessageError as Error;
    let id = find_rule(graph, &request.old_morphology_id).ok_or(missing(&request.old_morphology_id, Error::MorphologyBuiltIn, Error::MorphologyNotFound))?;
    if id.is_built_in_connectivity_rule() {
        return Err(Error::MorphologyBuiltIn);
    }
    let new_name = request.new_morphology_id.trim();
    if new_name.is_empty() {
        return Err(Error::BlankName);
    }
    if find_morphology_definition(graph, new_name).is_some() {
        return Err(Error::MorphologyIdTaken);
    }
    let metadata = graph.connectivity_rules.get_mut(&id).and_then(|(rule, _)| rule.edit_metadata()).ok_or(Error::MorphologyBuiltIn)?;
    metadata.name = new_name.to_string();
    Ok(EditRenameFeagiRequestMessageResponse {
        status: SUCCESS.to_string(),
        old_morphology_id: request.old_morphology_id.clone(),
        new_morphology_id: new_name.to_string(),
    })
}

fn delete_morphology<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    name: &str,
) -> Result<DeleteMorphologyFeagiRequestMessageResponse, DeleteMorphologyFeagiRequestMessageError> {
    use DeleteMorphologyFeagiRequestMessageError as Error;
    let id = find_rule(graph, name).ok_or(missing(name, Error::MorphologyBuiltIn, Error::MorphologyNotFound))?;
    if id.is_built_in_connectivity_rule() {
        return Err(Error::MorphologyBuiltIn);
    }
    if !usage_of(graph, id).is_empty() {
        return Err(Error::MorphologyInUse);
    }
    graph.connectivity_rules.remove(&id);
    Ok(DeleteMorphologyFeagiRequestMessageResponse { status: SUCCESS.to_string() })
}

/// The rule of that name, or else the built in one that the old core had under it
fn find_rule<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, name: &str) -> Option<ConnectivityRuleIdentifier> {
    let named = graph.connectivity_rules.iter().find(|(_, (rule, _))| rule.get_name() == name).map(|(id, _)| *id);
    named.or_else(|| built_in_of(name).filter(|id| graph.connectivity_rules.contains_key(id)))
}

/// Which error a name that is no rule of the genome gets: those of memory inputs and learned mappings are known, but built in
fn missing<E>(name: &str, built_in: E, not_found: E) -> E {
    if [MEMORY_INPUT_RULE, LEARNED_RULE].contains(&name) { built_in } else { not_found }
}

/// The ID in the identifier of a rule. None if it is built in
fn user_defined_id(rule: &ConnectivityRuleIdentifier) -> Option<UserDefinedConnectivityRuleID> {
    match rule {
        ConnectivityRuleIdentifier::AllToVoxel(id)
        | ConnectivityRuleIdentifier::SingleVoxel(id)
        | ConnectivityRuleIdentifier::VoxelToAll(id)
        | ConnectivityRuleIdentifier::Vector(id)
        | ConnectivityRuleIdentifier::Pattern(id)
        | ConnectivityRuleIdentifier::KnownList(id)
        | ConnectivityRuleIdentifier::Randomizer(id) => Some(*id),
        ConnectivityRuleIdentifier::AllToAll
        | ConnectivityRuleIdentifier::Projector
        | ConnectivityRuleIdentifier::TransposeXY
        | ConnectivityRuleIdentifier::TransposeYZ
        | ConnectivityRuleIdentifier::TransposeXZ
        | ConnectivityRuleIdentifier::LastToFirst
        | ConnectivityRuleIdentifier::FirstToLast
        | ConnectivityRuleIdentifier::Sweeper
        | ConnectivityRuleIdentifier::Tile
        | ConnectivityRuleIdentifier::RotatorZ => None,
    }
}

/// How BV sees a connectivity rule, as one of its morphologies
pub(crate) fn morphology_definition<FIQ: FeagiIndexQuantization>(rule: &ConnectivityRuleMappingContainerEnum<FIQ>) -> MorphologyDefinition {
    // TODO proper parameters per rule
    let morphology_type = match rule {
        ConnectivityRuleMappingContainerEnum::Vector(_) => "vectors",
        ConnectivityRuleMappingContainerEnum::Pattern(_) => "patterns",
        ConnectivityRuleMappingContainerEnum::AllToAll(_)
        | ConnectivityRuleMappingContainerEnum::AllToVoxel(_)
        | ConnectivityRuleMappingContainerEnum::SingleVoxelMap(_)
        | ConnectivityRuleMappingContainerEnum::VoxelToAll(_)
        | ConnectivityRuleMappingContainerEnum::KnownList(_)
        | ConnectivityRuleMappingContainerEnum::Projector(_)
        | ConnectivityRuleMappingContainerEnum::TransposeXY(_)
        | ConnectivityRuleMappingContainerEnum::TransposeYZ(_)
        | ConnectivityRuleMappingContainerEnum::TransposeXZ(_)
        | ConnectivityRuleMappingContainerEnum::LastToFirst(_)
        | ConnectivityRuleMappingContainerEnum::FirstToLast(_)
        | ConnectivityRuleMappingContainerEnum::Sweeper(_)
        | ConnectivityRuleMappingContainerEnum::Tile(_)
        | ConnectivityRuleMappingContainerEnum::RotatorZ(_)
        | ConnectivityRuleMappingContainerEnum::Randomizer(_) => "functions",
    };

    let parameters = match rule {
        ConnectivityRuleMappingContainerEnum::Vector(v) => MorphologyDefinitionParameters::Vectors(
            v.get_parameters().0.iter().map(vector_element_to_legacy::<FIQ>).collect()
        ),
        ConnectivityRuleMappingContainerEnum::Pattern(p) => MorphologyDefinitionParameters::Patterns(PatternTexts::from(p.get_parameters())),
        _ => MorphologyDefinitionParameters::Functions(),
    };

    MorphologyDefinition {
        name: rule.get_name().to_string(),
        morphology_type: morphology_type.to_string(),
        // Programs refuse to rename and delete those of class core
        class: if rule.can_be_stored_in_genome() { "custom" } else { "core" }.to_string(),
        parameters,
        source: "genome".to_string(),
    }
}

/// None if an offset does not fit the quantization
fn vector_parameters<FIQ: FeagiIndexQuantization>(offsets: &[[i64; 3]]) -> Option<ConnectivityRuleVectorParameters<FIQ>> {
    let to_axis = |offset: i64| -> Option<(bool, CorticalAreaVoxelLinearIndex<FIQ::NeuronIndexCountQuant>)> {
        let magnitude = usize::try_from(offset.unsigned_abs()).ok()?;
        Some((offset >= 0, CorticalAreaVoxelLinearIndex::quant_try_from_usize(magnitude).ok()?))
    };

    offsets.iter()
        .map(|&[x, y, z]| Some(ConnectivityRuleVectorElement {
            x: to_axis(x)?,
            y: to_axis(y)?,
            z: to_axis(z)?,
        }))
        .collect::<Option<Vec<_>>>()
        .map(ConnectivityRuleVectorParameters)
}

/// Programs that read JSON numbers as 64 bit floats only keep whole numbers of up to 53 bits
const SEED_BITS_SAFE_IN_JSON: u32 = 53;

fn new_seed() -> u64 {
    rand::random::<u64>() >> (u64::BITS - SEED_BITS_SAFE_IN_JSON)
}

/// A vector offset as BV expects it
fn vector_element_to_legacy<FIQ: FeagiIndexQuantization>(element: &ConnectivityRuleVectorElement<FIQ>) -> [i32; 3] {
    let from_axis = |(positive, magnitude): &(bool, CorticalAreaVoxelLinearIndex<FIQ::NeuronIndexCountQuant>)| -> i32 {
        let magnitude = i32::try_from(magnitude.quant_to_usize()).unwrap_or(i32::MAX);
        if *positive { magnitude } else { -magnitude }
    };
    [from_axis(&element.x), from_axis(&element.y), from_axis(&element.z)]
}

fn metadata_of(name: &str) -> GenomeObjectMetadata {
    GenomeObjectMetadata {
        name: name.to_string(),
        description: String::new(),
    }
}

/// Rolls user defined connectivity rule IDs until one is not already in use
fn new_unused_identifier<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    variant: fn(UserDefinedConnectivityRuleID) -> ConnectivityRuleIdentifier,
) -> ConnectivityRuleIdentifier {
    loop {
        let identifier = variant(UserDefinedConnectivityRuleID::new_random());
        if !graph.connectivity_rules.contains_key(&identifier) {
            return identifier;
        }
    }
}

/// The definition of the morphology of the given name, if there is one
fn find_morphology_definition<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>, morphology_name: &str) -> Option<MorphologyDefinition> {
    morphology_definitions(graph).find(|definition| definition.name == morphology_name).or_else(|| {
        // Asked for by the old name, it is answered under it
        let (rule, _) = graph.connectivity_rules.get(&built_in_of(morphology_name)?)?;
        Some(MorphologyDefinition { name: morphology_name.to_string(), ..morphology_definition(rule) })
    })
}

/// Every connectivity rule of the genome as a morphology, and the rules of memory inputs and learned mappings unless the genome has one of that name
fn morphology_definitions<FIQ: FeagiIndexQuantization>(graph: &GenomeDesigner<FIQ>) -> impl Iterator<Item = MorphologyDefinition> + '_ {
    let of_memory = [memory_input_morphology(), learned_morphology()].into_iter().filter(|morphology| find_rule(graph, &morphology.name).is_none());
    graph.connectivity_rules.values().map(|(rule, _)| morphology_definition(rule)).chain(of_memory)
}
