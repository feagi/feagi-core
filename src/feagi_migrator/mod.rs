// Takes in a genome file of the old FEAGI (any schema from 2 to 7), runs the chain of the old
// crate up to schema 7, then the one step of ours to the new version. Only with the feature
// `legacy-genomes`, which brings in the old crates.
//
// TODO I suggest having code here that takes in a file / source of a genome version,
// deduce what version it is in and ergo where in the chain to start migrating (though for now
// we only have 1 migrator step) then go through the chain, with the last step returning the
// genome struct

#![cfg(feature = "legacy-genomes")]

pub use crate::migrator_legacy_v7::dump::MigrationDump;
pub use crate::migrator_legacy_v7::report::MigrationReport;
pub use crate::migrator_legacy_v7::skip_reason::SkipReason;
// What the proof of the memory part needs: it changes the typed old genome, converts it, and reads the kinds of its areas
pub use crate::migrator_legacy_v7::{ConvertedMemoryInput, MigrateError, Migrated, areas, chain, constants, ids, input, memory, migrate_to_feagi_v8_lite_or_full, report};

/// Converts the bytes of an old genome file. The file stays untouched; convert it again as the
/// new core grows
pub fn migrate_genome(bytes: &[u8]) -> Result<Migrated, MigrateError> {
    let upgraded = crate::migrator_legacy_v7::chain::upgrade_to_v7(bytes)?;
    crate::migrator_legacy_v7::migrate_to_feagi_v8_lite_or_full(&upgraded.genome, &upgraded.header, upgraded.chain)
}

#[cfg(test)]
mod tests;
