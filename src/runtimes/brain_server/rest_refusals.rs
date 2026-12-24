//! What the brain server's REST server refuses without asking a worker

use crate::runtimes::brain_server::request_agents::{AgentInputRequestCategory, RegisteredAgentsRequestCategory};
use crate::runtimes::brain_server::request_system::SystemRequestCategory;
use crate::runtimes::brain_server::old_formats::OldAreaEditRequestCategory;
use feagi_genome::genome_worker::genome_server::requests::categories::evolution::EvolutionRequestCategory;
use feagi_genome::genome_worker::genome_server::requests::categories::genome::FeagiGenomeRequestCategory;
use feagi_genome::genome_worker::genome_server::requests::categories::genome_file::GenomeFileRequestCategory;
use feagi_genome::genome_worker::genome_server::requests::categories::neuroplasticity::NeuroplasticityRequestCategory;
use feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use feagi_genome::genome_worker::genome_server::requests::categories::training::TrainingRequestCategory;
use feagi_interop::transport::rest::server::server_basis::RestRefusals;

const FILES_BUSY: &str = r#"{"error":"FilesBusy","message":"Other brain file requests are running. Try again when they are done. The brain is unchanged"}"#;

pub(crate) struct BrainRefusals;

// A file can take as long as the disk does
impl RestRefusals<GenomeFileRequestCategory> for BrainRefusals {
    fn when_crowded(&self) -> Option<(u16, &'static str)> {
        Some((503, FILES_BUSY))
    }
}

/// For categories of which nothing is refused
macro_rules! refuses_nothing {
    ($($category:ty),+) => {
        $(impl RestRefusals<$category> for BrainRefusals {})+
    };
}

refuses_nothing!(
    AgentRequestCategory,
    OldAreaEditRequestCategory,
    BurstEngineRequestCategory,
    ConnectomeRequestCategory,
    CorticalAreaRequestCategory,
    CorticalMappingRequestCategory,
    GenomeRequestCategory,
    ModulatorRequestCategory,
    MorphologyRequestCategory,
    RegionRequestCategory,
    EvolutionRequestCategory,
    FeagiGenomeRequestCategory,
    NeuroplasticityRequestCategory,
    TrainingRequestCategory,
    SystemRequestCategory,
    RegisteredAgentsRequestCategory,
    AgentInputRequestCategory
);
