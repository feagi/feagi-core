//! Saves each reference genome as a genome file, loads it again, and saves that again. Needs the
//! old genome files; the folder comes from the environment variable named below, and the test is
//! left out of a plain test run:
//!
//! ```text
//! FEAGI_REFERENCE_GENOMES=<folder> cargo test -p migrator-legacy-v7 --features legacy-genomes --test file_roundtrip -- --ignored
//! ```
#![cfg(feature = "legacy-genomes")]

#[path = "../../../feagi-genome/tests/genome_file_support/mod.rs"]
mod genome_file_support;

use feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use migrator_legacy_v7::constants::Fiq;
use migrator_legacy_v7::migrate_to_feagi_v8_lite_or_full;

const FOLDER_VARIABLE: &str = "FEAGI_REFERENCE_GENOMES";

#[test]
#[ignore = "needs the folder of reference genomes in FEAGI_REFERENCE_GENOMES"]
fn every_reference_genome_survives_save_and_load() {
    let folder = std::env::var(FOLDER_VARIABLE).unwrap_or_else(|_| panic!("set {FOLDER_VARIABLE} to the folder of the reference genomes"));
    let mut files: Vec<_> = std::fs::read_dir(&folder)
        .unwrap_or_else(|error| panic!("cannot read {folder}: {error}"))
        .map(|entry| entry.expect("folder entry").path())
        .filter(|path| path.is_file())
        .collect();
    files.sort();
    assert!(!files.is_empty(), "{folder} holds no files");

    for path in &files {
        let name = path.file_name().expect("file name").to_string_lossy().to_string();
        let original_bytes = std::fs::read(path).expect("read genome");
        let upgraded = migrator_legacy_v7::chain::upgrade_to_v7(&original_bytes).unwrap_or_else(|error| panic!("{name}: {error}"));
        let migrated =
            migrate_to_feagi_v8_lite_or_full(&upgraded.genome, &upgraded.header, upgraded.chain).unwrap_or_else(|error| panic!("{name}: {error}"));

        let first = migrated.genome.to_file_bytes().unwrap_or_else(|error| panic!("{name}: save: {error}"));
        let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&first).unwrap_or_else(|error| panic!("{name}: load: {error}"));
        genome_file_support::assert_same_genome(&migrated.genome, &loaded);
        let second = loaded.to_file_bytes().unwrap_or_else(|error| panic!("{name}: save again: {error}"));
        assert!(first == second, "{name}: the second save is not byte identical to the first");
        println!("SIZE {name} original={} file={}", original_bytes.len(), first.len());
    }
}
