//! Writes replies the way the old interface did, where its shape differs from the message's

use alloc::collections::BTreeMap;
use alloc::string::String;
use feagi_basis::feagi_message::request::feagi_request_descriptor::FeagiMessageEnum;
use feagi_basis::feagi_message::request::feagi_request_response_payloads::{FeagiLegacyReply, FeagiLegacyReplyShape};
use serde_json::value::RawValue;

/// How the reply of the call at `segments` is written
pub(super) fn shape_of(tables: &[&[FeagiLegacyReply]], method: Option<FeagiMessageEnum>, segments: &[&str]) -> FeagiLegacyReplyShape {
    tables
        .iter()
        .flat_map(|table| table.iter())
        .find(|reply| Some(reply.method) == method && is_at(reply.path, segments))
        .map_or(FeagiLegacyReplyShape::AsIs, |reply| reply.shape)
}

fn is_at(path: &str, segments: &[&str]) -> bool {
    path.split('/').count() == segments.len() && path.split('/').zip(segments).all(|(part, segment)| part.starts_with(':') || part == *segment)
}

/// The body of a successful reply in a shape other than the message's. `None` if it can't be written
pub(super) fn shaped_body<Response: serde::Serialize>(shape: FeagiLegacyReplyShape, response: &Response) -> Option<String> {
    if shape == FeagiLegacyReplyShape::Empty {
        return Some(String::new());
    }
    let whole = serde_json::to_string(response).ok()?;
    if shape == FeagiLegacyReplyShape::SoleField {
        // Borrowed as written, so no number changes on the way
        let fields: BTreeMap<&str, &RawValue> = serde_json::from_str(&whole).ok()?;
        if let (1, Some(value)) = (fields.len(), fields.values().next()) {
            return Some(String::from(value.get()));
        }
    }
    Some(whole)
}
