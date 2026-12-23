#[cfg(feature = "std")]
pub mod designer_brain_server;
#[cfg(feature = "std")]
mod health;
#[cfg(feature = "std")]
pub mod legacy_registration;
#[cfg(feature = "std")]
mod legacy_replies;
#[cfg(feature = "std")]
pub mod old_formats;
#[cfg(feature = "std")]
pub mod peripheral_worker;
pub mod request_agents;
pub mod request_system;
#[cfg(feature = "std")]
mod waiting_input;
