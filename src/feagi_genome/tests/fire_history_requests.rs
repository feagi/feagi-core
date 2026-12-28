#![cfg(feature = "std")]
//! Paging the fire history while bursts run, with a real burst engine that runs bursts between every two queries of a reply

use super::common;

use common::real_brain::{genome, Layout, RealBrain, Script, WAIT_LIMIT};
use crate::basis::parallelism::block_on_thread;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::{channel, Receiver, Sender};

type Reply = ReadFireHistoryFeagiRequestMessageResponse;

/// A brain whose first created area fires when told to: all its neurons but some of the first 16
struct Recorded {
    brain: RealBrain,
    layout: Layout,
    run: Sender<usize>,
    is_done: Receiver<()>,
    between: Sender<usize>,
    area: String,
    neurons: usize,
}

impl Recorded {
    fn new(dimensions: [u32; 3]) -> Self {
        let ((run, to_run), (done, is_done), (between, between_queries)) = (channel(), channel(), channel());
        let neurons = dimensions.iter().product::<u32>() as usize;
        // Power and the area of the genome come first in the engine, then the areas made here
        let script = Script {
            bursts: to_run,
            done,
            area: 2,
            neurons,
            between_queries: Some(between_queries),
        };
        let (genome, layout) = genome(1, 0, |_| 0);
        let mut brain = RealBrain::start_with(genome, Some(script));
        let area = create(&mut brain, &layout, dimensions);
        Self {
            brain,
            layout,
            run,
            is_done,
            between,
            area,
            neurons,
        }
    }

    /// The fewest neurons of the area that fire in a burst
    fn all(&self) -> usize {
        self.neurons - 16
    }

    fn fill(&mut self, bursts: usize) {
        self.run.send(bursts).unwrap();
        self.is_done.recv_timeout(WAIT_LIMIT).expect("the bursts did not run");
    }

    fn history(&mut self, areas: &str, bursts: u32, since: Option<u32>, skip: Option<u64>) -> Reply {
        let message = ReadFireHistoryFeagiRequestMessage {
            areas: areas.to_string(),
            bursts: Some(bursts),
            since,
            skip,
        };
        let request = BurstEngineRequests::ReadFireHistory(message);
        let BurstEngineResponses::ReadFireHistory(Ok(reply)) = block_on_thread(self.brain.requesters.burst_engine.make_request(request)).unwrap()
        else {
            panic!("not read")
        };
        reply
    }

    fn set_window(&mut self, cortical_idx: u32, window_size: u32) {
        let message = EditFireLedgerAreaWindowSizeFeagiRequestMessage {
            area_id: cortical_idx,
            window_size,
        };
        let request = BurstEngineRequests::EditFireLedgerAreaWindowSize(message);
        let BurstEngineResponses::EditFireLedgerAreaWindowSize(Ok(reply)) =
            block_on_thread(self.brain.requesters.burst_engine.make_request(request)).unwrap()
        else {
            panic!("not set")
        };
        assert_eq!(reply.window_size, window_size);
    }
}

fn create(brain: &mut RealBrain, layout: &Layout, dimensions: [u32; 3]) -> String {
    let made = brain.create(&layout.region, dimensions, None).unwrap();
    made["cortical_id"].as_str().unwrap().to_string()
}

/// The bursts of an area of a reply, each with how many neurons fired in it
fn frames(reply: &Reply, area: &str) -> Vec<(u32, usize)> {
    reply.areas[area].frames.iter().map(|frame| (frame.burst, frame.voxels.len())).collect()
}

/// By area and burst, the neurons that fired, over all pages from `page` on, keeping the last burst of the request that gave it
fn all_pages(recorded: &mut Recorded, areas: &str, mut page: Reply, last: u32) -> BTreeMap<String, BTreeMap<u32, BTreeSet<[u32; 3]>>> {
    let mut all: BTreeMap<String, BTreeMap<u32, BTreeSet<[u32; 3]>>> = BTreeMap::new();
    let mut before = (0, None);
    for _ in 0..1000 {
        for (id, area) in &page.areas {
            for frame in &area.frames {
                assert!(frame.burst <= last, "a burst past the last one wanted: {}", frame.burst);
                all.entry(id.clone())
                    .or_default()
                    .entry(frame.burst)
                    .or_default()
                    .extend(frame.voxels.iter().copied());
            }
        }
        if !page.truncated {
            return all;
        }
        let next = (page.next_since.unwrap(), page.next_skip);
        assert!(next > before, "the pages do not go on: {before:?} then {next:?}");
        before = next;
        page = recorded.history(areas, last + 1 - next.0, Some(next.0), next.1);
    }
    panic!("the pages never end");
}

/// Every burst of the range, each with at least `fewest` neurons
fn assert_whole(all: &BTreeMap<u32, BTreeSet<[u32; 3]>>, bursts: std::ops::RangeInclusive<u32>, fewest: usize) {
    assert_eq!(all.keys().copied().collect::<Vec<_>>(), bursts.collect::<Vec<_>>());
    let short: Vec<(u32, usize)> = all
        .iter()
        .filter(|(_, fired)| fired.len() < fewest)
        .map(|(burst, fired)| (*burst, fired.len()))
        .collect();
    assert!(short.is_empty(), "bursts not whole: {short:?}");
}

#[test]
fn oldest_first_at_the_edge_of_the_record_gives_whole_bursts() {
    let mut recorded = Recorded::new([22, 28, 1]);
    let area = recorded.area.clone();
    recorded.history(&area, 10, None, None);
    recorded.fill(10);
    let first = recorded.history(&area, 10, None, None).current_burst - 9;

    recorded.between.send(1).unwrap();
    let page = recorded.history(&area, 10, Some(first), None);
    let got = frames(&page, &area);
    assert!(!got.is_empty(), "no frames");
    assert!(got.iter().all(|(burst, fired)| *burst >= first && *fired >= recorded.all()), "{got:?}");
    assert!(got.windows(2).all(|pair| pair[1].0 == pair[0].0 + 1), "{got:?}");
    assert_eq!((page.truncated, page.next_since), (true, Some(got.last().unwrap().0 + 1)));
    recorded.brain.stop();
}

#[test]
fn one_and_ten_bursts_of_a_large_area_give_the_newest_while_bursts_run() {
    let mut recorded = Recorded::new([101, 16, 1]);
    let area = recorded.area.clone();
    recorded.history(&area, 1, None, None);
    recorded.fill(3);
    recorded.between.send(2).unwrap();
    let page = recorded.history(&area, 1, None, None);
    let got = frames(&page, &area);
    assert!(got.len() == 1 && got[0].1 > 1000, "{got:?}");
    assert_eq!((page.truncated, page.next_since), (true, Some(got[0].0)));

    recorded.between.send(0).unwrap();
    recorded.history(&area, 10, None, None);
    recorded.fill(10);
    recorded.between.send(2).unwrap();
    let page = recorded.history(&area, 10, None, None);
    let got = frames(&page, &area);
    assert!(got.len() == 1 && got[0].1 > 1000, "{got:?}");
    // One burst does not fit in a page. The nine wanted before it are reported, and the pages from the first one give all ten whole
    let first = got[0].0 - 9;
    assert_eq!((page.truncated, page.next_since, page.next_skip), (true, Some(first), None));

    recorded.between.send(0).unwrap();
    recorded.fill(10);
    let page = recorded.history(&area, 10, None, None);
    let last = page.current_burst;
    let all = all_pages(&mut recorded, &area, page, last);
    assert_whole(&all[&area], last - 9..=last, recorded.all());
    recorded.brain.stop();
}

#[test]
fn thirty_areas_answer_the_same_bursts() {
    let mut recorded = Recorded::new([5, 4, 1]);
    let layout = &recorded.layout;
    let mut ids = vec![recorded.area.clone()];
    ids.extend((1..30).map(|_| create(&mut recorded.brain, layout, [5, 4, 1])));
    let areas = ids.join(",");
    recorded.history(&areas, 20, None, None);
    recorded.fill(20);

    recorded.between.send(1).unwrap();
    let page = recorded.history(&areas, 20, None, None);
    let bursts: Vec<u32> = frames(&page, &recorded.area).iter().map(|(burst, _)| *burst).collect();
    assert!(!bursts.is_empty(), "no frames");
    for id in &ids {
        assert_eq!(frames(&page, id).iter().map(|(burst, _)| *burst).collect::<Vec<_>>(), bursts, "{id}");
    }

    recorded.between.send(0).unwrap();
    recorded.fill(20);
    let page = recorded.history(&areas, 20, None, None);
    let last = page.current_burst;
    let all = all_pages(&mut recorded, &areas, page, last);
    for id in &ids {
        assert_eq!(
            all[id].keys().copied().collect::<Vec<_>>(),
            (last - 19..=last).collect::<Vec<_>>(),
            "{id}"
        );
    }
    assert!(all[&recorded.area].values().all(|fired| fired.len() >= recorded.all()));
    recorded.brain.stop();
}

#[test]
fn a_start_older_than_the_record_ends_at_the_last_burst_wanted_while_bursts_outrun_the_pages() {
    let mut recorded = Recorded::new([22, 28, 1]);
    let area = recorded.area.clone();
    recorded.history(&area, 20, None, None);
    recorded.fill(40);
    let last = recorded.history(&area, 20, None, None).current_burst;

    recorded.between.send(1).unwrap();
    let since = last - 30;
    let page = recorded.history(&area, last + 1 - since, Some(since), None);
    assert!(!frames(&page, &area).is_empty(), "no frames");
    let all = all_pages(&mut recorded, &area, page, last);
    let got = &all[&area];
    assert!(got.values().all(|fired| fired.len() >= recorded.all()), "a burst not whole");
    // The record went on while the pages were read, and every burst it still held came
    assert!(got.len() > 2 && got.keys().all(|burst| *burst >= since), "{:?}", got.keys());
    recorded.brain.stop();
}

#[test]
fn a_position_in_a_burst_that_is_gone_is_not_used_for_the_next_one() {
    let mut recorded = Recorded::new([101, 16, 1]);
    let area = recorded.area.clone();
    recorded.history(&area, 10, None, None);
    recorded.fill(10);
    let last = recorded.history(&area, 10, None, None).current_burst;
    let since = last - 9;
    let page = recorded.history(&area, 10, Some(since), None);
    assert_eq!(page.next_since, Some(since));
    let skip = page.next_skip.expect("one burst does not fit in a page");

    recorded.fill(3);
    recorded.between.send(1).unwrap();
    let page = recorded.history(&area, 10, Some(since), Some(skip));
    let frame = &page.areas[&area].frames[0];
    assert!(frame.burst > since, "burst {since} is still there");
    // From the start of the burst: neurons 16 and up fire in every one
    assert!(
        frame.voxels.len() > 1000 && frame.voxels.contains(&[20, 0, 0]),
        "{} voxels",
        frame.voxels.len()
    );
    recorded.brain.stop();
}

#[test]
fn a_longer_record_read_by_another_leaves_a_complete_reply_complete() {
    let mut recorded = Recorded::new([5, 4, 1]);
    let layout = &recorded.layout;
    let other = create(&mut recorded.brain, layout, [5, 4, 1]);
    recorded.history(&other, 100, None, None);
    recorded.fill(100);
    let mut ids = vec![recorded.area.clone()];
    ids.extend((1..10).map(|_| create(&mut recorded.brain, &recorded.layout, [5, 4, 1])));
    let areas = ids.join(",");
    // Ten areas leave a page less room than the other record is long
    recorded.history(&areas, 100, None, None);
    recorded.fill(5);

    let page = recorded.history(&areas, 100, None, None);
    assert_eq!(frames(&page, &recorded.area).len(), 5);
    assert_eq!((page.truncated, page.next_since), (false, None));
    recorded.brain.stop();
}

#[test]
fn a_long_record_of_a_large_area_read_by_another_takes_nothing_from_a_page() {
    let mut recorded = Recorded::new([5, 4, 1]);
    // So large that the copy of both records has no room for all the bursts wanted
    let large = create(&mut recorded.brain, &recorded.layout, [100, 100, 80]);
    let cortical_idx = recorded.history(&large, 1, None, None).areas[&large].cortical_idx;
    recorded.set_window(cortical_idx, 100);
    let area = recorded.area.clone();
    // The record holds more than is asked for, so that what is wanted stays while the pages are read
    recorded.history(&area, 100, None, None);
    recorded.fill(100);

    recorded.between.send(1).unwrap();
    let page = recorded.history(&area, 60, None, None);
    let last = page.current_burst;
    let got = frames(&page, &area);
    // Fewer than a page of silent bursts holds, as the copy of the large area ran out of room first
    assert!(got.len() > 30 && got.len() < 60, "{} frames", got.len());
    assert!(got.iter().all(|(_, fired)| *fired >= recorded.all()), "{got:?}");
    assert_eq!((got.last().unwrap().0, page.truncated, page.next_since), (last, true, Some(last - 59)));
    recorded.between.send(0).unwrap();

    let all = all_pages(&mut recorded, &area, page, last);
    assert_whole(&all[&area], last - 59..=last, recorded.all());
    recorded.brain.stop();
}
