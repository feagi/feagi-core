//! The one error type of the migration. Only files that cannot be read, or that the chain or the
//! builder refuses, are errors. Anything else that cannot be converted is skipped and reported.

use feagi_basis::target_frequency::TargetFrequencyError;
use feagi_genome::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierParseError};
use feagi_genome::basis::cortical_mapping::voxel_to_voxel::MappingEntryID;
use feagi_genome::data::genomes::genome_builder::GenomeBuilderError;

#[derive(Debug, thiserror::Error)]
pub enum MigrateError {
    #[error("the file is not valid JSON: {0}")]
    NotJson(#[source] serde_json::Error),
    #[error("the old chain refused the genome: {0}")]
    Chain(String),
    #[error("the old chain ended at schema {found}, expected {expected}")]
    WrongSchema { found: u32, expected: u32 },
    #[error("the genome after the chain does not have the version 7 shape: {0}")]
    NotVersion7(#[source] serde_json::Error),
    #[error("the genome builder refused {what}: {source}")]
    Builder {
        what: &'static str,
        #[source]
        source: GenomeBuilderError,
    },
    #[error("a cortical id was refused: {0}")]
    CorticalId(#[from] CorticalIdentifierParseError),
    #[error("the burst rate is not usable: {0}")]
    BurstRate(#[from] TargetFrequencyError),
    #[error("a rule or an area was refused by the new core: {0}")]
    NewCore(String),
    #[error("connection {entry} from area {source_area} to area {destination_area} has synapses that learn, which the migrator does not make yet")]
    PlasticConnection {
        source_area: CorticalIdentifier,
        destination_area: CorticalIdentifier,
        entry: MappingEntryID,
    },
}
