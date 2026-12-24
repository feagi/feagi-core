//! Old ids to new ids. Every new id is a hash of a label and the old value, cut to the length
//! the new type needs: no clock and no random numbers, so the same file always gives the same ids.

use crate::constants::{ID_LABEL_ADDED, ID_LABEL_REGION, ID_LABEL_ROOT, ID_LABEL_SEED, MADE_UP_REGION_UNIX_MILLIS, OLD_MAX_SEED};
use feagi_genome::basis::brain_region::BrainRegionID;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// The bytes that follow the label: the old value and a counter that only grows on a collision
fn hash_bytes<const N: usize>(label: &str, parts: &[&[u8]], counter: u32) -> [u8; N] {
    let mut hasher = Sha256::new();
    hasher.update(label.as_bytes());
    for part in parts {
        // The length first, so that ("ab", "c") and ("a", "bc") differ
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    if counter > 0 {
        hasher.update(counter.to_le_bytes());
    }
    let digest = hasher.finalize();
    let mut out = [0u8; N];
    out.copy_from_slice(&digest[..N]);
    out
}

/// An id of `N` bytes that is not in `taken`, which then holds it
pub fn unique_id<const N: usize>(label: &str, parts: &[&[u8]], taken: &mut BTreeSet<[u8; N]>) -> [u8; N] {
    unique_id_with(taken, |counter| hash_bytes::<N>(label, parts, counter))
}

/// The same with the hash given, so that tests can force collisions
pub fn unique_id_with<const N: usize>(taken: &mut BTreeSet<[u8; N]>, hash: impl Fn(u32) -> [u8; N]) -> [u8; N] {
    let mut counter = 0u32;
    loop {
        let candidate = hash(counter);
        if taken.insert(candidate) {
            return candidate;
        }
        counter += 1;
    }
}

/// New area ids for every old area id, collisions settled over all of them in the order of the old
/// ids, so that adding a conversion later cannot move an id already given. `reserved` ids are never given
pub fn assign_area_ids(old_ids: &[&str], label: &str, reserved: &[[u8; 6]]) -> BTreeMap<String, [u8; 6]> {
    assign_area_ids_with(old_ids, reserved, |old, counter| hash_bytes::<6>(label, &[old.as_bytes()], counter))
}

/// The same with the hash given
pub fn assign_area_ids_with(old_ids: &[&str], reserved: &[[u8; 6]], hash: impl Fn(&str, u32) -> [u8; 6]) -> BTreeMap<String, [u8; 6]> {
    let mut sorted: Vec<&str> = old_ids.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut taken: BTreeSet<[u8; 6]> = reserved.iter().copied().collect();
    let mut out = BTreeMap::new();
    for old in sorted {
        let id = unique_id_with(&mut taken, |counter| hash(old, counter));
        out.insert(old.to_string(), id);
    }
    out
}

/// The old id the converter gives a replay twin it makes, which the old core would give by a hash
/// (`build_memory_twin_id`, XXH64, not available here). It is only a name for `assign_area_ids`, the
/// report and the dump: no genome holds an area under the old core's id, so nothing refers to it
pub fn made_twin_old_id(memory: &str, source: &str) -> String {
    format!("{memory}/{source}/{}", crate::constants::TWIN_OLD_ID_SUFFIX)
}

/// A seed for a randomizer connection that has none, from the areas at its ends and its position between
/// them. Within the range the old core makes
pub fn made_up_seed(source: &str, destination: &str, position: usize) -> u64 {
    let bytes = hash_bytes::<8>(
        ID_LABEL_SEED,
        &[source.as_bytes(), destination.as_bytes(), &(position as u64).to_le_bytes()],
        0,
    );
    u64::from_le_bytes(bytes) & OLD_MAX_SEED
}

/// A region id from the old one: the same if it is a version 7 UUID, else made from its text.
/// The second value says it was made
pub fn region_id(old: &str, taken: &mut HashSet<BrainRegionID>) -> (BrainRegionID, bool) {
    if let Ok(id) = BrainRegionID::try_from_uuid_str(old)
        && taken.insert(id)
    {
        return (id, false);
    }
    (made_up_region_id(ID_LABEL_REGION, old.as_bytes(), taken), true)
}

/// The root region of a genome that has none, from the id of the genome
pub fn root_region_id(genome_id: &str, taken: &mut HashSet<BrainRegionID>) -> BrainRegionID {
    made_up_region_id(ID_LABEL_ROOT, genome_id.as_bytes(), taken)
}

/// The region that holds the areas of the root and of no region, from the id of the root
pub fn added_region_id(root: &BrainRegionID, taken: &mut HashSet<BrainRegionID>) -> BrainRegionID {
    made_up_region_id(ID_LABEL_ADDED, &root.to_uuid_string().into_bytes(), taken)
}

fn made_up_region_id(label: &str, old: &[u8], taken: &mut HashSet<BrainRegionID>) -> BrainRegionID {
    let mut counter = 0u32;
    loop {
        let bytes = hash_bytes::<10>(label, &[old], counter);
        let id = BrainRegionID::new_from_unix_millis(MADE_UP_REGION_UNIX_MILLIS, &bytes);
        if taken.insert(id) {
            return id;
        }
        counter += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colliding_area_ids_are_settled_in_the_order_of_the_old_ids() {
        // Every hash gives the same bytes first, then moves on with the counter
        let hash = |_old: &str, counter: u32| [counter as u8, 0, 0, 0, 0, 0];
        let ids = assign_area_ids_with(&["c", "a", "b"], &[], hash);
        // "a" comes first and gets the first id, then "b", then "c"
        assert_eq!(ids["a"], [0, 0, 0, 0, 0, 0]);
        assert_eq!(ids["b"], [1, 0, 0, 0, 0, 0]);
        assert_eq!(ids["c"], [2, 0, 0, 0, 0, 0]);
        // The same set in another order gives the same ids
        assert_eq!(ids, assign_area_ids_with(&["b", "c", "a"], &[], hash));
    }

    #[test]
    fn a_reserved_id_is_never_given() {
        let hash = |_old: &str, counter: u32| [counter as u8, 0, 0, 0, 0, 0];
        let ids = assign_area_ids_with(&["a"], &[[0, 0, 0, 0, 0, 0]], hash);
        assert_eq!(ids["a"], [1, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn real_hashes_do_not_collide_and_do_not_depend_on_the_other_areas() {
        let some = assign_area_ids(&["x", "y"], "area", &[]);
        let more = assign_area_ids(&["w", "x", "y", "z"], "area", &[]);
        assert_eq!(some["x"], more["x"]);
        assert_eq!(some["y"], more["y"]);
        assert_ne!(more["x"], more["y"]);
    }
}
