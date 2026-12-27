//! The ports of the regions: the areas the old genome marks as inputs and outputs, and their signal types

use crate::migrator_legacy_v7::areas::old_id_bytes;
use crate::migrator_legacy_v7::constants::*;
use crate::migrator_legacy_v7::error::MigrateError;
use crate::migrator_legacy_v7::input::{GenomeV7, Lenient, OriginalHeader, OriginalPorts, OriginalRegion, PortEncodingV7, PortSourceV7};
use crate::migrator_legacy_v7::report::DroppedPort;
use crate::feagi_genome::basis::brain_region::BrainRegionID;
use crate::feagi_genome::basis::brain_region_ports::{PortSignal, PortSignalSource, RegionPorts};
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::data::genomes::genome_builder::GenomeBuilder;
use std::collections::{BTreeMap, HashMap};

/// A region whose ports were set, with the old id of every area in them
struct SetRegion<'a> {
    old_id: &'a str,
    id: BrainRegionID,
    ports: RegionPorts,
    old_areas: HashMap<CorticalIdentifier, String>,
}

/// Puts the ports of the old regions on the new ones, once every area and mapping is in the genome, and derives what the old file
/// does not state. Returns every entry that did not make it
pub(in crate::migrator_legacy_v7) fn convert_ports(
    builder: &mut GenomeBuilder<Fiq>,
    genome: &GenomeV7,
    header: &OriginalHeader,
    region_ids: &BTreeMap<String, BrainRegionID>,
    area_ids: &BTreeMap<&str, CorticalIdentifier>,
) -> Result<Vec<DroppedPort>, MigrateError> {
    let mut dropped = Vec::new();
    let mut set = Vec::new();
    for (key, region) in &genome.brain_regions {
        let Some(id) = region_ids.get(key).copied() else {
            return Err(MigrateError::NewCore(format!("no id for region {key}")));
        };
        let properties = &region.properties;
        let inputs = properties.designated_inputs.as_ref().or(region.designated_inputs.as_ref());
        let outputs = properties.designated_outputs.as_ref().or(region.designated_outputs.as_ref());
        let encoding: Option<&BTreeMap<String, PortEncodingV7>> = properties.port_encoding.as_ref().or(region.port_encoding.as_ref());

        let mut old_areas = HashMap::new();
        let mut converted = |list: &str, old: &'_ String| match area_ids.get(old.as_str()) {
            Some(new) => Some((*new, old.clone())),
            None => {
                dropped.push(dropped_port(key, list, old, DROP_PORT_NOT_CONVERTED));
                None
            }
        };
        let mut side = |list: &str, areas: Option<&Vec<String>>| {
            let mut ids = Vec::new();
            for old in areas.into_iter().flatten() {
                if let Some((new, old)) = converted(list, old) {
                    ids.push(new);
                    old_areas.insert(new, old);
                }
            }
            ids
        };
        let inputs = side(KEY_DESIGNATED_INPUTS, inputs);
        let outputs = side(KEY_DESIGNATED_OUTPUTS, outputs);
        let mut signals = Vec::new();
        for (old, entry) in encoding.into_iter().flatten() {
            if old_id_bytes(old).is_none() {
                return Err(MigrateError::PortEncodingKey {
                    region: key.clone(),
                    key: old.clone(),
                });
            }
            if let Some((new, old)) = converted(KEY_PORT_ENCODING, old) {
                signals.push((new, signal_of(entry)));
                old_areas.insert(new, old);
            }
        }
        let original = header
            .brain_regions
            .as_ref()
            .and_then(Lenient::get)
            .and_then(|regions| regions.get(key))
            .and_then(Lenient::get);
        if let Some(original) = original {
            let (stated_inputs, stated_outputs, stated_encoding) = original_entries(original);
            for (list, stated, kept) in [
                (
                    KEY_DESIGNATED_INPUTS,
                    stated_inputs,
                    properties.designated_inputs.as_ref().or(region.designated_inputs.as_ref()),
                ),
                (
                    KEY_DESIGNATED_OUTPUTS,
                    stated_outputs,
                    properties.designated_outputs.as_ref().or(region.designated_outputs.as_ref()),
                ),
            ] {
                for old in stated.into_iter().filter(|old| !kept.is_some_and(|kept| kept.contains(old))) {
                    dropped.push(dropped_port(key, list, old, DROP_PORT_REMOVED_BY_CHAIN));
                }
            }
            // Checked here as well, as the chain takes out a key that names no area, whatever it looks like
            if let Some(old) = stated_encoding.iter().find(|old| old_id_bytes(old).is_none()) {
                return Err(MigrateError::PortEncodingKey {
                    region: key.clone(),
                    key: (*old).clone(),
                });
            }
            for old in stated_encoding
                .into_iter()
                .filter(|old| !encoding.is_some_and(|kept| kept.contains_key(*old)))
            {
                dropped.push(dropped_port(key, KEY_PORT_ENCODING, old, DROP_PORT_REMOVED_BY_CHAIN));
            }
        }
        let ports = RegionPorts::new(inputs, outputs, signals);
        builder.set_region_ports(id, ports.clone()).map_err(|source| MigrateError::Builder {
            what: "the ports of a region",
            source,
        })?;
        set.push(SetRegion {
            old_id: key,
            id,
            ports,
            old_areas,
        });
    }

    builder.refresh_ports();

    for region in set {
        let Some(after) = builder.get_region_ports(&region.id) else {
            return Err(MigrateError::NewCore(format!("region {} is gone", region.old_id)));
        };
        let old = |area: &CorticalIdentifier| region.old_areas.get(area).cloned().unwrap_or_default();
        for (list, before, after) in [
            (KEY_DESIGNATED_INPUTS, region.ports.inputs(), after.inputs()),
            (KEY_DESIGNATED_OUTPUTS, region.ports.outputs(), after.outputs()),
        ] {
            for area in before.iter().filter(|area| !after.contains(area)) {
                dropped.push(dropped_port(region.old_id, list, &old(area), DROP_PORT_NOT_A_PORT));
            }
        }
        for (area, _) in region.ports.signals() {
            if after.signal(area).is_none() {
                let listed = after.inputs().contains(area) || after.outputs().contains(area);
                let reason = if listed { DROP_PORT_EXPORTED } else { DROP_PORT_NOT_A_PORT };
                dropped.push(dropped_port(region.old_id, KEY_PORT_ENCODING, &old(area), reason));
            }
        }
    }
    Ok(dropped)
}

/// The port inputs, outputs and encoded areas of the original document, those under `properties` first
fn original_entries(region: &OriginalRegion) -> (Vec<&String>, Vec<&String>, Vec<&String>) {
    let properties = region.properties.as_ref().and_then(Lenient::get);
    let list = |pick: fn(&OriginalPorts) -> &Option<Lenient<Vec<String>>>| {
        let found = properties.and_then(|ports| pick(ports).as_ref()).or(pick(&region.ports).as_ref());
        found.and_then(Lenient::get).into_iter().flatten().collect()
    };
    let encoding = properties
        .and_then(|ports| ports.port_encoding.as_ref())
        .or(region.ports.port_encoding.as_ref());
    (
        list(|ports| &ports.designated_inputs),
        list(|ports| &ports.designated_outputs),
        encoding.and_then(Lenient::get).into_iter().flat_map(|entries| entries.keys()).collect(),
    )
}

fn dropped_port(region: &str, list: &str, area: &str, reason: &str) -> DroppedPort {
    DroppedPort {
        region: region.to_string(),
        list: list.to_string(),
        area: area.to_string(),
        reason: reason.to_string(),
    }
}

fn signal_of(entry: &PortEncodingV7) -> PortSignal {
    PortSignal {
        kind: entry.kind,
        signed: entry.signed,
        frame: entry.frame,
        positioning: entry.positioning,
        source: match entry.source {
            PortSourceV7::Wiring => PortSignalSource::Wiring,
            PortSourceV7::Author => PortSignalSource::Author,
        },
    }
}
