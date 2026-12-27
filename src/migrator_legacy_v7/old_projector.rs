//! The old core's projector where f32 rounding makes it differ from the new one; such connections become lists of pairs.

use crate::migrator_legacy_v7::skip_reason::SkipReason;
use crate::migrator_legacy_v7::areas::make_layout;
use crate::migrator_legacy_v7::constants::{Fiq, MAX_LISTED_PAIRS};
use crate::migrator_legacy_v7::rules::Ends;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::voxels::CorticalAreaVoxelCoordinates;
use crate::feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutParameters;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::projector::ConnectivityRuleMapperProjector;

/// The old core's sorted neuron pairs, if unlike the new projector's. `from_axis` names each destination axis's source axis.
/// The destination MUST have one neuron per voxel.
pub fn pairs_if_different(ends: &Ends<'_>, from_axis: [usize; 3]) -> Result<Option<Vec<(usize, usize)>>, SkipReason> {
    let lengths = [0, 1, 2].map(|axis| (ends.source_dimensions[from_axis[axis]], ends.destination_dimensions[axis]));
    let mut same = true;
    for (source_length, destination_length) in lengths {
        same &= is_same_in_new_core(source_length, destination_length)?;
    }
    if same {
        return Ok(None);
    }

    let [.., source_density] = ends
        .source_layout
        .get_cortical_layout_context()
        .as_slice()
        .map(|axis| axis.quant_to_usize());
    let number_pairs = lengths.iter().try_fold(source_density, |total, (source, destination)| {
        total.checked_mul(old_positions(*source, *destination).count())
    });
    if number_pairs.is_none_or(|number| number > MAX_LISTED_PAIRS) {
        return Err(SkipReason::ConnectionListTooLong);
    }

    let mut pairs = Vec::new();
    for (source_of_z, z) in old_positions(lengths[2].0, lengths[2].1) {
        for (source_of_y, y) in old_positions(lengths[1].0, lengths[1].1) {
            for (source_of_x, x) in old_positions(lengths[0].0, lengths[0].1) {
                let mut source = [0usize; 3];
                for (axis, position) in from_axis.into_iter().zip([source_of_x, source_of_y, source_of_z]) {
                    source[axis] = position as usize;
                }
                let source = CorticalAreaVoxelCoordinates::new_from_usizes_unchecked(source);
                let destination = CorticalAreaVoxelCoordinates::new_from_usizes_unchecked([x, y, z].map(|position| position as usize));
                let to = ends.destination_layout.voxel_neuron_to_index(&destination, 0).quant_to_usize();
                for rank in 0..source_density {
                    pairs.push((ends.source_layout.voxel_neuron_to_index(&source, QuantizedUnsignedIntegerTrait::quant_from_usize_unchecked(rank)).quant_to_usize(), to));
                }
            }
        }
    }
    pairs.sort_unstable();
    Ok(Some(pairs))
}

/// The (source, destination) positions the old core pairs along one axis, in order
/// (`calculate_axis_projection`, `feagi-brain-development` `rules/projector.rs`)
fn old_positions(source_length: u32, destination_length: u32) -> impl Iterator<Item = (u32, u32)> {
    let (longer, shorter) = (source_length.max(destination_length), source_length.min(destination_length));
    let ratio = longer as f32 / shorter as f32;
    (0..longer).filter_map(move |position| {
        let scaled = if longer == shorter { position } else { (position as f32 / ratio) as u32 };
        // May round up to the end of the axis, where the old core finds no voxel
        (scaled < shorter).then_some(if source_length >= destination_length {
            (position, scaled)
        } else {
            (scaled, position)
        })
    })
}

/// If the new core pairs the same positions along an axis. Asks its own projector, between two rows of
/// voxels, so that nothing here is a copy of it
fn is_same_in_new_core(source_length: u32, destination_length: u32) -> Result<bool, SkipReason> {
    let row = |length: u32| make_layout([length, 1, 1, 1]);
    let mapper = ConnectivityRuleMapperProjector::<Fiq>::init_generator(row(source_length)?, row(destination_length)?, ())
        .map_err(|_| SkipReason::ConnectionTooManySynapses)?;
    let new_positions = mapper.iter().map(|synapse| {
        (
            synapse.source_neuron_index.quant_to_usize() as u32,
            synapse.destination_neuron_index.quant_to_usize() as u32,
        )
    });
    Ok(old_positions(source_length, destination_length).eq(new_positions))
}
