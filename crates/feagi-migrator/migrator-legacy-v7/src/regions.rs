//! Brain regions: the new region tree, and the region each area goes into.
//!
//! The new genome has one root. Its name and description are the genome's title and description.
//! Core, sensor and motor areas that the old file put in the root region, or in no region, go
//! into the root. Other areas of the root or of no region go into one added region.

use crate::areas::{AreaKind, classify, pair_or_zero, triple_or_zero};
use crate::constants::*;
use crate::ids::{added_region_id, region_id, root_region_id};
use crate::input::{GenomeV7, OriginalHeader};
use crate::report::RegionEntry;
use feagi_basis::collections::spatial::integer_signed::SignedIntegerSpatial;
use feagi_genome::basis::brain_region::BrainRegionID;
use feagi_genome::data::containers::{GenomeObjectMetadata, GenomeObjectPositioning};
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// A region under the root, or under another region
pub struct InnerRegion {
    pub id: BrainRegionID,
    pub parent: BrainRegionID,
    pub metadata: GenomeObjectMetadata,
    pub positioning: GenomeObjectPositioning,
}

/// Where an area goes
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// The old root region or no region
    RootOrNone,
    Inner(BrainRegionID),
}

pub struct RegionsPlan {
    pub root_id: BrainRegionID,
    pub root_metadata: GenomeObjectMetadata,
    /// The new id of every old region, by its old id
    pub ids: BTreeMap<String, BrainRegionID>,
    /// Parents before their children
    pub inner: Vec<InnerRegion>,
    /// The region for the areas of the root or of no region that may not sit in the root, made
    /// only if one needs it
    pub added: InnerRegion,
    pub place_of_area: BTreeMap<String, Place>,
    pub area_notes: BTreeMap<String, Vec<String>>,
    pub entries: Vec<RegionEntry>,
    pub notes: Vec<String>,
}

pub fn plan_regions(genome: &GenomeV7, header: &OriginalHeader) -> RegionsPlan {
    let regions = &genome.brain_regions;
    let mut notes = Vec::new();

    // Ids for every old region, in the order of the old ids
    let mut taken: HashSet<BrainRegionID> = HashSet::new();
    let mut ids: BTreeMap<&str, (BrainRegionID, bool)> = BTreeMap::new();
    for key in regions.keys() {
        ids.insert(key.as_str(), region_id(key, &mut taken));
    }

    let root_key = genome.brain_regions_root.as_deref().filter(|key| regions.contains_key(*key)).or_else(|| {
        regions
            .iter()
            .find(|(_, region)| region.properties.parent_region_id.as_deref().is_none_or(str::is_empty))
            .map(|(key, _)| key.as_str())
    });

    let genome_id = genome.genome_id.as_deref().unwrap_or_default();
    let root_id = match root_key {
        Some(key) => ids[key].0,
        None => {
            notes.push(NOTE_ROOT_MADE_UP.to_string());
            root_region_id(genome_id, &mut taken)
        }
    };
    let added_id = added_region_id(&root_id, &mut taken);

    // The parent of every region but the root, as a key. A region without a usable parent goes under the root
    let mut entry_notes: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut parent_of: BTreeMap<&str, Option<&str>> = BTreeMap::new();
    for (key, region) in regions {
        if Some(key.as_str()) == root_key {
            continue;
        }
        let wanted = region.properties.parent_region_id.as_deref().filter(|parent| !parent.is_empty());
        let usable = wanted.filter(|parent| regions.contains_key(*parent) && *parent != key.as_str());
        match (wanted, usable) {
            (None, _) => entry_notes.entry(key).or_default().push(NOTE_SEVERAL_ROOTS.to_string()),
            (Some(_), None) => entry_notes.entry(key).or_default().push(NOTE_REGION_NO_PARENT.to_string()),
            _ => {}
        }
        parent_of.insert(key, usable);
    }

    // Parents before children. A region that cannot be reached from the root (a loop) goes under it
    let mut children: BTreeMap<Option<&str>, Vec<&str>> = BTreeMap::new();
    for (key, parent) in &parent_of {
        children.entry(*parent).or_default().push(key);
    }
    let mut order: Vec<&str> = Vec::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut parent_resolved: BTreeMap<&str, Option<&str>> = BTreeMap::new();
    let mut queue: Vec<(&str, Option<&str>)> = Vec::new();
    // Those under the root first (no parent means the root, and so does the root key itself)
    for child in children.get(&None).into_iter().flatten() {
        queue.push((child, None));
    }
    if let Some(root) = root_key {
        for child in children.get(&Some(root)).into_iter().flatten() {
            queue.push((child, None));
        }
    }
    let mut cursor = 0;
    loop {
        while cursor < queue.len() {
            let (key, parent) = queue[cursor];
            cursor += 1;
            if !seen.insert(key) {
                continue;
            }
            order.push(key);
            parent_resolved.insert(key, parent);
            for child in children.get(&Some(key)).into_iter().flatten() {
                queue.push((child, Some(key)));
            }
        }
        // What is left only has parents that are not reachable
        match parent_of.keys().find(|key| !seen.contains(*key)) {
            Some(left) => {
                entry_notes.entry(left).or_default().push(NOTE_REGION_NO_PARENT.to_string());
                queue.push((left, None));
            }
            None => break,
        }
    }

    let positioning = |region: &crate::input::RegionV7| GenomeObjectPositioning {
        position_2d: SignedIntegerSpatial::new_from_array_const(pair_or_zero(region.properties.coordinate_2d.as_deref())),
        position_3d: SignedIntegerSpatial::new_from_array_const(triple_or_zero(region.properties.coordinate_3d.as_deref())),
    };
    let mut inner = Vec::new();
    let mut entries = Vec::new();
    for key in order {
        let region = &regions[key];
        let (id, derived) = ids[key];
        let parent = match parent_resolved.get(key).copied().flatten() {
            Some(parent) => ids[parent].0,
            None => root_id,
        };
        let name = region.name.clone().unwrap_or_else(|| key.to_string());
        let mut region_notes = entry_notes.remove(key).unwrap_or_default();
        if derived {
            region_notes.push(NOTE_REGION_ID_DERIVED.to_string());
        }
        entries.push(RegionEntry {
            old_id: key.to_string(),
            name: name.clone(),
            new_id: id.to_uuid_string(),
            role: ROLE_INNER.to_string(),
            notes: region_notes,
        });
        inner.push(InnerRegion {
            id,
            parent,
            metadata: GenomeObjectMetadata::new(
                name,
                region.properties.description.clone().unwrap_or_else(|| EMPTY_DESCRIPTION.to_string()),
            ),
            positioning: positioning(region),
        });
    }
    let root_name = genome.genome_title.clone().unwrap_or_else(|| DEFAULT_ROOT_NAME.to_string());
    entries.push(RegionEntry {
        old_id: root_key.unwrap_or_default().to_string(),
        name: root_name.clone(),
        new_id: root_id.to_uuid_string(),
        role: ROLE_ROOT.to_string(),
        notes: root_key.map(|key| entry_notes.remove(key).unwrap_or_default()).unwrap_or_default(),
    });
    entries.sort_by(|a, b| (a.role.as_str(), a.old_id.as_str()).cmp(&(b.role.as_str(), b.old_id.as_str())));

    // The place of every area, by the first region (by id) that lists it
    let mut place_of_area: BTreeMap<String, Place> = BTreeMap::new();
    let mut area_notes: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (key, region) in regions {
        for area in &region.cortical_areas {
            if !genome.blueprint.contains_key(area) {
                continue;
            }
            if place_of_area.contains_key(area) {
                area_notes.entry(area.clone()).or_default().push(NOTE_AREA_SEVERAL_REGIONS.to_string());
                continue;
            }
            let place = if Some(key.as_str()) == root_key {
                Place::RootOrNone
            } else {
                Place::Inner(ids[key.as_str()].0)
            };
            place_of_area.insert(area.clone(), place);
        }
    }
    for (old_id, raw) in &genome.blueprint {
        place_of_area.entry(old_id.clone()).or_insert_with(|| {
            // The old core leaves such an area in no region, which the new core does not have
            if matches!(classify(old_id, raw), AreaKind::Sensor | AreaKind::Motor) {
                area_notes.entry(old_id.clone()).or_default().push(NOTE_IO_IN_NO_REGION.to_string());
            }
            Place::RootOrNone
        });
    }

    RegionsPlan {
        root_id,
        ids: ids.iter().map(|(key, (id, _))| (key.to_string(), *id)).collect(),
        root_metadata: GenomeObjectMetadata::new(
            root_name,
            header.genome_description.clone().unwrap_or_else(|| EMPTY_DESCRIPTION.to_string()),
        ),
        inner,
        added: InnerRegion {
            id: added_id,
            parent: root_id,
            metadata: GenomeObjectMetadata::new(ADDED_REGION_NAME.to_string(), ADDED_REGION_DESCRIPTION.to_string()),
            positioning: GenomeObjectPositioning::default(),
        },
        place_of_area,
        area_notes,
        entries,
        notes,
    }
}
