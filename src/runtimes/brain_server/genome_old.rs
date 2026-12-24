//! Genomes of the old FEAGI, turned into genome files for the genome file worker. Without the `legacy-genomes` feature
//! they are refused

use feagi_genome::genome_worker::genome_load::ConvertedGenome;
use feagi_genome::genome_worker::genome_server::requests::categories::genome_file::GenomeLoadError;

#[cfg(feature = "legacy-genomes")]
pub(crate) use converting::convert;

#[cfg(not(feature = "legacy-genomes"))]
pub(crate) use feagi_genome::genome_worker::genome_load::no_genome_converter as convert;

#[cfg(feature = "legacy-genomes")]
mod converting {
    use super::{ConvertedGenome, GenomeLoadError};
    use feagi_genome::genome_worker::genome_load::ConversionSummary;
    use feagi_basis::feagi_error;
    use feagi_basis::observability::component;
    use feagi_genome::genome_worker::genome_server::requests::categories::genome_file::ConversionStep;
    use feagi_migrator::MigrateError;

    pub(crate) fn convert(bytes: &[u8]) -> Result<ConvertedGenome, GenomeLoadError> {
        let migrated = feagi_migrator::migrate_genome(bytes).map_err(|error| {
            feagi_error!(component::GENOME, "The old genome can't be converted. {error}");
            step_of(&error)
        })?;
        // Also finds a connection that no file could hold
        let file = migrated.genome.to_file_bytes().map_err(|error| {
            feagi_error!(component::GENOME, "The converted genome can't be written. {error}");
            GenomeLoadError::OldGenomeInvalid { step: ConversionStep::Write }
        })?;
        let counts = &migrated.report.counts;
        let summary = ConversionSummary {
            areas_converted: counts.areas_converted,
            areas_total: counts.areas_total,
            connections_converted: counts.connections_converted,
            connections_total: counts.connections_total,
            left_out: migrated.report.skipped_by_reason.clone(),
            core_rules_replaced: migrated.report.core_rules.replaced,
        };
        Ok(ConvertedGenome { file, summary })
    }

    fn step_of(error: &MigrateError) -> GenomeLoadError {
        let step = match error {
            MigrateError::NotJson(_) => return GenomeLoadError::NotAGenome,
            MigrateError::Chain(_) | MigrateError::WrongSchema { .. } | MigrateError::NotVersion7(_) => ConversionStep::Upgrade,
            MigrateError::Builder { .. }
            | MigrateError::CorticalId(_)
            | MigrateError::BurstRate(_)
            | MigrateError::NewCore(_)
            | MigrateError::PortEncodingKey { .. } => ConversionStep::Build,
        };
        GenomeLoadError::OldGenomeInvalid { step }
    }
}
