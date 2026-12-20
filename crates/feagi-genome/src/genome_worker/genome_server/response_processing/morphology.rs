use crate::genome_worker::genome_server::requests::categories::prelude::*;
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

                    let mut morphology_names: Vec<String> = graph.get_connectivity_rules().values().map(
                        |(container, _context) | {
                            container.get_name().to_string()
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
                MorphologyRequests::CreateMorphology(m) => {

                    if find_morphology_definition(graph, &m.morphology_name).is_some() {
                        return MorphologyResponses::CreateMorphology(Err(CreateMorphologyFeagiRequestMessageError::MorphologyNameTaken));
                    }

                    match m.morphology_type.as_str() {
                        "vectors" => {
                            let Some(parameters) = parse_vector_parameters::<FIQ>(&m.morphology_parameters) else {
                                return MorphologyResponses::CreateMorphology(Err(CreateMorphologyFeagiRequestMessageError::InvalidParameters));
                            };

                            let container = ConnectivityRuleMappingContainerEnum::Vector(ConnectivityRuleMappingUserContainer::new(parameters, metadata_of(&m.morphology_name)));
                            add_connectivity_rule(graph, ConnectivityRuleIdentifier::Vector, container)
                        }
                        "patterns" => {
                            let parameters = match parse_pattern_parameters(&m.morphology_parameters) {
                                Ok(parameters) => parameters,
                                Err(error) => return MorphologyResponses::CreateMorphology(Err(error)),
                            };

                            let container = ConnectivityRuleMappingContainerEnum::Pattern(ConnectivityRuleMappingUserContainer::new(parameters, metadata_of(&m.morphology_name)));
                            add_connectivity_rule(graph, ConnectivityRuleIdentifier::Pattern, container)
                        }
                        "randomizer" => {
                            let Ok(RandomizerParameters { seed }) = serde_json::from_value(m.morphology_parameters.clone()) else {
                                return MorphologyResponses::CreateMorphology(Err(CreateMorphologyFeagiRequestMessageError::InvalidParameters));
                            };

                            let parameters = ConnectivityRuleRandomizerParameters { seed: seed.unwrap_or_else(new_seed) };
                            let container = ConnectivityRuleMappingContainerEnum::Randomizer(ConnectivityRuleMappingUserContainer::new(parameters, metadata_of(&m.morphology_name)));
                            add_connectivity_rule(graph, ConnectivityRuleIdentifier::Randomizer, container)
                        }
                        // TODO composite
                        "composite" => MorphologyRequestCategory::not_implemented_response(&request),
                        // Functions are innate and cannot be created
                        _ => MorphologyResponses::CreateMorphology(Err(CreateMorphologyFeagiRequestMessageError::UnknownMorphologyType)),
                    }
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
fn morphology_definition<FIQ: FeagiIndexQuantization>(rule: &ConnectivityRuleMappingContainerEnum<FIQ>) -> MorphologyDefinition {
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
        class: "core".to_string(),
        parameters,
        source: "genome".to_string(),
    }
}

/// Parses legacy vector parameters, either `{"vectors": [[x, y, z], ...]}` or a bare
/// `[[x, y, z], ...]`. None if the shape is wrong or an offset does not fit the quantization
fn parse_vector_parameters<FIQ: FeagiIndexQuantization>(value: &serde_json::Value) -> Option<ConnectivityRuleVectorParameters<FIQ>> {
    let vectors = value.get("vectors").unwrap_or(value);
    let offsets: Vec<[i64; 3]> = serde_json::from_value(vectors.clone()).ok()?;

    let to_axis = |offset: i64| -> Option<(bool, CorticalAreaVoxelLinearIndex<FIQ::NeuronIndexCountQuant>)> {
        let magnitude = usize::try_from(offset.unsigned_abs()).ok()?;
        Some((offset >= 0, CorticalAreaVoxelLinearIndex::quant_try_from_usize(magnitude).ok()?))
    };

    offsets.into_iter()
        .map(|[x, y, z]| Some(ConnectivityRuleVectorElement {
            x: to_axis(x)?,
            y: to_axis(y)?,
            z: to_axis(z)?,
        }))
        .collect::<Option<Vec<_>>>()
        .map(ConnectivityRuleVectorParameters)
}

/// Reads legacy pattern parameters: `{"patterns": [[[x, y, z], [x, y, z]], ...]}`
fn parse_pattern_parameters(value: &serde_json::Value) -> Result<ConnectivityRulePatternParameters, CreateMorphologyFeagiRequestMessageError> {
    match serde_json::from_value(value.clone()) {
        Ok(MorphologyDefinitionParameters::Patterns(patterns)) => {
            ConnectivityRulePatternParameters::try_from(&patterns).map_err(CreateMorphologyFeagiRequestMessageError::UnreadablePattern)
        }
        Ok(_) => Err(CreateMorphologyFeagiRequestMessageError::InvalidParameters),
        Err(_) => Err(CreateMorphologyFeagiRequestMessageError::PatternsWrongShape),
    }
}

/// What a new randomizer can be given
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RandomizerParameters {
    /// A new one is made up if it is missing
    seed: Option<u64>,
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

/// Adds a user defined connectivity rule under a new ID
fn add_connectivity_rule<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    variant: fn(UserDefinedConnectivityRuleID) -> ConnectivityRuleIdentifier,
    container: ConnectivityRuleMappingContainerEnum<FIQ>,
) -> MorphologyResponses {
    let identifier = new_unused_identifier(graph, variant);
    graph.connectivity_rules.insert(identifier, (container, Default::default()));

    MorphologyResponses::CreateMorphology(Ok(CreateMorphologyFeagiRequestMessageResponse {
        status: "success".to_string(),
    }))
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
    graph.connectivity_rules.values()
        .find(|(rule, _)| rule.get_name() == morphology_name)
        .map(|(rule, _)| morphology_definition(rule))
}
