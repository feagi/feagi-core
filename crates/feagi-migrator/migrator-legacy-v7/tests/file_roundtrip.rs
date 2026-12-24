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

/// Converts every genome of a list (one path per line, `#` lines are comments, paths relative to a root), saves it, loads it
/// and saves it again, and counts what became of each ordinary learning connection (memory rules left out). Prints the
/// counts per outcome. Files are numbered by their line in the list, as the files are private:
///
/// ```text
/// FEAGI_REFERENCE_GENOME_LIST=<list> FEAGI_REFERENCE_GENOME_ROOT=<root> cargo test -p migrator-legacy-v7 --features legacy-genomes --test file_roundtrip -- --ignored --nocapture every_listed
/// ```
#[test]
#[ignore = "needs FEAGI_REFERENCE_GENOME_LIST and FEAGI_REFERENCE_GENOME_ROOT"]
fn every_listed_genome_survives_save_and_load_and_counts_its_learning_connections() {
    use feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull as Storage;
    use migrator_legacy_v7::built::built_connections;
    use migrator_legacy_v7::constants::{ASSOCIATIVE_RULE, FEEDING_RULES, NOTE_SECOND_LEARNED_RULE, REPLAY_RULES};
    use migrator_legacy_v7::input::ConnectionV7;
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    let list = std::env::var("FEAGI_REFERENCE_GENOME_LIST").expect("set FEAGI_REFERENCE_GENOME_LIST");
    let root = std::path::PathBuf::from(std::env::var("FEAGI_REFERENCE_GENOME_ROOT").expect("set FEAGI_REFERENCE_GENOME_ROOT"));
    let text = std::fs::read_to_string(&list).expect("read the list");
    let files: Vec<(usize, std::path::PathBuf)> = text
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty() && !line.starts_with('#'))
        .map(|(number, line)| (number + 1, root.join(line.trim_end())))
        .collect();

    let next = AtomicUsize::new(0);
    // Per file (line of the list, how it ended, counts of its learning connections by outcome)
    type FileResult = (usize, String, BTreeMap<String, usize>);
    let results: Mutex<Vec<FileResult>> = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::SeqCst);
                    let Some((line, path)) = files.get(at) else { break };
                    let mut tally: BTreeMap<String, usize> = BTreeMap::new();
                    let outcome =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<(), String> {
                            let bytes = std::fs::read(path).map_err(|error| format!("unreadable: {error}"))?;
                            let upgraded = migrator_legacy_v7::chain::upgrade_to_v7(&bytes).map_err(|error| format!("chain refused: {error}"))?;
                            let migrated = migrate_to_feagi_v8_lite_or_full(&upgraded.genome, &upgraded.header, upgraded.chain)
                                .map_err(|error| format!("migration failed: {error}"))?;
                            let first = migrated.genome.to_file_bytes().map_err(|error| format!("save: {error}"))?;
                            let loaded = Storage::<Fiq>::from_file_bytes(&first).map_err(|error| format!("load: {error}"))?;
                            let second = loaded.to_file_bytes().map_err(|error| format!("save again: {error}"))?;
                            if first != second {
                                return Err("the second save is not byte identical to the first".to_string());
                            }
                            let Storage::Lite(lite) = &migrated.genome else {
                                return Err("not lite".to_string());
                            };
                            let built = built_connections(lite).map_err(|error| format!("read back: {error}"))?;
                            for modulator in &migrated.report.modulators {
                                let of = if modulator.is_own_driver { "its own area" } else { "an existing area or none" };
                                let key = match &modulator.skip_reason {
                                    Some(reason) => format!("modulator: left out: {reason}"),
                                    None => format!("modulator: carried, watches {of}"),
                                };
                                *tally.entry(key).or_insert(0) += 1;
                                if modulator.converted && modulator.users == 0 {
                                    *tally.entry("modulator: carried, listed by nothing".to_string()).or_insert(0) += 1;
                                }
                                for note in &modulator.notes {
                                    *tally.entry(format!("modulator: note: {note}")).or_insert(0) += 1;
                                }
                            }
                            let listing = lite.get_cortical_areas().values().filter(|area| !area.get_modulators().is_empty()).count();
                            let entries = lite.get_mappings_voxel_to_voxel().values().flat_map(|mapping| mapping.get_mappings().values());
                            let listing_mappings = entries.filter(|entry| !entry.modulators().is_empty()).count();
                            let listing_learned = lite.get_learned_mappings().values().filter(|learned| !learned.modulators.is_empty()).count();
                            for (what, count) in [("areas", listing), ("mapping entries", listing_mappings), ("learned mappings", listing_learned)] {
                                if count > 0 {
                                    *tally.entry(format!("modulator: {what} with a list")).or_insert(0) += count;
                                }
                            }
                            let mut converted_learning = 0usize;
                            let mut made_learned = 0usize;
                            for (source_id, area) in &upgraded.genome.blueprint {
                                for (destination, connections) in area.cortical_mapping_dst.iter().flatten() {
                                    for (position, connection) in connections.iter().enumerate() {
                                        // Learned connections: made, the same settings as another that made it, or skipped by a reason
                                        if connection.rule_name() == Some(ASSOCIATIVE_RULE) {
                                            let Some(entry) = migrated.report.connections.iter().find(|entry| {
                                                &entry.source == source_id && &entry.destination == destination && entry.position as usize == position
                                            }) else {
                                                *tally.entry("learned: no report entry".to_string()).or_insert(0) += 1;
                                                continue;
                                            };
                                            let key = match &entry.skip_reason {
                                                Some(reason) => format!("learned: skipped: {reason}"),
                                                None if entry.notes.iter().any(|note| note == NOTE_SECOND_LEARNED_RULE) => {
                                                    "learned: converted, the same settings as another of its pair".to_string()
                                                }
                                                None => {
                                                    made_learned += 1;
                                                    "learned: made".to_string()
                                                }
                                            };
                                            *tally.entry(key).or_insert(0) += 1;
                                            continue;
                                        }
                                        let ConnectionV7::Rule(rule) = connection else {
                                            // The list form: not counted as ordinary learning, shown apart
                                            let reason = migrated
                                                .report
                                                .connections
                                                .iter()
                                                .find(|entry| {
                                                    &entry.source == source_id && &entry.destination == destination && entry.position as usize == position
                                                })
                                                .and_then(|entry| entry.skip_reason.clone());
                                            *tally.entry(format!("facts: list form -> {reason:?}")).or_insert(0) += 1;
                                            continue;
                                        };
                                        let is_memory = [&FEEDING_RULES[..], &REPLAY_RULES[..], &[ASSOCIATIVE_RULE][..]]
                                            .iter()
                                            .any(|names| rule.morphology_id.as_deref().is_some_and(|name| names.contains(&name)));
                                        if rule.plasticity_flag != Some(true) || is_memory {
                                            continue;
                                        }
                                        let Some(entry) = migrated.report.connections.iter().find(|entry| {
                                            &entry.source == source_id && &entry.destination == destination && entry.position as usize == position
                                        }) else {
                                            *tally.entry("no report entry".to_string()).or_insert(0) += 1;
                                            continue;
                                        };
                                        let key = match (&entry.skip_reason, entry.entry_id.as_ref().and_then(|id| built.get(id))) {
                                            (Some(reason), _) => {
                                                // A skipped area: say why, as it is the cause of every connection that leaves it
                                                let area_reason = migrated
                                                    .report
                                                    .areas
                                                    .iter()
                                                    .find(|area| &area.old_id == source_id)
                                                    .and_then(|area| area.skip_reason.clone());
                                                match area_reason {
                                                    Some(area_reason) if reason.contains("area is not converted") => {
                                                        format!("skipped: {reason} ({area_reason})")
                                                    }
                                                    _ => format!("skipped: {reason}"),
                                                }
                                            }
                                            (None, Some(found)) => match found.learning {
                                                Some(properties) => {
                                                    converted_learning += 1;
                                                    format!("plastic: {:?}", properties.mode)
                                                }
                                                None => "converted but not plastic".to_string(),
                                            },
                                            (None, None) => "converted without an entry".to_string(),
                                        };
                                        // What else the rule says, to tell which check took it first
                                        let facts = format!(
                                            "facts: modulators={} window={} source_key={} mode={:?} -> {key}",
                                            rule.modulators.as_ref().and_then(|list| list.names()).is_some_and(|mut names| names.next().is_some()),
                                            rule.plasticity_window.is_some(),
                                            rule.reward_source_area.is_some()
                                                || rule.punishment_source_area.is_some()
                                                || rule.classifier_instance_reward.is_some(),
                                            rule.plasticity_mode.as_ref().and_then(|mode| mode.get()),
                                        );
                                        *tally.entry(facts).or_insert(0) += 1;
                                        *tally.entry(key).or_insert(0) += 1;
                                    }
                                }
                            }
                            if migrated.report.counts.learned_mappings as usize != made_learned || lite.get_learned_mappings().len() != made_learned {
                                return Err(format!(
                                    "the report counts {} learned mappings, the genome holds {}, the connections that made one are {made_learned}",
                                    migrated.report.counts.learned_mappings,
                                    lite.get_learned_mappings().len()
                                ));
                            }
                            if migrated.report.counts.plastic_connections as usize != converted_learning {
                                return Err(format!(
                                    "the report counts {} plastic connections, the connections converted are {converted_learning}",
                                    migrated.report.counts.plastic_connections
                                ));
                            }
                            Ok(())
                        }));
                    let outcome = match outcome {
                        Ok(Ok(())) => "ok".to_string(),
                        Ok(Err(message)) => message,
                        Err(_) => "panicked".to_string(),
                    };
                    results.lock().unwrap().push((*line, outcome, tally));
                }
            });
        }
    });

    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|(line, _, _)| *line);
    let (mut total, mut by_outcome, mut failures, mut with_learning) = (0usize, BTreeMap::<String, usize>::new(), Vec::new(), 0usize);
    let mut learned_total = 0usize;
    let mut with_learned_mappings = 0usize;
    for (line, outcome, tally) in &results {
        if outcome != "ok" {
            failures.push(format!("LINE {line}: {outcome}"));
        }
        if !tally.is_empty() {
            with_learning += 1;
        }
        if tally.contains_key("learned: made") {
            with_learned_mappings += 1;
        }
        for (key, count) in tally {
            if key.starts_with("learned:") {
                learned_total += count;
            } else if !key.starts_with("facts:") && !key.starts_with("modulator:") {
                total += count;
            }
            *by_outcome.entry(key.clone()).or_insert(0) += count;
        }
    }
    println!(
        "FILES {} listed, {} failed, {} with ordinary learning connections",
        results.len(),
        failures.len(),
        with_learning
    );
    println!("LEARNING CONNECTIONS {total}");
    println!("LEARNED CONNECTIONS {learned_total}, {with_learned_mappings} genomes make a learned mapping");
    for (key, count) in &by_outcome {
        println!("COUNT {count:5}  {key}");
    }
    for failure in &failures {
        println!("{failure}");
    }
    // Files that cannot be read or are not genomes are told apart from conversions that went wrong
    let wrong: Vec<&String> = failures
        .iter()
        .filter(|failure| !failure.contains("unreadable") && !failure.contains("chain refused"))
        .collect();
    assert!(wrong.is_empty(), "{wrong:?}");
}
