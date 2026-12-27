//! The names the old core had for the connectivity rules that are built in now. The genome knows only the current ones, so a call
//! that names a rule gets the current name here, unless the genome has a rule of that very name

use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::feagi_message::request::feagi_request_message_category::FeagiCategoryRequester;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::projector::ConnectivityRuleMapperProjector;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::{
    CorticalAreaIdOnly, CreateCorticalAreaPropertiesFeagiRequestMessage,
};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::{
    CorticalMappingRequestCategory, CorticalMappingRequests, CorticalMappingResponses, MappingRule, MorphologyRequestCategory, MorphologyRequests, MorphologyResponses, ReadInfoFeagiRequestMessage, ReadInfoFeagiRequestMessageError,
};

use super::area_edits::CorticalAreas;
use crate::runtimes::brain_server::designer_brain_server::FIQ;

pub(crate) type Mappings = FeagiCategoryRequester<CorticalMappingRequestCategory, FeagiRequestResponseChannelsAllocBackend>;
pub(crate) type Rules = FeagiCategoryRequester<MorphologyRequestCategory, FeagiRequestResponseChannelsAllocBackend>;

/// A rule that has another name now
struct RenamedRule {
    old: &'static str,
    now: &'static str,
    /// The source axis that each destination axis is scaled from, if the rule scales one area to the other
    scaled_from: Option<[usize; 3]>,
}

const fn renamed(old: &'static str, now: &'static str, scaled_from: Option<[usize; 3]>) -> RenamedRule {
    RenamedRule { old, now, scaled_from }
}

const RENAMED_RULES: [RenamedRule; 9] = [
    renamed("projector", "Projector", Some([0, 1, 2])),
    renamed("transpose_xy", "Transpose XY", Some([1, 0, 2])),
    renamed("transpose_yz", "Transpose YZ", Some([0, 2, 1])),
    renamed("transpose_xz", "Transpose XZ", Some([2, 1, 0])),
    renamed("last_to_first", "Last to First", None),
    renamed("first_to_last", "First to Last", None),
    renamed("sweeper", "Sweeper", None),
    renamed("tile", "Tile", None),
    renamed("rotator_z", "Rotator Z", None),
];

//region Answering

/// Sends a call about mappings on to the genome, and gives its answer. An old rule name becomes the current one if that rule connects
/// the two areas as the old one did. Else it goes on as sent, and the genome refuses it. None if the genome's worker is gone
pub(super) async fn answer_mapping(
    mappings: &mut Mappings,
    rules: &mut Rules,
    areas: &mut CorticalAreas,
    mut request: CorticalMappingRequests,
) -> Option<CorticalMappingResponses> {
    if let CorticalMappingRequests::EditMappingProperties(edit) = &mut request {
        take_old_names(rules, areas, [&edit.src_cortical_area, &edit.dst_cortical_area], &mut edit.mapping_string).await;
    }
    mappings.make_request(request).await.ok()
}

/// `between` are the source and the destination of the mapping
pub(super) async fn take_old_names(rules: &mut Rules, areas: &mut CorticalAreas, between: [&CorticalIdentifierBase64; 2], mapping: &mut [MappingRule]) {
    // Both areas are the same for every rule, so they are read once
    let mut sizes = None;
    for asked in mapping {
        let Some(rule) = renamed_rule(rules, &asked.morphology_id).await else {
            continue;
        };
        let (source, destination) = match sizes {
            Some(sizes) => sizes,
            None => *sizes.insert((size_of(areas, between[0]).await, size_of(areas, between[1]).await)),
        };
        if let (Some(source), Some(destination)) = (source, destination) {
            if connects_as_before(rule, source, destination) {
                asked.morphology_id = rule.now.to_string();
            }
        }
    }
}

async fn size_of(areas: &mut CorticalAreas, area: &CorticalIdentifierBase64) -> Option<[u32; 3]> {
    let message = CreateCorticalAreaPropertiesFeagiRequestMessage::new(CorticalAreaIdOnly { cortical_id: *area });
    Some(areas.request(message).await.ok()?.ok()?.info.cortical_dimensions)
}

/// Sends a call about rules on to the genome, and gives its answer under the name that was asked for. None if the genome's worker is
/// gone
pub(super) async fn answer_rule(rules: &mut Rules, mut request: MorphologyRequests) -> Option<MorphologyResponses> {
    let mut asked_name = None;
    match &mut request {
        MorphologyRequests::ReadInfo(message) => asked_name = take_old_name(rules, &mut message.morphology_id).await,
        MorphologyRequests::CreateMorphologyProperties(message) => asked_name = take_old_name(rules, &mut message.morphology_name).await,
        MorphologyRequests::CreateMorphologyUsage(message) => _ = take_old_name(rules, &mut message.morphology_name).await,
        MorphologyRequests::EditMorphology(message) => _ = take_old_name(rules, &mut message.morphology_name).await,
        MorphologyRequests::DeleteMorphology(message) => _ = take_old_name(rules, &mut message.morphology_name).await,
        // A new rule can't have an old name. The genome refuses the current one, as it has that rule
        MorphologyRequests::CreateMorphology(message) => _ = take_old_name(rules, &mut message.morphology_name).await,
        MorphologyRequests::EditRename(message) => {
            take_old_names_of_rename(rules, &mut message.old_morphology_id, &mut message.new_morphology_id).await
        }
        _ => {}
    }
    let mut response = rules.make_request(request).await.ok()?;
    if let Some(asked_name) = asked_name {
        match &mut response {
            MorphologyResponses::ReadInfo(Ok(rule)) => rule.morphology_name = asked_name,
            MorphologyResponses::CreateMorphologyProperties(Ok(rule)) => rule.morphology_name = asked_name,
            _ => {}
        }
    }
    Some(response)
}

pub(super) async fn take_old_names_of_rename(rules: &mut Rules, from: &mut String, to: &mut String) {
    take_old_name(rules, from).await;
    // The genome leaves out the space around a new name
    let mut new_name = to.trim().to_string();
    if take_old_name(rules, &mut new_name).await.is_some() {
        *to = new_name;
    }
}

/// Turns the name into the current one if it is an old one. Then gives the old one
pub(super) async fn take_old_name(rules: &mut Rules, name: &mut String) -> Option<String> {
    let rule = renamed_rule(rules, name).await?;
    Some(core::mem::replace(name, rule.now.to_string()))
}

/// The rule that had this name in the old core. None if the genome has a rule of that very name, which is the one that is meant
async fn renamed_rule(rules: &mut Rules, name: &str) -> Option<&'static RenamedRule> {
    let rule = RENAMED_RULES.iter().find(|rule| rule.old == name)?;
    let named = rules.request(ReadInfoFeagiRequestMessage::new(name.to_string())).await;
    matches!(named, Ok(Err(ReadInfoFeagiRequestMessageError::MorphologyNotFound))).then_some(rule)
}

//endregion

//region The same connections

/// Whether the built in rule connects two areas of these sizes as the old rule did. The projector and the transposes of the
/// old core divided 32 bit floats, so for some sizes they paired a few other voxels
fn connects_as_before(rule: &RenamedRule, source: [u32; 3], destination: [u32; 3]) -> bool {
    rule.scaled_from.is_none_or(|axes| axes.into_iter().zip(destination).all(|(from, to)| projects_as_before(source[from], to)))
}

/// Whether the projector pairs the same positions along an axis as the old one. Asks it, between two rows of voxels
fn projects_as_before(source_length: u32, destination_length: u32) -> bool {
    let row = |length| {
        let dimensions = NeuronLayoutVoxel::<FIQ>::checked_dimensions([length, 1, 1, 1]).ok()?;
        Some(NeuronLayoutVoxel::<FIQ>::new_with_writer::<SpatialIndexerWriterIncrementing>(dimensions))
    };
    let (Some(source), Some(destination)) = (row(source_length), row(destination_length)) else {
        return false;
    };
    let Ok(mapper) = ConnectivityRuleMapperProjector::<FIQ>::init_generator(source, destination, ()) else {
        return false;
    };
    let pairs = mapper.iter().map(|synapse| {
        (
            synapse.source_neuron_index.quant_to_usize() as u32,
            synapse.destination_neuron_index.quant_to_usize() as u32,
        )
    });
    old_pairs(source_length, destination_length).eq(pairs)
}

/// The (source, destination) positions the old core paired along one axis, in order
fn old_pairs(source_length: u32, destination_length: u32) -> impl Iterator<Item = (u32, u32)> {
    let (longer, shorter) = (source_length.max(destination_length), source_length.min(destination_length));
    let ratio = longer as f32 / shorter as f32;
    (0..longer).filter_map(move |position| {
        let scaled = if longer == shorter { position } else { (position as f32 / ratio) as u32 };
        // May round up to the end of the axis, where the old core found no voxel
        (scaled < shorter).then_some(if source_length >= destination_length {
            (position, scaled)
        } else {
            (scaled, position)
        })
    })
}

//endregion
