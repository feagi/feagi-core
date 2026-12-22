//! The calls about the system and about agents whose replies the old interface did not wrap in an
//! object, for the REST server

use feagi_basis::feagi_message::request::feagi_request_descriptor::FeagiMessageEnum;
use feagi_basis::feagi_message::request::feagi_request_response_payloads::{FeagiLegacyReply, FeagiLegacyReplyShape};

const fn sole(method: FeagiMessageEnum, path: &'static str) -> FeagiLegacyReply {
    FeagiLegacyReply {
        method,
        path,
        shape: FeagiLegacyReplyShape::SoleField,
    }
}

pub(crate) const BRAIN_SERVER_LEGACY_REPLIES: &[FeagiLegacyReply] = &[
    sole(FeagiMessageEnum::Read, "v1/system/cortical_area_visualization_skip_rate"),
    sole(FeagiMessageEnum::Read, "v1/system/cortical_area_visualization_suppression_threshold"),
    sole(FeagiMessageEnum::Read, "v1/system/version"),
    sole(FeagiMessageEnum::Read, "v1/system/versions"),
    sole(FeagiMessageEnum::Read, "v1/system/cortical_area_types"),
    sole(FeagiMessageEnum::Read, "v1/system/beacon/subscribers"),
    sole(FeagiMessageEnum::Read, "v1/agent/list"),
];
