
pub mod error;

pub mod transport;
pub mod reference_endpoints;
pub mod node;
pub mod registration;

#[cfg(feature = "rest_server")]
#[cfg(feature = "rest_open_api")]
pub(crate) use transport::feagi_open_api_json;

#[cfg(test)]
mod tests;
