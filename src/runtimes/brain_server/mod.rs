#[cfg(feature = "runtime_feagi_design_server")]
pub mod designer_brain_server;
#[cfg(feature = "runtime_feagi_design_server")]
mod health;
#[cfg(feature = "runtime_feagi_design_server")]
pub mod legacy_registration;
#[cfg(feature = "runtime_feagi_design_server")]
pub mod old_formats;
#[cfg(feature = "runtime_feagi_design_server")]
pub mod peripheral_worker;
#[cfg(feature = "runtime_feagi_design_server")]
pub mod request_agents;
pub mod request_network;
#[cfg(feature = "runtime_feagi_design_server")]
pub mod request_system;
#[cfg(feature = "runtime_feagi_design_server")]
mod waiting_input;
