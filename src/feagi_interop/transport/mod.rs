#[cfg(feature = "rest_server")]
pub mod rest;
pub mod zenoh;
#[cfg(feature = "std")]
pub(crate) mod start_errors;

#[cfg(feature = "rest_server")]
#[cfg(feature = "rest_open_api")]
pub(crate) use rest::feagi_open_api_json;
