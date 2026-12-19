//! Converts one genome file of the old FEAGI to the new core and prints the report as JSON.
//!
//! With `--dump <out.json>`, also writes the settings of each converted area and every connected
//! pair of each converted connection, under the old area ids, for comparing with the old core.
//!
//! ```text
//! cargo run --example migrate_genome --features legacy-genomes -- <file> [--dump <out.json>]
//! ```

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
    let usage = "usage: migrate_genome <file> [--dump <out.json>]";
    let file = arguments.next().ok_or(usage)?;
    let mut dump_path = None;
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--dump" => dump_path = Some(arguments.next().ok_or(usage)?),
            _ => return Err(usage.to_string()),
        }
    }

    let bytes = std::fs::read(&file).map_err(|error| format!("cannot read {file}: {error}"))?;
    let migrated = feagi_migrator::migrate_genome(&bytes).map_err(|error| format!("cannot convert {file}: {error}"))?;
    println!(
        "{}",
        migrated.report.to_json().map_err(|error| format!("cannot write the report: {error}"))?
    );

    if let Some(path) = dump_path {
        let output = File::create(&path).map_err(|error| format!("cannot create {path}: {error}"))?;
        serde_json::to_writer(BufWriter::new(output), &migrated.dump()).map_err(|error| format!("cannot write {path}: {error}"))?;
    }
    Ok(())
}
