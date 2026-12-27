//! The ports of brain regions in requests and replies: reads what a request says about them, refusing by name what can't be read, and
//! writes what the genome holds

use crate::feagi_genome::genome_worker::genome_server::requests::unread::Unread;
use crate::feagi_genome::basis::brain_region_ports::{PortKind, PortSignal, PortSignalSource};
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierBase64};
use crate::feagi_genome::basis::error_words::{error_words, ErrorWords};
use crate::feagi_genome::data::genomes::designer::{NamedViolation, RegionPortView, RegionPortsEdit};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use crate::feagi_io_units::{Frames, Placement};
use serde::de::value::StrDeserializer;
use serde::de::IntoDeserializer;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fmt::Display;

const PORT_KINDS: [PortKind; 12] = [
    PortKind::Boolean,
    PortKind::Percentage,
    PortKind::Percentage2D,
    PortKind::Percentage3D,
    PortKind::Percentage4D,
    PortKind::SignedPercentage,
    PortKind::SignedPercentage2D,
    PortKind::SignedPercentage3D,
    PortKind::SignedPercentage4D,
    PortKind::CartesianPlane,
    PortKind::Misc,
    PortKind::PoseEstimation,
];

/// Which entries a `port_encoding` of a request may have
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EntryForm {
    /// Of a change: what a person states. The source is the server's to give
    Stated,
    /// Of a new region: also as entries are stored, with their source
    Stored,
}

/// What a request says about the ports of a region. What it leaves out stays as it is
pub(super) fn ports_edit(
    inputs: Option<&PortAreaList>,
    outputs: Option<&PortAreaList>,
    encoding: Option<&PortEncodingBody>,
    form: EntryForm,
) -> Result<RegionPortsEdit, EditRegionError> {
    let signals = match encoding {
        Some(encoding) => signal_changes(encoding, form)?,
        None => Vec::new(),
    };
    Ok(RegionPortsEdit {
        inputs: inputs.map(area_list).transpose()?,
        outputs: outputs.map(area_list).transpose()?,
        signals,
    })
}

/// The ports of one region as a reply writes them, by area ID
pub(in crate::feagi_genome) fn encoding_entries(view: &RegionPortView) -> BTreeMap<String, PortEncodingEntry> {
    view.signals
        .iter()
        .map(|(area, signal)| {
            let source = match signal.source {
                PortSignalSource::Wiring => PortEncodingSource::Wiring,
                PortSignalSource::Author => PortEncodingSource::Author,
            };
            let entry = PortEncodingEntry {
                kind: signal.kind,
                signed: signal.signed,
                frame: signal.frame,
                positioning: signal.positioning,
                source,
            };
            (area.to_base_64().to_string(), entry)
        })
        .collect()
}

pub(super) fn area_texts(areas: &[CorticalIdentifier]) -> Vec<String> {
    areas.iter().map(|area| area.to_base_64().to_string()).collect()
}

pub(super) fn board_violations(violations: &[NamedViolation]) -> Vec<BoardViolation> {
    violations
        .iter()
        .map(|named| BoardViolation {
            source_area: named.violation.source.to_base_64().to_string(),
            destination_area: named.violation.destination.to_base_64().to_string(),
            region_id: named.violation.region.to_uuid_string(),
            side: named.violation.side.word().to_string(),
            message: named.message.clone(),
        })
        .collect()
}

fn invalid(message: impl Display) -> EditRegionError {
    EditRegionError::InvalidPorts(error_words(message))
}

fn area_list(list: &PortAreaList) -> Result<Vec<CorticalIdentifier>, EditRegionError> {
    let PortAreaList::Areas(areas) = list else {
        return Err(invalid("designated_inputs/designated_outputs must be JSON arrays of cortical id strings"));
    };
    areas
        .iter()
        .map(|area| {
            let PortWord::Text(text) = area else {
                return Err(invalid(
                    "designated_inputs/designated_outputs entries must be strings (base64 cortical ids)",
                ));
            };
            CorticalIdentifierBase64::try_from_str(text)
                .map(CorticalIdentifier::from)
                .map_err(|error| invalid(format!("Invalid cortical id in designated list: {error}")))
        })
        .collect()
}

fn signal_changes(encoding: &PortEncodingBody, form: EntryForm) -> Result<Vec<(CorticalIdentifier, Option<PortSignal>)>, EditRegionError> {
    let PortEncodingBody::Changes(changes) = encoding else {
        return Err(invalid("port_encoding must be a JSON object keyed by designated area id"));
    };
    let mut signals = Vec::with_capacity(changes.len());
    for (key, change) in changes {
        let area = CorticalIdentifierBase64::try_from_str(key)
            .map(CorticalIdentifier::from)
            .map_err(|error| invalid(format!("port_encoding key '{key}' is not a base64 cortical id: {error}")))?;
        let refused = |detail: ErrorWords| invalid(format!("port_encoding entry for {key}: Bad Parameters: {detail}"));
        match change {
            PortChangeBody::Other(Unread::Null) => signals.push((area, None)),
            PortChangeBody::Other(_) => return Err(refused(error_words("a port_encoding entry must be a JSON object"))),
            PortChangeBody::Entry(entry) => {
                if let Some(signal) = stated_signal(entry, form).map_err(refused)? {
                    signals.push((area, Some(signal)));
                }
            }
        }
    }
    Ok(signals)
}

/// None for an entry that was stored as worked out from the wiring, which is worked out again
fn stated_signal(entry: &PortEntryBody, form: EntryForm) -> Result<Option<PortSignal>, ErrorWords> {
    let source_allowed = form == EntryForm::Stored;
    let misplaced = (!source_allowed && entry.source.is_some()).then_some("source");
    if let Some(key) = entry.others.0.keys().map(String::as_str).chain(misplaced).min() {
        let source = if source_allowed { ", source" } else { "" };
        return Err(error_words(format_args!(
            "port_encoding entry has unknown field '{key}' (allowed: kind, signed, frame, positioning{source})"
        )));
    }
    let is_wiring = match &entry.source {
        None => false,
        Some(PortWord::Text(source)) if source == "author" => false,
        Some(PortWord::Text(source)) if source == "wiring" => true,
        Some(source) => return Err(error_words(format_args!("port_encoding source {} is not one of: wiring, author", shown(source)))),
    };
    let signed = match &entry.signed {
        None => None,
        Some(PortWord::Flag(flag)) => Some(*flag),
        Some(other) => {
            return Err(error_words(format_args!(
                "port_encoding signed {} must be true, false or null",
                shown(other)
            )))
        }
    };
    let kind = word_of(entry.kind.as_ref(), "kind", &PORT_KINDS.map(PortKind::word))?;
    let frame = word_of::<Frames>(entry.frame.as_ref(), "frame", &["Absolute", "Incremental"])?;
    let positioning = word_of::<Placement>(entry.positioning.as_ref(), "positioning", &["Linear", "Fractional"])?;
    let signal = PortSignal {
        kind,
        signed,
        frame,
        positioning,
        source: PortSignalSource::Author,
    };
    Ok((!is_wiring).then_some(signal))
}

/// A value that is one of a few words, which are the names of the variants of its type
fn word_of<'de, T: Deserialize<'de>>(value: Option<&'de PortWord>, field: &str, allowed: &[&str]) -> Result<Option<T>, ErrorWords> {
    let Some(value) = value else { return Ok(None) };
    if let PortWord::Text(text) = value {
        if allowed.contains(&text.as_str()) {
            let word: StrDeserializer<'de, serde::de::value::Error> = text.as_str().into_deserializer();
            if let Ok(found) = T::deserialize(word) {
                return Ok(Some(found));
            }
        }
    }
    Err(error_words(format_args!(
        "port_encoding {field} {} is not one of: {}",
        shown(value),
        allowed.join(", ")
    )))
}

/// The value as it was written. A list or an object is only named, as it is not kept
fn shown(value: &PortWord) -> String {
    match value {
        PortWord::Other(Unread::Given) => "(a list or an object)".to_string(),
        value => serde_json::to_string(value).unwrap_or_default(),
    }
}
