//! Genomes of the old FEAGI, turned into genome files. Without the `legacy-genomes` feature they are refused

use super::genome_upload::{ConversionSummary, UploadError};

#[cfg(feature = "legacy-genomes")]
pub(super) use converting::convert;

#[cfg(not(feature = "legacy-genomes"))]
pub(super) fn convert(_bytes: &[u8]) -> Result<(Vec<u8>, ConversionSummary), UploadError> {
    crate::basis::feagi_error!(
        crate::basis::observability::component::GENOME,
        "A file that is not a genome file was sent, and FEAGI is built without the converter of old genomes (feature legacy-genomes)"
    );
    Err(UploadError::OldGenomesNotSupported)
}

#[cfg(feature = "legacy-genomes")]
mod converting {
    use super::{ConversionSummary, UploadError};
    use crate::runtimes::brain_server::old_formats::genome_upload::ConversionStep;
    use crate::basis::feagi_error;
    use crate::basis::observability::component;
    use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome_file::GenomeLoadError;
    use crate::feagi_migrator::MigrateError;
    use std::collections::BTreeMap;

    pub(in super::super) fn convert(bytes: &[u8]) -> Result<(Vec<u8>, ConversionSummary), UploadError> {
        let migrated = crate::feagi_migrator::migrate_genome(bytes).map_err(|error| {
            let refused = step_of(&error);
            feagi_error!(component::GENOME, "The file can't be converted. {refused:?}: {error}");
            refused
        })?;
        // Also finds a connection that no file could hold
        let file = migrated.genome.to_file_bytes().map_err(|error| {
            feagi_error!(component::GENOME, "The converted genome can't be written, at the step `{}`. {error}", ConversionStep::Write);
            UploadError::OldGenomeInvalid { step: ConversionStep::Write }
        })?;
        // By their words: some reasons with a code of their own have the same ones
        let mut left_out = BTreeMap::new();
        for (reason, count) in &migrated.report.skipped_by_reason {
            *left_out.entry(reason.to_string()).or_insert(0) += count;
        }
        let counts = &migrated.report.counts;
        let summary = ConversionSummary {
            areas_converted: counts.areas_converted,
            areas_total: counts.areas_total,
            connections_converted: counts.connections_converted,
            connections_total: counts.connections_total,
            left_out,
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

    #[cfg(test)]
    mod tests {
        use super::convert;
        use serde_json::json;

        /// The reply has words and no codes, so what two codes say with the same words is one entry
        #[test]
        fn reasons_with_the_same_words_are_added_up() {
            // `custfrst` and `custscnd` in base64
            let [first, second] = ["Y3VzdGZyc3Q=", "Y3VzdHNjbmQ="];
            // With learning off it had no effect, in the list form that isn't sure: two codes
            let connections = json!({ second: [{ "morphology_id": "episodic_memory" }, ["episodic_memory", 1, 1]] });
            let area = |connections| json!({ "cortical_name": "A", "block_boundaries": [1, 1, 1], "per_voxel_neuron_cnt": 1, "cortical_mapping_dst": connections });
            let genome = json!({
                "version": "3.0", "genome_title": "", "genome_schema_version": 7, "physiology": {}, "neuron_morphologies": {},
                "blueprint": { first: area(connections), second: area(json!({})) },
            });
            let (_, summary) = convert(&serde_json::to_vec(&genome).unwrap()).unwrap();
            assert_eq!(summary.left_out.into_values().collect::<Vec<_>>(), [2]);
        }
    }
}
