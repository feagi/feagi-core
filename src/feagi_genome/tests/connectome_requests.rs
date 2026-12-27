#![cfg(feature = "std")]
//! The counts of the whole brain, which the genome answers, are those of a real burst engine, also after edits. And holding the bursts lasts
//! through an edit, which itself needs them to stand still

use super::common;

use common::real_brain::{genome, Layout, RealBrain};
use crate::basis::parallelism::block_on_thread;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::burst_engine::BurstEngineAction;
// Other categories have stats of their own, so this name is not unique in the prelude
use crate::feagi_genome::genome_worker::genome_server::requests::categories::connectome::ReadStatsFeagiRequestMessage as ReadConnectomeStats;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;

fn brain() -> (RealBrain, Layout) {
    let (genome, layout) = genome(2, 1, |below| 1 % below);
    (RealBrain::start(genome), layout)
}

/// The number of neurons and synapses that requests answer
fn counts(brain: &mut RealBrain) -> (usize, usize) {
    let mut ask = |request| block_on_thread(brain.requesters.connectome.make_request(request)).unwrap();
    let ConnectomeResponses::ReadStats(Ok(stats)) = ask(ConnectomeRequests::ReadStats(ReadConnectomeStats {})) else {
        panic!("no stats")
    };
    let ConnectomeResponses::ReadSynapseCount(Ok(synapses)) = ask(ConnectomeRequests::ReadSynapseCount(ReadSynapseCountFeagiRequestMessage {}))
    else {
        panic!("no count")
    };
    (stats.neuron_count as usize, synapses.count as usize)
}

fn control(brain: &mut RealBrain, action: BurstEngineAction) {
    let request = BurstEngineRequests::CreateControl(CreateControlFeagiRequestMessage { action });
    let BurstEngineResponses::CreateControl(Ok(_)) = block_on_thread(brain.requesters.burst_engine.make_request(request)).unwrap() else {
        panic!("not done")
    };
}

#[test]
fn the_counts_are_those_of_the_engine() {
    let (mut brain, layout) = brain();
    assert_eq!(counts(&mut brain), brain.engine_counts());
    brain.create(&layout.region, [2, 3, 4], None).unwrap();
    assert_eq!(counts(&mut brain), brain.engine_counts());
    let id = layout.areas[0].0.to_base_64();
    brain.edit(id.as_str(), serde_json::json!({"cortical_dimensions": [3, 3, 1]})).unwrap();
    assert_eq!(counts(&mut brain), brain.engine_counts());
    brain.delete(id.as_str()).unwrap();
    assert_eq!(counts(&mut brain), brain.engine_counts());
    brain.stop();
}

#[test]
fn held_bursts_stay_held_through_an_edit_until_resumed() {
    let (mut brain, layout) = brain();
    assert!(brain.is_bursting());
    // Twice, as nothing is wrong with holding what is held already
    for action in [BurstEngineAction::Pause, BurstEngineAction::Stop] {
        control(&mut brain, action);
        assert!(brain.is_paused());
        assert!(!brain.is_bursting());
    }
    brain.create(&layout.region, [2, 2, 2], None).unwrap();
    assert!(brain.is_paused());
    for action in [BurstEngineAction::Resume, BurstEngineAction::Start] {
        control(&mut brain, action);
        assert!(!brain.is_paused());
        assert!(brain.is_bursting());
    }
    brain.check_counts();
    brain.stop();
}
