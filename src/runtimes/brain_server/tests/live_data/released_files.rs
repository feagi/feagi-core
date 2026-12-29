//! Brain files written by released versions of FEAGI load, in all three forms

use super::learned_files::{download, read, send};
use super::*;

/// The genome, Genome+ and connectome that a release saved of one taught brain: plastic weights, three memories and their links
macro_rules! released {
    ($version:literal) => {
        (
            $version,
            [
                include_bytes!(concat!("../../../../feagi_genome/tests/data/released_", $version, "_genome.bin")).as_slice(),
                include_bytes!(concat!("../../../../feagi_genome/tests/data/released_", $version, "_genome_plus.bin")).as_slice(),
                include_bytes!(concat!("../../../../feagi_genome/tests/data/released_", $version, "_connectome.bin")).as_slice(),
            ],
        )
    };
}

#[test]
fn files_made_by_released_versions_load() {
    for (version, [genome, genome_plus, connectome]) in [released!("0_1_2"), released!("0_1_3")] {
        let saved = read(genome_plus);
        let (weights, memories) = (saved.learned_weights(), saved.stored_memories());
        assert!(weights.is_some() && memories.is_some(), "{version}: the file holds nothing learned");
        for (form, file) in [("genome", genome), ("genome_plus", genome_plus), ("connectome", connectome)] {
            let (zenoh, rest) = (free_address(), free_address());
            let brain = start_brain_that(zenoh, rest, sensor_to_motor_genome(BURSTS_PER_SECOND), false);
            let (status, reply) = send(rest, "POST", "/v1/genome/upload", file);
            assert_eq!(status, 200, "{version} {form}: {}", String::from_utf8_lossy(&reply));
            let reply: serde_json::Value = serde_json::from_slice(&reply).unwrap();
            // Files of these releases never say what memories learned to reach
            assert_eq!(reply["left_out"]["learned_links"].as_bool().unwrap_or(false), form != "genome", "{version} {form}: {reply}");
            let (status, names) = send(rest, "GET", "/v1/cortical_area/cortical_area_id_list", b"");
            assert_eq!(status, 200);
            let names = String::from_utf8_lossy(&names).into_owned();
            let now = read(&download(rest, "genome_plus"));
            assert_eq!(now.get_cortical_areas().len(), saved.get_cortical_areas().len(), "{version} {form}: {names}");
            if form != "genome" {
                assert_eq!(now.learned_weights(), weights, "{version} {form}: weights or traces");
                assert_eq!(now.stored_memories(), memories, "{version} {form}: memories");
            }
            stop_brain(brain);
        }
    }
}
