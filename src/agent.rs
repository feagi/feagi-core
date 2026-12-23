//! The agent side: what a program needs to connect a body to a brain. Each name has a program that uses it

pub use feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
pub use feagi_io_units::{CorticalUnitSpawnRequest, SensorUnit, Unit};
pub use feagi_pns::agent::{AgentEvent, FeagiAgent};
pub use feagi_pns::connection::ConnectionError;
pub use feagi_pns::registration::{FeagiAgentIdentifier, RegistrationRefusal};
pub use feagi_pns::safe_stop::SafeStop;
