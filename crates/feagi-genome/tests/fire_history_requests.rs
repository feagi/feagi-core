#![cfg(feature = "std")]
//! Paging the fire history while bursts run, with a real burst engine that runs them between two queries of one reply

mod common;

use common::real_brain::{genome, RealBrain, Script, WAIT_LIMIT};
use feagi_basis::parallelism::block_on_thread;
use feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use std::sync::mpsc::channel;

fn history(brain: &mut RealBrain, area: &str, bursts: u32, since: Option<u32>, skip: Option<u64>) -> ReadFireHistoryFeagiRequestMessageResponse {
    let message = ReadFireHistoryFeagiRequestMessage {
        areas: area.to_string(),
        bursts: Some(bursts),
        since,
        skip,
    };
    let request = BurstEngineRequests::ReadFireHistory(message);
    let BurstEngineResponses::ReadFireHistory(Ok(reply)) = block_on_thread(brain.requesters.burst_engine.make_request(request)).unwrap() else {
        panic!("not read")
    };
    reply
}

/// The bursts of a reply, each with how many neurons fired in it
fn frames(reply: &ReadFireHistoryFeagiRequestMessageResponse) -> Vec<(u32, usize)> {
    reply
        .areas
        .values()
        .next()
        .unwrap()
        .frames
        .iter()
        .map(|frame| (frame.burst, frame.voxels.len()))
        .collect()
}

#[test]
fn a_burst_overwritten_between_two_queries_leaves_no_unread_burst_in_the_page() {
    const BURSTS: u32 = 10;
    let ((run, to_run), (done, is_done), (between, between_queries)) = (channel(), channel(), channel());
    // Power and the area of the genome come first in the engine, then the area made here
    let script = Script {
        bursts: to_run,
        done,
        area: 2,
        neurons: 2000,
        between_queries: Some(between_queries),
    };
    let (genome, layout) = genome(1, 0, |_| 0);
    let mut brain = RealBrain::start_with(genome, Some(script));
    // So many neurons that one burst alone does not fit in a reply
    let made = brain.create(&layout.region, [20, 20, 5], None).unwrap();
    let area = made["cortical_id"].as_str().unwrap().to_string();
    history(&mut brain, &area, BURSTS, None, None);
    run.send(BURSTS as usize).unwrap();
    is_done.recv_timeout(WAIT_LIMIT).expect("the bursts did not run");
    let first = history(&mut brain, &area, BURSTS, None, None).current_burst - (BURSTS - 1);

    // The record is full, so one more burst drops the oldest one before its own query is answered
    between.send(1).unwrap();
    let page = history(&mut brain, &area, BURSTS, Some(first), None);
    assert!(is_done.try_recv().is_ok(), "no burst ran between the queries");
    assert!(
        frames(&page).iter().all(|(_, fired)| *fired > 1900),
        "unread bursts in the page: {:?}",
        frames(&page)
    );
    assert_eq!((page.truncated, page.next_since), (true, Some(first + 1)));

    // The pages from there on hold every other burst whole
    let (mut since, mut skip, mut all) = (first + 1, None, Vec::<(u32, usize)>::new());
    loop {
        let page = history(&mut brain, &area, first + BURSTS - since, Some(since), skip);
        for (burst, fired) in frames(&page) {
            match all.last_mut().filter(|(last, _)| *last == burst) {
                Some((_, count)) => *count += fired,
                None => all.push((burst, fired)),
            }
        }
        if !page.truncated {
            break;
        }
        (since, skip) = (page.next_since.unwrap(), page.next_skip);
    }
    assert_eq!(
        all.iter().map(|(burst, _)| *burst).collect::<Vec<_>>(),
        (first + 1..first + BURSTS).collect::<Vec<_>>()
    );
    assert!(all.iter().all(|(_, fired)| *fired > 1900), "{all:?}");
    brain.stop();
}
