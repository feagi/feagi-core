//! The 7 to 8 step of the genome migrator: the genome of the old FEAGI at schema 7 becomes a
//! genome of the new core, built with `GenomeBuilder`, with a report of what converted and what
//! was skipped and why.
//!
//! Only what the new core supports today converts. A skipped part never stops the conversion;
//! the original file stays untouched and is converted again as the core grows. Adding a feature
//! later means one new arm in `areas.rs` or `rules.rs`, and one skip reason removed.
//!
//! Everything here needs the feature `legacy-genomes`, which brings in the old crates.

#![cfg(feature = "legacy-genomes")]

pub mod areas;
pub mod built;
pub mod chain;
pub mod constants;
mod digest;
pub mod dump;
pub mod error;
pub mod ids;
pub mod input;
mod keys;
pub mod regions;
pub mod report;
pub mod rules;

use crate::areas::{AreaKind, AreaSettings, BuiltArea, build_area, classify};
use crate::constants::*;
use crate::digest::ResultDigest;
use crate::input::{AreaV7, ConnectionV7, GenomeV7, OriginalHeader};
use crate::keys::KeyLedger;
use crate::regions::{InnerRegion, Place, RegionsPlan, plan_regions};
use crate::report::{AreaEntry, ChainSummary, ConnectionEntry, Counts, IdList, MigrationReport};
use crate::built::built_connections;
use crate::rules::{Ends, Form, RuleBook, RuleRequest, check_connection, spawn_mapper, spec_of, synaptogenesis_of, translate, visit_pairs};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_genome::basis::brain_region::BrainRegionID;
use feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use feagi_genome::basis::cortical_area::foundation::power::CSTFoundationPower;
use feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use feagi_genome::basis::cortical_mapping::voxel_to_voxel::MappingEntryID;
use feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};
use feagi_genome::data::genomes::storage::{GenomeStorageLite, GenomeStorageLiteOrFull};
use std::collections::{BTreeMap, BTreeSet};

pub use crate::error::MigrateError;

/// The result of a migration
pub struct Migrated {
    pub genome: GenomeStorageLiteOrFull<Fiq>,
    pub report: MigrationReport,
    /// Every converted area, by old id, for comparing with the old core
    pub areas: Vec<ConvertedArea>,
    /// Every converted connection, for comparing with the old core
    pub connections: Vec<ConvertedConnection>,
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
    pub position: usize,
    pub morphology_id: String,
    pub rule: String,
    pub entry_id: String,
}

/// One old area on its way to the new genome
struct AreaRow<'a> {
    old_id: &'a str,
    raw: &'a AreaV7,
    kind: AreaKind,
    built: Result<BuiltArea, &'static str>,
    new_id: Option<CorticalIdentifier>,
}

/// The 7 to 8 step. `chain` is what the old chain did before (it goes into the report)
pub fn migrate_to_feagi_v8_lite_or_full(genome: &GenomeV7, header: &OriginalHeader, chain: ChainSummary) -> Result<Migrated, MigrateError> {
    let mut ledger = KeyLedger::default();
    note_unread_keys(genome, header, &mut ledger);
    let mut notes = vec![NOTE_POSITIONS.to_string()];

    let plan = plan_regions(genome, header);
    notes.extend(plan.notes.iter().cloned());

    // Rows for every old area, in the order of the old ids
    let old_ids: Vec<&str> = genome.blueprint.keys().map(String::as_str).collect();
    let new_bytes = ids::assign_area_ids(&old_ids, ID_LABEL_AREA, &[NEW_POWER_ID_BYTES]);
    let mut rows: Vec<AreaRow<'_>> = Vec::new();
    for (old_id, raw) in &genome.blueprint {
        let kind = classify(old_id);
        let built = build_area(old_id, raw, kind);
        let new_id = match (&built, new_bytes.get(old_id.as_str())) {
            (Ok(area), Some(_)) if area.is_power => Some(CorticalIdentifier::try_new_id_from_bytes::<CSTFoundationPower>(NEW_POWER_ID_BYTES)?),
            (Ok(_), Some(bytes)) => Some(CorticalIdentifier::try_new_id_from_bytes::<CSTProcessingInterconnect>(*bytes)?),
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
        .any(|row| row.built.as_ref().is_ok_and(|area| !area.is_power) && plan.place_of_area.get(row.old_id) == Some(&Place::RootOrNone));
    if needs_added_region {
        add_region(&mut builder, &plan.added)?;
    }

    // The areas
    let mut converted_areas = Vec::new();
    let mut area_entries = Vec::new();
    let mut skipped_by_reason: BTreeMap<String, usize> = BTreeMap::new();
    for row in &rows {
        let place = plan.place_of_area.get(row.old_id).copied().unwrap_or(Place::RootOrNone);
        let mut entry_notes = plan.area_notes.get(row.old_id).cloned().unwrap_or_default();
        let name = row.raw.cortical_name.clone().unwrap_or_else(|| row.old_id.to_string());
        match &row.built {
            Ok(area) => {
                let parent = parent_region(&plan, area.is_power, place);
                if area.is_power && place != Place::RootOrNone {
                    entry_notes.push(NOTE_POWER_MOVED.to_string());
                }
                if !area.is_power && place == Place::RootOrNone {
                    entry_notes.push(NOTE_AREA_IN_ROOT.to_string());
                }
                entry_notes.extend(area.notes.iter().cloned());
                let Some(cortical_id) = row.new_id else {
                    return Err(MigrateError::NewCore(format!("no id for area {}", row.old_id)));
                };
                builder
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
                    })?;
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
                *skipped_by_reason.entry((*reason).to_string()).or_insert(0) += 1;
                area_entries.push(AreaEntry {
                    old_id: row.old_id.to_string(),
                    name,
                    kind: row.kind.label().to_string(),
                    converted: false,
                    skip_reason: Some((*reason).to_string()),
                    new_id: None,
                    notes: entry_notes,
                });
            }
        }
    }

    // The connections
    let mut rule_book = RuleBook::new();
    let mut entry_ids: BTreeSet<[u8; 8]> = BTreeSet::new();
    let mut converted_connections = Vec::new();
    let mut connection_entries = Vec::new();
    let mut counts = Counts::default();
    let by_old_id: BTreeMap<&str, &AreaRow<'_>> = rows.iter().map(|row| (row.old_id, row)).collect();
    for source in &rows {
        let Some(destinations) = &source.raw.cortical_mapping_dst else {
            continue;
        };
        for (destination_old, connections) in destinations {
            for (position, connection) in connections.iter().enumerate() {
                counts.connections_total += 1;
                let mut entry = ConnectionEntry {
                    source: source.old_id.to_string(),
                    destination: destination_old.clone(),
                    position,
                    morphology_id: None,
                    converted: false,
                    skip_reason: None,
                    rule: None,
                    entry_id: None,
                    pairs: None,
                    notes: Vec::new(),
                };
                let attempt = convert_connection(
                    genome,
                    &mut builder,
                    &mut rule_book,
                    &mut entry_ids,
                    &mut ledger,
                    &by_old_id,
                    source,
                    destination_old,
                    position,
                    connection,
                    &mut entry,
                )?;
                match attempt {
                    Attempt::Converted(converted) => {
                        counts.connections_converted += 1;
                        counts.pairs_total += entry.pairs.unwrap_or(0);
                        if entry.notes.iter().any(|note| note == NOTE_PLASTIC) {
                            counts.plastic_connections += 1;
                        }
                        converted_connections.push(*converted);
                    }
                    Attempt::Skipped(reason) => {
                        *skipped_by_reason.entry(reason.to_string()).or_insert(0) += 1;
                        entry.skip_reason = Some(reason.to_string());
                    }
                }
                connection_entries.push(entry);
            }
        }
    }

    counts.areas_total = rows.len();
    counts.areas_converted = converted_areas.len();
    counts.regions_total = genome.brain_regions.len();
    counts.regions_converted = plan.entries.iter().filter(|entry| !entry.old_id.is_empty()).count();
    counts.rules_made = rule_book_len(&rule_book);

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
    };

    let built_genome = builder.export_as_storage_genome_lite();
    let digest = digest_of(&converted_areas, &converted_connections, &built_genome, &plan, needs_added_region);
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
        regions: region_entries,
        rules,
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
    })
}

//region Parts

/// What happened to one old connection
enum Attempt {
    Converted(Box<ConvertedConnection>),
    Skipped(&'static str),
}

#[allow(clippy::too_many_arguments)]
fn convert_connection(
    genome: &GenomeV7,
    builder: &mut GenomeBuilder<Fiq>,
    rule_book: &mut RuleBook,
    entry_ids: &mut BTreeSet<[u8; 8]>,
    ledger: &mut KeyLedger,
    by_old_id: &BTreeMap<&str, &AreaRow<'_>>,
    source: &AreaRow<'_>,
    destination_old: &str,
    position: usize,
    connection: &ConnectionV7,
    entry: &mut ConnectionEntry,
) -> Result<Attempt, MigrateError> {
    if let ConnectionV7::Rule(rule) = connection {
        ledger.note_all(SCOPE_CONNECTION, &rule.other);
        entry.morphology_id = rule.morphology_id.clone();
    }
    let (Ok(source_area), Some(source_id)) = (&source.built, source.new_id) else {
        return Ok(Attempt::Skipped(SKIP_CONNECTION_SOURCE));
    };
    let destination = by_old_id.get(destination_old);
    let (Some(Ok(destination_area)), Some(destination_id)) = (
        destination.map(|row| &row.built).map(|built| built.as_ref()),
        destination.and_then(|row| row.new_id),
    ) else {
        return Ok(Attempt::Skipped(SKIP_CONNECTION_DESTINATION));
    };
    if destination_area.neurons_per_voxel > 1 {
        return Ok(Attempt::Skipped(SKIP_CONNECTION_DENSITY));
    }
    let ConnectionV7::Rule(rule) = connection else {
        return Ok(Attempt::Skipped(SKIP_CONNECTION_LEGACY_FORM));
    };
    let Some(morphology_id) = rule.morphology_id.as_deref() else {
        return Ok(Attempt::Skipped(SKIP_CONNECTION_NO_MORPHOLOGY));
    };
    let Some(morphology) = genome.neuron_morphologies.get(morphology_id) else {
        return Ok(Attempt::Skipped(SKIP_CONNECTION_UNKNOWN_MORPHOLOGY));
    };
    let settings = match check_connection(rule) {
        Ok(settings) => settings,
        Err(reason) => return Ok(Attempt::Skipped(reason)),
    };
    let ends = Ends {
        source_layout: &source_area.layout,
        source_dimensions: source_area.dimensions,
        source_neurons_per_voxel: source_area.neurons_per_voxel,
        destination_layout: &destination_area.layout,
        destination_dimensions: destination_area.dimensions,
    };
    let translation = match translate(morphology_id, morphology, &ends) {
        Ok(translation) => translation,
        Err(reason) => return Ok(Attempt::Skipped(reason)),
    };
    let spec = spec_of(&translation.form);
    let mapper = match spawn_mapper(&spec, &source_area.layout, &destination_area.layout) {
        Ok(mapper) => mapper,
        Err(reason) => return Ok(Attempt::Skipped(reason)),
    };

    let sizes = format!(
        "{}{SIZES_JOINER}{}",
        size_text(source_area.dimensions, source_area.neurons_per_voxel),
        size_text(destination_area.dimensions, destination_area.neurons_per_voxel)
    );
    let (key, name_base) = match &translation.form {
        Form::KnownList(_) => (
            format!("{}|{morphology_id}|{sizes}", translation.form.label()),
            format!("{morphology_id} ({sizes})"),
        ),
        Form::ZeroVector => (format!("{}|{OLD_PROJECTOR}|", translation.form.label()), NAME_ZERO_VECTOR.to_string()),
        form => (format!("{}|{morphology_id}|", form.label()), morphology_id.to_string()),
    };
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
            synaptogenesis_of(mapper.clone(), settings.multiplier),
            Some(entry_id),
        )
        .map_err(|error| MigrateError::Builder {
            what: "a mapping entry",
            source: error,
        })?;

    entry.converted = true;
    entry.rule = Some(rule_name.clone());
    entry.entry_id = Some(entry_id.to_string());
    entry.pairs = Some(pair_count as u64);
    entry.notes = translation.notes.clone();
    if settings.is_plastic {
        entry.notes.push(NOTE_PLASTIC.to_string());
    }
    Ok(Attempt::Converted(Box::new(ConvertedConnection {
        source: source.old_id.to_string(),
        destination: destination_old.to_string(),
        position,
        morphology_id: morphology_id.to_string(),
        rule: rule_name,
        entry_id: entry_id.to_string(),
    })))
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

/// Power sits in the root region, every other area in an inner one
fn parent_region(plan: &RegionsPlan, is_power: bool, place: Place) -> BrainRegionID {
    match (is_power, place) {
        (true, _) => plan.root_id,
        (false, Place::Inner(id)) => id,
        (false, Place::RootOrNone) => plan.added.id,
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
    for area in genome.blueprint.values() {
        ledger.note_all(SCOPE_AREA, &area.other);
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

fn size_text([x, y, z]: [u32; 3], density: u32) -> String {
    format!("{x}x{y}x{z}x{density}")
}

fn bytes_text(bytes: &[u8; 6]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn rule_book_len(book: &RuleBook) -> usize {
    book.len()
}

/// SHA-256 of ids, settings and connected pairs, in the order of the old ids. The connections are
/// read from the built genome, not from the migrator's own notes
fn digest_of(
    areas: &[ConvertedArea],
    connections: &[ConvertedConnection],
    genome: &GenomeStorageLite<Fiq>,
    plan: &RegionsPlan,
    added_region: bool,
) -> String {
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
    }
    let built = built_connections(genome);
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
        visit_pairs(entry.mapper, |from, to| {
            digest.number(from as u64);
            digest.number(to as u64);
        });
    }
    digest.finish()
}

//endregion
