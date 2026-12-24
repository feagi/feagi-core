#[cfg(feature = "std")]
pub mod designer_brain_server;
#[cfg(feature = "std")]
mod health;
#[cfg(feature = "std")]
pub mod legacy_registration;
#[cfg(feature = "std")]
pub mod old_formats;
#[cfg(feature = "std")]
pub mod peripheral_worker;
#[cfg(feature = "std")]
mod genome_old;
pub mod request_agents;
pub mod request_system;
#[cfg(feature = "std")]
mod rest_refusals;
#[cfg(feature = "std")]
mod waiting_input;
