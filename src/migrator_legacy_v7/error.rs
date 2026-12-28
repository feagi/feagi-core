//! The one error type of the migration. Only files that cannot be read, or that the chain or the
//! builder refuses, are errors. Anything else that cannot be converted is skipped and reported.

use crate::basis::target_frequency::TargetFrequencyError;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifierParseError;
use crate::feagi_genome::data::genomes::genome_builder::GenomeBuilderError;

#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum MigrateError {
    #[error("the file is not valid JSON: {0}")]
    NotJson(#[source] serde_json::Error),
    #[error("the file is not a genome: it has no version, genome_schema_version or blueprint")]
    NotAGenome,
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
    #[error("the port_encoding of region {region} names {key}, which is not a cortical id")]
    PortEncodingKey { region: String, key: String },
    #[error("a cortical id was refused: {0}")]
    CorticalId(#[from] CorticalIdentifierParseError),
    #[error("the burst rate is not usable: {0}")]
    BurstRate(#[from] TargetFrequencyError),
    #[error("a rule or an area was refused by the new core: {0}")]
    NewCore(String),
}
