#[cfg(feature = "std")]
mod agent_numbers;
#[cfg(feature = "std")]
mod agent_store;
#[cfg(feature = "std")]
pub mod agent_unit;
#[cfg(feature = "std")]
mod circuit_size;
#[cfg(feature = "std")]
pub mod designer_brain_server;
#[cfg(feature = "std")]
mod health;
#[cfg(feature = "std")]
mod motor_repeats;
#[cfg(all(feature = "std", feature = "old-formats"))]
pub mod old_formats;
#[cfg(feature = "std")]
pub mod peripheral_worker;
pub mod request_agents;
pub mod request_network;
pub mod request_system;
#[cfg(feature = "std")]
mod rest_refusals;
#[cfg(all(feature = "std", not(feature = "old-formats")))]
mod rest_forms;
#[cfg(feature = "std")]
mod served;
#[cfg(feature = "std")]
mod rest_registration;
#[cfg(feature = "std")]
mod waiting_input;

#[cfg(test)]
mod tests;
