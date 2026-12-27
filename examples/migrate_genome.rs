//! Converts one genome file of the old FEAGI to the new core and prints the report as JSON.
//!
//! With `--dump <out.json>`, also writes the settings of each converted area and every connected
//! pair of each converted connection, under the old area ids, for comparing with the old core.
//!
//! With `--out <file>`, also saves the genome as a genome file. When `--dump` is given too, the
//! connections of the dump come from the genome read back from that file on disk, so the dump
//! shows what loading the file gives and not what was built in memory.
//!
//! ```text
//! cargo run --example migrate_genome --features legacy-genomes -- <file> [--out <genome file>] [--dump <out.json>]
//! ```

use feagi_core::genome::data::genomes::storage::GenomeStorageLiteOrFull;
use std::fs::File;
use std::io::BufWriter;
use std::process::ExitCode;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut arguments = std::env::args().skip(1);
    let usage = "usage: migrate_genome <file> [--out <genome file>] [--dump <out.json>]";
    let file = arguments.next().ok_or(usage)?;
    let mut dump_path = None;
    let mut out_path = None;
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--out" => out_path = Some(arguments.next().ok_or(usage)?),
            "--dump" => dump_path = Some(arguments.next().ok_or(usage)?),
            _ => return Err(usage.to_string()),
        }
    }

    let bytes = std::fs::read(&file).map_err(|error| format!("cannot read {file}: {error}"))?;
    let mut migrated = feagi_core::migrator::migrate_genome(&bytes).map_err(|error| format!("cannot convert {file}: {error}"))?;
    println!(
        "{}",
        migrated.report.to_json().map_err(|error| format!("cannot write the report: {error}"))?
    );

    if let Some(path) = out_path {
        let file_bytes = migrated.genome.to_file_bytes().map_err(|error| format!("cannot save {path}: {error}"))?;
        std::fs::write(&path, file_bytes).map_err(|error| format!("cannot write {path}: {error}"))?;
        // From here on the genome is the one read back from the disk
        let written = std::fs::read(&path).map_err(|error| format!("cannot read back {path}: {error}"))?;
        migrated.genome = GenomeStorageLiteOrFull::from_file_bytes(&written).map_err(|error| format!("cannot load {path}: {error}"))?;
    }

    if let Some(path) = dump_path {
        let dump = migrated.dump().map_err(|error| format!("cannot read the genome back: {error}"))?;
        let output = File::create(&path).map_err(|error| format!("cannot create {path}: {error}"))?;
        serde_json::to_writer(BufWriter::new(output), &dump).map_err(|error| format!("cannot write {path}: {error}"))?;
    }
    Ok(())
}
