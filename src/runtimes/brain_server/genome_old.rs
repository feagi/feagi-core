//! Genomes of the old FEAGI, turned into genome files before the genome manager sees them. Without the
//! `legacy-genomes` feature they are refused

#[cfg(feature = "legacy-genomes")]
pub(crate) use converting::{convert, ConversionReport};
#[cfg(not(feature = "legacy-genomes"))]
pub(crate) use refusing::{convert, ConversionReport};

/// What an old genome was converted to, in numbers
// Counts of what an old genome file holds, which no index level of this brain bounds: fixed, in the types of
// the converter's report
#[derive(serde::Serialize)]
pub(crate) struct ConversionSummary {
    pub areas_converted: u32,
    pub areas_total: u32,
    pub connections_converted: u32,
    pub connections_total: u32,
    /// Each reason something was left out for, with how often
    pub left_out: std::collections::BTreeMap<String, u64>,
    /// The old FEAGI would have replaced the rules of the file with its own
    pub core_rules_replaced: bool,
}

/// A genome of the old FEAGI, converted
#[cfg_attr(not(feature = "legacy-genomes"), allow(dead_code))]
pub(crate) struct Converted {
    /// The bytes of a genome file
    pub file: Vec<u8>,
    pub summary: ConversionSummary,
    pub report: ConversionReport,
}

#[cfg_attr(not(feature = "legacy-genomes"), allow(dead_code))]
pub(crate) enum ConversionError {
    NotAGenome,
    /// The converter gave up at this step
    Invalid {
        step: &'static str,
    },
    #[cfg(not(feature = "legacy-genomes"))]
    NotSupported,
}

#[cfg(feature = "legacy-genomes")]
mod converting {
    use super::{ConversionError, ConversionSummary, Converted};
    use feagi_basis::feagi_error;
    use feagi_basis::observability::component;
    use feagi_migrator::MigrateError;

    pub(crate) type ConversionReport = feagi_migrator::MigrationReport;

    pub(crate) fn convert(bytes: &[u8]) -> Result<Converted, ConversionError> {
        let migrated = feagi_migrator::migrate_genome(bytes).map_err(|error| {
            feagi_error!(component::GENOME, "The old genome can't be converted. {error}");
            step_of(&error)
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
        // Also finds a connection that no file could hold
        let file = migrated.genome.to_file_bytes().map_err(|error| {
            feagi_error!(component::GENOME, "The converted genome can't be written. {error}");
            ConversionError::Invalid { step: "write" }
        })?;
        Ok(Converted {
            file,
            summary,
            report: migrated.report,
        })
    }

    fn step_of(error: &MigrateError) -> ConversionError {
        let step = match error {
            MigrateError::NotJson(_) => return ConversionError::NotAGenome,
            MigrateError::Chain(_) | MigrateError::WrongSchema { .. } | MigrateError::NotVersion7(_) => "upgrade",
            MigrateError::Builder { .. }
            | MigrateError::CorticalId(_)
            | MigrateError::BurstRate(_)
            | MigrateError::NewCore(_)
            | MigrateError::PortEncodingKey { .. } => "build",
        };
        ConversionError::Invalid { step }
    }
}

#[cfg(not(feature = "legacy-genomes"))]
mod refusing {
    use super::{ConversionError, Converted};

    /// Nothing is converted, so there is nothing to report
    #[derive(serde::Serialize)]
    pub(crate) struct ConversionReport;

    pub(crate) fn convert(_bytes: &[u8]) -> Result<Converted, ConversionError> {
        Err(ConversionError::NotSupported)
    }
}
