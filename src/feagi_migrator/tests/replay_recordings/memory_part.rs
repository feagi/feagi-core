//! The memory part of a recorded genome, played on the new core. The old genome is cut down to its
//! switched-on memory areas, what feeds them, their twins and Power. The recorded fires of the
//! sources are played, and every fire of every twin must be where the old core had it. The
//! recording keeps no more than a few fires of memory neurons, so those are only looked for.

use crate::feagi_migrator::tests::replay_recordings::brain;
use crate::feagi_migrator::tests::replay_recordings::player;
use crate::feagi_migrator::tests::replay_recordings::recording::{RecordedFire, RecordedInput, Recording};
use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::feagi_migrator::areas::{classify, AreaKind};
use crate::feagi_migrator::constants::{Fiq, FEEDING_RULES, REPLAY_RULES};
use crate::feagi_migrator::input::{GenomeV7, Lenient, OriginalHeader};
use crate::feagi_migrator::memory::is_rule_of;
use crate::feagi_migrator::report::ChainSummary;
use crate::feagi_migrator::{migrate_to_feagi_v8_lite_or_full, Migrated};
use std::collections::{BTreeMap, BTreeSet};

/// The id the old core gives its Power area
const OLD_POWER_ID: &str = "X19fcG93ZXI=";

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// The 8 bytes of an old id, which is standard base 64
fn decode(id: &str) -> [u8; 8] {
    let mut value: u32 = 0;
    let mut bits = 0;
    let mut out = Vec::new();
    for character in id.trim_end_matches('=').bytes() {
        value = value << 6 | BASE64.iter().position(|b| *b == character).expect("a base 64 character") as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((value >> bits) as u8);
            value &= (1 << bits) - 1;
        }
    }
    out.try_into().expect("an old id is 8 bytes")
}

fn encode(bytes: [u8; 8]) -> String {
    let mut text = String::new();
    for chunk in bytes.chunks(3) {
        let mut group = 0u32;
        for index in 0..3 {
            group = group << 8 | u32::from(*chunk.get(index).unwrap_or(&0));
        }
        for index in 0..4 {
            if index <= chunk.len() {
                text.push(BASE64[(group >> (18 - 6 * index) & 63) as usize] as char);
            } else {
                text.push('=');
            }
        }
    }
    text
}

/// The old id with its first byte `c`, as an ordinary area has
fn as_ordinary(id: &str) -> String {
    let mut bytes = decode(id);
    bytes[0] = b'c';
    encode(bytes)
}

/// What the cut down genome holds
struct Cut {
    genome: GenomeV7,
    /// The sources, by the id they have now, with the id the recording has for them
    sources: BTreeMap<String, String>,
    memories: BTreeSet<String>,
    twins: BTreeSet<String>,
}

fn rename(field: &mut Option<Lenient<String>>, renamed: &BTreeMap<String, String>) {
    if let Some(Lenient::Value(text)) = field {
        if let Some(new) = renamed.get(text.as_str()) {
            *text = new.clone();
        }
    }
}

/// Keeps the memory part of the genome. A source that is a sensor gets an ordinary id, everywhere it
/// is named: the new core has no sensors yet, and only the fires of the source matter here
fn cut(mut genome: GenomeV7) -> Cut {
    let memories: BTreeSet<String> = genome.blueprint.iter().filter(|(id, raw)| classify(id, raw) == AreaKind::Memory).map(|(id, _)| id.clone()).collect();
    // What feeds a memory area, and what a memory area replays onto
    let mut feeders = BTreeSet::new();
    let mut twins = BTreeSet::new();
    for (source, area) in &genome.blueprint {
        for (destination, connections) in area.cortical_mapping_dst.iter().flatten() {
            if memories.contains(destination) && connections.iter().any(|connection| is_rule_of(connection, &FEEDING_RULES)) {
                feeders.insert(source.clone());
            }
            if memories.contains(source) && !memories.contains(destination) && connections.iter().any(|connection| is_rule_of(connection, &REPLAY_RULES)) {
                twins.insert(destination.clone());
            }
        }
    }
    let kept: BTreeSet<String> = memories
        .iter()
        .chain(&feeders)
        .chain(&twins)
        .cloned()
        .chain(std::iter::once(OLD_POWER_ID.to_string()))
        .filter(|id| genome.blueprint.contains_key(id))
        .collect();

    // Sensors as sources get an ordinary id
    let mut renamed = BTreeMap::new();
    for id in feeders.iter().filter(|id| !memories.contains(*id)) {
        let new = as_ordinary(id);
        if new != *id {
            assert!(!genome.blueprint.contains_key(&new), "{new} is taken");
            renamed.insert(id.clone(), new);
        }
    }

    let old = std::mem::take(&mut genome.blueprint);
    for (id, mut area) in old {
        if !kept.contains(&id) {
            continue;
        }
        let is_source = feeders.contains(&id) && !memories.contains(&id);
        // Connections: a feeding rule into a kept memory area, and a replay rule from a memory area to a kept twin
        let mut destinations = BTreeMap::new();
        for (destination, connections) in area.cortical_mapping_dst.take().into_iter().flatten() {
            let kept_connections: Vec<_> = connections
                .into_iter()
                .filter(|connection| {
                    (memories.contains(&destination) && is_rule_of(connection, &FEEDING_RULES))
                        || (memories.contains(&id) && twins.contains(&destination) && is_rule_of(connection, &REPLAY_RULES))
                })
                .collect();
            if !kept_connections.is_empty() {
                destinations.insert(renamed.get(&destination).cloned().unwrap_or(destination), kept_connections);
            }
        }
        area.cortical_mapping_dst = Some(destinations);
        if is_source {
            // What could stop a source from firing when it is played
            area.refractory_period = Some(0.0);
            area.consecutive_fire_cnt_max = Some(0.0);
            area.snooze_length = Some(0.0);
            area.leak_coefficient = Some(0.0);
            area.leak_variability = Some(0.0);
            area.firing_threshold = Some(1.0);
            area.firing_threshold_limit = Some(0.0);
            area.firing_threshold_increment_x = Some(0.0);
            area.firing_threshold_increment_y = Some(0.0);
            area.firing_threshold_increment_z = Some(0.0);
            area.neuron_excitability = Some(1.0);
            area.neuron_constant_leak = None;
            area.per_voxel_neuron_cnt = Some(1.0);
        }
        rename(&mut area.memory_twin_of, &renamed);
        genome.blueprint.insert(renamed.get(&id).cloned().unwrap_or(id), area);
    }
    for region in genome.brain_regions.values_mut() {
        region.cortical_areas.retain(|id| kept.contains(id));
        for id in &mut region.cortical_areas {
            if let Some(new) = renamed.get(id) {
                *id = new.clone();
            }
        }
    }
    if let Some(Lenient::Value(classifiers)) = &mut genome.classifiers {
        for classifier in classifiers.values_mut() {
            rename(&mut classifier.sample_memory_id, &renamed);
            rename(&mut classifier.class_memory_id, &renamed);
            if let Some(Lenient::Value(bindings)) = &mut classifier.class_bindings {
                for binding in bindings {
                    rename(&mut binding.class_area_id, &renamed);
                    rename(&mut binding.class_output_area_id, &renamed);
                }
            }
        }
    }
    let sources = feeders.iter().filter(|id| !memories.contains(*id)).map(|id| (renamed.get(id).cloned().unwrap_or_else(|| id.clone()), id.clone())).collect();
    Cut {
        genome,
        sources,
        memories,
        twins,
    }
}

/// Converts, saves, reads back (and saves again, which must give the same bytes)
fn through_file(mut migrated: Migrated) -> Migrated {
    let bytes = migrated.genome.to_file_bytes().expect("the genome saves");
    let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&bytes).expect("the file loads");
    assert!(loaded.to_file_bytes().expect("the genome saves again") == bytes, "the second save differs from the first");
    migrated.genome = loaded;
    migrated
}

pub fn convert_through_file(genome: &GenomeV7) -> Migrated {
    let chain = ChainSummary {
        from_version: 7,
        to_version: 7,
        migrators_applied: Vec::new(),
        normalizers_applied: Vec::new(),
        advisory_warnings: Vec::new(),
        blocking_errors: Vec::new(),
    };
    through_file(migrate_to_feagi_v8_lite_or_full(genome, &OriginalHeader::default(), chain).expect("the memory part converts"))
}

/// What a replay found
#[derive(Debug, Default)]
pub struct Findings {
    pub memory_areas: usize,
    pub sources: usize,
    pub twins: usize,
    pub source_fires_recorded: usize,
    pub twin_fires_compared: usize,
    pub memory_fires_compared: usize,
    pub memory_fires_extra: usize,
    /// (burst, old area, voxel) the new core lacks or has too much of, for sources and twins
    pub missing: Vec<RecordedFire>,
    pub extra: Vec<RecordedFire>,
    pub memory_missing: Vec<(usize, String)>,
}

impl Findings {
    pub fn is_clean(&self) -> bool {
        self.missing.is_empty() && self.extra.is_empty() && self.memory_missing.is_empty()
    }
}

/// How the proof is changed for a control
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Control {
    None,
    /// The first source is played one burst later
    SourceOneBurstLater,
    /// The first twin is left out of the genome
    TwinLeftOut,
}

/// Plays the memory part of `genome_bytes` with the fires of `recording`, and compares
pub fn replay(name: &str, genome_bytes: &[u8], recording: &Recording, control: Control) -> Findings {
    let upgraded = crate::feagi_migrator::chain::upgrade_to_v7(genome_bytes).unwrap_or_else(|error| panic!("{name}: {error}"));
    let mut cut = cut(upgraded.genome);
    let twin_left_out = (control == Control::TwinLeftOut).then(|| cut.twins.iter().next().cloned().expect("the genome has a twin")).inspect(|twin| {
        cut.genome.blueprint.remove(twin);
        for area in cut.genome.blueprint.values_mut() {
            if let Some(destinations) = &mut area.cortical_mapping_dst {
                destinations.remove(twin);
            }
        }
    });
    let migrated = convert_through_file(&cut.genome);
    let converted: BTreeSet<&str> = migrated.areas.iter().map(|area| area.old_id.as_str()).collect();
    for memory in &cut.memories {
        assert!(converted.contains(memory.as_str()), "{name}: memory area {memory} was not converted: {:?}", migrated.report.areas.iter().find(|area| area.old_id == *memory).and_then(|area| area.skip_reason.clone()));
    }
    let twins: BTreeSet<String> = migrated.memory_inputs.iter().filter_map(|input| input.twin.clone()).chain(twin_left_out.clone()).collect();
    // A twin the converter made is not in the recording: only the twins of the file are compared. One
    // left out for the control is still compared, and its fires are missing
    let recorded_twins: BTreeSet<String> = twins.iter().filter(|twin| recording.areas.contains_key(*twin)).cloned().collect();

    // The recorded fires of the sources, played. For the control the first source plays one burst late
    let late = (control == Control::SourceOneBurstLater).then(|| {
        cut.sources.iter().find(|(_, recorded)| recording.fires.iter().any(|fire| fire.old_area == **recorded)).map(|(now, _)| now.clone()).expect("a source fires")
    });
    let mut inputs = Vec::new();
    let mut source_fires = BTreeSet::new();
    for fire in &recording.fires {
        let Some((now, _)) = cut.sources.iter().find(|(_, recorded)| **recorded == fire.old_area) else { continue };
        source_fires.insert(RecordedFire {
            burst: fire.burst,
            old_area: now.clone(),
            voxel: fire.voxel,
        });
        let burst = fire.burst + usize::from(late.as_ref() == Some(now));
        assert!(burst >= 2, "{name}: source {now} fires in burst {burst}, before the player can reach it (burst 2)");
        inputs.push(RecordedInput {
            old_area: now.clone(),
            burst,
            voxel: fire.voxel,
            potential: 2.0,
        });
    }

    let compared: BTreeSet<String> = cut
        .sources
        .keys()
        .cloned()
        .chain(cut.memories.iter().cloned())
        .chain(recorded_twins.iter().cloned())
        .collect();
    let actual = crate::feagi_migrator::tests::replay_recordings::play(name, migrated, &inputs, &compared, recording.last_burst);

    let mut findings = Findings {
        memory_areas: cut.memories.len(),
        sources: cut.sources.len(),
        twins: recorded_twins.len(),
        source_fires_recorded: source_fires.len(),
        ..Findings::default()
    };
    // Sources and twins: every fire, both ways. The recording names the sources by their old id
    let recorded_now: BTreeSet<RecordedFire> = recording
        .fires
        .iter()
        .filter_map(|fire| {
            let now = cut.sources.iter().find(|(_, recorded)| **recorded == fire.old_area).map(|(now, _)| now.clone());
            let area = now.or_else(|| recorded_twins.contains(&fire.old_area).then(|| fire.old_area.clone()))?;
            Some(RecordedFire {
                burst: fire.burst,
                old_area: area,
                voxel: fire.voxel,
            })
        })
        .collect();
    let is_memory = |area: &str| cut.memories.contains(area);
    let actual_ordinary: BTreeSet<RecordedFire> = actual.iter().filter(|fire| !is_memory(&fire.old_area)).cloned().collect();
    findings.missing = recorded_now.difference(&actual_ordinary).cloned().collect();
    findings.extra = actual_ordinary.difference(&recorded_now).cloned().collect();
    findings.twin_fires_compared = recorded_now.iter().filter(|fire| recorded_twins.contains(&fire.old_area)).count();

    // Memory areas: every recorded fire must be there. Extra ones are counted
    let actual_memory: BTreeSet<(usize, String)> = actual.iter().filter(|fire| is_memory(&fire.old_area)).map(|fire| (fire.burst, fire.old_area.clone())).collect();
    let recorded_memory: BTreeSet<(usize, String)> = recording.memory_fires.iter().filter(|fire| cut.memories.contains(&fire.old_area)).map(|fire| (fire.burst, fire.old_area.clone())).collect();
    findings.memory_missing = recorded_memory.difference(&actual_memory).cloned().collect();
    findings.memory_fires_compared = recorded_memory.len();
    findings.memory_fires_extra = actual_memory.difference(&recorded_memory).count();
    findings
}

/// Plays the memory part of a recorded genome and prints what it found
pub fn prove(set: &std::path::Path, name: &str) {
    let recording = Recording::read(&set.join("recordings").join(name)).unwrap_or_else(|error| panic!("{name}: {error}"));
    let path = crate::feagi_migrator::tests::replay_recordings::genome_path(set, &recording);
    let bytes = std::fs::read(&path).unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    let findings = replay(name, &bytes, &recording, Control::None);
    println!(
        "{name} ({}): memory areas {}, sources {}, source fires played {}, twins {}, twin fires compared {}, memory fires compared {} (missing {}), memory fires extra {}; sources and twins: missing {}, extra {}",
        recording.genome_file,
        findings.memory_areas,
        findings.sources,
        findings.source_fires_recorded,
        findings.twins,
        findings.twin_fires_compared,
        findings.memory_fires_compared,
        findings.memory_missing.len(),
        findings.memory_fires_extra,
        findings.missing.len(),
        findings.extra.len()
    );
    for fire in findings.missing.iter().chain(&findings.extra).take(10) {
        println!("  differs: burst {} area {} voxel {:?}", fire.burst, fire.old_area, fire.voxel);
    }
    for (burst, area) in findings.memory_missing.iter().take(10) {
        println!("  memory fire missing: burst {burst} area {area}");
    }
    assert!(findings.is_clean(), "{name}: the new core differs from the recording");
    assert!(findings.twin_fires_compared > 0 || findings.memory_fires_compared > 0, "{name}: nothing was compared");
    for control in [Control::SourceOneBurstLater, Control::TwinLeftOut] {
        if control == Control::TwinLeftOut && findings.twins == 0 {
            continue;
        }
        let controlled = replay(name, &bytes, &recording, control);
        println!("  control {}: missing {}, extra {}, memory missing {}", if control == Control::TwinLeftOut { "twin left out" } else { "one source one burst later" }, controlled.missing.len(), controlled.extra.len(), controlled.memory_missing.len());
        assert!(!controlled.is_clean(), "{name}: the control found no difference");
    }
}
