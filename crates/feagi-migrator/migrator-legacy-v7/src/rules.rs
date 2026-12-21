//! Connections: the old morphology of each one as a rule of the new core, and the rules made.
//!
//! One old connection becomes one mapping entry. The rule is the exact equal of the old
//! morphology for the two areas, or the connection is skipped with a reason.

use crate::constants::*;
use crate::error::MigrateError;
use crate::ids::unique_id;
use crate::input::{ModulatorsV7, MorphologyV7, OldCoreNumber, RuleV7};
use crate::old_projector;
use crate::report::RuleEntry;
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::voxels::{CorticalAreaVoxelCoordinates, CorticalAreaVoxelLinearIndex};
use feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutParameters;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_voxel::{
    ConnectivityRuleAllToVoxelParameters, ConnectivityRuleMapperAllToVoxel,
};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::known_list::{
    ConnectivityRuleKnownListParameters, ConnectivityRuleMapperKnownList,
};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::pattern::{
    ConnectivityRuleMapperPattern, ConnectivityRulePatternPair, ConnectivityRulePatternParameters, PatternElementValue,
};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::randomizer::{
    ConnectivityRuleMapperRandomizer, ConnectivityRuleRandomizerParameters,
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
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapper, ConnectivityRuleMapperEnum, ConnectivityRuleMapperInitError};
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
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{
    ConnectivityRuleIdentifier, ConnectivityRuleMapperUserDefined, ConnectivityRuleMappingContainerEnum, ConnectivityRuleMappingInnateAllToAll,
    ConnectivityRuleMappingInnateProjector, ConnectivityRuleMappingInnateTransposeXY, ConnectivityRuleMappingInnateTransposeYZ, ConnectivityRuleMappingInnateTransposeXZ, ConnectivityRuleMappingInnateLastToFirst, ConnectivityRuleMappingInnateFirstToLast, ConnectivityRuleMappingInnateSweeper, ConnectivityRuleMappingInnateTile, ConnectivityRuleMappingInnateRotatorZ, UserDefinedConnectivityRuleID,
};
use feagi_genome::genome_worker::genome_server::requests::pattern_text::{PatternTextElement, PatternTextElementError};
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
    pub delay: SynapticDelay,
}

/// The delay of a connection. The old core reads it as an unsigned whole number, and anything else, or a missing
/// value, as the default. A delay above 255 does not fit its byte and is read as 1 as well
pub fn read_delay(rule: &RuleV7) -> Result<SynapticDelay, &'static str> {
    match rule.synaptic_delay_bursts.and_then(OldCoreNumber::whole) {
        Some(0) => Err(SKIP_CONNECTION_DELAY_ZERO),
        Some(delay) => Ok(u8::try_from(delay).ok().and_then(|delay| SynapticDelay::new(delay).ok()).unwrap_or_default()),
        None => Ok(SynapticDelay::SHORTEST),
    }
}

/// The checks that do not depend on the morphology: a connection that the new core would wire
/// differently is skipped
pub fn check_connection(rule: &RuleV7) -> Result<ConnectionSettings, &'static str> {
    let delay = read_delay(rule)?;
    if ModulatorsV7::lists_any(rule.modulators.as_ref()) {
        return Err(SKIP_CONNECTION_MODULATORS);
    }
    // The old core keeps the whole number in one byte, cutting off the rest, and a synapse is wired
    // if a random number from 0 to 99 is below it
    if let Some(attractivity) = rule.synapse_attractivity.and_then(OldCoreNumber::whole).filter(|&value| (value as u8) < FULL_ATTRACTIVITY) {
        return Err(if attractivity > u64::from(u8::MAX) { SKIP_CONNECTION_ATTRACTIVITY_WRAPS } else { SKIP_CONNECTION_ATTRACTIVITY });
    }
    let multiplier = rule.post_synaptic_current_multiplier.unwrap_or(DEFAULT_MULTIPLIER) as f32;
    if !multiplier.is_finite() {
        return Err(SKIP_CONNECTION_MULTIPLIER);
    }
    Ok(ConnectionSettings {
        multiplier,
        is_plastic: rule.plasticity_flag == Some(true),
        delay,
    })
}

//endregion

//region Forms

/// A rule that every genome has, and that no file stores
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuiltInRule {
    AllToAll,
    Projector,
    TransposeXY,
    TransposeYZ,
    TransposeXZ,
    LastToFirst,
    FirstToLast,
    Sweeper,
    Tile,
    RotatorZ,
}

impl BuiltInRule {
    /// Every built in rule of the new core
    pub const ALL: [BuiltInRule; 10] = [
        BuiltInRule::AllToAll,
        BuiltInRule::Projector,
        BuiltInRule::TransposeXY,
        BuiltInRule::TransposeYZ,
        BuiltInRule::TransposeXZ,
        BuiltInRule::LastToFirst,
        BuiltInRule::FirstToLast,
        BuiltInRule::Sweeper,
        BuiltInRule::Tile,
        BuiltInRule::RotatorZ,
    ];

    pub fn identifier(&self) -> ConnectivityRuleIdentifier {
        match *self {
            BuiltInRule::AllToAll => ConnectivityRuleIdentifier::AllToAll,
            BuiltInRule::Projector => ConnectivityRuleIdentifier::Projector,
            BuiltInRule::TransposeXY => ConnectivityRuleIdentifier::TransposeXY,
            BuiltInRule::TransposeYZ => ConnectivityRuleIdentifier::TransposeYZ,
            BuiltInRule::TransposeXZ => ConnectivityRuleIdentifier::TransposeXZ,
            BuiltInRule::LastToFirst => ConnectivityRuleIdentifier::LastToFirst,
            BuiltInRule::FirstToLast => ConnectivityRuleIdentifier::FirstToLast,
            BuiltInRule::Sweeper => ConnectivityRuleIdentifier::Sweeper,
            BuiltInRule::Tile => ConnectivityRuleIdentifier::Tile,
            BuiltInRule::RotatorZ => ConnectivityRuleIdentifier::RotatorZ,
        }
    }

    fn container(&self) -> ConnectivityRuleMappingContainerEnum<Fiq> {
        match *self {
            BuiltInRule::AllToAll => ConnectivityRuleMappingContainerEnum::AllToAll(ConnectivityRuleMappingInnateAllToAll),
            BuiltInRule::Projector => ConnectivityRuleMappingContainerEnum::Projector(ConnectivityRuleMappingInnateProjector),
            BuiltInRule::TransposeXY => ConnectivityRuleMappingContainerEnum::TransposeXY(ConnectivityRuleMappingInnateTransposeXY),
            BuiltInRule::TransposeYZ => ConnectivityRuleMappingContainerEnum::TransposeYZ(ConnectivityRuleMappingInnateTransposeYZ),
            BuiltInRule::TransposeXZ => ConnectivityRuleMappingContainerEnum::TransposeXZ(ConnectivityRuleMappingInnateTransposeXZ),
            BuiltInRule::LastToFirst => ConnectivityRuleMappingContainerEnum::LastToFirst(ConnectivityRuleMappingInnateLastToFirst),
            BuiltInRule::FirstToLast => ConnectivityRuleMappingContainerEnum::FirstToLast(ConnectivityRuleMappingInnateFirstToLast),
            BuiltInRule::Sweeper => ConnectivityRuleMappingContainerEnum::Sweeper(ConnectivityRuleMappingInnateSweeper),
            BuiltInRule::Tile => ConnectivityRuleMappingContainerEnum::Tile(ConnectivityRuleMappingInnateTile),
            BuiltInRule::RotatorZ => ConnectivityRuleMappingContainerEnum::RotatorZ(ConnectivityRuleMappingInnateRotatorZ),
        }
    }

    /// The name the new core gives the rule, with the mark that it is built in
    pub fn display_name(&self) -> String {
        format!("{}{NAME_BUILT_IN_SUFFIX}", self.container().get_name())
    }
}

/// The rule of the new core an old morphology is the exact equal of
#[derive(Debug, Clone, PartialEq)]
pub enum Form {
    /// A rule without parameters, that the new core has built in
    BuiltIn(BuiltInRule),
    AllToVoxel([u32; 3]),
    VoxelToAll([u32; 3]),
    SingleVoxel {
        source: [u32; 3],
        destination: [u32; 3],
    },
    /// The distinct vectors, in the order of the file
    Vector(Vec<[i64; 3]>),
    /// Pairs of patterns, which the new core reads as the old one does
    Pattern(ConnectivityRulePatternParameters),
    /// Every pair by neuron number, where no rule of the new core makes the same
    KnownList(Vec<(usize, usize)>),
    /// With its seed
    Randomizer(u64),
}

impl Form {
    /// The name in the report
    pub fn label(&self) -> &'static str {
        match self {
            Form::AllToVoxel(_) => FORM_ALL_TO_VOXEL,
            Form::VoxelToAll(_) => FORM_VOXEL_TO_ALL,
            Form::SingleVoxel { .. } => FORM_SINGLE_VOXEL,
            Form::Vector(_) => FORM_VECTOR,
            Form::Pattern(_) => FORM_PATTERN,
            Form::BuiltIn(BuiltInRule::AllToAll) => FORM_ALL_TO_ALL,
            Form::BuiltIn(BuiltInRule::Projector | BuiltInRule::TransposeXY | BuiltInRule::TransposeYZ | BuiltInRule::TransposeXZ) => FORM_PROJECTOR,
            Form::BuiltIn(
                BuiltInRule::LastToFirst | BuiltInRule::FirstToLast | BuiltInRule::Sweeper | BuiltInRule::Tile | BuiltInRule::RotatorZ,
            ) => FORM_FUNCTION,
            Form::KnownList(_) => FORM_KNOWN_LIST,
            Form::Randomizer(_) => FORM_RANDOMIZER,
        }
    }

    /// The same for all connections that can share one rule. Of a morphology that is mostly all of them, but
    /// a list is made for the sizes of two areas, and a randomizer has a seed
    pub fn sharing_key(&self, morphology_id: &str, ends: &Ends<'_>) -> String {
        let label = self.label();
        match self {
            Form::KnownList(_) => {
                let [source, destination] = [ends.source_layout, ends.destination_layout]
                    .map(|layout| layout.get_cortical_layout_context().as_slice().map(|axis| axis.quant_to_usize()));
                format!("{label}|{morphology_id}|{source:?}|{destination:?}")
            }
            Form::Randomizer(seed) => format!("{label}|{morphology_id}|{seed}"),
            _ => format!("{label}|{morphology_id}"),
        }
    }
}

/// The areas at the two ends, as far as a translation needs them
pub struct Ends<'a> {
    pub source_layout: &'a NeuronLayoutVoxel<Fiq>,
    pub source_dimensions: [u32; 3],
    pub destination_layout: &'a NeuronLayoutVoxel<Fiq>,
    pub destination_dimensions: [u32; 3],
}

/// The seed of a connection, used if it is a randomizer
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seed {
    Stored(u64),
    MadeUp(u64),
}

/// A form and what to say about it
pub struct Translation {
    pub form: Form,
    pub notes: Vec<String>,
}

/// The exact equal of a morphology between two areas, or why there is none. The old core picks
/// what to do by the type of the morphology first, and for functions and composites by its name
/// (`apply_single_morphology_rule`, `apply_function_morphology`)
pub fn translate(morphology_id: &str, morphology: &MorphologyV7, ends: &Ends<'_>, seed: Seed) -> Result<Translation, &'static str> {
    let (kind, inferred) = morphology.kind_and_inferred().ok_or(SKIP_CONNECTION_TYPE)?;
    let mut translation = match kind {
        OLD_TYPE_VECTORS => translate_vectors(morphology),
        OLD_TYPE_PATTERNS => translate_patterns(morphology, ends),
        OLD_TYPE_FUNCTIONS => translate_function(morphology_id, ends, seed),
        OLD_TYPE_COMPOSITE => translate_composite(morphology_id),
        _ => Err(SKIP_CONNECTION_TYPE),
    }?;
    if inferred {
        translation.notes.push(NOTE_TYPE_INFERRED.to_string());
    }
    Ok(translation)
}

/// The functions with an equal in the new core. Any other name makes other wiring in the old core, or
/// none. `tile` as a function is one of those: the old core wires it only as a composite
fn translate_function(morphology_id: &str, ends: &Ends<'_>, seed: Seed) -> Result<Translation, &'static str> {
    let form = match morphology_id {
        OLD_PROJECTOR => return translate_projector(BuiltInRule::Projector, [0, 1, 2], ends),
        OLD_TRANSPOSE_XY => return translate_projector(BuiltInRule::TransposeXY, [1, 0, 2], ends),
        OLD_TRANSPOSE_YZ => return translate_projector(BuiltInRule::TransposeYZ, [0, 2, 1], ends),
        OLD_TRANSPOSE_XZ => return translate_projector(BuiltInRule::TransposeXZ, [2, 1, 0], ends),
        OLD_RANDOMIZER => return Ok(translate_randomizer(seed)),
        OLD_LAST_TO_FIRST => Form::BuiltIn(BuiltInRule::LastToFirst),
        OLD_FIRST_TO_LAST => Form::BuiltIn(BuiltInRule::FirstToLast),
        OLD_SWEEPER => Form::BuiltIn(BuiltInRule::Sweeper),
        OLD_ROTATOR_Z => Form::BuiltIn(BuiltInRule::RotatorZ),
        OLD_TILE => return Err(SKIP_CONNECTION_TILE_AS_FUNCTION),
        _ => return Err(SKIP_CONNECTION_FUNCTION),
    };
    Ok(Translation { form, notes: Vec::new() })
}

/// The built in projector or transpose, or the list of pairs for sizes where the old core connects others.
/// `from_axis` is the source axis that each destination axis is scaled from
fn translate_projector(rule: BuiltInRule, from_axis: [usize; 3], ends: &Ends<'_>) -> Result<Translation, &'static str> {
    Ok(match old_projector::pairs_if_different(ends, from_axis)? {
        None => Translation {
            form: Form::BuiltIn(rule),
            notes: Vec::new(),
        },
        Some(pairs) => Translation {
            form: Form::KnownList(pairs),
            notes: vec![NOTE_PROJECTOR_LISTED.to_string()],
        },
    })
}

fn translate_randomizer(seed: Seed) -> Translation {
    match seed {
        Seed::Stored(seed) => Translation {
            form: Form::Randomizer(seed),
            notes: Vec::new(),
        },
        Seed::MadeUp(seed) => Translation {
            form: Form::Randomizer(seed),
            notes: vec![NOTE_SEED_MADE_UP.to_string()],
        },
    }
}

/// The old core wires one composite, `tile`, and ignores the stored seed, pattern and mapper of it
fn translate_composite(morphology_id: &str) -> Result<Translation, &'static str> {
    if morphology_id != OLD_TILE {
        return Err(SKIP_CONNECTION_COMPOSITE);
    }
    Ok(Translation {
        form: Form::BuiltIn(BuiltInRule::Tile),
        notes: Vec::new(),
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

fn source_axis(element: &PatternElementValue) -> SourceAxis {
    match element {
        PatternElementValue::Number(number) => SourceAxis::Exact(i64::from(*number)),
        PatternElementValue::NumberRange(..) => SourceAxis::Selects,
        _ => SourceAxis::Any,
    }
}

fn destination_axis(element: &PatternElementValue) -> DestinationAxis {
    match element {
        PatternElementValue::Wildcard => DestinationAxis::All,
        PatternElementValue::Number(number) => DestinationAxis::Exact(i64::from(*number)),
        PatternElementValue::SameAsSource => DestinationAxis::Step(0),
        PatternElementValue::SourceOffset(step) => DestinationAxis::Step(i64::from(*step)),
        _ => DestinationAxis::Other,
    }
}

fn translate_patterns(morphology: &MorphologyV7, ends: &Ends<'_>) -> Result<Translation, &'static str> {
    let written = morphology.parameters.as_ref().and_then(|parameters| parameters.patterns.as_ref());
    let written = written.filter(|pairs| !pairs.is_empty()).ok_or(SKIP_CONNECTION_PATTERN)?;
    // Every axis is read, so that the reason named is the same whatever the order of the pairs
    let mut errors: Vec<PatternTextElementError> = Vec::new();
    let mut pairs: Vec<ConnectivityRulePatternPair> = Vec::new();
    for (source, destination) in written {
        let (Ok(source), Ok(destination)) = (<&[PatternTextElement; 3]>::try_from(source.as_slice()), <&[PatternTextElement; 3]>::try_from(destination.as_slice()))
        else {
            return Err(SKIP_CONNECTION_PATTERN_UNREADABLE);
        };
        let mut read = |axes: &[PatternTextElement; 3]| {
            let mut out = [PatternElementValue::Wildcard; 3];
            for (slot, element) in out.iter_mut().zip(axes) {
                match PatternElementValue::try_from(element) {
                    Ok(value) => *slot = value,
                    Err(error) => errors.push(error),
                }
            }
            out
        };
        let (source, destination) = (read(source), read(destination));
        pairs.push(ConnectivityRulePatternPair { source, destination });
    }
    // The old core refuses a negative position, and with it the whole connection
    for (error, reason) in [
        (PatternTextElementError::Unreadable, SKIP_CONNECTION_PATTERN_UNREADABLE),
        (PatternTextElementError::Negative, SKIP_CONNECTION_PATTERN_NEGATIVE),
        (PatternTextElementError::TooLarge, SKIP_CONNECTION_PATTERN_TOO_LARGE),
    ] {
        if errors.contains(&error) {
            return Err(reason);
        }
    }

    if let [pair] = pairs.as_slice()
        && let Some(form) = simple_form(&pair.source, &pair.destination)?
    {
        return Ok(Translation { form, notes: Vec::new() });
    }

    check_same_as_old_core(&pairs, ends)?;
    Ok(Translation {
        form: Form::Pattern(ConnectivityRulePatternParameters(pairs)),
        notes: Vec::new(),
    })
}

/// Where the new pattern rule and the old matcher differ (`07-pattern-rule-design.md`, section 8)
/// for a rule that was read without error: a relative range whose end falls below 0 for some source
/// position, a destination range up to the largest number, and offsets that make the old core's
/// own `i32` sum of a source position and an offset overflow (`expand_axis`). Those pairs are not
/// converted: what the old core wires for them is not the documented result
fn check_same_as_old_core(pairs: &[ConnectivityRulePatternPair], ends: &Ends<'_>) -> Result<(), &'static str> {
    for pair in pairs {
        for (axis, element) in pair.destination.iter().enumerate() {
            // The old sum is the source position plus the offset, plus one for the end of a range
            let highest_source = i64::from(ends.source_dimensions[axis]) - 1;
            let overflows = |offset: i32| highest_source + i64::from(offset) + 1 > i64::from(i32::MAX);
            let too_large = match *element {
                PatternElementValue::NumberRange(_, last) => last == i32::MAX,
                PatternElementValue::SourceOffset(offset) => overflows(offset),
                PatternElementValue::SourceOffsetRange(_, last) => overflows(last),
                _ => false,
            };
            if too_large {
                return Err(SKIP_CONNECTION_PATTERN_TOO_LARGE);
            }
        }
        // Only source positions that take part can reach the end below 0, and the lowest one reaches it first
        let mut lowest = [0i64; 3];
        let mut has_source = true;
        for (axis, slot) in lowest.iter_mut().enumerate() {
            match lowest_source_position(&pair.source[axis], ends.source_dimensions[axis]) {
                Some(position) => *slot = position,
                None => has_source = false,
            }
        }
        if !has_source {
            continue;
        }
        for (axis, element) in pair.destination.iter().enumerate() {
            if let PatternElementValue::SourceOffsetRange(_, last) = *element
                && lowest[axis] + i64::from(last) + 1 < 0
            {
                return Err(SKIP_CONNECTION_PATTERN_RANGE_BELOW_ZERO);
            }
        }
    }
    Ok(())
}

/// The lowest source position of an axis of `size` that the element selects, if it selects any
fn lowest_source_position(element: &PatternElementValue, size: u32) -> Option<i64> {
    let last = i64::from(size) - 1;
    match *element {
        PatternElementValue::Number(number) => (i64::from(number) <= last).then_some(i64::from(number)),
        PatternElementValue::NumberRange(first, end) => {
            let (first, end) = (i64::from(first).max(0), i64::from(end).min(last));
            (first <= end).then_some(first)
        }
        _ => (last >= 0).then_some(0),
    }
}

/// The simple rule one pair of patterns is the exact equal of (the table of the design)
fn simple_form(source: &[PatternElementValue; 3], destination: &[PatternElementValue; 3]) -> Result<Option<Form>, &'static str> {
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
        return Ok(Some(Form::BuiltIn(BuiltInRule::AllToAll)));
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

//endregion

//endregion

//region Mappers

/// What to register in the genome for a rule, and what to spawn the mapper from
#[derive(Debug, Clone)]
pub enum RuleSpec {
    /// Nothing to register: the rule is in every genome
    BuiltIn(BuiltInRule),
    AllToVoxel(ConnectivityRuleAllToVoxelParameters<Fiq>),
    VoxelToAll(ConnectivityRuleVoxelToAllParameters<Fiq>),
    SingleVoxel(ConnectivityRuleSingleVoxelMapParameters<Fiq>),
    Vector(ConnectivityRuleVectorParameters<Fiq>),
    Pattern(ConnectivityRulePatternParameters),
    KnownList(ConnectivityRuleKnownListParameters<Fiq>),
    Randomizer(ConnectivityRuleRandomizerParameters),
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
        Form::BuiltIn(rule) => RuleSpec::BuiltIn(*rule),
        Form::AllToVoxel(destination) => RuleSpec::AllToVoxel(ConnectivityRuleAllToVoxelParameters(voxel(*destination))),
        Form::VoxelToAll(source) => RuleSpec::VoxelToAll(ConnectivityRuleVoxelToAllParameters(voxel(*source))),
        Form::SingleVoxel { source, destination } => RuleSpec::SingleVoxel(ConnectivityRuleSingleVoxelMapParameters {
            source: voxel(*source),
            destination: voxel(*destination),
        }),
        Form::Vector(vectors) => RuleSpec::Vector(ConnectivityRuleVectorParameters(vectors.iter().copied().map(vector_element).collect())),
        Form::Pattern(parameters) => RuleSpec::Pattern(parameters.clone()),
        Form::KnownList(pairs) => {
            let neuron = |number: usize| CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(number);
            RuleSpec::KnownList(ConnectivityRuleKnownListParameters(
                pairs
                    .iter()
                    .map(|(source, destination)| (neuron(*source), neuron(*destination)))
                    .collect(),
            ))
        }
        Form::Randomizer(seed) => RuleSpec::Randomizer(ConnectivityRuleRandomizerParameters { seed: *seed }),
    }
}

/// The mapper of a rule between two layouts. Fails if there are more synapses than the index size holds
pub fn spawn_mapper(
    spec: &RuleSpec,
    source: &NeuronLayoutVoxel<Fiq>,
    destination: &NeuronLayoutVoxel<Fiq>,
) -> Result<ConnectivityRuleMapperEnum<Fiq>, &'static str> {
    let (source, destination) = (source.clone(), destination.clone());
    let refused = |error: ConnectivityRuleMapperInitError| match error {
        ConnectivityRuleMapperInitError::TooManySynapses => SKIP_CONNECTION_TOO_MANY_SYNAPSES,
        ConnectivityRuleMapperInitError::NegativePosition => SKIP_CONNECTION_PATTERN_NEGATIVE,
    };
    Ok(match spec {
        RuleSpec::BuiltIn(rule) => rule.container().spawn_mapper(source, destination).map_err(refused)?,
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
        RuleSpec::Pattern(parameters) => ConnectivityRuleMapperPattern::init_generator(source, destination, parameters.clone())
            .map_err(refused)?
            .into_enum(),
        RuleSpec::KnownList(parameters) => ConnectivityRuleMapperKnownList::init_generator(source, destination, parameters.clone())
            .map_err(refused)?
            .into_enum(),
        RuleSpec::Randomizer(parameters) => ConnectivityRuleMapperRandomizer::init_generator(source, destination, *parameters)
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
    mapper.for_each_synapse(|synapse| {
        visit(
            synapse.source_neuron_index.quant_to_usize(),
            synapse.destination_neuron_index.quant_to_usize(),
        );
    });
}

/// The x, y, z and rank of a neuron of a layout
pub fn neuron_place(layout: &NeuronLayoutVoxel<Fiq>, number: usize) -> [u32; 4] {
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
        // The names of the built in rules are taken in every genome
        let taken_names = BuiltInRule::ALL.iter().map(|rule| rule.container().get_name().to_string()).collect();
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
        if let RuleSpec::BuiltIn(rule) = spec {
            return Ok((rule.identifier(), rule.display_name()));
        }
        if let Some(found) = self.made.get(key) {
            return Ok(found.clone());
        }
        let name = self.free_name(name_base);
        let id = UserDefinedConnectivityRuleID::from_id_bytes(unique_id::<8>(ID_LABEL_RULE, &[key.as_bytes()], &mut self.taken_ids));
        let metadata = GenomeObjectMetadata::new(name.clone(), DESCRIPTION_FROM_MORPHOLOGY.to_string());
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
        RuleSpec::BuiltIn(rule) => Ok(rule.identifier()),
        RuleSpec::AllToVoxel(parameters) => add::<ConnectivityRuleMapperAllToVoxel<Fiq>>(builder, metadata, parameters.clone(), id),
        RuleSpec::VoxelToAll(parameters) => add::<ConnectivityRuleMapperVoxelToAll<Fiq>>(builder, metadata, parameters.clone(), id),
        RuleSpec::SingleVoxel(parameters) => add::<ConnectivityRuleMapperSingleVoxelMap<Fiq>>(builder, metadata, parameters.clone(), id),
        RuleSpec::Vector(parameters) => add::<ConnectivityRuleMapperVector<Fiq>>(builder, metadata, parameters.clone(), id),
        RuleSpec::Pattern(parameters) => add::<ConnectivityRuleMapperPattern<Fiq>>(builder, metadata, parameters.clone(), id),
        RuleSpec::KnownList(parameters) => add::<ConnectivityRuleMapperKnownList<Fiq>>(builder, metadata, parameters.clone(), id),
        RuleSpec::Randomizer(parameters) => add::<ConnectivityRuleMapperRandomizer<Fiq>>(builder, metadata, *parameters, id),
    }
}

//endregion
