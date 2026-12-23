#![cfg(feature = "std")]
//! Memory areas through the genome manager, with a real burst engine behind it: creating them, and reading and changing their settings, with
//! the JSON the Brain Visualizer sends. A refused call changes nothing and leaves the engine bursting

mod common;

use common::real_brain::{base_64, builder_with_learning, genome, id, unit_message, RealBrain};
use common::FIQ;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::quant_standard_32_bit::NMMemoryFireHashingQuantStandard32Bit;
use feagi_genome::basis::brain_region_ports::RegionPorts;
use feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use feagi_genome::basis::cortical_area::processing::memory::CSTProcessingMemory;
use feagi_genome::basis::cortical_area::CorticalSubType;
use feagi_genome::data::containers::GenomeObjectMetadata;
use feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// The same numbers every run
fn numbers(mut state: u64) -> impl FnMut(usize) -> usize {
    move |below| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    }
}

/// What the window for a new memory area sends once the area is there, with its first settings
fn settings_of_the_create_window() -> Value {
    json!({
        "neuron_init_lifespan": 9,
        "neuron_lifespan_growth_rate": 1,
        "neuron_longterm_mem_threshold": 100,
        "temporal_depth": 1,
        "memory_neuron_cap": 0,
        "ltm_eviction": "lru",
        "mp_learning_enabled": false,
        "mp_change_mode": "none",
    })
}

fn assert_has(properties: &Value, wanted: &Value) {
    for (key, value) in wanted.as_object().unwrap() {
        let now = &properties[key];
        let is_same = now == value || (now.is_number() && now.as_f64() == value.as_f64());
        assert!(is_same, "{key} is {now}, not {value}");
    }
}

#[test]
fn a_memory_area_is_created_while_the_brain_runs_and_gets_the_settings_of_the_window() {
    let (genome, layout) = genome(4, 3, numbers(7));
    let mut brain = RealBrain::start(genome);
    let counts = brain.engine_counts();
    let created = brain.create(&layout.region, [1, 1, 1], Some("MEMORY")).unwrap();
    let id = created["cortical_id"].as_str().unwrap().to_string();
    // It is drawn as one voxel, and has room for this many memories
    assert_eq!(brain.engine_counts(), (counts.0 + 50_000, counts.1));
    let info = brain.area_properties(&id);
    assert_eq!(info["cortical_type"], "memory");
    assert_eq!(info["cortical_dimensions"], json!([1, 1, 1]));
    assert_has(&info, &settings_of_the_create_window());

    // The window sends every setting, also those that ask for nothing
    brain.edit(&id, settings_of_the_create_window()).unwrap();
    assert_eq!(brain.area_properties(&id), info);

    // Every setting there is. The area holds no memories yet, so also the temporal depth
    let changes = json!({
        "neuron_init_lifespan": 20,
        "neuron_lifespan_growth_rate": 3,
        "neuron_longterm_mem_threshold": 70,
        "temporal_depth": 4,
        "memory_neuron_cap": 500,
        "ltm_eviction": "none",
        "neuron_fire_threshold": 2.5,
        "neuron_firing_threshold_limit": 8.0,
        "neuron_refractory_period": 3,
        "neuron_consecutive_fire_count": 4,
        "neuron_snooze_period": 5,
        "neuron_post_synaptic_potential": 6.5,
        "neuron_psp_uniform_distribution": true,
        "neuron_mp_driven_psp": true,
    });
    brain.edit(&id, changes.clone()).unwrap();
    let edited = brain.area_properties(&id);
    assert_has(&edited, &changes);
    // The form of each number too, which `assert_has` does not look at
    for (key, written) in [
        ("neuron_init_lifespan", "20"),
        ("neuron_lifespan_growth_rate", "3.0"),
        ("neuron_longterm_mem_threshold", "70"),
        ("neuron_refractory_period", "3"),
        ("neuron_consecutive_fire_count", "4"),
        ("neuron_snooze_period", "5"),
    ] {
        assert_eq!(edited[key].to_string(), written, "{key}");
    }

    // What was read can be sent back, and one setting leaves the others alone
    let mut all = edited.clone();
    for key in ["coordinates_3d", "coordinates_2d"] {
        all.as_object_mut().unwrap().remove(key);
    }
    brain.edit(&id, all).unwrap();
    assert_eq!(brain.area_properties(&id), edited);
    brain.edit(&id, json!({"memory_neuron_cap": 0.0})).unwrap();
    assert_eq!(brain.area_properties(&id)["memory_neuron_cap"], 0);
    assert_eq!(brain.area_properties(&id)["neuron_init_lifespan"], 20);
    assert!(brain.is_bursting() && !brain.is_paused());

    // It goes like any other area
    brain.delete(&id).unwrap();
    assert_eq!(brain.engine_counts(), counts);
    brain.stop();
}

#[test]
fn a_refused_setting_changes_nothing_and_is_named() {
    let (genome, layout) = genome(4, 3, numbers(7));
    let mut brain = RealBrain::start(genome);
    let id = brain.create(&layout.region, [1, 1, 1], Some("MEMORY")).unwrap()["cortical_id"]
        .as_str()
        .unwrap()
        .to_string();
    let ordinary = base_64(&layout.areas[0].0).as_str().to_string();
    let before = (brain.area_properties(&id), brain.area_properties(&ordinary));
    let not_supported = |names: &str| json!({"FieldsNotSupported": names});
    for (area, changes, wanted) in [
        (
            &id,
            json!({"mp_learning_enabled": true, "neuron_init_lifespan": 20}),
            not_supported("mp_learning_enabled"),
        ),
        (
            &id,
            json!({"mp_change_mode": "ratio", "mp_ratio_quantization": 0.1}),
            not_supported("mp_change_mode, mp_ratio_quantization"),
        ),
        (
            &id,
            json!({"neuron_leak_coefficient": 0.5, "neuron_fire_threshold": 3.0}),
            not_supported("neuron_leak_coefficient"),
        ),
        (&id, json!({"neuron_init_lifespan": 0}), json!("InvalidInput")),
        (&id, json!({"neuron_longterm_mem_threshold": 0}), json!("InvalidInput")),
        (
            &id,
            json!({"neuron_init_lifespan": 16_777_217}),
            json!({"OutOfRange": "neuron_init_lifespan"}),
        ),
        (
            &id,
            json!({"neuron_lifespan_growth_rate": u32::MAX}),
            json!({"OutOfRange": "neuron_lifespan_growth_rate"}),
        ),
        (
            &id,
            json!({"neuron_longterm_mem_threshold": 33_554_432}),
            json!({"OutOfRange": "neuron_longterm_mem_threshold"}),
        ),
        (&id, json!({"temporal_depth": 0}), json!("InvalidInput")),
        (&id, json!({"temporal_depth": 65536}), json!("InvalidInput")),
        (&id, json!({"neuron_refractory_period": 65536}), json!("InvalidInput")),
        (&id, json!({"neuron_fire_threshold": 1.0e300}), json!("InvalidInput")),
        (&id, json!({"memory_neuron_cap": 50_001}), json!({"NoRoomForMemoryCap": {"most": 50_000}})),
        (
            &ordinary,
            json!({"neuron_init_lifespan": 20, "ltm_eviction": "lru"}),
            not_supported("ltm_eviction, neuron_init_lifespan"),
        ),
    ] {
        assert_eq!(brain.edit(area, changes.clone()).unwrap_err(), wanted, "{changes}");
        assert_eq!(
            (brain.area_properties(&id), brain.area_properties(&ordinary)),
            before,
            "{changes} changed something"
        );
        assert!(brain.is_bursting() && !brain.is_paused(), "{changes} stopped the brain");
    }
    brain.stop();
}

/// The rule the Brain Visualizer sends for a connection to a memory area
fn memory_rule() -> Value {
    json!({
        "morphology_id": "episodic_memory",
        "morphology_scalar": [1, 1, 1],
        "postSynapticCurrent_multiplier": 1.0,
        "plasticity_flag": false,
        "synaptic_delay_bursts": 1,
    })
}

#[test]
fn a_memory_input_is_added_and_removed_with_its_twin_while_the_brain_runs() {
    let (genome, layout) = genome(4, 3, numbers(7));
    let mut brain = RealBrain::start(genome);
    let memory = brain.create(&layout.region, [1, 1, 1], Some("MEMORY")).unwrap()["cortical_id"]
        .as_str()
        .unwrap()
        .to_string();
    // Power feeds it, so it fires
    let source = base_64(&layout.areas[0].0).as_str().to_string();
    let (counts, pairs, areas) = (brain.engine_counts(), brain.mapping_pairs(), brain.region_areas(&layout.region));

    let reply = brain.edit_mapping_properties(&source, &memory, json!([memory_rule()])).unwrap();
    assert_eq!(reply["synapse_count"], 0);
    let twin = brain
        .region_areas(&layout.region)
        .into_iter()
        .find(|id| !areas.contains(id))
        .expect("the source has no twin");
    let source_info = brain.area_properties(&source);
    let twin_info = brain.area_properties(&twin);
    assert_eq!(
        twin_info["cortical_name"],
        format!("{}_twin", source_info["cortical_name"].as_str().unwrap().replace(' ', "_"))
    );
    assert_eq!(twin_info["cortical_dimensions"], source_info["cortical_dimensions"]);
    let voxels = layout.areas[0].1.iter().product::<usize>();
    assert_eq!(brain.engine_counts(), (counts.0 + voxels, counts.1));

    // Programs see it as a mapping with that rule, and so the playback
    for (from, to) in [(&source, &memory), (&memory, &twin)] {
        assert!(brain.mapping_pairs().contains(&[from.clone(), to.clone()]));
        let rules = brain.mapping_rules(from, to);
        assert_eq!(rules.len(), 1);
        assert_has(&rules[0], &memory_rule());
    }
    // What was read can be sent back, and makes no second twin
    let read = json!(brain.mapping_rules(&source, &memory));
    brain.edit_mapping_properties(&source, &memory, read).unwrap();
    assert_eq!(brain.region_areas(&layout.region).len(), areas.len() + 1);

    // The area holds memories soon. From then on another temporal depth needs a go, as they would no longer mean anything
    let end = Instant::now() + Duration::from_secs(20);
    let mut depths = [3, 1].into_iter().cycle();
    // A memory may be made after either edit, so either can be the one that is refused
    let refused = loop {
        if let Err(error) = brain.edit(&memory, json!({"temporal_depth": depths.next()})) {
            break error;
        }
        assert!(Instant::now() < end, "no memory was made");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(refused["TemporalDepthForgetsMemories"]["memory_areas"][0]["cortical_id"], memory);
    let before = brain.area_properties(&memory);
    brain.edit(&memory, json!({"temporal_depth": 7, "neuron_init_lifespan": 33})).unwrap_err();
    assert_eq!(brain.area_properties(&memory), before);
    brain.edit(&memory, json!({"neuron_init_lifespan": 33})).unwrap();

    // The twin can't go on its own, and the playback neither
    assert!(brain.delete(&twin).is_err());
    assert_eq!(brain.delete_mapping(&memory, &twin).unwrap_err(), "MappingConflict");

    // An empty list of rules takes the input away, and the twin with it
    brain.edit_mapping_properties(&source, &memory, json!([])).unwrap();
    assert_eq!(brain.region_areas(&layout.region), areas);
    assert_eq!((brain.engine_counts(), brain.mapping_pairs()), (counts, pairs));
    brain.edit_mapping_properties(&source, &memory, json!([memory_rule()])).unwrap();
    brain.delete_mapping(&source, &memory).unwrap();
    assert_eq!(brain.region_areas(&layout.region), areas);
    assert!(brain.is_bursting() && !brain.is_paused());
    brain.stop();
}

#[test]
fn a_memory_input_that_asks_for_more_is_refused_and_changes_nothing() {
    let (genome, layout) = genome(4, 3, numbers(7));
    let mut brain = RealBrain::start(genome);
    let memory = brain.create(&layout.region, [1, 1, 1], Some("MEMORY")).unwrap()["cortical_id"]
        .as_str()
        .unwrap()
        .to_string();
    let id = |number: usize| base_64(&layout.areas[number].0).as_str().to_string();
    let changed = |changes: Value| {
        let mut rule = memory_rule();
        rule.as_object_mut().unwrap().extend(changes.as_object().unwrap().clone());
        json!([rule])
    };
    let before = (brain.region_areas(&layout.region), brain.engine_counts(), brain.mapping_pairs());
    for (to, rules, wanted) in [
        (
            memory.clone(),
            changed(json!({"postSynapticCurrent_multiplier": 2.0})),
            "MemoryInputTakesNoSettings",
        ),
        (memory.clone(), changed(json!({"synaptic_delay_bursts": 2})), "MemoryInputTakesNoSettings"),
        (memory.clone(), changed(json!({"plasticity_flag": true})), "MemoryInputTakesNoSettings"),
        (memory.clone(), json!([memory_rule(), memory_rule()]), "MemoryInputTakesNoSettings"),
        (memory.clone(), changed(json!({"morphology_id": "All to All"})), "InvalidMapping"),
        (id(3), json!([memory_rule()]), "InvalidMapping"),
    ] {
        let error = brain.edit_mapping_properties(&id(0), &to, rules.clone()).unwrap_err();
        assert_eq!(error, wanted, "{rules}");
        assert_eq!(
            (brain.region_areas(&layout.region), brain.engine_counts(), brain.mapping_pairs()),
            before,
            "{rules} changed something"
        );
        assert!(brain.is_bursting() && !brain.is_paused(), "{rules} stopped the brain");
    }
    brain.stop();
}

/// Waits until the memory area holds a memory, and gives how many it holds
fn wait_for_memories(brain: &mut RealBrain, memory: &str) -> u64 {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let held = brain.memory_detail(memory, None, None).unwrap()["total_memory_neuron_ids"]
            .as_u64()
            .unwrap();
        if held > 0 {
            return held;
        }
        assert!(Instant::now() < end, "no memory was made");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The counts of a brain with one memory area that watches a source of `voxels` voxels, and has a twin of it. The memory area is drawn as one
/// voxel, but has room for 50,000 memories, and the connections to it and from it to the twin have no synapses
fn check_counts_with_memory(brain: &mut RealBrain, voxels: usize) {
    let (neurons, synapses) = brain.genome_counts();
    assert_eq!(brain.engine_counts(), (neurons - 1 + 50_000, synapses - 2 * voxels));
}

#[test]
fn a_source_is_only_resized_once_the_caller_lets_the_memories_go() {
    let (genome, layout) = genome(4, 3, numbers(7));
    let mut brain = RealBrain::start(genome);
    let memory = brain.create(&layout.region, [1, 1, 1], Some("MEMORY")).unwrap()["cortical_id"]
        .as_str()
        .unwrap()
        .to_string();
    // Power feeds it, so it fires
    let source = base_64(&layout.areas[0].0).as_str().to_string();
    let other = base_64(&layout.areas[1].0).as_str().to_string();
    let areas = brain.region_areas(&layout.region);
    brain.edit_mapping_properties(&source, &memory, json!([memory_rule()])).unwrap();
    let twin = brain
        .region_areas(&layout.region)
        .into_iter()
        .find(|id| !areas.contains(id))
        .expect("the source has no twin");
    // No new ones, so that the counts below are known
    let held = freeze_holding_memories(&mut brain, &memory);

    let everything = |brain: &mut RealBrain| {
        let held = brain.memory_detail(&memory, None, None).unwrap()["total_memory_neuron_ids"].clone();
        let areas = [&source, &twin, &memory].map(|id| brain.area_properties(id));
        (held, areas, brain.engine_counts(), brain.visualization())
    };
    let before = everything(&mut brain);
    let asked = json!({"ResizeForgetsMemories": {"memory_areas": [{"cortical_id": memory, "memories": held, "twin": twin, "learned_directly": true}], "not_listed": 0}});
    for (id, changes, wanted) in [
        // A program that doesn't know the field, or says no. The other change goes with the size, or not at all
        (&source, json!({"cortical_dimensions": [5, 2, 1]}), asked.clone()),
        (&source, json!({"cortical_dimensions": [5, 2, 1], "forget_memories": null}), asked.clone()),
        (
            &source,
            json!({"cortical_dimensions": [5, 2, 1], "forget_memories": false, "neuron_fire_threshold": 0.5}),
            asked,
        ),
        // What can't be done with a go either says so at once
        (&source, json!({"cortical_dimensions": [0, 2, 1]}), json!("InvalidInput")),
        (
            &source,
            json!({"cortical_dimensions": [5, 2, 1], "neurons_per_voxel": 2}),
            json!("DensityNotSupported"),
        ),
        (
            &twin,
            json!({"cortical_dimensions": [5, 2, 1], "forget_memories": true}),
            json!("ResizeAreaFeedsMemory"),
        ),
        (
            &memory,
            json!({"cortical_dimensions": [5, 2, 1], "forget_memories": true}),
            json!("ResizeAreaFeedsMemory"),
        ),
    ] {
        assert_eq!(brain.edit(id, changes.clone()).unwrap_err(), wanted, "{changes}");
        assert_eq!(everything(&mut brain), before, "{changes}");
    }
    // Only the connectome knows that this is too large, and it changes nothing either: not the size, the threshold or the memories
    let too_large = json!({"cortical_dimensions": [2000, 1000, 1000], "forget_memories": true, "neuron_fire_threshold": 0.5});
    brain.edit(&source, too_large).unwrap_err();
    assert_eq!(everything(&mut brain), before);
    // The size it has asks for nothing, with or without a go
    let same = json!({"cortical_dimensions": before.1[0]["cortical_dimensions"], "forget_memories": true});
    let reply = brain.edit(&source, same).unwrap();
    assert!(
        reply.get("forgotten_memories").is_none() && reply.get("resized_twins").is_none(),
        "{reply}"
    );
    assert_eq!(everything(&mut brain), before);

    // With the go, the size and the threshold go in one step
    brain.steps_sent();
    let changes = json!({"cortical_dimensions": [5, 2, 1], "forget_memories": true, "neuron_fire_threshold": 0.5});
    let reply = brain.edit(&source, changes).unwrap();
    assert_eq!(brain.steps_sent(), 1);
    assert_eq!(reply["forgotten_memories"], json!([{"cortical_id": memory, "memories": held}]));
    assert_eq!(reply["resized_twins"], json!([twin]));
    assert_eq!(brain.area_properties(&source)["neuron_fire_threshold"].as_f64(), Some(0.5));
    assert_eq!(
        brain.area_properties(&twin)["neuron_fire_threshold"],
        before.1[1]["neuron_fire_threshold"]
    );
    for id in [&source, &twin] {
        assert_eq!(brain.area_properties(id)["cortical_dimensions"], json!([5, 2, 1]));
    }
    assert_eq!(brain.memory_detail(&memory, None, None).unwrap()["total_memory_neuron_ids"], 0);
    check_counts_with_memory(&mut brain, 10);

    // It learns again. In an edit of several areas the answer names what was forgotten as well, and an area without memories needs no go
    brain.freeze_area(&memory, false).unwrap();
    freeze_holding_memories(&mut brain, &memory);
    let both = json!({"cortical_id_list": [source, other], "cortical_dimensions": [2, 2, 2]});
    let error = brain.edit_multi(both.clone()).unwrap_err();
    assert_eq!(error["ResizeForgetsMemories"]["memory_areas"][0]["cortical_id"], memory);
    let mut with_go = both;
    with_go["forget_memories"] = json!(true);
    let reply = brain.edit_multi(with_go).unwrap();
    assert_eq!(reply["forgotten_memories"][0]["cortical_id"], memory);
    assert!(reply["forgotten_memories"][0]["memories"].as_u64().unwrap() > 0);
    assert_eq!(reply["resized_twins"], json!([twin]));
    for id in [&source, &twin, &other] {
        assert_eq!(brain.area_properties(id)["cortical_dimensions"], json!([2, 2, 2]));
    }
    let reply = brain.edit(&other, json!({"cortical_dimensions": [1, 2, 2]})).unwrap();
    assert!(reply.get("forgotten_memories").is_none(), "{reply}");
    brain.freeze_area(&memory, false).unwrap();
    wait_for_memories(&mut brain, &memory);
    check_counts_with_memory(&mut brain, 8);
    assert!(brain.is_bursting() && !brain.is_paused());

    // One that watches the memory area forgets too, and is marked as one that never learned from the area itself
    let behind = brain.create(&layout.region, [1, 1, 1], Some("MEMORY")).unwrap()["cortical_id"]
        .as_str()
        .unwrap()
        .to_string();
    brain.edit_mapping_properties(&memory, &behind, json!([memory_rule()])).unwrap();
    let refused = brain.edit(&source, json!({"cortical_dimensions": [3, 2, 1]})).unwrap_err();
    let named: Vec<(&Value, &Value)> = refused["ResizeForgetsMemories"]["memory_areas"]
        .as_array()
        .unwrap()
        .iter()
        .map(|area| (&area["cortical_id"], &area["learned_directly"]))
        .collect();
    assert_eq!(named, [(&json!(memory), &json!(true)), (&json!(behind), &json!(false))]);
    let reply = brain
        .edit(&source, json!({"cortical_dimensions": [3, 2, 1], "forget_memories": true}))
        .unwrap();
    assert_eq!(reply["forgotten_memories"].as_array().unwrap().len(), 2);
    brain.stop();
}

fn memories_held(brain: &mut RealBrain, memory: &str) -> u64 {
    brain.memory_detail(memory, None, None).unwrap()["total_memory_neuron_ids"]
        .as_u64()
        .unwrap()
}

/// Freezes the memory area while it holds memories, and gives how many. A memory that is not seen again ages away within bursts, and a
/// frozen area neither ages nor learns, so the count is read after the freeze: if it is none, the area learns again and the freeze is retried
fn freeze_holding_memories(brain: &mut RealBrain, memory: &str) -> u64 {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        wait_for_memories(brain, memory);
        brain.freeze_area(memory, true).unwrap();
        let held = memories_held(brain, memory);
        if held > 0 {
            return held;
        }
        brain.freeze_area(memory, false).unwrap();
        assert!(Instant::now() < end, "the memories never held long enough to be frozen");
    }
}

#[test]
fn another_temporal_depth_is_only_set_once_the_caller_lets_the_memories_go() {
    let (genome, layout) = genome(4, 3, numbers(7));
    let mut brain = RealBrain::start(genome);
    let create = |brain: &mut RealBrain| {
        brain.create(&layout.region, [1, 1, 1], Some("MEMORY")).unwrap()["cortical_id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let [memory, behind, further, apart] = [(); 4].map(|_| create(&mut brain));
    // Power feeds it, so it fires
    let source = base_64(&layout.areas[0].0).as_str().to_string();
    for (from, to) in [(&source, &memory), (&memory, &behind), (&behind, &further), (&source, &apart)] {
        brain.edit_mapping_properties(from, to, json!([memory_rule()])).unwrap();
    }
    let all = [&memory, &behind, &further, &apart];
    // No new ones, so that the counts below are known
    for id in all {
        freeze_holding_memories(&mut brain, id);
    }
    let everything = |brain: &mut RealBrain| {
        let areas = all.map(|id| (memories_held(brain, id), brain.area_properties(id)));
        (areas, brain.engine_counts())
    };
    let before = everything(&mut brain);
    let held = [0, 1, 2].map(|area| before.0[area].0);
    let named = |area: usize, learned_directly: bool| json!({"cortical_id": all[area], "memories": held[area], "twin": null, "learned_directly": learned_directly});
    let asked = json!({"TemporalDepthForgetsMemories": {"memory_areas": [named(0, true), named(1, true), named(2, false)], "not_listed": 0}});
    for (changes, wanted) in [
        // A program that doesn't know the field, or says no. The other changes go with the depth, or not at all
        (json!({"temporal_depth": 5}), asked.clone()),
        (
            json!({"temporal_depth": 5, "forget_memories": null, "cortical_name": "Other"}),
            asked.clone(),
        ),
        (
            json!({"temporal_depth": 5, "forget_memories": false, "neuron_init_lifespan": 33}),
            asked.clone(),
        ),
        // With a go, but something else can't be done
        (
            json!({"temporal_depth": 5, "forget_memories": true, "cortical_dimensions": [2, 1, 1]}),
            json!("ResizeAreaFeedsMemory"),
        ),
        (
            json!({"temporal_depth": 5, "forget_memories": true, "neurons_per_voxel": 2}),
            json!("DensityNotSupported"),
        ),
    ] {
        assert_eq!(brain.edit(&memory, changes.clone()).unwrap_err(), wanted, "{changes}");
        assert_eq!(everything(&mut brain), before, "{changes}");
    }
    brain.edit(&memory, json!({"temporal_depth": 0, "forget_memories": true})).unwrap_err();
    // One of several that lacks a go refuses them all
    let both =
        json!({"cortical_id_list": [source, memory], "temporal_depth": null, "neuron_fire_threshold": 0.5, memory.as_str(): {"temporal_depth": 5}});
    assert_eq!(brain.edit_multi(both).unwrap_err(), asked);
    assert_eq!(everything(&mut brain), before);
    // The depth it has asks for nothing, with or without a go
    for go in [true, false] {
        let reply = brain
            .edit(&memory, json!({"temporal_depth": before.0[0].1["temporal_depth"], "forget_memories": go}))
            .unwrap();
        assert!(reply.get("forgotten_memories").is_none(), "{reply}");
        assert_eq!(everything(&mut brain), before);
    }

    // With the go everything goes in one step
    brain.steps_sent();
    let reply = brain
        .edit(
            &memory,
            json!({"temporal_depth": 5, "forget_memories": true, "neuron_init_lifespan": 33, "cortical_name": "Other"}),
        )
        .unwrap();
    assert_eq!(brain.steps_sent(), 1);
    let mut forgotten = reply["forgotten_memories"].as_array().unwrap().clone();
    forgotten.sort_by_key(|area| all.iter().position(|id| area["cortical_id"] == **id));
    assert_eq!(forgotten, [0, 1, 2].map(|area| json!({"cortical_id": all[area], "memories": held[area]})));
    assert_has(
        &brain.area_properties(&memory),
        &json!({"temporal_depth": 5, "neuron_init_lifespan": 33, "cortical_name": "Other"}),
    );
    assert_eq!([&memory, &behind, &further].map(|id| memories_held(&mut brain, id)), [0, 0, 0]);
    // What learned from the same source, but not from the area, keeps its own
    let (areas, _) = everything(&mut brain);
    assert_eq!(areas[3], before.0[3]);

    // While it holds none, no go is needed
    let reply = brain.edit(&memory, json!({"temporal_depth": 2})).unwrap();
    assert!(reply.get("forgotten_memories").is_none(), "{reply}");
    assert_eq!(brain.area_properties(&memory)["temporal_depth"], 2);

    // They learn again, and an edit of several areas names what was forgotten too
    for id in all {
        brain.freeze_area(id, false).unwrap();
    }
    for id in all {
        freeze_holding_memories(&mut brain, id);
    }
    let reply = brain
        .edit_multi(json!({"cortical_id_list": [memory, apart], "temporal_depth": 3, "forget_memories": true}))
        .unwrap();
    let mut forgot: Vec<_> = reply["forgotten_memories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|area| area["cortical_id"].as_str().unwrap())
        .collect();
    let mut wanted = all.map(|id| id.as_str());
    forgot.sort_unstable();
    wanted.sort_unstable();
    assert_eq!(forgot, wanted);
    for id in all {
        brain.freeze_area(id, false).unwrap();
    }
    for id in all {
        wait_for_memories(&mut brain, id);
    }
    assert!(brain.is_bursting() && !brain.is_paused());
    brain.stop();
}

#[test]
fn a_refusal_of_a_temporal_depth_counts_the_memory_areas_it_has_no_room_for() {
    let (genome, layout) = genome(4, 3, numbers(7));
    let mut brain = RealBrain::start(genome);
    let create = |brain: &mut RealBrain| {
        brain.create(&layout.region, [1, 1, 1], Some("MEMORY")).unwrap()["cortical_id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let source = base_64(&layout.areas[0].0).as_str().to_string();
    let memory = create(&mut brain);
    brain.edit_mapping_properties(&source, &memory, json!([memory_rule()])).unwrap();
    let watch = |brain: &mut RealBrain, count: usize| {
        for _ in 0..count {
            let behind = create(brain);
            brain.edit_mapping_properties(&memory, &behind, json!([memory_rule()])).unwrap();
        }
    };
    watch(&mut brain, 17);
    // So that its memories don't age away between the calls: an area that holds none forgets nothing
    freeze_holding_memories(&mut brain, &memory);
    let refused = brain.edit(&memory, json!({"temporal_depth": 3})).unwrap_err();
    assert_eq!(refused["TemporalDepthForgetsMemories"]["memory_areas"].as_array().unwrap().len(), 16);
    assert_eq!(refused["TemporalDepthForgetsMemories"]["not_listed"], 2);
    let reply = brain.edit(&memory, json!({"temporal_depth": 3, "forget_memories": true})).unwrap();
    assert_eq!(reply["forgotten_memories"].as_array().unwrap().len(), 18);

    // With 32 behind it there are 33 that would forget, one more than a step takes
    brain.freeze_area(&memory, false).unwrap();
    watch(&mut brain, 15);
    freeze_holding_memories(&mut brain, &memory);
    let refused = brain.edit(&memory, json!({"temporal_depth": 1, "forget_memories": true})).unwrap_err();
    assert_eq!(refused, json!({"ResizeTooManyAreas": {"most": 32}}));
    assert_eq!(brain.area_properties(&memory)["temporal_depth"], 3);
    assert!(brain.is_bursting() && !brain.is_paused());
    brain.stop();
}

#[test]
fn a_refusal_lists_as_many_memory_areas_as_it_has_room_for_and_counts_the_others() {
    let (genome, layout) = genome(4, 3, numbers(7));
    let mut brain = RealBrain::start(genome);
    let source = base_64(&layout.areas[0].0).as_str().to_string();
    let mut made = 0;
    let mut watch = |brain: &mut RealBrain, count: usize| {
        for _ in 0..count {
            let memory = brain.create(&layout.region, [1, 1, 1], Some("MEMORY")).unwrap()["cortical_id"]
                .as_str()
                .unwrap()
                .to_string();
            brain.edit_mapping_properties(&source, &memory, json!([memory_rule()])).unwrap();
            made += 1;
        }
    };
    watch(&mut brain, 18);
    let refused = brain.edit(&source, json!({"cortical_dimensions": [1, 1, 1]})).unwrap_err();
    assert_eq!(refused["ResizeForgetsMemories"]["memory_areas"].as_array().unwrap().len(), 16);
    assert_eq!(refused["ResizeForgetsMemories"]["not_listed"], 2);
    let reply = brain
        .edit(&source, json!({"cortical_dimensions": [1, 1, 1], "forget_memories": true}))
        .unwrap();
    assert_eq!(reply["forgotten_memories"].as_array().unwrap().len(), 18);
    assert_eq!(reply["resized_twins"].as_array().unwrap().len(), 18);

    // With 32 twins there are 33 areas to resize, one more than a step takes
    watch(&mut brain, 14);
    let refused = brain
        .edit(&source, json!({"cortical_dimensions": [2, 1, 1], "forget_memories": true}))
        .unwrap_err();
    assert_eq!(refused, json!({"ResizeTooManyAreas": {"most": 32}}));
    assert!(brain.is_bursting() && !brain.is_paused());
    brain.stop();
}

#[test]
fn a_unit_is_only_resized_by_creating_it_again_once_the_caller_lets_the_memories_go() {
    // Two memory areas of the file, as they are fed by motor areas of the root region, so have to be input ports of theirs
    let (mut builder, layout) = builder_with_learning(4, 3, numbers(7), None);
    let in_file: Vec<CorticalIdentifier> = (1..=2)
        .map(|number| {
            builder
                .add_cortical_area_with_neurogenesis_and_specific_id(
                    GenomeObjectMetadata::new(format!("Memory {number}"), String::new()),
                    Default::default(),
                    layout.region,
                    id::<CSTProcessingMemory>(number, 1),
                    CSTProcessingMemory::new_default_spawning_request_for::<FIQ, NMMemoryFireHashingQuantStandard32Bit>(())
                        .export_internal_neurogenesis(),
                )
                .unwrap()
        })
        .collect();
    let areas: Vec<CorticalIdentifier> = layout.areas.iter().map(|(area, _)| *area).collect();
    let inputs = areas.iter().chain(&in_file).copied().collect();
    builder
        .set_region_ports(layout.region, RegionPorts::new(inputs, areas, Vec::new()))
        .unwrap();
    let mut brain = RealBrain::start(GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite()));
    // Area 1 of the unit has incremental frames
    let servo = |channels| unit_message("opse", "OPU", channels, &[(0, 1), (1, 1 | 1 << 8), (2, 1)]);
    let made: Vec<String> = brain.create_unit(servo(2)).unwrap()["cortical_ids"]
        .as_str()
        .unwrap()
        .split(", ")
        .map(str::to_string)
        .collect();
    // Two areas of the unit, each with a memory of its own
    let source = base_64(&layout.areas[0].0).as_str().to_string();
    let all_to_all =
        json!({"morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 100, "plasticity_flag": false});
    let memories: Vec<(String, u64)> = made[..2]
        .iter()
        .zip(&in_file)
        .map(|(area, memory)| {
            let memory = base_64(memory).as_str().to_string();
            brain.edit_mapping_properties(&source, area, json!([all_to_all])).unwrap();
            brain.edit_mapping_properties(area, &memory, json!([memory_rule()])).unwrap();
            let held = freeze_holding_memories(&mut brain, &memory);
            (memory, held)
        })
        .collect();
    let everything = |brain: &mut RealBrain| {
        let held: Vec<u64> = memories.iter().map(|(memory, _)| memories_held(brain, memory)).collect();
        let areas: Vec<Value> = made.iter().map(|id| brain.area_properties(id)).collect();
        (held, areas, brain.engine_counts(), brain.visualization())
    };
    let before = everything(&mut brain);

    let refused = brain.create_unit(servo(5)).unwrap_err();
    assert_eq!(refused["ResizeRefused"]["cortical_id"], made[0].as_str(), "{refused}");
    let named = &refused["ResizeRefused"]["reason"]["ResizeForgetsMemories"];
    let listed: Vec<(&str, u64)> = named["memory_areas"]
        .as_array()
        .unwrap()
        .iter()
        .map(|area| (area["cortical_id"].as_str().unwrap(), area["memories"].as_u64().unwrap()))
        .collect();
    assert_eq!(listed.len(), 2, "{refused}");
    assert!(
        memories.iter().all(|(memory, held)| listed.contains(&(memory.as_str(), *held))),
        "{refused}"
    );
    assert_eq!(everything(&mut brain), before);

    let mut with_go = servo(5);
    with_go.forget_memories = Some(true);
    let reply = brain.create_unit(with_go).unwrap();
    assert_eq!(reply["message"], "Created 0 cortical areas, resized 3");
    let forgotten = reply["forgotten_memories"].as_array().unwrap();
    assert_eq!(forgotten.len(), 2, "{reply}");
    assert!(
        memories
            .iter()
            .all(|(memory, held)| forgotten.contains(&json!({"cortical_id": memory, "memories": held}))),
        "{reply}"
    );
    // Areas of units are given no twins
    assert!(reply["resized_twins"].is_null(), "{reply}");
    assert!(memories.iter().all(|(memory, _)| memories_held(&mut brain, memory) == 0));
    assert_eq!(brain.area_properties(&made[0])["cortical_dimensions"], json!([5, 1, 20]));
    brain.stop();
}
