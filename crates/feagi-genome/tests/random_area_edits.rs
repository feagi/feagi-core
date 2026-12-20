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
                5 => (brain.create(&layout.region, [1, 1, 1], Some("MEMORY")), false, 0),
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
