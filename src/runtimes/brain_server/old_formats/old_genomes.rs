//! Genomes of the old FEAGI, turned into genome files. Without the `legacy-genomes` feature they are refused

use super::genome_upload::{ConversionSummary, UploadError};

#[cfg(feature = "legacy-genomes")]
pub(super) use converting::convert;

#[cfg(not(feature = "legacy-genomes"))]
pub(super) fn convert(_bytes: &[u8]) -> Result<(Vec<u8>, ConversionSummary), UploadError> {
    feagi_basis::feagi_error!(
        feagi_basis::observability::component::GENOME,
        "A file that is not a genome file was sent, and FEAGI is built without the converter of old genomes (feature legacy-genomes)"
    );
    Err(UploadError::OldGenomesNotSupported)
}

#[cfg(feature = "legacy-genomes")]
mod converting {
    use super::{ConversionSummary, UploadError};
    use crate::runtimes::brain_server::old_formats::genome_upload::ConversionStep;
    use feagi_basis::feagi_error;
    use feagi_basis::observability::component;
    use feagi_genome::genome_worker::genome_server::requests::categories::genome_file::GenomeLoadError;
    use feagi_migrator::MigrateError;

    pub(in super::super) fn convert(bytes: &[u8]) -> Result<(Vec<u8>, ConversionSummary), UploadError> {
        let migrated = feagi_migrator::migrate_genome(bytes).map_err(|error| {
            let refused = step_of(&error);
            feagi_error!(component::GENOME, "The file can't be converted. {refused:?}: {error}");
            refused
        })?;
        // Also finds a connection that no file could hold
        let file = migrated.genome.to_file_bytes().map_err(|error| {
            feagi_error!(component::GENOME, "The converted genome can't be written, at the step `{}`. {error}", ConversionStep::Write);
            UploadError::OldGenomeInvalid { step: ConversionStep::Write }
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
        Ok((file, summary))
    }

    fn step_of(error: &MigrateError) -> UploadError {
        let step = match error {
            MigrateError::NotJson(_) | MigrateError::NotAGenome => return UploadError::Load(GenomeLoadError::NotAGenome),
            MigrateError::Chain(_) | MigrateError::WrongSchema { .. } | MigrateError::NotVersion7(_) => ConversionStep::Upgrade,
            MigrateError::Builder { .. }
            | MigrateError::CorticalId(_)
            | MigrateError::BurstRate(_)
            | MigrateError::NewCore(_)
            | MigrateError::PortEncodingKey { .. } => ConversionStep::Build,
        };
        UploadError::OldGenomeInvalid { step }
    }
}
