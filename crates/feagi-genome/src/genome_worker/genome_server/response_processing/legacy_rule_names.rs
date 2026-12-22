//! The names the old core had for connectivity rules that are built in here. Requests that name a rule may use them, unless
//! the genome has a rule of that very name

use crate::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::ConnectivityRuleIdentifier;
use crate::data::genomes::designer::voxel_dimensions;
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::projector::ConnectivityRuleMapperProjector;

/// The built in rule that the old core had under this name
pub(super) fn built_in_of(old_name: &str) -> Option<ConnectivityRuleIdentifier> {
    use ConnectivityRuleIdentifier as Rule;
    Some(match old_name {
        "projector" => Rule::Projector,
        "transpose_xy" => Rule::TransposeXY,
        "transpose_yz" => Rule::TransposeYZ,
        "transpose_xz" => Rule::TransposeXZ,
        "last_to_first" => Rule::LastToFirst,
        "first_to_last" => Rule::FirstToLast,
        "sweeper" => Rule::Sweeper,
        "tile" => Rule::Tile,
        "rotator_z" => Rule::RotatorZ,
        _ => return None,
    })
}

/// Whether the built in rule connects two areas of these sizes as the old rule did. The projector and the transposes of the
/// old core divided 32 bit floats, so for some sizes they paired a few other voxels
pub(super) fn connects_as_before<FIQ: FeagiIndexQuantization>(rule: ConnectivityRuleIdentifier, source: [u32; 3], destination: [u32; 3]) -> bool {
    use ConnectivityRuleIdentifier as Rule;
    // The source axis that each destination axis is scaled from
    let from_axis: [usize; 3] = match rule {
        Rule::Projector => [0, 1, 2],
        Rule::TransposeXY => [1, 0, 2],
        Rule::TransposeYZ => [0, 2, 1],
        Rule::TransposeXZ => [2, 1, 0],
        _ => return true,
    };
    from_axis
        .into_iter()
        .zip(destination)
        .all(|(from, to)| projects_as_before::<FIQ>(source[from], to))
}

/// Whether the projector pairs the same positions along an axis as the old one. Asks it, between two rows of voxels
fn projects_as_before<FIQ: FeagiIndexQuantization>(source_length: u32, destination_length: u32) -> bool {
    let row = |length| {
        Some(NeuronLayoutVoxel::<FIQ>::new_with_writer::<SpatialIndexerWriterIncrementing>(
            voxel_dimensions::<FIQ>([length, 1, 1])?,
        ))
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
