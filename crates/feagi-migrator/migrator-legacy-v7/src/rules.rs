//! Connections: the old morphology of each one as a rule of the new core, and the rules made.
//!
//! One old connection becomes one mapping entry. The rule is the exact equal of the old
//! morphology for the two areas, or the connection is skipped with a reason.

use crate::constants::*;
use crate::error::MigrateError;
use crate::ids::unique_id;
use crate::input::{ModulatorsV7, MorphologyV7, PatternToken, RuleV7};
use crate::report::RuleEntry;
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::voxels::{CorticalAreaVoxelCoordinates, CorticalAreaVoxelLinearIndex};
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_voxel::{
    ConnectivityRuleAllToVoxelParameters, ConnectivityRuleMapperAllToVoxel,
};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::known_list::{
    ConnectivityRuleKnownListParameters, ConnectivityRuleMapperKnownList,
};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::single_voxel_map::{
    ConnectivityRuleMapperSingleVoxelMap, ConnectivityRuleSingleVoxelMapParameters,
};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::vector::{
    ConnectivityRuleMapperVector, ConnectivityRuleVectorElement, ConnectivityRuleVectorParameters,
};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::voxel_to_all::{
    ConnectivityRuleMapperVoxelToAll, ConnectivityRuleVoxelToAllParameters,
};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapper, ConnectivityRuleMapperEnum};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::{
    SMV2VMultiplierDataAxonBundleProperties, SMV2VMultiplierQuantEnum, V2VMultiplier,
};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::{
    VoxelToVoxelSynaptogenesisGenerator, VoxelToVoxelSynaptogenesisGeneratorParameters,
};
use feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{
    ConnectivityRuleIdentifier, ConnectivityRuleMapperUserDefined, UserDefinedConnectivityRuleID,
};
use feagi_genome::data::containers::GenomeObjectMetadata;
use feagi_genome::data::genomes::genome_builder::GenomeBuilder;
use std::collections::{BTreeMap, BTreeSet};

//region Connection checks

/// What the old connection says that the new entry needs
#[derive(Debug, Clone, Copy)]
pub struct ConnectionSettings {
    /// Signed: the sign is kept, a negative one is inhibitory
    pub multiplier: f32,
    pub is_plastic: bool,
}

/// The checks that do not depend on the morphology: a connection that the new core would wire
/// differently is skipped
pub fn check_connection(rule: &RuleV7) -> Result<ConnectionSettings, &'static str> {
    let delay = rule.synaptic_delay_bursts.unwrap_or(DEFAULT_SYNAPTIC_DELAY);
    if !delay.is_finite() || delay > NO_EXTRA_DELAY {
        return Err(SKIP_CONNECTION_DELAY);
    }
    let has_modulators = match &rule.modulators {
        None => false,
        Some(ModulatorsV7::List(list)) => !list.is_empty(),
        Some(ModulatorsV7::Other(_)) => true,
    };
    if has_modulators {
        return Err(SKIP_CONNECTION_MODULATORS);
    }
    let attractivity = rule.synapse_attractivity.unwrap_or(DEFAULT_SYNAPSE_ATTRACTIVITY);
    if !attractivity.is_finite() || attractivity < FULL_ATTRACTIVITY {
        return Err(SKIP_CONNECTION_ATTRACTIVITY);
    }
    let multiplier = rule.post_synaptic_current_multiplier.unwrap_or(DEFAULT_MULTIPLIER) as f32;
    if !multiplier.is_finite() {
        return Err(SKIP_CONNECTION_MULTIPLIER);
    }
    Ok(ConnectionSettings {
        multiplier,
        is_plastic: rule.plasticity_flag == Some(true),
    })
}

//endregion

//region Forms

/// The rule of the new core an old morphology is the exact equal of
#[derive(Debug, Clone, PartialEq)]
pub enum Form {
    AllToAll,
    AllToVoxel([u32; 3]),
    VoxelToAll([u32; 3]),
    SingleVoxel {
        source: [u32; 3],
        destination: [u32; 3],
    },
    /// The distinct vectors, in the order of the file
    Vector(Vec<[i64; 3]>),
    /// The vector (0, 0, 0): the old projector between equal sizes
    ZeroVector,
    /// Neuron numbers (source, destination), sorted, for one pair of sizes
    KnownList(Vec<(usize, usize)>),
}

impl Form {
    /// The name in the report
    pub fn label(&self) -> &'static str {
        match self {
            Form::AllToAll => FORM_ALL_TO_ALL,
            Form::AllToVoxel(_) => FORM_ALL_TO_VOXEL,
            Form::VoxelToAll(_) => FORM_VOXEL_TO_ALL,
            Form::SingleVoxel { .. } => FORM_SINGLE_VOXEL,
            Form::Vector(_) => FORM_VECTOR,
            Form::ZeroVector => FORM_ZERO_VECTOR,
            Form::KnownList(_) => FORM_KNOWN_LIST,
        }
    }
}

/// The areas at the two ends, as far as a translation needs them
pub struct Ends<'a> {
    pub source_layout: &'a NeuronLayoutVoxel<Fiq>,
    pub source_dimensions: [u32; 3],
    pub source_neurons_per_voxel: u32,
    pub destination_layout: &'a NeuronLayoutVoxel<Fiq>,
    pub destination_dimensions: [u32; 3],
}

/// A form and what to say about it
pub struct Translation {
    pub form: Form,
    pub notes: Vec<String>,
}

/// The exact equal of a morphology between two areas, or why there is none
pub fn translate(morphology_id: &str, morphology: &MorphologyV7, ends: &Ends<'_>) -> Result<Translation, &'static str> {
    match morphology.kind.as_deref() {
        Some(OLD_TYPE_VECTORS) => translate_vectors(morphology),
        Some(OLD_TYPE_PATTERNS) => translate_patterns(morphology, ends),
        Some(OLD_TYPE_FUNCTIONS) => translate_function(morphology_id, ends),
        Some(OLD_TYPE_COMPOSITE) => Err(SKIP_CONNECTION_COMPOSITE),
        _ => Err(SKIP_CONNECTION_TYPE),
    }
}

/// Only the projector between equal sizes has an equal: each axis maps to the same position when
/// the sizes match (`calculate_axis_projection`, third case, in `projector.rs`)
fn translate_function(morphology_id: &str, ends: &Ends<'_>) -> Result<Translation, &'static str> {
    if morphology_id != OLD_PROJECTOR {
        return Err(SKIP_CONNECTION_FUNCTION);
    }
    if ends.source_dimensions != ends.destination_dimensions {
        return Err(SKIP_CONNECTION_PROJECTOR_SIZES);
    }
    Ok(Translation {
        form: Form::ZeroVector,
        notes: vec![NOTE_RULE_STAND_IN.to_string()],
    })
}

fn translate_vectors(morphology: &MorphologyV7) -> Result<Translation, &'static str> {
    let listed = morphology.parameters.as_ref().and_then(|parameters| parameters.vectors.as_ref());
    let listed = listed.filter(|vectors| !vectors.is_empty()).ok_or(SKIP_CONNECTION_VECTOR_EMPTY)?;
    let mut distinct: Vec<[i64; 3]> = Vec::new();
    for vector in listed {
        let vector = <[i64; 3]>::try_from(vector.as_slice()).map_err(|_| SKIP_CONNECTION_VECTOR_BAD)?;
        if vector.iter().any(|axis| axis.unsigned_abs() > u64::from(u32::MAX)) {
            return Err(SKIP_CONNECTION_VECTOR_BAD);
        }
        // The old core keeps one synapse when several vectors give the same target
        if !distinct.contains(&vector) {
            distinct.push(vector);
        }
    }
    let mut notes = Vec::new();
    if distinct.len() != listed.len() {
        notes.push(NOTE_REPEATED_VECTORS.to_string());
    }
    Ok(Translation {
        form: Form::Vector(distinct),
        notes,
    })
}

//region Patterns

/// How the old core reads an axis on the source side: only `*`, a number and `N..M` select
/// neurons, every other token (`?` included) means any (`rules/patterns.rs`, `source_axis_matches`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourceAxis {
    Any,
    Exact(i64),
    Selects,
}

/// How the old core reads an axis on the destination side, when a simple rule can say it
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DestinationAxis {
    All,
    Exact(i64),
    /// `?` (0) or `?+N` / `?-N`: a fixed step from the source position
    Step(i64),
    Other,
}

fn source_axis(token: &PatternToken) -> SourceAxis {
    match token {
        PatternToken::Exact(number) => SourceAxis::Exact(*number),
        PatternToken::AbsoluteRange => SourceAxis::Selects,
        _ => SourceAxis::Any,
    }
}

fn destination_axis(token: &PatternToken) -> DestinationAxis {
    match token {
        PatternToken::Wildcard => DestinationAxis::All,
        PatternToken::Exact(number) => DestinationAxis::Exact(*number),
        PatternToken::Skip => DestinationAxis::Step(0),
        PatternToken::Offset(step) => DestinationAxis::Step(*step),
        _ => DestinationAxis::Other,
    }
}

fn translate_patterns(morphology: &MorphologyV7, ends: &Ends<'_>) -> Result<Translation, &'static str> {
    let pairs = morphology.parameters.as_ref().and_then(|parameters| parameters.patterns.as_ref());
    let pairs = pairs.filter(|pairs| !pairs.is_empty()).ok_or(SKIP_CONNECTION_PATTERN)?;
    let mut readable: Vec<([PatternToken; 3], [PatternToken; 3])> = Vec::new();
    for (source, destination) in pairs {
        let source = <[PatternToken; 3]>::try_from(source.clone()).map_err(|_| SKIP_CONNECTION_PATTERN_UNREADABLE)?;
        let destination = <[PatternToken; 3]>::try_from(destination.clone()).map_err(|_| SKIP_CONNECTION_PATTERN_UNREADABLE)?;
        if source.iter().chain(destination.iter()).any(|token| *token == PatternToken::Unreadable) {
            return Err(SKIP_CONNECTION_PATTERN_UNREADABLE);
        }
        // The old core refuses a negative position, and with it the whole connection
        let negative = source
            .iter()
            .chain(destination.iter())
            .any(|token| matches!(token, PatternToken::Exact(number) if *number < 0));
        if negative {
            return Err(SKIP_CONNECTION_PATTERN_NEGATIVE);
        }
        readable.push((source, destination));
    }

    if let [(source, destination)] = readable.as_slice()
        && let Some(form) = simple_form(source, destination)?
    {
        return Ok(Translation { form, notes: Vec::new() });
    }

    let fixed = readable.iter().all(|(source, destination)| {
        source
            .iter()
            .chain(destination.iter())
            .all(|token| matches!(token, PatternToken::Exact(_)))
    });
    if fixed {
        return Ok(Translation {
            form: Form::KnownList(known_list(&readable, ends)),
            notes: Vec::new(),
        });
    }
    Err(SKIP_CONNECTION_PATTERN)
}

/// The simple rule one pair of patterns is the exact equal of (the table of the design)
fn simple_form(source: &[PatternToken; 3], destination: &[PatternToken; 3]) -> Result<Option<Form>, &'static str> {
    let source_axes = source.each_ref().map(source_axis);
    let destination_axes = destination.each_ref().map(destination_axis);
    let source_any = source_axes.iter().all(|axis| *axis == SourceAxis::Any);
    let destination_all = destination_axes.iter().all(|axis| *axis == DestinationAxis::All);
    let destination_exact = all_axes(&destination_axes, |axis| match axis {
        DestinationAxis::Exact(number) => Some(*number),
        _ => None,
    });
    let destination_steps = all_axes(&destination_axes, |axis| match axis {
        DestinationAxis::Step(step) => Some(*step),
        _ => None,
    });

    if source_any && destination_all {
        return Ok(Some(Form::AllToAll));
    }
    if source_any {
        if let Some(exact) = destination_exact {
            return Ok(Some(Form::AllToVoxel(voxel_of(&exact)?)));
        }
        if let Some(steps) = destination_steps {
            return Ok(Some(Form::Vector(vec![steps])));
        }
        return Ok(None);
    }
    let Some(source_voxel) = all_axes(&source_axes, |axis| match axis {
        SourceAxis::Exact(number) => Some(*number),
        _ => None,
    }) else {
        return Ok(None);
    };
    if destination_all {
        return Ok(Some(Form::VoxelToAll(voxel_of(&source_voxel)?)));
    }
    // Exact numbers, `?` and steps: one voxel, the steps counted from the source position
    let target = all_axes_indexed(&destination_axes, |index, axis| match axis {
        DestinationAxis::Exact(number) => Some(*number),
        DestinationAxis::Step(step) => Some(source_voxel[index] + *step),
        _ => None,
    });
    match target {
        Some(target) => Ok(Some(Form::SingleVoxel {
            source: voxel_of(&source_voxel)?,
            destination: voxel_of(&target)?,
        })),
        None => Ok(None),
    }
}

/// The value of every axis, if there is one for each
fn all_axes<A, T: Copy>(axes: &[A; 3], value: impl Fn(&A) -> Option<T>) -> Option<[T; 3]> {
    all_axes_indexed(axes, |_, axis| value(axis))
}

fn all_axes_indexed<A, T: Copy>(axes: &[A; 3], value: impl Fn(usize, &A) -> Option<T>) -> Option<[T; 3]> {
    Some([value(0, &axes[0])?, value(1, &axes[1])?, value(2, &axes[2])?])
}

/// A voxel from three numbers that are not negative and fit the index size
fn voxel_of(numbers: &[i64]) -> Result<[u32; 3], &'static str> {
    let mut out = [0u32; 3];
    for (slot, number) in out.iter_mut().zip(numbers) {
        *slot = u32::try_from(*number).map_err(|_| SKIP_CONNECTION_PATTERN_NEGATIVE)?;
    }
    Ok(out)
}

/// The neuron numbers of fixed points. Points outside an area are dropped, as the old core does,
/// and one pair is made per source neuron of the voxel. Sorted, repeats removed
fn known_list(pairs: &[([PatternToken; 3], [PatternToken; 3])], ends: &Ends<'_>) -> Vec<(usize, usize)> {
    let mut list: Vec<(usize, usize)> = Vec::new();
    for (source, destination) in pairs {
        let (Some(source), Some(destination)) = (fixed_voxel(source), fixed_voxel(destination)) else {
            continue;
        };
        if !ends.source_layout.contains_voxel(&source) || !ends.destination_layout.contains_voxel(&destination) {
            continue;
        }
        for rank in 0..ends.source_neurons_per_voxel as usize {
            let from = ends.source_layout.voxel_neuron_to_index(&source, rank).quant_to_usize();
            let to = ends.destination_layout.voxel_neuron_to_index(&destination, 0).quant_to_usize();
            list.push((from, to));
        }
    }
    list.sort_unstable();
    list.dedup();
    list
}

fn fixed_voxel(tokens: &[PatternToken; 3]) -> Option<CorticalAreaVoxelCoordinates<u32>> {
    let mut out = [0usize; 3];
    for (token, slot) in tokens.iter().zip(out.iter_mut()) {
        match token {
            PatternToken::Exact(number) => *slot = usize::try_from(u32::try_from(*number).ok()?).ok()?,
            _ => return None,
        }
    }
    Some(CorticalAreaVoxelCoordinates::new_from_usizes_unchecked(out))
}

//endregion

//endregion

//region Mappers

/// What to register in the genome for a rule, and what to spawn the mapper from
#[derive(Debug, Clone)]
pub enum RuleSpec {
    BuiltInAllToAll,
    AllToVoxel(ConnectivityRuleAllToVoxelParameters<Fiq>),
    VoxelToAll(ConnectivityRuleVoxelToAllParameters<Fiq>),
    SingleVoxel(ConnectivityRuleSingleVoxelMapParameters<Fiq>),
    Vector(ConnectivityRuleVectorParameters<Fiq>),
    KnownList(ConnectivityRuleKnownListParameters<Fiq>),
}

fn voxel(coordinates: [u32; 3]) -> CorticalAreaVoxelCoordinates<u32> {
    CorticalAreaVoxelCoordinates::new_from_usizes_unchecked(coordinates.map(|axis| axis as usize))
}

fn vector_element(vector: [i64; 3]) -> ConnectivityRuleVectorElement<Fiq> {
    // The distances were checked to fit 32 bits in `translate_vectors`
    let axis = |value: i64| {
        (
            value >= 0,
            CorticalAreaVoxelLinearIndex::<u32>::quant_from_usize_unchecked(value.unsigned_abs() as usize),
        )
    };
    ConnectivityRuleVectorElement {
        x: axis(vector[0]),
        y: axis(vector[1]),
        z: axis(vector[2]),
    }
}

/// The parameters of the rule a form is
pub fn spec_of(form: &Form) -> RuleSpec {
    match form {
        Form::AllToAll => RuleSpec::BuiltInAllToAll,
        Form::AllToVoxel(destination) => RuleSpec::AllToVoxel(ConnectivityRuleAllToVoxelParameters(voxel(*destination))),
        Form::VoxelToAll(source) => RuleSpec::VoxelToAll(ConnectivityRuleVoxelToAllParameters(voxel(*source))),
        Form::SingleVoxel { source, destination } => RuleSpec::SingleVoxel(ConnectivityRuleSingleVoxelMapParameters {
            source: voxel(*source),
            destination: voxel(*destination),
        }),
        Form::Vector(vectors) => RuleSpec::Vector(ConnectivityRuleVectorParameters(vectors.iter().copied().map(vector_element).collect())),
        Form::ZeroVector => RuleSpec::Vector(ConnectivityRuleVectorParameters(vec![vector_element([0, 0, 0])])),
        Form::KnownList(pairs) => RuleSpec::KnownList(ConnectivityRuleKnownListParameters(
            pairs
                .iter()
                .map(|(from, to)| {
                    (
                        CorticalAreaNeuronLocalIndex::<u32>::quant_from_usize_unchecked(*from),
                        CorticalAreaNeuronLocalIndex::<u32>::quant_from_usize_unchecked(*to),
                    )
                })
                .collect(),
        )),
    }
}

/// The mapper of a rule between two layouts. Fails if there are more synapses than the index size holds
pub fn spawn_mapper(
    spec: &RuleSpec,
    source: &NeuronLayoutVoxel<Fiq>,
    destination: &NeuronLayoutVoxel<Fiq>,
) -> Result<ConnectivityRuleMapperEnum<Fiq>, &'static str> {
    let (source, destination) = (source.clone(), destination.clone());
    let refused = |_| SKIP_CONNECTION_TOO_MANY_SYNAPSES;
    Ok(match spec {
        RuleSpec::BuiltInAllToAll => ConnectivityRuleMapperAllToAll::init_generator(source, destination, ())
            .map_err(refused)?
            .into_enum(),
        RuleSpec::AllToVoxel(parameters) => ConnectivityRuleMapperAllToVoxel::init_generator(source, destination, parameters.clone())
            .map_err(refused)?
            .into_enum(),
        RuleSpec::VoxelToAll(parameters) => ConnectivityRuleMapperVoxelToAll::init_generator(source, destination, parameters.clone())
            .map_err(refused)?
            .into_enum(),
        RuleSpec::SingleVoxel(parameters) => ConnectivityRuleMapperSingleVoxelMap::init_generator(source, destination, parameters.clone())
            .map_err(refused)?
            .into_enum(),
        RuleSpec::Vector(parameters) => ConnectivityRuleMapperVector::init_generator(source, destination, parameters.clone())
            .map_err(refused)?
            .into_enum(),
        RuleSpec::KnownList(parameters) => ConnectivityRuleMapperKnownList::init_generator(source, destination, parameters.clone())
            .map_err(refused)?
            .into_enum(),
    })
}

/// The synapse data of an entry: the mapper and the multiplier, as a generator
pub fn synaptogenesis_of(
    mapper: ConnectivityRuleMapperEnum<Fiq>,
    multiplier: f32,
) -> SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<Fiq>> {
    let generator = VoxelToVoxelSynaptogenesisGenerator::<Fiq, SMV2VMultiplierFloat32Definition>::new(
        mapper,
        VoxelToVoxelSynaptogenesisGeneratorParameters {
            axon_bundle_properties: SMV2VMultiplierDataAxonBundleProperties {
                multiplier: V2VMultiplier::new(multiplier),
            },
            axon_bundle_internal: (),
            axon_bundle_scratch: (),
            axon_bundle_variance: (),
        },
    );
    SMV2VMultiplierQuantEnum::Float32(generator.into_storage_or_generator_enum()).into()
}

/// Calls `visit` with the source and destination neuron number of every connected pair, in the
/// order of the rule
pub fn visit_pairs(mapper: &ConnectivityRuleMapperEnum<Fiq>, mut visit: impl FnMut(usize, usize)) {
    fn each<M: ConnectivityRuleMapper<Fiq>>(mapper: &M, visit: &mut impl FnMut(usize, usize)) {
        for synapse in mapper.iter() {
            visit(
                synapse.source_neuron_index.quant_to_usize(),
                synapse.destination_neuron_index.quant_to_usize(),
            );
        }
    }
    match mapper {
        ConnectivityRuleMapperEnum::KnownList(mapper) => each(mapper, &mut visit),
        ConnectivityRuleMapperEnum::AllToAll(mapper) => each(mapper, &mut visit),
        ConnectivityRuleMapperEnum::AllToVoxel(mapper) => each(mapper, &mut visit),
        ConnectivityRuleMapperEnum::Pattern(mapper) => each(mapper, &mut visit),
        ConnectivityRuleMapperEnum::SingleVoxelMap(mapper) => each(mapper, &mut visit),
        ConnectivityRuleMapperEnum::VoxelToAll(mapper) => each(mapper, &mut visit),
        ConnectivityRuleMapperEnum::Vector(mapper) => each(mapper, &mut visit),
    }
}

/// The x, y, z and rank of a neuron of a layout
pub fn neuron_place(layout: &NeuronLayoutVoxel<Fiq>, number: usize) -> [u32; 4] {
    use feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutParameters;
    let index = CorticalAreaNeuronLocalIndex::<u32>::quant_from_usize_unchecked(number);
    match layout.get_neuron_layout_context(&index) {
        Ok(place) => place.unwrap_to_array().map(|axis| axis.quant_to_usize() as u32),
        // A number that came from this layout's own mapper is always inside it
        Err(_) => [0; 4],
    }
}

//endregion

//region Rule book

/// A rule a connection needs
#[derive(Clone, Copy)]
pub struct RuleRequest<'a> {
    pub spec: &'a RuleSpec,
    /// Says which requests ask for the same rule
    pub key: &'a str,
    pub name_base: &'a str,
    pub from_morphology: &'a str,
    pub form: &'a Form,
    pub notes: &'a [String],
}

/// The rules made so far, so that connections of the same morphology share one rule
pub struct RuleBook {
    taken_ids: BTreeSet<[u8; 8]>,
    taken_names: BTreeSet<String>,
    made: BTreeMap<String, (ConnectivityRuleIdentifier, String)>,
    entries: Vec<RuleEntry>,
}

impl Default for RuleBook {
    fn default() -> Self {
        Self::new()
    }
}

impl RuleBook {
    pub fn new() -> Self {
        let mut taken_names = BTreeSet::new();
        taken_names.insert(NAME_BUILT_IN_ALL_TO_ALL.to_string());
        Self {
            taken_ids: BTreeSet::new(),
            taken_names,
            made: BTreeMap::new(),
            entries: Vec::new(),
        }
    }

    /// How many rules were made
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// If no rule was made
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The rules made, for the report
    pub fn into_entries(self) -> Vec<RuleEntry> {
        self.entries
    }

    /// The rule asked for, made if it was not yet
    pub fn rule_for(
        &mut self,
        builder: &mut GenomeBuilder<Fiq>,
        request: &RuleRequest<'_>,
    ) -> Result<(ConnectivityRuleIdentifier, String), MigrateError> {
        let RuleRequest {
            spec,
            key,
            name_base,
            from_morphology,
            form,
            notes,
        } = *request;
        if matches!(spec, RuleSpec::BuiltInAllToAll) {
            return Ok((
                ConnectivityRuleIdentifier::AllToAll,
                format!("{NAME_BUILT_IN_ALL_TO_ALL}{NAME_BUILT_IN_SUFFIX}"),
            ));
        }
        if let Some(found) = self.made.get(key) {
            return Ok(found.clone());
        }
        let name = self.free_name(name_base);
        let id = UserDefinedConnectivityRuleID::from_id_bytes(unique_id::<8>(ID_LABEL_RULE, &[key.as_bytes()], &mut self.taken_ids));
        let description = match form {
            Form::ZeroVector => DESCRIPTION_ZERO_VECTOR,
            Form::KnownList(_) => DESCRIPTION_KNOWN_LIST,
            _ => DESCRIPTION_FROM_MORPHOLOGY,
        };
        let metadata = GenomeObjectMetadata::new(name.clone(), description.to_string());
        let identifier = add_rule(builder, spec, metadata, id)?;
        self.entries.push(RuleEntry {
            name: name.clone(),
            id: identifier.to_string(),
            form: form.label().to_string(),
            from_morphology: from_morphology.to_string(),
            notes: notes.to_vec(),
        });
        self.made.insert(key.to_string(), (identifier, name.clone()));
        Ok((identifier, name))
    }

    /// The name, with a suffix if the genome already has a rule of that name
    fn free_name(&mut self, base: &str) -> String {
        let mut name = base.to_string();
        let mut round = 0u32;
        while !self.taken_names.insert(name.clone()) {
            round += 1;
            name = if round == 1 {
                format!("{base}{NAME_TAKEN_SUFFIX}")
            } else {
                format!("{base}{NAME_TAKEN_SUFFIX} {round}")
            };
        }
        name
    }
}

fn add_rule(
    builder: &mut GenomeBuilder<Fiq>,
    spec: &RuleSpec,
    metadata: GenomeObjectMetadata,
    id: UserDefinedConnectivityRuleID,
) -> Result<ConnectivityRuleIdentifier, MigrateError> {
    fn add<CRM: ConnectivityRuleMapperUserDefined<Fiq>>(
        builder: &mut GenomeBuilder<Fiq>,
        metadata: GenomeObjectMetadata,
        parameters: CRM::InitParameters,
        id: UserDefinedConnectivityRuleID,
    ) -> Result<ConnectivityRuleIdentifier, MigrateError> {
        builder
            .add_connectivity_rule_with_typed_parameters::<CRM>(metadata, parameters, Some(id))
            .map_err(|source| MigrateError::Builder {
                what: "a connectivity rule",
                source,
            })
    }
    match spec {
        RuleSpec::BuiltInAllToAll => Ok(ConnectivityRuleIdentifier::AllToAll),
        RuleSpec::AllToVoxel(parameters) => add::<ConnectivityRuleMapperAllToVoxel<Fiq>>(builder, metadata, parameters.clone(), id),
        RuleSpec::VoxelToAll(parameters) => add::<ConnectivityRuleMapperVoxelToAll<Fiq>>(builder, metadata, parameters.clone(), id),
        RuleSpec::SingleVoxel(parameters) => add::<ConnectivityRuleMapperSingleVoxelMap<Fiq>>(builder, metadata, parameters.clone(), id),
        RuleSpec::Vector(parameters) => add::<ConnectivityRuleMapperVector<Fiq>>(builder, metadata, parameters.clone(), id),
        RuleSpec::KnownList(parameters) => add::<ConnectivityRuleMapperKnownList<Fiq>>(builder, metadata, parameters.clone(), id),
    }
}

//endregion
