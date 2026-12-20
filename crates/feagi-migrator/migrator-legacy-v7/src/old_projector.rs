//! The old core's projector, for the sizes where the projector of the new core connects other voxels.
//!
//! Both pair every position of the longer one of two axes with one of the shorter one. The old core
//! divides 32 bit floats for that, the new one whole numbers. Now and then a float ends up just below
//! the exact result, and is rounded down to the position before it. The new core does not copy that:
//! such a connection is converted to the list of its pairs instead.

use crate::areas::make_layout;
use crate::constants::{Fiq, MAX_LISTED_PAIRS, SKIP_CONNECTION_LIST_TOO_LONG, SKIP_CONNECTION_TOO_MANY_SYNAPSES};
use crate::rules::Ends;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::voxels::CorticalAreaVoxelCoordinates;
use feagi_connectome::connectome_basis::neuron_layout::NeuronLayoutParameters;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::projector::{
    ConnectivityRuleMapperProjector, ProjectorAxes,
};

/// The neuron numbers of every pair the old core makes, sorted, if those are not the pairs of the new
/// core's projector. The destination MUST have one neuron per voxel
pub fn pairs_if_different(ends: &Ends<'_>, axes: ProjectorAxes) -> Result<Option<Vec<(usize, usize)>>, &'static str> {
    // Which source axis each destination axis is scaled from
    let from_axis = match axes {
        ProjectorAxes::Straight => [0, 1, 2],
        ProjectorAxes::SwappedXY => [1, 0, 2],
        ProjectorAxes::SwappedYZ => [0, 2, 1],
        ProjectorAxes::SwappedXZ => [2, 1, 0],
    };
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
        return Err(SKIP_CONNECTION_LIST_TOO_LONG);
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
                    pairs.push((ends.source_layout.voxel_neuron_to_index(&source, rank).quant_to_usize(), to));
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
fn is_same_in_new_core(source_length: u32, destination_length: u32) -> Result<bool, &'static str> {
    let row = |length: u32| make_layout([length, 1, 1, 1]);
    let mapper = ConnectivityRuleMapperProjector::<Fiq>::init_generator(row(source_length)?, row(destination_length)?, ProjectorAxes::Straight)
        .map_err(|_| SKIP_CONNECTION_TOO_MANY_SYNAPSES)?;
    let new_positions = mapper.iter().map(|synapse| {
        (
            synapse.source_neuron_index.quant_to_usize() as u32,
            synapse.destination_neuron_index.quant_to_usize() as u32,
        )
    });
    Ok(old_positions(source_length, destination_length).eq(new_positions))
}
