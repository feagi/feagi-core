//! The 7 to 8 genome migration with a report; unsupported parts are skipped and the original is untouched. Needs `legacy-genomes`.

#![cfg(feature = "legacy-genomes")]

pub mod areas;
pub mod built;
pub mod chain;
pub mod constants;
pub mod core_rules;
mod digest;
pub mod dump;
pub mod error;
pub mod ids;
pub mod io_ids;
pub mod io_layout;
pub mod input;
pub mod leak;
mod keys;
pub mod learned;
pub mod memory;
pub mod modulators;
mod old_projector;
pub mod plastic;
mod plastic_numbers;
mod ports;
pub mod regions;
pub mod report;
pub mod rules;
pub mod skip_reason;

use crate::migrator_legacy_v7::areas::{AreaKind, AreaSettings, BuiltArea, build_area, classify, is_unflagged_memory_id, old_id_bytes};
use crate::migrator_legacy_v7::io_layout::{FoundLayout, find_layout};
use crate::migrator_legacy_v7::memory::{AreaFacts, MemoryPlan, PlannedTwin, is_rule_of, plan_memory};
use crate::migrator_legacy_v7::constants::*;
use crate::migrator_legacy_v7::digest::ResultDigest;
use crate::migrator_legacy_v7::core_rules::effective_morphologies;
use crate::migrator_legacy_v7::io_ids::IdLayout;
use crate::migrator_legacy_v7::input::{AreaV7, ConnectionV7, GenomeV7, Lenient, ModulatorsV7, MorphologyV7, OriginalHeader, RuleV7, SeedV7, read, read_text};
use crate::migrator_legacy_v7::modulators::{DriverArea, ModulatorPlan, PlannedDriver, PlannedModulator, plan_modulators};
use crate::migrator_legacy_v7::keys::KeyLedger;
use crate::migrator_legacy_v7::regions::{InnerRegion, Place, RegionsPlan, plan_regions};
use crate::migrator_legacy_v7::report::{AreaEntry, ChainSummary, ClassifierEntry, ConnectionEntry, Counts, IdList, MigrationReport, ModulatorEntry};
use crate::migrator_legacy_v7::built::built_connections;
use crate::migrator_legacy_v7::learned::{LearnedSettings, LearnedVerdict, judge_learned_pair};
use crate::migrator_legacy_v7::ports::convert_ports;
use crate::migrator_legacy_v7::plastic::{PairLearning, judge_pair, plastic_synaptogenesis_of, properties_of};
use crate::migrator_legacy_v7::skip_reason::SkipReason;
use crate::migrator_legacy_v7::rules::{Ends, RuleBook, RuleRequest, Seed, check_connection, read_delay, spawn_mapper, spec_of, synaptogenesis_of, translate, visit_pairs};
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::target_frequency::TargetFrequency;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::LeakRegulationSettings;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::feagi_genome::basis::brain_region::BrainRegionID;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::cortical_area::foundation::power::CSTFoundationPower;
use crate::feagi_genome::basis::cortical_area::foundation::signal::CSTFoundationSignal;
use crate::feagi_genome::basis::cortical_area::motor::unit_area::CSTMotorUnitArea;
use crate::feagi_genome::basis::cortical_area::sensor::unit_area::CSTSensorUnitArea;
use crate::feagi_io_units::UnitAreaRole;
use crate::feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::feagi_genome::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::feagi_genome::basis::cortical_area::processing::modulator_driver::CSTProcessingModulatorDriver;
use crate::feagi_connectome::connectome_basis::modulation::ModulatorTarget;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::MappingEntryID;
use crate::feagi_genome::basis::modulator::ModulatorID;
use crate::feagi_genome::data::containers::modulator::ModulatorContainer;
use crate::feagi_connectome::connectome_basis::modulation::{ModulatorStrength, ModulatorTiming};
use crate::feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};
use crate::feagi_genome::data::genomes::storage::{GenomeStorageLite, GenomeStorageLiteOrFull};
use std::collections::{BTreeMap, BTreeSet};

pub use crate::migrator_legacy_v7::error::MigrateError;

/// The result of a migration
pub struct Migrated {
    pub genome: GenomeStorageLiteOrFull<Fiq>,
    pub report: MigrationReport,
    /// Every converted area, by old id, for comparing with the old core
    pub areas: Vec<ConvertedArea>,
    /// Every converted connection, for comparing with the old core
    pub connections: Vec<ConvertedConnection>,
    /// Every memory input of the genome, with its twin
    pub memory_inputs: Vec<ConvertedMemoryInput>,
}

/// A memory input of the new genome, by old ids. A twin the converter made has the old id of `ids::made_twin_old_id`
#[derive(Debug, Clone, serde::Serialize)]
pub struct ConvertedMemoryInput {
    pub source: String,
    pub memory: String,
    pub twin: Option<String>,
    /// The converter made the twin, as the file had none
    pub twin_made: bool,
}

/// A converted area, as the step built it
pub struct ConvertedArea {
    pub old_id: String,
    pub name: String,
    pub kind: &'static str,
    pub new_id: String,
    pub dimensions: [u32; 3],
    pub neurons_per_voxel: u32,
    pub settings: AreaSettings,
}

/// A converted connection: its labels. The pairs, strength and sign are read from the built genome
/// (`built.rs`)
pub struct ConvertedConnection {
    pub source: String,
    pub destination: String,
    pub position: u32,
    pub morphology_id: String,
    pub rule: String,
    pub entry_id: String,
}

/// One old area on its way to the new genome
struct AreaRow<'a> {
    old_id: &'a str,
    raw: &'a AreaV7,
    kind: AreaKind,
    built: Result<BuiltArea, SkipReason>,
    new_id: Option<CorticalIdentifier>,
}

/// The 7 to 8 step. `chain` is what the old chain did before (it goes into the report)
pub fn migrate_to_feagi_v8_lite_or_full(genome: &GenomeV7, header: &OriginalHeader, chain: ChainSummary) -> Result<Migrated, MigrateError> {
    let mut ledger = KeyLedger::default();
    note_unread_keys(genome, header, &mut ledger);
    let mut notes = vec![NOTE_POSITIONS.to_string()];

    // The rules the connections mean: the old core's own when one of its 30 core names is missing
    let effective = effective_morphologies(genome)?;
    if effective.report.replaced {
        notes.push(NOTE_CORE_RULES_REPLACED.to_string());
    }

    let plan = plan_regions(genome, header);
    notes.extend(plan.notes.iter().cloned());

    // The layout of the sensor and motor ids, from all of them together
    let io_ids: Vec<[u8; 8]> = genome
        .blueprint
        .iter()
        .filter(|(old_id, raw)| matches!(classify(old_id, raw), AreaKind::Sensor | AreaKind::Motor))
        .filter_map(|(old_id, _)| old_id_bytes(old_id))
        .collect();
    let found = find_layout(&io_ids).map_err(|error| MigrateError::NewCore(error.to_string()))?;
    let io_layout: IdLayout = found.layout();
    if !io_ids.is_empty() {
        notes.push(note_of_layout(found).to_string());
    }

    // Rows for every old area, in the order of the old ids
    let old_ids: Vec<&str> = genome.blueprint.keys().map(String::as_str).collect();
    let new_bytes = ids::assign_area_ids(&old_ids, ID_LABEL_AREA, &[NEW_POWER_ID_BYTES]);
    let mut built_areas: BTreeMap<&str, Result<BuiltArea, SkipReason>> = genome
        .blueprint
        .iter()
        .map(|(old_id, raw)| (old_id.as_str(), build_area(old_id, raw, classify(old_id, raw), io_layout)))
        .collect();
    let modulator_plan = plan_modulators(genome, |old_id| match built_areas.get(old_id) {
        Some(Ok(area)) => area.own_driver.map_or(DriverArea::Existing, DriverArea::Own),
        Some(Err(_)) | None => DriverArea::NotThere,
    });
    let mut rows: Vec<AreaRow<'_>> = Vec::new();
    for (old_id, raw) in &genome.blueprint {
        let kind = classify(old_id, raw);
        let Some(mut built) = built_areas.remove(old_id.as_str()) else { continue };
        // The driver a modulator made for itself is there only with its modulator
        if built.as_ref().is_ok_and(|area| area.own_driver.is_some()) && !modulator_plan.by_own_driver.contains_key(old_id) {
            built = Err(SkipReason::AreaModulatorUnused);
        }
        let new_id = match (&built, new_bytes.get(old_id.as_str())) {
            (Ok(area), Some(_)) if area.is_power => Some(CorticalIdentifier::try_new_id_from_bytes::<CSTFoundationPower>(NEW_POWER_ID_BYTES)?),
            (
                Ok(BuiltArea {
                    signal: Some(signal), ..
                }),
                Some(_),
            ) => Some(CorticalIdentifier::try_new_id_from_bytes::<CSTFoundationSignal>(signal.inner_bytes())?),
            (Ok(area), Some(bytes)) if area.is_memory => Some(CorticalIdentifier::try_new_id_from_bytes::<CSTProcessingMemory>(*bytes)?),
            (Ok(area), Some(bytes)) if area.own_driver.is_some() => {
                Some(CorticalIdentifier::try_new_id_from_bytes::<CSTProcessingModulatorDriver>(*bytes)?)
            }
            (Ok(area), Some(bytes)) => Some(match area.settings.unit_area.map(|unit_area| unit_area.role()) {
                None => CorticalIdentifier::try_new_id_from_bytes::<CSTProcessingInterconnect>(*bytes)?,
                Some(UnitAreaRole::Sensor { .. }) => CorticalIdentifier::try_new_id_from_bytes::<CSTSensorUnitArea>(*bytes)?,
                Some(UnitAreaRole::Motor { .. }) => CorticalIdentifier::try_new_id_from_bytes::<CSTMotorUnitArea>(*bytes)?,
            }),
            _ => None,
        };
        rows.push(AreaRow {
            old_id,
            raw,
            kind,
            built,
            new_id,
        });
    }

    // Memory inputs and twins. A twin the converter makes gets its id from a second call, which
    // knows every id of the first, so that no id of an area moves
    let facts: BTreeMap<&str, AreaFacts> = rows
        .iter()
        .map(|row| {
            let facts = AreaFacts {
                kind: row.kind,
                converted: row.built.is_ok(),
                is_power: row.built.as_ref().is_ok_and(|area| area.is_power),
            };
            (row.old_id, facts)
        })
        .collect();
    let memory_plan = plan_memory(genome, &facts);
    let twins_to_make: Vec<String> = memory_plan
        .inputs
        .iter()
        .filter(|(_, twin)| **twin == PlannedTwin::Make)
        .map(|((source, memory), _)| ids::made_twin_old_id(memory, source))
        .collect();
    let mut reserved: Vec<[u8; 6]> = new_bytes.values().copied().collect();
    reserved.push(NEW_POWER_ID_BYTES);
    let twin_names: Vec<&str> = twins_to_make.iter().map(String::as_str).collect();
    let twin_bytes = ids::assign_area_ids(&twin_names, ID_LABEL_TWIN, &reserved);
    if !twins_to_make.is_empty() {
        notes.push(NOTE_TWIN_OLD_ID.to_string());
    }

    // The builder, with the regions
    let burst_time = genome
        .physiology
        .as_ref()
        .and_then(|physiology| physiology.simulation_timestep.or(physiology.burst_delay))
        .unwrap_or(DEFAULT_SIMULATION_TIMESTEP);
    let frequency = match TargetFrequency::new_from_time_between_ticks(burst_time) {
        Ok(frequency) => frequency,
        Err(_) => {
            notes.push(NOTE_TIMESTEP_UNUSABLE.to_string());
            TargetFrequency::new_from_time_between_ticks(DEFAULT_SIMULATION_TIMESTEP)?
        }
    };
    let mut builder = GenomeBuilder::<Fiq>::init_void(
        plan.root_metadata.clone(),
        frequency,
        BrainRegionIDBuilder::Specific(plan.root_id, plan.root_id.into()),
    );
    for region in &plan.inner {
        add_region(&mut builder, region)?;
    }
    let needs_added_region = rows
        .iter()
        .any(|row| row.built.as_ref().is_ok_and(|area| !may_sit_in_root(area)) && plan.place_of_area.get(row.old_id) == Some(&Place::RootOrNone));
    if needs_added_region {
        add_region(&mut builder, &plan.added)?;
    }

    // The areas
    let mut converted_areas = Vec::new();
    let mut area_entries = Vec::new();
    let mut skipped_by_reason: BTreeMap<SkipReason, u64> = BTreeMap::new();
    let mut counts = Counts::default();
    let mut extra_ids: BTreeMap<String, String> = BTreeMap::new();
    // The list of each area, set once every modulator is there
    let mut area_lists = Vec::new();
    for row in &rows {
        let place = plan.place_of_area.get(row.old_id).copied().unwrap_or(Place::RootOrNone);
        let mut entry_notes = plan.area_notes.get(row.old_id).cloned().unwrap_or_default();
        if is_unflagged_memory_id(row.old_id, row.raw) {
            entry_notes.push(NOTE_MEMORY_NOT_FLAGGED.to_string());
        }
        let name = row.raw.cortical_name.clone().unwrap_or_else(|| row.old_id.to_string());
        match &row.built {
            Ok(area) => {
                let parent = parent_region(&plan, area, place);
                if area.is_power && place != Place::RootOrNone {
                    entry_notes.push(NOTE_POWER_MOVED.to_string());
                }
                if area.signal.is_some() && place != Place::RootOrNone {
                    entry_notes.push(NOTE_SIGNAL_MOVED.to_string());
                }
                if !may_sit_in_root(area) && place == Place::RootOrNone {
                    entry_notes.push(NOTE_AREA_IN_ROOT.to_string());
                }
                entry_notes.extend(area.notes.iter().cloned());
                let Some(cortical_id) = row.new_id else {
                    return Err(MigrateError::NewCore(format!("no id for area {}", row.old_id)));
                };
                let target = match row.kind {
                    AreaKind::Memory => Some(ModulatorTarget::MemoryArea),
                    AreaKind::Power => None,
                    _ => Some(ModulatorTarget::NeuronArea),
                };
                let listed = modulator_plan.list(row.raw.modulators.as_ref(), target);
                entry_notes.extend(listed.notes);
                if !listed.ids.is_empty() {
                    area_lists.push((cortical_id, listed.ids));
                }
                let own_modulator = modulator_plan.by_own_driver.get(row.old_id).and_then(|name| modulator_plan.modulators.get_key_value(name));
                let added = match area.settings.unit_area {
                    None if let Some((name, PlannedModulator::Carried(modulator))) = own_modulator => builder
                        .add_modulator_with_own_driver(
                            Some(modulator.id),
                            name.clone(),
                            modulator.settings,
                            cortical_id,
                            area.metadata.clone(),
                            area.positioning,
                            parent,
                            area.neurogenesis.clone(),
                        )
                        .map(|_| cortical_id)
                        .map_err(|source| MigrateError::Builder { what: "a modulator with its driver area", source }),
                    None => builder
                        .add_cortical_area_with_neurogenesis_and_specific_id(
                            area.metadata.clone(),
                            area.positioning,
                            parent,
                            cortical_id,
                            area.neurogenesis.clone(),
                        )
                        .map_err(|source| MigrateError::Builder {
                            what: "a cortical area",
                            source,
                        }),
                    // Two areas with the same unit, area, group and coding are refused here
                    Some(unit_area) => builder
                        .add_unit_area_with_neurogenesis_and_specific_id(
                            area.metadata.clone(),
                            area.positioning,
                            parent,
                            cortical_id,
                            area.neurogenesis.clone(),
                            unit_area,
                        )
                        .map_err(|source| MigrateError::Builder {
                            what: "a sensor or motor area",
                            source,
                        }),
                };
                added?;
                let visible = read(&row.raw.visualization).unwrap_or(true);
                builder
                    .set_area_display(cortical_id, visible, read_text(&row.raw.sub_group_id).map(str::to_string))
                    .map_err(|source| MigrateError::Builder { what: "the display settings of an area", source })?;
                if let Some(leak) = area.settings.leak {
                    builder.set_area_leak(cortical_id, leak).map_err(|source| MigrateError::Builder {
                        what: "the leak of a cortical area",
                        source,
                    })?;
                }
                converted_areas.push(ConvertedArea {
                    old_id: row.old_id.to_string(),
                    name: area.metadata.name.clone(),
                    kind: row.kind.label(),
                    new_id: cortical_id.to_string(),
                    dimensions: area.dimensions,
                    neurons_per_voxel: area.neurons_per_voxel,
                    settings: area.settings.clone(),
                });
                area_entries.push(AreaEntry {
                    old_id: row.old_id.to_string(),
                    name,
                    kind: row.kind.label().to_string(),
                    converted: true,
                    skip_reason: None,
                    new_id: Some(cortical_id.to_string()),
                    notes: entry_notes,
                });
            }
            Err(reason) => {
                *skipped_by_reason.entry(*reason).or_insert(0) += 1;
                area_entries.push(AreaEntry {
                    old_id: row.old_id.to_string(),
                    name,
                    kind: row.kind.label().to_string(),
                    converted: false,
                    skip_reason: Some(*reason),
                    new_id: None,
                    notes: entry_notes,
                });
            }
        }
    }

    let by_old_id: BTreeMap<&str, &AreaRow<'_>> = rows.iter().map(|row| (row.old_id, row)).collect();

    // The modulators that watch an existing area or none, after every area, and then who lists which
    for (name, modulator) in modulator_plan.carried() {
        let driver = match &modulator.driver {
            PlannedDriver::Own(_) => continue,
            PlannedDriver::Nothing => None,
            PlannedDriver::Existing(old_id) => by_old_id.get(old_id.as_str()).and_then(|row| row.new_id),
        };
        builder
            .add_modulator(Some(modulator.id), name.clone(), modulator.settings, driver)
            .map_err(|source| MigrateError::Builder { what: "a modulator", source })?;
    }
    for (area, list) in area_lists {
        builder.set_area_modulators(area, list).map_err(|source| MigrateError::Builder { what: "the modulators of an area", source })?;
    }
    // The areas that give the reward of something that learns. The old core lets nothing that learns end there
    let reward_drivers: BTreeSet<&str> = genome
        .blueprint
        .values()
        .flat_map(|area| area.cortical_mapping_dst.iter().flat_map(|destinations| destinations.values().flatten()))
        .filter_map(|connection| match connection {
            ConnectionV7::Rule(rule) if rule.plasticity_flag == Some(true) || connection.rule_name() == Some(ASSOCIATIVE_RULE) => Some(rule),
            _ => None,
        })
        .flat_map(|rule| modulator_plan.reward_drivers(rule.modulators.as_ref()))
        .collect();

    // The memory inputs, with their twins, after every area
    let mut inputs: BTreeMap<(String, String), InputOutcome> = BTreeMap::new();
    let mut made_twins: Vec<(String, CorticalIdentifier)> = Vec::new();
    let mut memory_inputs = Vec::new();
    for ((source_old, memory_old), planned) in &memory_plan.inputs {
        let ids_of = |old: &str| by_old_id.get(old).and_then(|row| row.new_id);
        let (Some(source_id), Some(memory_id)) = (ids_of(source_old), ids_of(memory_old)) else {
            continue;
        };
        let mut outcome = InputOutcome::default();
        let mut twin_old = None;
        let with_twin = match planned {
            PlannedTwin::None => None,
            PlannedTwin::File(twin) => ids_of(twin).map(|twin_id| (twin.clone(), twin_id, false)),
            PlannedTwin::Make => {
                let pseudo = ids::made_twin_old_id(memory_old, source_old);
                let bytes = twin_bytes.get(&pseudo).ok_or_else(|| MigrateError::NewCore(format!("no id for twin {pseudo}")))?;
                Some((pseudo, CorticalIdentifier::try_new_id_from_bytes::<CSTProcessingInterconnect>(*bytes)?, true))
            }
        };
        if let Some((twin, twin_id, made)) = with_twin {
            let result = if made {
                builder.add_memory_input_with_new_twin(source_id, memory_id, twin_id).map(|_| ())
            } else {
                builder.add_memory_input(source_id, memory_id, Some(twin_id))
            };
            match result {
                Ok(()) => {
                    twin_old = Some(twin.clone());
                    outcome.twin_made = made;
                    if made {
                        if let Some(source_area) = converted_areas.iter().find(|area| area.old_id == *source_old) {
                            let name = format!("{}_twin", source_area.name.replace(' ', "_"));
                            let copy = ConvertedArea {
                                old_id: twin.clone(),
                                name: name.clone(),
                                kind: KIND_MEMORY_TWIN,
                                new_id: twin_id.to_string(),
                                dimensions: source_area.dimensions,
                                neurons_per_voxel: source_area.neurons_per_voxel,
                                settings: source_area.settings.clone(),
                            };
                            area_entries.push(AreaEntry {
                                old_id: twin.clone(),
                                name,
                                kind: KIND_MEMORY_TWIN.to_string(),
                                converted: true,
                                skip_reason: None,
                                new_id: Some(twin_id.to_string()),
                                notes: vec![NOTE_TWIN_MADE.to_string()],
                            });
                            extra_ids.insert(twin.clone(), twin_id.to_string());
                            made_twins.push((twin.clone(), twin_id));
                            converted_areas.push(copy);
                            counts.twins_made += 1;
                        }
                    }
                }
                Err(_) => outcome.twin_refused = true,
            }
        }
        // A twin the genome refused leaves the input without one. An input that is refused too has no connection
        outcome.accepted = twin_old.is_some() || builder.add_memory_input(source_id, memory_id, None).is_ok();
        if outcome.accepted {
            counts.memory_inputs += 1;
            if twin_old.is_some() && !outcome.twin_made {
                counts.twins_in_file += 1;
            }
            outcome.twin = twin_old.clone();
            memory_inputs.push(ConvertedMemoryInput {
                source: source_old.clone(),
                memory: memory_old.clone(),
                twin: twin_old,
                twin_made: outcome.twin_made,
            });
        }
        inputs.insert((source_old.clone(), memory_old.clone()), outcome);
    }
    let mut seen_pairs: BTreeSet<(String, String)> = BTreeSet::new();

    // The connections
    let mut rule_book = RuleBook::new();
    let mut entry_ids: BTreeSet<[u8; 8]> = BTreeSet::new();
    let mut converted_connections = Vec::new();
    let mut connection_entries = Vec::new();
    for source in &rows {
        let Some(destinations) = &source.raw.cortical_mapping_dst else {
            continue;
        };
        for (destination_old, connections) in destinations {
            let pair = judge_pair(connections);
            let learned_verdicts = judge_learned_pair(connections, &modulator_plan);
            for (position, connection) in connections.iter().enumerate() {
                counts.connections_total += 1;
                let mut entry = ConnectionEntry {
                    source: source.old_id.to_string(),
                    destination: destination_old.clone(),
                    position: position as u32,
                    morphology_id: None,
                    converted: false,
                    skip_reason: None,
                    rule: None,
                    entry_id: None,
                    pairs: None,
                    notes: Vec::new(),
                };
                let memory_attempt = if is_learning(connection) && reward_drivers.contains(destination_old.as_str()) {
                    Some(Attempt::Skipped(SkipReason::ConnectionLearningIntoReward))
                } else if connection.rule_name() == Some(ASSOCIATIVE_RULE) {
                    if let ConnectionV7::Rule(rule) = connection {
                        entry.notes.extend(modulator_plan.list(rule.modulators.as_ref(), Some(ModulatorTarget::Mapping)).notes);
                    }
                    Some(learned_connection(&mut builder, &mut ledger, &by_old_id, source, destination_old, connection, learned_verdicts.get(&position), &mut entry)?)
                } else {
                    memory_connection(&effective.morphologies, &memory_plan, &inputs, &mut seen_pairs, &mut ledger, &by_old_id, source, destination_old, connection, &mut entry)
                };
                let attempt = match memory_attempt {
                    Some(attempt) => attempt,
                    None => convert_connection(
                    &effective.morphologies,
                    &modulator_plan,
                    &mut builder,
                    &mut rule_book,
                    &mut entry_ids,
                    &mut ledger,
                    &by_old_id,
                    source,
                    destination_old,
                    position,
                    connection,
                    pair,
                    &mut entry,
                )?,
                };
                match attempt {
                    Attempt::Converted(converted) => {
                        counts.connections_converted += 1;
                        counts.pairs_total += entry.pairs.unwrap_or(0);
                        converted_connections.push(converted);
                    }
                    Attempt::ConvertedMemory => {
                        counts.connections_converted += 1;
                    }
                    Attempt::Skipped(reason) => {
                        *skipped_by_reason.entry(reason).or_insert(0) += 1;
                        entry.skip_reason = Some(reason);
                    }
                }
                connection_entries.push(entry);
            }
        }
    }

    counts.areas_total = rows.len() as u32;
    counts.areas_converted = converted_areas.len() as u32;
    counts.memory_areas = (converted_areas.iter().filter(|area| area.kind == KIND_MEMORY).count()) as u32;
    counts.regions_total = genome.brain_regions.len() as u32;
    counts.regions_converted = (plan.entries.iter().filter(|entry| !entry.old_id.is_empty()).count()) as u32;
    counts.rules_made = rule_book_len(&rule_book) as u32;

    let mut region_entries = plan.entries.clone();
    if needs_added_region {
        region_entries.push(report::RegionEntry {
            old_id: String::new(),
            name: ADDED_REGION_NAME.to_string(),
            new_id: plan.added.id.to_uuid_string(),
            role: ROLE_ADDED.to_string(),
            notes: Vec::new(),
        });
    }
    let ids = IdList {
        areas: rows
            .iter()
            .filter_map(|row| {
                let text = match (&row.new_id, new_bytes.get(row.old_id)) {
                    (Some(id), _) => id.to_string(),
                    (None, Some(bytes)) => bytes_text(bytes),
                    (None, None) => return None,
                };
                Some((row.old_id.to_string(), text))
            })
            .collect(),
        regions: region_entries.iter().map(|entry| (entry.old_id.clone(), entry.new_id.clone())).collect(),
        modulators: BTreeMap::new(),
    };
    let mut ids = ids;
    ids.areas.extend(extra_ids);
    ids.modulators = modulator_plan.carried().map(|(name, modulator)| (name.clone(), modulator.id.to_string())).collect();

    let area_ids: BTreeMap<&str, CorticalIdentifier> = rows
        .iter()
        .filter(|row| row.built.is_ok())
        .filter_map(|row| Some((row.old_id, row.new_id?)))
        .chain(made_twins.iter().map(|(old_id, id)| (old_id.as_str(), *id)))
        .collect();
    let dropped_ports = convert_ports(&mut builder, genome, header, &plan.ids, &area_ids)?;

    let built_genome = builder.export_as_storage_genome_lite();
    counts.plastic_connections = (built_connections(&built_genome)?.values().filter(|built| built.learning.is_some()).count()) as u32;
    counts.learned_mappings = (built_genome.get_learned_mappings().len()) as u32;
    let modulator_entries = modulator_entries(genome, &modulator_plan, &built_genome);
    counts.modulators_total = modulator_entries.len() as u32;
    counts.modulators_converted = (modulator_entries.iter().filter(|entry| entry.converted).count()) as u32;
    let classifier_entries = classifier_entries(genome);
    let reasons = modulator_entries.iter().filter_map(|entry| entry.skip_reason);
    for reason in reasons.chain(classifier_entries.iter().map(|entry| entry.skip_reason)) {
        *skipped_by_reason.entry(reason).or_insert(0) += 1;
    }
    let digest = digest_of(&converted_areas, &converted_connections, &memory_inputs, &built_genome, &plan, needs_added_region)?;
    let (ignored_keys, unaccounted_keys) = ledger.finish();
    let rules = rule_book.into_entries();
    let report = MigrationReport {
        schema_in: SCHEMA_VERSION_IN,
        schema_out: SCHEMA_VERSION_OUT,
        genome_title: genome.genome_title.clone().unwrap_or_default(),
        genome_id: genome.genome_id.clone().unwrap_or_default(),
        chain,
        counts,
        areas: area_entries,
        connections: connection_entries,
        modulators: modulator_entries,
        classifiers: classifier_entries,
        regions: region_entries,
        dropped_ports,
        rules,
        core_rules: effective.report,
        skipped_by_reason,
        ignored_keys,
        unaccounted_keys,
        notes,
        ids,
        digest,
    };
    Ok(Migrated {
        genome: GenomeStorageLiteOrFull::Lite(built_genome),
        report,
        areas: converted_areas,
        connections: converted_connections,
        memory_inputs,
    })
}

//region Parts

/// What happened to one old connection
enum Attempt {
    Converted(ConvertedConnection),
    /// A connection that became (part of) a memory input or the link to a twin: no mapping entry
    ConvertedMemory,
    Skipped(SkipReason),
}

#[allow(clippy::too_many_arguments)]
fn convert_connection(
    morphologies: &BTreeMap<String, MorphologyV7>,
    modulator_plan: &ModulatorPlan,
    builder: &mut GenomeBuilder<Fiq>,
    rule_book: &mut RuleBook,
    entry_ids: &mut BTreeSet<[u8; 8]>,
    ledger: &mut KeyLedger,
    by_old_id: &BTreeMap<&str, &AreaRow<'_>>,
    source: &AreaRow<'_>,
    destination_old: &str,
    position: usize,
    connection: &ConnectionV7,
    pair: PairLearning,
    entry: &mut ConnectionEntry,
) -> Result<Attempt, MigrateError> {
    if let ConnectionV7::Rule(rule) = connection {
        ledger.note_all(SCOPE_CONNECTION, &rule.other);
        entry.morphology_id = rule.morphology_id.clone();
    }
    let (Ok(source_area), Some(source_id)) = (&source.built, source.new_id) else {
        return Ok(Attempt::Skipped(SkipReason::ConnectionSource));
    };
    let destination = by_old_id.get(destination_old);
    let (Some(Ok(destination_area)), Some(destination_id)) = (
        destination.map(|row| &row.built).map(|built| built.as_ref()),
        destination.and_then(|row| row.new_id),
    ) else {
        return Ok(Attempt::Skipped(SkipReason::ConnectionDestination));
    };
    if destination_area.neurons_per_voxel > 1 {
        return Ok(Attempt::Skipped(SkipReason::ConnectionDensity));
    }
    let ConnectionV7::Rule(rule) = connection else {
        return Ok(Attempt::Skipped(SkipReason::ConnectionLegacyForm));
    };
    let Some(morphology_id) = rule.morphology_id.as_deref() else {
        return Ok(Attempt::Skipped(SkipReason::ConnectionNoMorphology));
    };
    let Some(morphology) = morphologies.get(morphology_id) else {
        return Ok(Attempt::Skipped(SkipReason::ConnectionUnknownMorphology));
    };
    let settings = match check_connection(rule) {
        Ok(settings) => settings,
        Err(reason) => return Ok(Attempt::Skipped(reason)),
    };
    let listed = modulator_plan.list(rule.modulators.as_ref(), Some(ModulatorTarget::Mapping));
    if listed.misses_one {
        entry.notes = listed.notes;
        return Ok(Attempt::Skipped(SkipReason::ConnectionModulators));
    }
    // What a connection that learns becomes is worked out before anything is made for it, so that a skip leaves nothing behind
    let learning = if settings.is_plastic {
        match properties_of(rule, settings.multiplier) {
            Ok(properties) => Some(properties),
            Err(reason) => return Ok(Attempt::Skipped(reason)),
        }
    } else {
        None
    };
    if let Some(reason) = pair.skip_reason() {
        return Ok(Attempt::Skipped(reason));
    }
    let ends = Ends {
        source_layout: &source_area.layout,
        source_dimensions: source_area.dimensions,
        destination_layout: &destination_area.layout,
        destination_dimensions: destination_area.dimensions,
    };
    let seed = match rule.seed.as_ref().and_then(SeedV7::usable) {
        Some(seed) => Seed::Stored(seed),
        None => Seed::MadeUp(ids::made_up_seed(source.old_id, destination_old, position)),
    };
    let translation = match translate(morphology_id, morphology, &ends, seed) {
        Ok(translation) => translation,
        Err(reason) => return Ok(Attempt::Skipped(reason)),
    };
    let spec = spec_of(&translation.form);
    let mapper = match spawn_mapper(&spec, &source_area.layout, &destination_area.layout) {
        Ok(mapper) => mapper,
        Err(reason) => return Ok(Attempt::Skipped(reason)),
    };

    let synapses = match learning {
        Some(properties) => match plastic_synaptogenesis_of(mapper.clone(), properties) {
            Ok(synapses) => synapses,
            Err(reason) => return Ok(Attempt::Skipped(reason)),
        },
        None => synaptogenesis_of(mapper.clone(), settings.multiplier),
    };

    let (key, name_base) = (translation.form.sharing_key(morphology_id, &ends), morphology_id.to_string());
    let request = RuleRequest {
        spec: &spec,
        key: &key,
        name_base: &name_base,
        from_morphology: morphology_id,
        form: &translation.form,
        notes: &translation.notes,
    };
    let (rule_id, rule_name) = rule_book.rule_for(builder, &request)?;

    let entry_bytes = ids::unique_id::<8>(
        ID_LABEL_ENTRY,
        &[
            source.old_id.as_bytes(),
            destination_old.as_bytes(),
            &(position as u64).to_le_bytes(),
            &ENTRY_PART_WHOLE.to_le_bytes(),
        ],
        entry_ids,
    );
    let entry_id = MappingEntryID::from_id_bytes(entry_bytes);
    let pair_count = mapper.number_of_neuron_pairs().quant_to_usize();
    builder
        .add_cortical_mapping_entry_voxel_to_voxel(
            source_id,
            destination_id,
            rule_id,
            synapses,
            Some(entry_id),
            settings.delay,
        )
        .and_then(|_| builder.set_mapping_entry_modulators(source_id, destination_id, entry_id, listed.ids))
        .map_err(|error| MigrateError::Builder {
            what: "a mapping entry",
            source: error,
        })?;

    entry.converted = true;
    entry.rule = Some(rule_name.clone());
    entry.entry_id = Some(entry_id.to_string());
    entry.pairs = Some(pair_count as u64);
    entry.notes = translation.notes.iter().cloned().chain(listed.notes).collect();
    Ok(Attempt::Converted(ConvertedConnection {
        source: source.old_id.to_string(),
        destination: destination_old.to_string(),
        position: position as u32,
        morphology_id: morphology_id.to_string(),
        rule: rule_name,
        entry_id: entry_id.to_string(),
    }))
}

/// What became of one memory input
#[derive(Debug, Default)]
struct InputOutcome {
    accepted: bool,
    /// The old id of the twin the input has
    twin: Option<String>,
    twin_made: bool,
    /// The genome refused the twin, so the input has none
    twin_refused: bool,
}

/// A connection the old core reads as a memory rule or that touches a memory area, else None.
#[allow(clippy::too_many_arguments)]
fn memory_connection(
    morphologies: &BTreeMap<String, MorphologyV7>,
    plan: &MemoryPlan,
    inputs: &BTreeMap<(String, String), InputOutcome>,
    seen_pairs: &mut BTreeSet<(String, String)>,
    ledger: &mut KeyLedger,
    by_old_id: &BTreeMap<&str, &AreaRow<'_>>,
    source: &AreaRow<'_>,
    destination_old: &str,
    connection: &ConnectionV7,
    entry: &mut ConnectionEntry,
) -> Option<Attempt> {
    let destination = by_old_id.get(destination_old);
    let source_is_memory = source.kind == AreaKind::Memory;
    let destination_is_memory = destination.is_some_and(|row| row.kind == AreaKind::Memory);
    let feeding = is_rule_of(connection, &FEEDING_RULES);
    if !source_is_memory && !destination_is_memory && !feeding {
        return None;
    }
    if let ConnectionV7::Rule(rule) = connection {
        ledger.note_all(SCOPE_CONNECTION, &rule.other);
        entry.morphology_id = rule.morphology_id.clone();
    }
    if source.built.is_err() {
        return Some(Attempt::Skipped(SkipReason::ConnectionSource));
    }
    let Some(destination) = destination.filter(|row| row.built.is_ok()) else {
        return Some(Attempt::Skipped(SkipReason::ConnectionDestination));
    };
    if !destination_is_memory && !source_is_memory {
        return Some(Attempt::Skipped(if is_feeding_without_effect(morphologies, source, destination, connection) {
            SkipReason::ConnectionFeedingWithoutEffect
        } else {
            SkipReason::ConnectionFeedingOrdinary
        }));
    }
    let other = SkipReason::ConnectionMemoryOther;
    let pair = (source.old_id.to_string(), destination_old.to_string());
    if destination_is_memory {
        if !feeding {
            return Some(Attempt::Skipped(other));
        }
        if source.built.as_ref().is_ok_and(|area| area.is_power) {
            return Some(Attempt::Skipped(SkipReason::ConnectionMemorySourcePower));
        }
        let Some(outcome) = inputs.get(&pair).filter(|outcome| outcome.accepted) else {
            return Some(Attempt::Skipped(SkipReason::ConnectionInputRefused));
        };
        if connection.rule_name().is_some() && matches!(connection, ConnectionV7::List(_)) {
            entry.notes.push(NOTE_FEEDING_LIST_FORM.to_string());
        }
        if let ConnectionV7::Rule(rule) = connection {
            if !has_default_feeding_values(rule) {
                entry.notes.push(NOTE_FEEDING_IGNORED.to_string());
            }
        }
        if !seen_pairs.insert(pair) {
            entry.notes.push(NOTE_SECOND_FEEDING_RULE.to_string());
        } else if outcome.twin_made {
            entry.notes.push(NOTE_TWIN_MADE.to_string());
        } else if outcome.twin.is_none()
            && matches!(source.kind, AreaKind::CoreSignal(_))
            && connection.rule_name() == Some(FEEDING_RULE_WITH_TWIN)
            && !plan.classifier_memories.contains(destination_old)
        {
            entry.notes.push(NOTE_TWIN_NOT_OF_SIGNAL.to_string());
        }
        entry.converted = true;
        return Some(Attempt::ConvertedMemory);
    }
    // From a memory area to an ordinary one: only the link to a twin of one of its inputs
    if !source_is_memory || !is_rule_of(connection, &REPLAY_RULES) {
        return Some(Attempt::Skipped(if feeding { SkipReason::ConnectionFeedingFromMemory } else { other }));
    }
    let Some(twin_source) = plan.twin_links.get(&(source.old_id.to_string(), destination_old.to_string())) else {
        // Not a twin of any input
        return Some(Attempt::Skipped(if plan.classifier_memories.contains(source.old_id) {
            SkipReason::ConnectionReplayClassifier
        } else if feeding {
            SkipReason::ConnectionFeedingFromMemory
        } else {
            SkipReason::ConnectionNotATwin
        }));
    };
    let linked = inputs
        .get(&(twin_source.clone(), source.old_id.to_string()))
        .is_some_and(|outcome| outcome.twin.as_deref() == Some(destination_old));
    if !linked {
        return Some(Attempt::Skipped(SkipReason::ConnectionTwinRefused));
    }
    entry.notes.push(NOTE_TWIN_OF_INPUT.to_string());
    entry.converted = true;
    Some(Attempt::ConvertedMemory)
}

/// A learned connection (`associative_memory`): a learned mapping from a memory area. What the settings of its pair say was
/// judged before (`judge_learned_pair`). The two areas must be converted, and the source a memory area that is switched on
#[allow(clippy::too_many_arguments)]
fn learned_connection(
    builder: &mut GenomeBuilder<Fiq>,
    ledger: &mut KeyLedger,
    by_old_id: &BTreeMap<&str, &AreaRow<'_>>,
    source: &AreaRow<'_>,
    destination_old: &str,
    connection: &ConnectionV7,
    verdict: Option<&LearnedVerdict>,
    entry: &mut ConnectionEntry,
) -> Result<Attempt, MigrateError> {
    if let ConnectionV7::Rule(rule) = connection {
        ledger.note_all(SCOPE_CONNECTION, &rule.other);
        entry.morphology_id = rule.morphology_id.clone();
    }
    let (Ok(_), Some(source_id)) = (&source.built, source.new_id) else {
        return Ok(Attempt::Skipped(SkipReason::ConnectionSource));
    };
    let destination = by_old_id.get(destination_old);
    let (Some(Ok(_)), Some(destination_id)) = (destination.map(|row| &row.built).map(|built| built.as_ref()), destination.and_then(|row| row.new_id)) else {
        return Ok(Attempt::Skipped(SkipReason::ConnectionDestination));
    };
    if source.kind != AreaKind::Memory {
        return Ok(Attempt::Skipped(SkipReason::ConnectionLearnedSourceNotMemory));
    }
    match verdict {
        Some(LearnedVerdict::Skip(reason)) => Ok(Attempt::Skipped(*reason)),
        Some(LearnedVerdict::SameAsEarlier) => {
            entry.notes.push(NOTE_SECOND_LEARNED_RULE.to_string());
            entry.converted = true;
            Ok(Attempt::ConvertedMemory)
        }
        Some(LearnedVerdict::Make(LearnedSettings { properties, delay, modulators })) => {
            // The settings were checked against the learning rule, so the builder refuses only what is wrong in the plan itself
            builder
                .add_learned_mapping(source_id, destination_id, properties.clone(), *delay, None)
                .and_then(|_| builder.set_learned_mapping_modulators(source_id, destination_id, modulators.clone()))
                .map_err(|error| MigrateError::Builder { what: "a learned mapping", source: error })?;
            entry.converted = true;
            Ok(Attempt::ConvertedMemory)
        }
        // Every learned connection was judged
        None => Err(MigrateError::NewCore("a learned connection was not judged".to_string())),
    }
}

/// A feeding rule says nothing the old core reads besides its name. These are the values a
/// connection has when it says nothing
fn has_default_feeding_values(rule: &RuleV7) -> bool {
    let delay = rule.synaptic_delay_bursts.is_none_or(|delay| delay.whole() == Some(1));
    let strength = rule.post_synaptic_current_multiplier.is_none_or(|strength| strength == 1.0);
    let attractivity = rule.synapse_attractivity.is_none_or(|value| value.whole() == Some(100));
    let modulators = rule.modulators.as_ref().and_then(ModulatorsV7::names).is_none_or(|mut names| names.next().is_none());
    delay && strength && attractivity && modulators
}

fn add_region(builder: &mut GenomeBuilder<Fiq>, region: &InnerRegion) -> Result<(), MigrateError> {
    builder
        .add_brain_region(
            region.metadata.clone(),
            region.positioning,
            region.parent,
            BrainRegionIDBuilder::Specific(region.id, region.id.into()),
        )
        .map_err(|source| MigrateError::Builder {
            what: "a brain region",
            source,
        })?;
    Ok(())
}

/// Core, sensor and motor areas, and the drivers of modulators, may sit in the root region
fn may_sit_in_root(area: &BuiltArea) -> bool {
    area.is_power || area.signal.is_some() || area.settings.unit_area.is_some() || area.own_driver.is_some()
}

/// Power and the other core areas go to the root region. A sensor or motor area keeps its region, the root included.
/// Every other area sits in an inner region
fn parent_region(plan: &RegionsPlan, area: &BuiltArea, place: Place) -> BrainRegionID {
    match place {
        _ if area.is_power || area.signal.is_some() => plan.root_id,
        Place::Inner(id) => id,
        Place::RootOrNone if may_sit_in_root(area) => plan.root_id,
        Place::RootOrNone => plan.added.id,
    }
}

fn note_of_layout(found: FoundLayout) -> &'static str {
    match found {
        FoundLayout::NothingToDecide => NOTE_IO_LAYOUT_SAME,
        FoundLayout::Undecided(_) => NOTE_IO_LAYOUT_UNDECIDED,
        FoundLayout::HighGroup | FoundLayout::OtherLayoutRuledOut(_) | FoundLayout::FewerAreasMissing { .. } => match found.layout() {
            IdLayout::Today => NOTE_IO_LAYOUT_TODAY,
            IdLayout::Earlier => NOTE_IO_LAYOUT_EARLIER,
        },
    }
}

/// Names the keys no struct reads, so that none is lost without a word
fn note_unread_keys(genome: &GenomeV7, header: &OriginalHeader, ledger: &mut KeyLedger) {
    ledger.note_all(SCOPE_GENOME, &genome.other);
    if header.visualization_voxel_granularity_overrides.is_some() {
        ledger.note(SCOPE_GENOME, "visualization_voxel_granularity_overrides");
    }
    if let Some(physiology) = &genome.physiology {
        ledger.note_all(SCOPE_PHYSIOLOGY, &physiology.other);
    }
    for (old_id, area) in &genome.blueprint {
        ledger.note_all(SCOPE_AREA, &area.other);
        if !matches!(classify(old_id, area), AreaKind::Sensor | AreaKind::Motor) {
            if area.dev_count.is_some() {
                ledger.note(SCOPE_AREA, "dev_count");
            }
            if area.sensory_hold_last_frame.is_some() {
                ledger.note(SCOPE_AREA, "sensory_hold_last_frame");
            }
        }
    }
    for modulator in genome.modulators.iter().filter_map(Lenient::get).flat_map(|modulators| modulators.values()) {
        ledger.note_all(SCOPE_MODULATOR, &modulator.other);
    }
    for region in genome.brain_regions.values() {
        ledger.note_all(SCOPE_REGION, &region.other);
        ledger.note_all(SCOPE_REGION_PROPERTIES, &region.properties.other);
    }
    for morphology in genome.neuron_morphologies.values() {
        ledger.note_all(SCOPE_MORPHOLOGY, &morphology.other);
        if let Some(parameters) = &morphology.parameters {
            ledger.note_all(SCOPE_MORPHOLOGY, &parameters.other);
        }
    }
}

fn bytes_text(bytes: &[u8; 6]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn rule_book_len(book: &RuleBook) -> usize {
    book.len()
}

fn digest_leak(digest: &mut ResultDigest, leak: &LeakRegulationSettings<NMFeagiLegacyQuantStandard32Bit>) {
    digest.float(leak.constant_leak);
    digest.flag(leak.homeostat.is_some());
    let Some(homeostat) = &leak.homeostat else {
        return;
    };
    digest.number(homeostat.rule as u64);
    digest.number(homeostat.target as u64);
    digest.number(homeostat.set_point as u64);
    digest.number(homeostat.silent_neurons as u64);
    digest.float(homeostat.target_firing_per_burst);
    digest.float(homeostat.rate_ema_tau_bursts);
    digest.float(homeostat.gain);
    digest.float(homeostat.min);
    digest.float(homeostat.max);
    digest.number(homeostat.update_every_n_bursts as u64);
    digest.number(homeostat.arm_bursts as u64);
    digest.flag(homeostat.arm_tau_bursts.is_some());
    digest.float(homeostat.arm_tau_bursts.unwrap_or_default());
    digest.float(homeostat.min_target_firing_per_burst);
    digest.number(homeostat.leak_levels as u64);
    digest.number(homeostat.counter_timeout_bursts as u64);
}

/// SHA-256 of ids, settings and connected pairs, in the order of the old ids. The connections are
/// read from the built genome, not from the migrator's own notes
fn digest_of(
    areas: &[ConvertedArea],
    connections: &[ConvertedConnection],
    memory_inputs: &[ConvertedMemoryInput],
    genome: &GenomeStorageLite<Fiq>,
    plan: &RegionsPlan,
    added_region: bool,
) -> Result<String, MigrateError> {
    let mut digest = ResultDigest::new();
    digest.text(&plan.root_id.to_uuid_string());
    for region in &plan.inner {
        digest.text(&region.id.to_uuid_string());
        digest.text(&region.parent.to_uuid_string());
    }
    if added_region {
        digest.text(&plan.added.id.to_uuid_string());
    }
    for area in areas {
        digest.text(&area.old_id);
        digest.text(&area.new_id);
        for size in area.dimensions {
            digest.number(u64::from(size));
        }
        digest.number(u64::from(area.neurons_per_voxel));
        digest.float(area.settings.cortical_level_psp);
        digest.flag(area.settings.is_psp_uniform);
        digest.flag(area.settings.is_psp_using_neuron_potential);
        digest.flag(area.settings.leak.is_some());
        if let Some(leak) = &area.settings.leak {
            digest_leak(&mut digest, leak);
        }
        if let Some(unit_area) = &area.settings.unit_area {
            digest.text(&format!("{unit_area:?}"));
        }
        if let Some(model) = &area.settings.model {
            digest.float(model.refractory_period);
            digest.float(model.firing_threshold);
            digest.float(model.firing_threshold_limit);
            for increment in model.firing_threshold_increment {
                digest.float(increment);
            }
            digest.float(model.leak_coefficient);
            digest.float(model.leak_variability);
            digest.float(model.postsynaptic_current_max);
            digest.float(model.degeneration);
            digest.float(model.excitability);
            digest.number(u64::from(model.consecutive_fire_count_max));
            digest.float(model.snooze_period);
            digest.flag(model.is_accumulating_charge);
        }
        if let Some(memory) = &area.settings.memory {
            digest.number(u64::from(memory.temporal_depth));
            digest.number(u64::from(memory.initial_lifespan));
            digest.number(u64::from(memory.lifespan_growth));
            digest.number(u64::from(memory.longterm_threshold));
            digest.number(u64::from(memory.slots));
            digest.number(memory.most_neurons.map_or(0, u64::from));
            digest.flag(memory.makes_room);
            digest.float(memory.pattern_firing_potential);
            digest.float(memory.recall_threshold);
            digest.float(memory.recall_threshold_limit);
            digest.number(u64::from(memory.refractory_period));
            digest.number(u64::from(memory.consecutive_fire_limit));
            digest.number(u64::from(memory.snooze_period));
        }
    }
    for input in memory_inputs {
        digest.text(&input.source);
        digest.text(&input.memory);
        digest.text(input.twin.as_deref().unwrap_or(""));
        digest.flag(input.twin_made);
    }
    let built = built_connections(genome)?;
    for connection in connections {
        digest.text(&connection.source);
        digest.text(&connection.destination);
        digest.number(connection.position as u64);
        digest.text(&connection.entry_id);
        let Some(entry) = built.get(&connection.entry_id) else {
            // The entry is not in the genome: a different digest, and no pairs
            digest.text(DIGEST_NOT_BUILT);
            continue;
        };
        digest.text(&entry.source);
        digest.text(&entry.destination);
        digest.text(&entry.rule);
        digest.float(entry.strength);
        digest.flag(entry.inhibitory);
        digest.number(u64::from(entry.delay.bursts()));
        if let Some(learning) = entry.learning {
            digest.text(&format!("{:?}", (learning.mode, &learning.rule)));
        }
        visit_pairs(entry.mapper, |from, to| {
            digest.number(from as u64);
            digest.number(to as u64);
        });
    }
    // Nothing is added for a genome without learned mappings, so its digest is the one it had
    let mut learned: Vec<(String, String, String)> = genome
        .get_learned_mappings()
        .iter()
        .map(|(id, mapping)| (id.source.to_string(), id.destination.to_string(), format!("{:?}", (&mapping.properties, mapping.delay.bursts(), mapping.most_links))))
        .collect();
    learned.sort();
    for (source, destination, settings) in &learned {
        digest.text(source);
        digest.text(destination);
        digest.text(settings);
    }
    // Nothing is added for a genome without modulators either
    let mut modulators: Vec<(String, &ModulatorContainer)> = genome.get_modulators().iter().map(|(id, modulator)| (id.to_string(), modulator)).collect();
    modulators.sort_by(|a, b| a.0.cmp(&b.0));
    for (id, modulator) in modulators {
        digest.text(&id);
        digest_modulator(&mut digest, modulator);
    }
    let mut lists: Vec<String> = users_of_modulators(genome).map(|(user, list)| format!("{user} {list:?}")).collect();
    lists.sort();
    lists.iter().for_each(|text| digest.text(text));
    Ok(digest.finish())
}

/// Field by field, as the Debug text of the driver holds a type path, which changes when the type moves
fn digest_modulator(digest: &mut ResultDigest, modulator: &ModulatorContainer) {
    digest.text(modulator.get_name());
    let settings = modulator.get_settings();
    // Genome files hold the number of a kind, so it stays
    digest.number(settings.kind() as u64);
    digest.float(settings.magnitude_percent());
    match settings.strength() {
        ModulatorStrength::Fixed => digest.flag(false),
        ModulatorStrength::Graded { full_scale } => {
            digest.flag(true);
            digest.float(full_scale);
        }
    }
    let ModulatorTiming { duration_bursts, pause_bursts } = settings.timing();
    digest.number(u64::from(duration_bursts));
    digest.number(u64::from(pause_bursts));
    // An id is never empty, so no driver is told apart
    digest.text(&modulator.get_driver().map(|driver| driver.to_string()).unwrap_or_default());
}

/// Everything of a genome that lists modulators, by a name of its own, with its list
fn users_of_modulators(genome: &GenomeStorageLite<Fiq>) -> impl Iterator<Item = (String, &[ModulatorID])> {
    let areas = genome.get_cortical_areas().iter().map(|(id, area)| (format!("area {id}"), area.get_modulators()));
    let mappings = genome.get_mappings_voxel_to_voxel().values().flat_map(|mapping| mapping.get_mappings());
    let mappings = mappings.map(|(id, entry)| (format!("mapping entry {id}"), entry.modulators()));
    let learned = genome.get_learned_mappings().iter();
    let learned = learned.map(|(id, learned)| (format!("learned mapping {} {}", id.source, id.destination), learned.modulators.as_slice()));
    areas.chain(mappings).chain(learned).filter(|(_, list)| !list.is_empty())
}

/// If the old core did nothing at all with a feeding rule whose ends aren't of the memory kind. In doubt it says no
fn is_feeding_without_effect(
    morphologies: &BTreeMap<String, MorphologyV7>,
    source: &AreaRow<'_>,
    destination: &AreaRow<'_>,
    connection: &ConnectionV7,
) -> bool {
    let ConnectionV7::Rule(rule) = connection else { return false };
    // A genome may define the rule as another type, which then makes synapses
    let definition = rule.morphology_id.as_ref().and_then(|name| morphologies.get(name));
    let makes_no_synapses = definition.is_none_or(|definition| definition.kind_and_inferred().is_some_and(|(kind, _)| kind == OLD_TYPE_FUNCTIONS));
    // The old core gives any area memory by its switch, whatever its id says, and makes a twin for a destination by its id
    let is_switched_on = |area: &AreaRow<'_>| area.raw.is_mem_type == Some(true);
    let is_memory = is_switched_on(source) || is_switched_on(destination) || is_unflagged_memory_id(destination.old_id, destination.raw);
    // A delay of 0 is an error there, and the rules after it in the same connection are then left out
    makes_no_synapses && !is_memory && !is_learning(connection) && read_delay(rule).is_ok()
}

/// Whether the old core sets up learning for the connection
fn is_learning(connection: &ConnectionV7) -> bool {
    matches!(connection, ConnectionV7::Rule(rule) if rule.plasticity_flag == Some(true)) || connection.rule_name() == Some(ASSOCIATIVE_RULE)
}

/// Every classifier of the old genome
fn classifier_entries(genome: &GenomeV7) -> Vec<ClassifierEntry> {
    let classifiers = genome.classifiers.as_ref().and_then(Lenient::get).into_iter().flatten();
    classifiers
        .map(|(old_id, classifier)| ClassifierEntry {
            old_id: old_id.clone(),
            name: read_text(&classifier.name).map(str::to_string),
            skip_reason: SkipReason::Classifier,
        })
        .collect()
}

/// What became of each modulator, by name
fn modulator_entries(genome: &GenomeV7, plan: &ModulatorPlan, built: &GenomeStorageLite<Fiq>) -> Vec<ModulatorEntry> {
    let raw = genome.modulators.as_ref().and_then(Lenient::get);
    let entry_of = |(name, planned): (&String, &PlannedModulator)| {
        let raw = raw.and_then(|modulators| modulators.get(name));
        let mut entry = ModulatorEntry {
            name: name.clone(),
            kind: raw.and_then(|raw| read_text(&raw.kind)).map(str::to_string),
            converted: false,
            skip_reason: None,
            new_id: None,
            driver: raw.and_then(|raw| read_text(&raw.driver_cortical_id)).map(str::to_string),
            is_own_driver: false,
            duration_bursts: None,
            pause_bursts: None,
            users: 0,
            notes: Vec::new(),
        };
        match planned {
            PlannedModulator::LeftOut { reason, .. } => entry.skip_reason = Some(*reason),
            PlannedModulator::Carried(carried) => {
                entry.converted = true;
                entry.new_id = Some(carried.id.to_string());
                entry.duration_bursts = Some(carried.settings.timing().duration_bursts);
                entry.pause_bursts = Some(carried.settings.timing().pause_bursts);
                entry.users = (users_of_modulators(built).filter(|(_, list)| list.contains(&carried.id)).count()) as u32;
                entry.notes = carried.notes.clone();
                if let PlannedDriver::Own(old_id) = &carried.driver {
                    entry.is_own_driver = true;
                    let destinations = genome.blueprint.get(old_id).and_then(|area| area.cortical_mapping_dst.as_ref());
                    if destinations.is_some_and(|destinations| destinations.values().any(|connections| !connections.is_empty())) {
                        entry.notes.push(NOTE_MODULATOR_DRIVER_IS_READ.to_string());
                    }
                }
            }
        }
        entry
    };
    plan.modulators.iter().map(entry_of).collect()
}

//endregion

#[cfg(test)]
mod tests;
