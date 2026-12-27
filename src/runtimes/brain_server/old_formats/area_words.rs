//! The old interface had other words than the core for the kind of an area, in `area_type` and `cortical_type`. Replies
//! get the old words, and what an area sent back is compared with gets them too

use crate::feagi_genome::genome_worker::genome_server::requests::categories::connectome::ConnectomeResponses;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::{CorticalAreaInfo, CorticalAreaResponses};

/// Each word of the core in `area_type`, with the old one
const AREA_TYPES: [(&str, &str); 6] = [
    ("Sensory", "IPU"),
    ("Motor", "OPU"),
    ("Core", "CORE"),
    ("Custom", "CUSTOM"),
    ("Memory", "MEMORY"),
    ("Modulator", "MODULATOR"),
];

/// As [`AREA_TYPES`], for `cortical_type`. Its other words are the same in both
const CORTICAL_TYPES: [(&str, &str); 2] = [("ipu", "sensory"), ("opu", "motor")];

/// Turns a word of the core into its old one, and leaves any other
fn old_word(word: &mut String, words: &[(&str, &str)]) {
    if let Some((_, old)) = words.iter().find(|(core, _)| word == core) {
        *word = old.to_string();
    }
}

/// An area as old programs read it
pub(super) fn of_area(area: &mut CorticalAreaInfo) {
    old_word(&mut area.area_type, &AREA_TYPES);
    old_word(&mut area.cortical_type, &CORTICAL_TYPES);
}

pub(super) fn in_reply(response: &mut CorticalAreaResponses) {
    use CorticalAreaResponses::*;
    match response {
        CreateCorticalAreaProperties(Ok(reply)) => of_area(&mut reply.info),
        CreateMultiCorticalAreaProperties(Ok(reply)) => reply.areas.values_mut().for_each(of_area),
        CreateCorticalArea(Ok(reply)) => reply.areas.iter_mut().for_each(of_area),
        ReadCorticalAreaGeometry(Ok(reply)) => reply
            .areas
            .values_mut()
            .for_each(|area| old_word(&mut area.cortical_type, &CORTICAL_TYPES)),
        _ => {}
    }
}

pub(super) fn in_connectome_reply(response: &mut ConnectomeResponses) {
    if let ConnectomeResponses::ReadCorticalAreasListDetailed(Ok(reply)) = response {
        reply.areas.values_mut().for_each(of_area);
    }
}
