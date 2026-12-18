// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*!
Randomizer morphology implementation.

Each source neuron connects to one destination voxel chosen at random. The draw is a pure
function of the rule's seed and the source neuron's identity (voxel and its ordinal among the
neurons of that voxel), so it does not depend on build order or threads, and the same seed on
the same areas gives the same synapses on every platform. The seed is stored on the mapping
rule (see `feagi_evolutionary::randomizer_seed`).

The per-synapse `synapse_attractivity` check uses the same hash family with its own salt.
*/

use crate::types::{BduResult, Position};
use feagi_npu_neural::pcg_hash;
use feagi_npu_neural::types::{NeuronId, SynapticPsp, SynapticWeight};
use feagi_npu_neural::SynapseType;
use std::collections::HashMap;

/// Salts that keep the draws of one source neuron independent of each other.
const SALT_AXIS_X: u32 = 0;
const SALT_AXIS_Y: u32 = 1;
const SALT_AXIS_Z: u32 = 2;
const SALT_NEURON_IN_VOXEL: u32 = 3;
const SALT_ATTRACTIVITY: u32 = 4;

/// Deterministic 32-bit hash of the rule seed, one source neuron and a salt.
fn draw(seed: u64, src_pos: Position, src_ordinal: u32, salt: u32) -> u32 {
    let mut h = pcg_hash(seed as u32);
    h = pcg_hash(h ^ (seed >> 32) as u32);
    for value in [src_pos.0, src_pos.1, src_pos.2, src_ordinal, salt] {
        h = pcg_hash(h.wrapping_add(0x9E37_79B9) ^ value);
    }
    h
}

/// Map a 32-bit draw onto `0..bound` (`bound` > 0).
fn scale(draw: u32, bound: u32) -> u32 {
    ((draw as u64 * bound as u64) >> 32) as u32
}

/// Destination voxel the source neuron `src_ordinal` of voxel `src_pos` connects to.
///
/// Each coordinate comes from its own hash of (seed, source voxel, ordinal, axis).
/// `dst_dimensions` must be non-zero on every axis.
pub fn randomizer_destination(
    seed: u64,
    src_pos: Position,
    src_ordinal: u32,
    dst_dimensions: (usize, usize, usize),
) -> Position {
    (
        scale(
            draw(seed, src_pos, src_ordinal, SALT_AXIS_X),
            dst_dimensions.0 as u32,
        ),
        scale(
            draw(seed, src_pos, src_ordinal, SALT_AXIS_Y),
            dst_dimensions.1 as u32,
        ),
        scale(
            draw(seed, src_pos, src_ordinal, SALT_AXIS_Z),
            dst_dimensions.2 as u32,
        ),
    )
}

/// True when the synapse of this source neuron is kept at `synapse_attractivity` percent.
pub fn randomizer_keeps(
    seed: u64,
    src_pos: Position,
    src_ordinal: u32,
    synapse_attractivity: u8,
) -> bool {
    scale(draw(seed, src_pos, src_ordinal, SALT_ATTRACTIVITY), 100) < synapse_attractivity as u32
}

/// Index of the destination neuron among the `count` neurons of the chosen voxel (`count` > 0).
pub fn randomizer_neuron_in_voxel(
    seed: u64,
    src_pos: Position,
    src_ordinal: u32,
    count: usize,
) -> usize {
    scale(
        draw(seed, src_pos, src_ordinal, SALT_NEURON_IN_VOXEL),
        count as u32,
    ) as usize
}

/// Create the synapses of one `randomizer` mapping: one per source neuron (before the
/// attractivity check), each to a neuron of a randomly drawn destination voxel.
///
/// Neurons are ordered by (voxel, neuron id) before the draws, so the result depends only on
/// the seed and on which neurons sit in which voxel. A drawn voxel that holds no neuron gets no
/// synapse.
#[allow(clippy::too_many_arguments)]
pub fn apply_randomizer_morphology_with_dimensions(
    npu: &mut feagi_npu_burst_engine::DynamicNPU,
    src_area_id: u32,
    dst_area_id: u32,
    dst_dimensions: (usize, usize, usize),
    seed: u64,
    weight: f32,
    psp: f32,
    synapse_attractivity: u8,
    synapse_type: SynapseType,
    delay_bursts: u8,
) -> BduResult<u32> {
    if dst_dimensions.0 == 0 || dst_dimensions.1 == 0 || dst_dimensions.2 == 0 {
        return Ok(0);
    }

    let mut dst_by_voxel: HashMap<Position, Vec<u32>> = HashMap::new();
    for dst_nid in npu.get_neurons_in_cortical_area(dst_area_id) {
        if let Some(coords) = npu.get_neuron_coordinates(dst_nid) {
            dst_by_voxel.entry(coords).or_default().push(dst_nid);
        }
    }
    for neurons in dst_by_voxel.values_mut() {
        neurons.sort_unstable();
    }
    if dst_by_voxel.is_empty() {
        return Ok(0);
    }

    let mut src_neurons: Vec<(Position, u32)> = npu
        .get_neurons_in_cortical_area(src_area_id)
        .into_iter()
        .filter_map(|nid| npu.get_neuron_coordinates(nid).map(|pos| (pos, nid)))
        .collect();
    src_neurons.sort_unstable();

    let mut synapse_count = 0u32;
    let mut ordinal = 0u32;
    let mut previous_voxel: Option<Position> = None;
    for (src_pos, src_nid) in src_neurons {
        ordinal = if previous_voxel == Some(src_pos) {
            ordinal + 1
        } else {
            0
        };
        previous_voxel = Some(src_pos);

        if !randomizer_keeps(seed, src_pos, ordinal, synapse_attractivity) {
            continue;
        }
        let dst_pos = randomizer_destination(seed, src_pos, ordinal, dst_dimensions);
        let Some(candidates) = dst_by_voxel.get(&dst_pos) else {
            continue;
        };
        let dst_nid =
            candidates[randomizer_neuron_in_voxel(seed, src_pos, ordinal, candidates.len())];
        if npu
            .add_synapse(
                NeuronId(src_nid),
                NeuronId(dst_nid),
                SynapticWeight(weight),
                SynapticPsp(psp),
                synapse_type,
                0,
                delay_bursts,
            )
            .is_ok()
        {
            synapse_count += 1;
        }
    }

    Ok(synapse_count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draw_is_repeatable_and_stays_inside_the_destination() {
        let dims = (5usize, 4usize, 3usize);
        for x in 0..6 {
            for ordinal in 0..3 {
                let a = randomizer_destination(7, (x, 1, 0), ordinal, dims);
                let b = randomizer_destination(7, (x, 1, 0), ordinal, dims);
                assert_eq!(a, b);
                assert!(a.0 < 5 && a.1 < 4 && a.2 < 3);
            }
        }
    }

    #[test]
    fn seed_ordinal_and_voxel_each_change_the_draw() {
        let dims = (64usize, 64usize, 64usize);
        let base = randomizer_destination(1, (3, 4, 5), 0, dims);
        assert_ne!(base, randomizer_destination(2, (3, 4, 5), 0, dims));
        assert_ne!(base, randomizer_destination(1, (3, 4, 5), 1, dims));
        assert_ne!(base, randomizer_destination(1, (4, 4, 5), 0, dims));
    }

    #[test]
    fn attractivity_extremes_and_rate() {
        assert!((0..500).all(|i| randomizer_keeps(9, (i, 0, 0), 0, 100)));
        assert!((0..500).all(|i| !randomizer_keeps(9, (i, 0, 0), 0, 0)));
        let kept = (0..4000)
            .filter(|i| randomizer_keeps(9, (*i, 0, 0), 0, 50))
            .count();
        assert!((1800..2200).contains(&kept), "kept {kept} of 4000 at 50%");
    }

    #[test]
    fn destinations_spread_over_the_area() {
        let mut hits = [0u32; 8];
        for i in 0..4000u32 {
            let (x, _, _) = randomizer_destination(11, (i, 0, 0), 0, (8, 1, 1));
            hits[x as usize] += 1;
        }
        assert!(hits.iter().all(|&h| (350..650).contains(&h)), "{hits:?}");
    }
}
