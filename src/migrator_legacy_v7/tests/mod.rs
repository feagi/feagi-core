#[cfg(feature = "legacy-genomes")]
#[allow(dead_code)]
#[path = "../../feagi_genome/tests/genome_file_support/mod.rs"]
mod genome_file_support;
pub(super) mod convert;
pub(super) mod file_roundtrip;
pub(super) mod io_convert;
pub(super) mod io_ids;
pub(super) mod io_layout;
pub(super) mod learned_convert;
pub(super) mod modulators_convert;
pub(super) mod plastic_connection;
pub(super) mod plastic_convert;
pub(super) mod ports_convert;
pub(super) mod unnamed_rules;
