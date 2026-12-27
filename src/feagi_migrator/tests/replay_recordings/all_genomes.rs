//! Every genome of a list is converted, saved, read back, saved again, loaded into an engine and run
//! for 100 bursts. One genome is in memory at a time, and its engine is dropped before the next.
//! Prints one line of JSON per genome.

use crate::feagi_migrator::tests::replay_recordings::brain;
use crate::basis::parallelism::block_on_thread;
use crate::feagi_connectome::connectome_burst::burst_basis::burst_engine::BurstEngine;
use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::feagi_migrator::constants::Fiq;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

/// How many bursts each loaded genome runs
const BURSTS: usize = 100;

/// Runs one genome. Returns the JSON line, or what failed
fn run_one(root: &Path, relative: &str) -> Result<serde_json::Value, String> {
    let bytes = std::fs::read(root.join(relative)).map_err(|error| format!("cannot read: {error}"))?;
    let migrated = crate::feagi_migrator::migrate_genome(&bytes).map_err(|error| format!("cannot convert: {error}"))?;
    drop(bytes);
    let counts = &migrated.report.counts;
    let line = serde_json::json!({
        "path": relative,
        "areas_converted": counts.areas_converted,
        "areas_total": counts.areas_total,
        "connections_converted": counts.connections_converted,
        "connections_total": counts.connections_total,
        "memory_areas": counts.memory_areas,
        "memory_inputs": counts.memory_inputs,
        "twins_in_file": counts.twins_in_file,
        "twins_made": counts.twins_made,
        "skips": migrated.report.skipped_by_reason,
    });

    let first = migrated.genome.to_file_bytes().map_err(|error| format!("cannot save: {error}"))?;
    let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&first).map_err(|error| format!("cannot load the file: {error}"))?;
    let second = loaded.to_file_bytes().map_err(|error| format!("cannot save again: {error}"))?;
    if first != second {
        return Err("the second save is not byte identical to the first".to_string());
    }
    drop(first);
    let mut migrated = migrated;
    migrated.genome = loaded;
    let mut loaded_brain = brain::load(migrated).map_err(|error| format!("cannot load into the engine: {error}"))?;
    for _ in 0..BURSTS {
        block_on_thread(loaded_brain.engine.run_burst(true));
        // A frame is read after every burst, or the channel fills
        let _ = loaded_brain.receiver.try_recv();
    }
    drop(loaded_brain);
    Ok(line)
}

/// Runs every genome of the list. Each failure is printed as a line of JSON too, and the test fails at the end
pub fn run_list(list: &Path, root: &Path) -> usize {
    let text = std::fs::read_to_string(list).unwrap_or_else(|error| panic!("cannot read {}: {error}", list.display()));
    let mut failures = 0;
    for relative in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let result = catch_unwind(AssertUnwindSafe(|| run_one(root, relative))).unwrap_or_else(|_| Err("panicked".to_string()));
        match result {
            Ok(line) => println!("GENOME {line}"),
            Err(error) => {
                failures += 1;
                println!("GENOME {}", serde_json::json!({"path": relative, "error": error}));
            }
        }
    }
    failures
}
