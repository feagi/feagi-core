pub mod client;
pub mod server;

#[cfg(feature = "rest_open_api")]
pub(crate) use server::feagi_open_api_json;
