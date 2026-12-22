//! The calls whose replies the old interface did not wrap in an object, for the REST server

use feagi_basis::feagi_message::request::feagi_request_descriptor::FeagiMessageEnum;
use feagi_basis::feagi_message::request::feagi_request_response_payloads::{FeagiLegacyReply, FeagiLegacyReplyShape};

const fn sole(method: FeagiMessageEnum, path: &'static str) -> FeagiLegacyReply {
    FeagiLegacyReply { method, path, shape: FeagiLegacyReplyShape::SoleField }
}

const fn empty(method: FeagiMessageEnum, path: &'static str) -> FeagiLegacyReply {
    FeagiLegacyReply { method, path, shape: FeagiLegacyReplyShape::Empty }
}

pub const GENOME_LEGACY_REPLIES: &[FeagiLegacyReply] = &[
    sole(FeagiMessageEnum::Read, "v1/cortical_area/ipu"),
    sole(FeagiMessageEnum::Read, "v1/cortical_area/opu"),
    sole(FeagiMessageEnum::Read, "v1/cortical_area/cortical_id_name_mapping"),
    sole(FeagiMessageEnum::Read, "v1/cortical_area/cortical_types"),
    sole(FeagiMessageEnum::Read, "v1/cortical_area/cortical_locations_2d"),
    sole(FeagiMessageEnum::Read, "v1/cortical_area/cortical_visibility"),
    sole(FeagiMessageEnum::Read, "v1/connectome/properties/mappings"),
    sole(FeagiMessageEnum::Read, "v1/connectome/properties/dimensions"),
    sole(FeagiMessageEnum::Read, "v1/connectome/neuron_count"),
    sole(FeagiMessageEnum::Read, "v1/connectome/synapse_count"),
    sole(FeagiMessageEnum::Read, "v1/connectome/paths"),
    sole(FeagiMessageEnum::Read, "v1/connectome/path"),
    sole(FeagiMessageEnum::Read, "v1/connectome/area_neurons"),
    sole(FeagiMessageEnum::Read, "v1/connectome/cortical_areas/list/transforming"),
    sole(FeagiMessageEnum::Read, "v1/burst_engine/simulation_timestep"),
    sole(FeagiMessageEnum::Read, "v1/burst_engine/burst_counter"),
    sole(FeagiMessageEnum::Read, "v1/region/regions"),
    sole(FeagiMessageEnum::Read, "v1/region/region_titles"),
    sole(FeagiMessageEnum::Read, "v1/genome/circuits"),
    sole(FeagiMessageEnum::Read, "v1/genome/timestamp"),
    sole(FeagiMessageEnum::Read, "v1/genome/genome_number"),
    sole(FeagiMessageEnum::Read, "v1/genome/defaults/files"),
    sole(FeagiMessageEnum::Read, "v1/cortical_mapping/mapping_list"),
    sole(FeagiMessageEnum::Read, "v1/morphology/morphology_types"),
    sole(FeagiMessageEnum::Read, "v1/morphology/list/types"),
    sole(FeagiMessageEnum::Read, "v1/modulator/types"),
    sole(FeagiMessageEnum::Read, "v1/neuroplasticity/plasticity_queue_depth"),
    sole(FeagiMessageEnum::Read, "v1/neuroplasticity/transforming"),
    sole(FeagiMessageEnum::Create, "v1/cortical_area/cortical_name_location"),
    sole(FeagiMessageEnum::Create, "v1/cortical_mapping/mapping_properties"),
    sole(FeagiMessageEnum::Create, "v1/morphology/morphology_usage"),
    empty(FeagiMessageEnum::Delete, "v1/modulator/modulator"),
    empty(FeagiMessageEnum::Edit, "v1/modulator/rename"),
];
