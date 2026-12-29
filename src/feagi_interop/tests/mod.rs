#[cfg(any(all(feature = "std", feature = "rest_swagger_ui"), all(feature = "std", feature = "rest_server")))]
#[allow(dead_code)]
pub(in crate::feagi_interop) mod common;
pub(super) mod rest_server_manual;
pub(super) mod rest_server_requests;
pub(super) mod rest_server_requests_manual;
pub(super) mod rest_server_slots;
pub(super) mod rest_server_web_page_access;
pub(super) mod zenoh_configuration_builder;
pub(super) mod zenoh_liveliness_path;
pub(super) mod zenoh_worker;
