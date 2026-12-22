#![cfg(feature = "std")]
//! A thousand edits of cortical areas in a row, through the genome manager, with the engine bursting at 1,000 Hz: creating, moving,
//! renaming, resizing and deleting, and about a fifth that are wrong on purpose. Nothing may panic or hang, every reply comes within 2
//! seconds, the wrong ones are refused and the others are not, and after every 50 edits the engine holds as many neurons and synapses as
//! the genome says, the regions and the places in the visualization agree, and the engine still bursts

mod common;

use common::real_brain::{genome, id, RealBrain};
use feagi_genome::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

const SEED: u64 = 20_261_220;
const EDITS: usize = 1_000;
const REPLY_LIMIT: Duration = Duration::from_secs(2);

struct Numbers(u64);

impl Numbers {
    /// 0 up to but not including `below`
    fn next(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % below as u64) as usize
    }
}

fn dimensions(numbers: &mut Numbers) -> [u32; 3] {
    [1 + numbers.next(4) as u32, 1 + numbers.next(4) as u32, 1 + numbers.next(3) as u32]
}

/// The IDs of the areas that can be edited, those made by the genome first, and those made by the edits after
fn editable(brain: &mut RealBrain) -> (Vec<String>, Vec<String>) {
    let geometry = brain.geometry();
    let mut genome_made = Vec::new();
    let mut edit_made = Vec::new();
    let mut ids: Vec<&String> = geometry.as_object().unwrap().keys().collect();
    ids.sort();
    for id in ids {
        match geometry[id]["cortical_name"].as_str().unwrap() {
            "Power" => {}
            name if name.starts_with("Area ") => genome_made.push(id.clone()),
            _ => edit_made.push(id.clone()),
        }
    }
    (genome_made, edit_made)
}

#[test]
fn a_thousand_edits_in_a_row_keep_the_genome_and_the_engine_the_same() {
    println!("seed {SEED}");
    let mut numbers = Numbers(SEED);
    let mut genome_numbers = Numbers(SEED ^ 0x5555);
    let (genome, layout) = genome(80, 200, |below| genome_numbers.next(below));
    let mut brain = RealBrain::start(genome);
    brain.check_counts();
    let unknown = common::real_brain::base_64(&id::<CSTProcessingInterconnect>(250, 0)).as_str().to_string();

    let (mut wrong, mut kinds) = (0usize, [0usize; 9]);
    let mut slowest = Duration::ZERO;
    for edit in 1..=EDITS {
        let (genome_made, edit_made) = editable(&mut brain);
        let all: Vec<&String> = genome_made.iter().chain(&edit_made).collect();
        let pick = |numbers: &mut Numbers| all[numbers.next(all.len())].clone();
        let is_wrong = numbers.next(5) == 0;
        let start = Instant::now();
        let (result, should_work, kind): (Result<Value, Value>, bool, usize) = if is_wrong {
            wrong += 1;
            match numbers.next(9) {
                0 => (brain.delete(&unknown), false, 0),
                1 => (brain.delete_many(&[]), false, 0),
                2 => (brain.edit(&pick(&mut numbers), json!({"cortical_dimensions": [0, 2, 2]})), false, 0),
                3 => (brain.edit(&pick(&mut numbers), json!({"cortical_dimensions": [u32::MAX, u32::MAX, u32::MAX]})), false, 0),
                4 => (brain.create(&layout.region, [0, 1, 1], None), false, 0),
                5 => (brain.create(&feagi_genome::basis::brain_region::BrainRegionID::new_from_unix_millis(1_700_000_000_000, &[9; 10]), [2, 1, 1], Some("MEMORY")), false, 0),
                6 => (brain.delete_many(&[&pick(&mut numbers), &unknown]), false, 0),
                7 => (brain.edit(&unknown, json!({"cortical_dimensions": [2, 2, 2]})), false, 0),
                _ => (brain.edit(&pick(&mut numbers), json!({"cortical_dimensions": [7, 7, 7], "neurons_per_voxel": 2})), false, 0),
            }
        } else {
            // Few areas left: make one
            let choice = if all.len() < 30 { 0 } else { numbers.next(100) };
            match choice {
                0..=24 => (brain.create(&layout.region, dimensions(&mut numbers), None), true, 1),
                25..=39 => {
                    let position = json!({"x": numbers.next(100) as i32 - 50, "y": numbers.next(100), "z": numbers.next(100)});
                    let changes = if numbers.next(2) == 0 { json!({"coordinates_3d": [1, 2, 3], "cortical_name": "Moved"}) } else { json!({ "coordinates_3d": position }) };
                    (brain.edit(&pick(&mut numbers), changes), true, 2)
                }
                40..=69 => (brain.edit(&pick(&mut numbers), json!({"cortical_dimensions": dimensions(&mut numbers)})), true, 3),
                70..=79 => {
                    let (first, second) = (pick(&mut numbers), pick(&mut numbers));
                    let body = json!({"cortical_id_list": [first, second], "cortical_dimensions": dimensions(&mut numbers), second.as_str(): {"cortical_dimensions": dimensions(&mut numbers)}});
                    (brain.edit_multi(body), true, 4)
                }
                80..=91 => {
                    // Those that edits made have no mappings, so most of what is deleted is those, and the mapped ones last
                    let from = if !edit_made.is_empty() && numbers.next(20) != 0 { &edit_made } else { &genome_made };
                    if from.is_empty() {
                        (brain.create(&layout.region, dimensions(&mut numbers), None), true, 1)
                    } else {
                        (brain.delete(&from[numbers.next(from.len())]), true, 5)
                    }
                }
                _ => {
                    if edit_made.len() < 3 {
                        (brain.create(&layout.region, dimensions(&mut numbers), None), true, 1)
                    } else {
                        let (first, second) = (edit_made[numbers.next(edit_made.len())].clone(), edit_made[numbers.next(edit_made.len())].clone());
                        (brain.delete_many(&[&first, &second]), true, 6)
                    }
                }
            }
        };
        let took = start.elapsed();
        slowest = slowest.max(took);
        assert!(took < REPLY_LIMIT, "edit {edit} took {took:?}");
        match (&result, should_work) {
            (Ok(_), true) | (Err(_), false) => {}
            _ => panic!("edit {edit} (kind {kind}, wrong: {is_wrong}) gave {result:?}"),
        }
        kinds[kind] += 1;

        if edit % 50 == 0 {
            brain.check_counts();
            let geometry = brain.geometry();
            let number_areas = geometry.as_object().unwrap().len();
            assert_eq!(brain.region_areas(&layout.region).len() + 1, number_areas, "areas in the inner region and Power");
            let (_, starts) = brain.visualization();
            assert_eq!(starts.len(), number_areas);
            let mut places: Vec<u64> = starts.values().copied().collect();
            places.sort();
            assert_eq!(places[0], 0);
            assert!(places.windows(2).all(|pair| pair[0] < pair[1]), "two areas start at the same place");
            assert!(!brain.is_paused());
            println!("edit {edit}: {number_areas} areas, {:?} neurons and synapses, slowest reply {slowest:?}", brain.engine_counts());
        }
    }
    println!("{EDITS} edits, {wrong} wrong on purpose, by kind (other, create, move, resize, resize several, delete, delete several): {kinds:?}");
    brain.stop();
}

fn all_to_all(multiplier: f32) -> Value {
    json!({"morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": multiplier, "plasticity_flag": false, "plasticity_constant": 1, "ltp_multiplier": 1,
           "ltd_multiplier": 1, "plasticity_window": 30, "synaptic_delay_bursts": 1})
}

/// Five hundred edits with mappings deleted among them: creating, resizing, deleting areas, deleting the mapping of a pair that has one,
/// and about a fifth that are wrong on purpose. After every 50 the engine holds as many neurons and synapses as the genome says, and
/// each deleted pair is gone from the list of mappings and the others are still there
#[test]
fn five_hundred_edits_with_mapping_deletes_mixed_in_keep_the_genome_and_the_engine_the_same() {
    const MAPPING_EDITS: usize = 500;
    println!("seed {SEED}");
    let mut numbers = Numbers(SEED ^ 0xAAAA);
    let mut genome_numbers = Numbers(SEED ^ 0x3333);
    let (genome, layout) = genome(40, 160, |below| genome_numbers.next(below));
    let mut brain = RealBrain::start(genome);
    brain.check_counts();
    let unknown = common::real_brain::base_64(&id::<CSTProcessingInterconnect>(250, 0)).as_str().to_string();
    let power = common::real_brain::base_64(&layout.power).as_str().to_string();

    let (mut wrong, mut kinds, mut mapping_deletes, mut replaces) = (0usize, [0usize; 7], 0usize, 0usize);
    let mut slowest = Duration::ZERO;
    for edit in 1..=MAPPING_EDITS {
        let (genome_made, edit_made) = editable(&mut brain);
        let all: Vec<&String> = genome_made.iter().chain(&edit_made).collect();
        let pairs = brain.mapping_pairs();
        let is_wrong = numbers.next(5) == 0;
        let start = Instant::now();
        let (result, should_work, kind): (Result<Value, Value>, bool, usize) = if is_wrong {
            wrong += 1;
            match numbers.next(7) {
                4 => (brain.edit_mapping_properties(&unknown, &all[numbers.next(all.len())].clone(), json!([all_to_all(1.0)])), false, 0),
                5 => (brain.edit_mapping_properties(&all[numbers.next(all.len())].clone(), &all[numbers.next(all.len())].clone(), json!([{"morphology_id": "no such rule", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 1.0, "plasticity_flag": false, "plasticity_constant": 0, "ltp_multiplier": 0, "ltd_multiplier": 0, "plasticity_window": 0}])), false, 0),
                6 => {
                    let mut rule = all_to_all(1.0);
                    rule["synaptic_delay_bursts"] = json!(256);
                    (brain.edit_mapping_properties(&all[numbers.next(all.len())].clone(), &all[numbers.next(all.len())].clone(), json!([rule])), false, 0)
                }
                0 => (brain.delete_mapping(&unknown, &all[numbers.next(all.len())].clone()), false, 0),
                1 => (brain.delete_mapping(&all[numbers.next(all.len())].clone(), &unknown), false, 0),
                2 => (brain.delete(&unknown), false, 0),
                _ => (brain.edit(&unknown, json!({"cortical_dimensions": [2, 2, 2]})), false, 0),
            }
        } else {
            let choice = if all.len() < 20 { 0 } else { numbers.next(100) };
            match choice {
                0..=19 => (brain.create(&layout.region, dimensions(&mut numbers), None), true, 1),
                20..=44 => (brain.edit(&all[numbers.next(all.len())].clone(), json!({"cortical_dimensions": dimensions(&mut numbers)})), true, 2),
                45..=54 => {
                    if edit_made.is_empty() {
                        (brain.create(&layout.region, dimensions(&mut numbers), None), true, 1)
                    } else {
                        (brain.delete(&edit_made[numbers.next(edit_made.len())]), true, 3)
                    }
                }
                80..=94 => {
                    // One to three rules, for a pair that has a mapping or has none, then the same rules read back
                    let (from, to) = (all[numbers.next(all.len())].clone(), all[numbers.next(all.len())].clone());
                    // Some of the rules learn, with numbers of their own
                    let sent: Vec<(f32, Option<[u64; 4]>)> = (0..1 + numbers.next(3))
                        .map(|_| {
                            let multiplier = numbers.next(7) as f32 - 3.0;
                            let learns = numbers.next(3) == 0;
                            (multiplier, learns.then(|| [1 + numbers.next(9) as u64, 1 + numbers.next(3) as u64, 1 + numbers.next(3) as u64, 1 + numbers.next(8) as u64]))
                        })
                        .collect();
                    let rules: Vec<Value> = sent
                        .iter()
                        .map(|(multiplier, learning)| {
                            let mut rule = all_to_all(*multiplier);
                            if let Some([constant, ltp, ltd, window]) = learning {
                                // As Brain Visualizer writes them: decimals
                                rule["plasticity_flag"] = json!(true);
                                rule["plasticity_constant"] = json!(*constant as f64);
                                rule["ltp_multiplier"] = json!(*ltp as f64);
                                rule["ltd_multiplier"] = json!(*ltd as f64);
                                rule["plasticity_window"] = json!(*window);
                            }
                            rule
                        })
                        .collect();
                    replaces += 1;
                    let result = brain.edit_mapping_properties(&from, &to, Value::Array(rules));
                    if let Ok(reply) = &result {
                        assert_eq!(reply["message"], format!("Cortical mapping properties updated successfully from {from} to {to}"));
                        let geometry = brain.geometry();
                        let size = |id: &str| -> u64 { geometry[id]["cortical_dimensions"].as_array().unwrap().iter().map(|side| side.as_u64().unwrap()).product() };
                        assert_eq!(reply["synapse_count"], sent.len() as u64 * size(&from) * size(&to));
                        assert!(reply["src_region"].is_null() && reply["dst_region"].is_null());
                        assert!(reply["apply_mode"] == "in_place" || reply["apply_mode"] == "rebuilt");
                        // A rule that doesn't learn reads back with whatever numbers an earlier rule left, so only its multiplier counts
                        let mut read: Vec<(f64, Option<[u64; 4]>)> = brain
                            .mapping_rules(&from, &to)
                            .iter()
                            .map(|rule| {
                                let learning = (rule["plasticity_flag"] == true).then(|| {
                                    ["plasticity_constant", "ltp_multiplier", "ltd_multiplier", "plasticity_window"].map(|key| rule[key].as_u64().unwrap())
                                });
                                (rule["postSynapticCurrent_multiplier"].as_f64().unwrap(), learning)
                            })
                            .collect();
                        let mut wanted: Vec<(f64, Option<[u64; 4]>)> = sent.iter().map(|(multiplier, learning)| (f64::from(*multiplier), *learning)).collect();
                        read.sort_by(|a, b| a.partial_cmp(b).unwrap());
                        wanted.sort_by(|a, b| a.partial_cmp(b).unwrap());
                        assert_eq!(read, wanted, "the rules read back are the rules sent");
                        assert!(brain.mapping_pairs().contains(&[from.clone(), to.clone()]));
                    }
                    (result, true, 6)
                }
                55..=79 if !pairs.is_empty() => {
                    // A pair that has a mapping, except those of Power, which the delete of a mapping handles as well
                    let [from, to] = pairs[numbers.next(pairs.len())].clone();
                    mapping_deletes += 1;
                    let result = brain.delete_mapping(&from, &to);
                    if let Ok(reply) = &result {
                        assert_eq!(reply["message"], format!("Cortical mapping deleted from {from} to {to}"));
                        assert_eq!(reply["src_cortical_area"], from);
                        assert_eq!(reply["dst_cortical_area"], to);
                        assert_eq!(reply["synapse_count"], 0);
                        assert!(!brain.mapping_pairs().contains(&[from.clone(), to.clone()]), "the pair is still listed");
                        assert_eq!(brain.mapping_pairs().len() + 1, pairs.len(), "only that pair went");
                    }
                    (result, true, 4)
                }
                // A pair that has no mapping, and Power as a destination: answered as the old core does
                _ => {
                    let (from, to) = (all[numbers.next(all.len())].clone(), if numbers.next(4) == 0 { power.clone() } else { all[numbers.next(all.len())].clone() });
                    let has = pairs.contains(&[from.clone(), to.clone()]);
                    let result = brain.delete_mapping(&from, &to);
                    if has {
                        mapping_deletes += 1;
                    } else {
                        assert_eq!(brain.mapping_pairs().len(), pairs.len(), "a pair without a mapping changed the list");
                    }
                    (result, true, 5)
                }
            }
        };
        let took = start.elapsed();
        slowest = slowest.max(took);
        assert!(took < REPLY_LIMIT, "edit {edit} took {took:?}");
        match (&result, should_work) {
            (Ok(_), true) | (Err(_), false) => {}
            _ => panic!("edit {edit} (kind {kind}, wrong: {is_wrong}) gave {result:?}"),
        }
        kinds[kind] += 1;

        if edit % 50 == 0 {
            brain.check_counts();
            let number_areas = brain.geometry().as_object().unwrap().len();
            assert_eq!(brain.region_areas(&layout.region).len() + 1, number_areas, "areas in the inner region and Power");
            assert!(!brain.is_paused());
            println!("edit {edit}: {number_areas} areas, {:?} neurons and synapses, {} mappings, slowest reply {slowest:?}", brain.engine_counts(), brain.mapping_pairs().len());
        }
    }
    println!("{MAPPING_EDITS} edits, {wrong} wrong on purpose, {mapping_deletes} mapping deletes, {replaces} replaces, by kind (other, create, resize, delete, delete mapping, delete any pair, replace): {kinds:?}");
    assert!(mapping_deletes > 60 && replaces > 40, "so few mappings were deleted that the test shows little: {mapping_deletes}");
    brain.stop();
}
