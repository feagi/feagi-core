//! The old interface had other words than the core for the kind of an area, in `area_type` and `cortical_type`. Replies
//! get the old words, and an area sent back gets those of the core again

use feagi_basis::feagi_message::request::feagi_request_message::FeagiRequestMessage;
use feagi_genome::genome_worker::genome_server::requests::categories::connectome::ConnectomeResponses;
use feagi_genome::genome_worker::genome_server::requests::categories::cortical_area::{
    CorticalAreaInfo, CorticalAreaRequests, CorticalAreaResponses, EditCorticalAreaFeagiRequestMessage, EditMultiCorticalAreaFeagiRequestMessage,
    ReadOnlyKeys,
};
use feagi_genome::genome_worker::genome_server::requests::unread::SentBack;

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

/// Exchanges a word of the core with its old one, and leaves any other. So a word of the core that was sent becomes one
/// that no area has, and is refused as the old interface refused it
fn exchange(word: &mut String, words: &[(&str, &str)]) {
    for &(core, old) in words {
        if word == core {
            *word = old.to_string();
            return;
        }
        if word == old {
            *word = core.to_string();
            return;
        }
    }
}

fn of_area(area: &mut CorticalAreaInfo) {
    exchange(&mut area.area_type, &AREA_TYPES);
    exchange(&mut area.cortical_type, &CORTICAL_TYPES);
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
            .for_each(|area| exchange(&mut area.cortical_type, &CORTICAL_TYPES)),
        _ => {}
    }
}

pub(super) fn in_connectome_reply(response: &mut ConnectomeResponses) {
    if let ConnectomeResponses::ReadCorticalAreasListDetailed(Ok(reply)) = response {
        reply.areas.values_mut().for_each(of_area);
    }
}

fn sent_back(area_type: &mut Option<SentBack<String>>, cortical_type: &mut Option<SentBack<String>>) {
    if let Some(SentBack::Readable(word)) = area_type {
        exchange(word, &AREA_TYPES);
    }
    if let Some(SentBack::Readable(word)) = cortical_type {
        exchange(word, &CORTICAL_TYPES);
    }
}

fn of_keys(keys: &mut ReadOnlyKeys) {
    sent_back(&mut keys.area_type, &mut keys.cortical_type);
}

pub(super) fn in_request(request: CorticalAreaRequests) -> CorticalAreaRequests {
    match request {
        CorticalAreaRequests::EditCorticalArea(message) => {
            let (parameters, mut payload) = message.decompose();
            of_keys(&mut payload.edit.read_only);
            EditCorticalAreaFeagiRequestMessage::compose(parameters, payload).into()
        }
        CorticalAreaRequests::EditMultiCorticalArea(message) => {
            let (parameters, mut payload) = message.decompose();
            of_keys(&mut payload.edit.read_only);
            EditMultiCorticalAreaFeagiRequestMessage::compose(parameters, payload).into()
        }
        other => other,
    }
}
