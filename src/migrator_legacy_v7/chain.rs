//! Brings an old genome to schema 7 with `feagi-evolutionary` and reads it typed, never as `RuntimeGenome`, which adds random ids and seeds.

use crate::migrator_legacy_v7::constants::SCHEMA_VERSION_IN;
use crate::migrator_legacy_v7::error::MigrateError;
use crate::migrator_legacy_v7::input::{GenomeV7, OriginalHeader};
use crate::migrator_legacy_v7::report::ChainSummary;
use feagi_evolutionary::genome::migrate_genome_value_to_current;

/// A genome at schema 7
pub struct Upgraded {
    pub genome: GenomeV7,
    /// What the chain drops from flat files, read from the original document
    pub header: OriginalHeader,
    pub chain: ChainSummary,
}

/// Runs the chain on the bytes of a genome file of any schema from 2 to 7
pub fn upgrade_to_v7(bytes: &[u8]) -> Result<Upgraded, MigrateError> {
    let original: serde_json::Value = serde_json::from_slice(bytes).map_err(MigrateError::NotJson)?;
    let header: OriginalHeader = serde_json::from_slice(bytes).map_err(MigrateError::NotJson)?;
    if header.version.is_none() && header.genome_schema_version.is_none() && header.blueprint.is_none() {
        return Err(MigrateError::NotAGenome);
    }
    let (upgraded, result) = migrate_genome_value_to_current(original).map_err(|error| MigrateError::Chain(error.to_string()))?;
    if result.to_version.0 != SCHEMA_VERSION_IN {
        return Err(MigrateError::WrongSchema {
            found: result.to_version.0,
            expected: SCHEMA_VERSION_IN,
        });
    }
    let genome: GenomeV7 = serde_json::from_value(upgraded).map_err(MigrateError::NotVersion7)?;
    let names = |list: &[&'static str]| list.iter().map(|name| (*name).to_string()).collect::<Vec<String>>();
    Ok(Upgraded {
        genome,
        header,
        chain: ChainSummary {
            from_version: result.from_version.0,
            to_version: result.to_version.0,
            migrators_applied: names(&result.migrators_applied),
            normalizers_applied: names(&result.normalizers_applied),
            advisory_warnings: result.advisory_warnings,
            blocking_errors: result.blocking_errors,
        },
    })
}
