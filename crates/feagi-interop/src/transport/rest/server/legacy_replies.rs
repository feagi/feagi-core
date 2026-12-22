//! Reads bodies and writes replies the way the old interface did, where it differs from the message

use alloc::collections::BTreeMap;
use alloc::string::String;
use feagi_basis::feagi_message::request::feagi_request_descriptor::FeagiMessageEnum;
use feagi_basis::feagi_message::request::feagi_request_response_payloads::{
    FeagiLegacyBody, FeagiLegacyReply, FeagiLegacyReplyShape, FeagiLegacyRequest,
};
use serde::de::value::MapDeserializer;
use serde_json::value::RawValue;
use serde_json::Value;

/// How the reply of the call at `segments` is written
pub(super) fn shape_of(tables: &[&[FeagiLegacyReply]], method: Option<FeagiMessageEnum>, segments: &[&str]) -> FeagiLegacyReplyShape {
    tables
        .iter()
        .flat_map(|table| table.iter())
        .find(|reply| Some(reply.method) == method && is_at(reply.path, segments))
        .map_or(FeagiLegacyReplyShape::AsIs, |reply| reply.shape)
}

/// What the old interface took as the body of the call at `segments`, if not what the message does
pub(super) fn body_of(tables: &[&[FeagiLegacyRequest]], method: Option<FeagiMessageEnum>, segments: &[&str]) -> Option<FeagiLegacyBody> {
    tables
        .iter()
        .flat_map(|table| table.iter())
        .find(|request| Some(request.method) == method && is_at(request.path, segments))
        .map(|request| request.body)
}

/// The payload from a body in its old form. `None` if it is not in that form
pub(super) fn old_payload<Payload: serde::de::DeserializeOwned>(form: FeagiLegacyBody, body: &[u8]) -> Option<Payload> {
    let value: Value = serde_json::from_slice(body).ok()?;
    match (form, value) {
        (FeagiLegacyBody::BareAs(_), Value::Object(_)) => None,
        (FeagiLegacyBody::BareAs(field), value) => {
            Payload::deserialize(MapDeserializer::<_, serde_json::Error>::new(core::iter::once((field, value)))).ok()
        }
        (FeagiLegacyBody::Aliases(aliases), Value::Object(mut fields)) => {
            for (old, new) in aliases {
                if !fields.contains_key(*new) {
                    if let Some(value) = fields.remove(*old) {
                        fields.insert(String::from(*new), value);
                    }
                }
            }
            Payload::deserialize(Value::Object(fields)).ok()
        }
        (FeagiLegacyBody::Aliases(_), _) => None,
    }
}

fn is_at(path: &str, segments: &[&str]) -> bool {
    path.split('/').count() == segments.len()
        && path
            .split('/')
            .zip(segments)
            .all(|(part, segment)| part.starts_with(':') || part == *segment)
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
    if shape == FeagiLegacyReplyShape::WithoutNulls {
        let mut fields: BTreeMap<&str, &RawValue> = serde_json::from_str(&whole).ok()?;
        fields.retain(|_, value| value.get() != "null");
        return serde_json::to_string(&fields).ok();
    }
    Some(whole)
}
