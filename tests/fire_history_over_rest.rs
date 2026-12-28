//! The fire history, window size and neuron state calls, over HTTP against the real designer brain server while it bursts at 1,000 Hz:
//! a known fire pattern comes back, replies stay below 20 kB, and the pages fit together
// As the library does: the types of a REST server nest once per category
#![recursion_limit = "256"]
#![cfg(feature = "runtime_feagi_design_server")]

use core::time::Duration;
use feagi::feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi::feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi::feagi_basis::target_frequency::TargetFrequency;
use feagi::connectome::quantization_levels::FeagiIndexQuantizationLegacy;
use feagi::runtimes::brain_server::designer_brain_server::{DesignerBrainServerWorker, DesignerBrainServerWorkerBuilder};
use feagi::genome::data::genomes::genome_builder::GenomeBuilder;
use feagi::genome::data::genomes::storage::GenomeStorageLiteOrFull;
use feagi::interop::transport::rest::server::web_page_access::WebPageAccess;
use feagi::interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::Instant;

type FIQ = FeagiIndexQuantizationLegacy;

fn free_address() -> SocketAddr {
    TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .expect("a free port")
}

/// Sends one HTTP request, and gives the status and the body of the reply as JSON, or as text if it is not JSON
fn call(address: SocketAddr, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
    let mut stream = TcpStream::connect(address).expect("server accepts connections");
    let body = body.map(Value::to_string).unwrap_or_default();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .expect("response has a status line");
    let text = response
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.trim().to_string())
        .unwrap_or_default();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

fn upload(address: SocketAddr, file: &[u8]) -> (u16, Value) {
    let mut stream = TcpStream::connect(address).expect("server accepts connections");
    write!(
        stream,
        "POST /v1/genome/upload HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        file.len()
    )
    .unwrap();
    stream.write_all(file).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .expect("response has a status line");
    (status, Value::String(response))
}

const REPLY_LIMIT: usize = 20_000;
/// Power, which fires in every burst
const POWER: &str = "X19fcG93ZXI=";

/// An ID as a query parameter carries it
fn encoded(id: &str) -> String {
    id.replace('+', "%2B").replace('/', "%2F").replace('=', "%3D")
}

fn get(address: SocketAddr, path: &str) -> Value {
    let (status, body) = call(address, "GET", path, None);
    assert_eq!(status, 200, "GET {path}: {body}");
    let size = body.to_string().len();
    assert!(size < REPLY_LIMIT, "GET {path} answered {size} bytes");
    body
}

/// By area: the bursts answered, each with how many neurons fired in it
type Frames = Vec<(String, Vec<(u64, usize)>)>;

/// The frames of each area over as many pages as it takes, and the number of pages
fn all_pages(address: SocketAddr, areas: &str, since: u64, bursts: u64) -> (Frames, usize) {
    let mut all: Frames = vec![];
    let (mut since, mut skip, mut pages) = (since, 0, 0);
    let last = since + bursts - 1;
    loop {
        let reply = get(
            address,
            &format!(
                "/v1/burst_engine/fire_history?areas={areas}&since={since}&skip={skip}&bursts={}",
                last + 1 - since
            ),
        );
        pages += 1;
        for (id, area) in reply["areas"].as_object().unwrap() {
            if !all.iter().any(|(have, _)| have == id) {
                all.push((id.clone(), vec![]));
            }
            let frames = &mut all.iter_mut().find(|(have, _)| have == id).unwrap().1;
            for frame in area["frames"].as_array().unwrap() {
                let (burst, fired) = (frame["burst"].as_u64().unwrap(), frame["voxels"].as_array().unwrap().len());
                match frames.iter_mut().find(|(have, _)| *have == burst) {
                    Some((_, count)) => *count += fired,
                    None => frames.push((burst, fired)),
                }
            }
        }
        if reply["truncated"] == json!(false) {
            return (all, pages);
        }
        since = reply["next_since"].as_u64().unwrap();
        skip = reply["next_skip"].as_u64().unwrap_or(0);
        assert!(pages < 10_000, "the pages never end");
    }
}

/// The bursts of an area in a reply, each with how many neurons fired in it
fn frames_in(reply: &Value, area: &str) -> Vec<(u64, usize)> {
    reply["areas"][area]["frames"]
        .as_array()
        .unwrap()
        .iter()
        .map(|frame| (frame["burst"].as_u64().unwrap(), frame["voxels"].as_array().unwrap().len()))
        .collect()
}

#[test]
fn fire_history_and_neuron_state_are_read_over_http_while_bursts_run() {
    let frequency = TargetFrequency::new_from_frequency(1000.0).unwrap();
    let genome = GenomeBuilder::<FIQ>::init_essentials_genome(frequency).export_as_storage_genome_lite();
    let file = GenomeStorageLiteOrFull::Lite(GenomeBuilder::<FIQ>::init_essentials_genome(frequency).export_as_storage_genome_lite())
        .to_file_bytes()
        .unwrap();
    let address = free_address();
    let mut zenoh = ZenohConfigurationBuilder::new();
    zenoh.set_ws_server_bind(free_address());
    let builder = DesignerBrainServerWorkerBuilder {
        rest_server_socket: address,
        rest_web_page_access: WebPageAccess::default(),
        zenoh_configuration: zenoh.build().unwrap(),
        auto_create_missing_cortical_areas: true,
        advertised_addresses: Default::default(),
        initial_genome: GenomeStorageLiteOrFull::Lite(genome),
        run_seed: 0,
        data_folder: None,
        built_in_genomes: Default::default(),
    };
    let _brain: DesignerBrainServerWorker = builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0;
    let start = Instant::now();
    loop {
        let (status, body) = call(address, "GET", "/v1/burst_engine/status", None);
        if status == 200 && body["active"] == json!(true) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "the engine never answered: {body}");
        std::thread::sleep(Duration::from_millis(5));
    }

    // Power is in the main circuit, which takes no custom area, so the area goes into a circuit of its own with an input port
    let (status, power) = call(
        address,
        "POST",
        "/v1/cortical_area/cortical_area_properties",
        Some(&json!({"cortical_id": POWER})),
    );
    assert_eq!(status, 200, "{power}");
    let root = power["parent_region_id"].as_str().unwrap_or_else(|| panic!("{power}"));
    let outer = json!({"title": "Outer", "parent_region_id": root, "coordinates_2d": [0, 0], "coordinates_3d": [0, 0, 0]});
    let (status, made) = call(address, "POST", "/v1/region/region", Some(&outer));
    assert_eq!(status, 200, "{made}");
    let region = made["region_id"].as_str().unwrap().to_string();
    let create = json!({"cortical_name": "Recorded", "cortical_dimensions": [40, 20, 2], "coordinates_3d": [1, 2, 3], "brain_region_id": region});
    let (status, created) = call(address, "POST", "/v1/cortical_area/custom_cortical_area", Some(&create));
    assert_eq!(status, 200, "{created}");
    let id = created["cortical_id"].as_str().unwrap().to_string();
    let ports = json!({"region_id": region, "designated_inputs": [id], "region_type": "Undefined"});
    let (status, ported) = call(address, "PUT", "/v1/region/region", Some(&ports));
    assert_eq!(status, 200, "{ported}");
    let rule = json!({"morphology_id": "All to All", "morphology_scalar": [1, 1, 1], "postSynapticCurrent_multiplier": 10000.0, "plasticity_flag": false,
        "plasticity_constant": 1, "ltp_multiplier": 1, "ltd_multiplier": 1, "plasticity_window": 30, "synaptic_delay_bursts": 1});
    let body = json!({"src_cortical_area": POWER, "dst_cortical_area": id, "mapping_string": [rule]});
    let (status, mapped) = call(address, "PUT", "/v1/cortical_mapping/mapping_properties", Some(&body));
    assert_eq!(status, 200, "{mapped}");

    let areas = format!("{},{}", encoded(&id), encoded(POWER));
    let subscribed = get(address, &format!("/v1/burst_engine/fire_history?areas={areas}&bursts=20"));
    assert_eq!(subscribed["areas"][&id]["window"], json!(20), "{subscribed}");
    assert_eq!(subscribed["areas"][&id]["name"], json!("Recorded"));
    let cortical_idx = subscribed["areas"][&id]["cortical_idx"].as_u64().unwrap();
    // Twenty bursts have to pass while the record runs, however long the engine takes for them
    let first = subscribed["current_burst"].as_u64().unwrap();
    let waiting = Instant::now();
    while get(address, &format!("/v1/burst_engine/fire_history?areas={areas}&bursts=20"))["current_burst"]
        .as_u64()
        .unwrap()
        < first + 25
    {
        assert!(waiting.elapsed() < Duration::from_secs(60), "the bursts did not go on");
        std::thread::sleep(Duration::from_millis(5));
    }

    // While bursts run, a burst may drop out of a reply, but one that is in it is never shown as silent. The 1,600 neurons fire in every
    // other burst, so two silent ones in a row are a fault. `since` near the oldest burst of the record makes it lose frames while it is read.
    // Each reply is judged by itself, however many bursts the computer lets pass. With `since`, its `current_burst` is read before the engine
    // copies the record, so the copy is from then or later, and no later than the burst a following request answers
    for round in 0..40 {
        let now = get(address, &format!("/v1/burst_engine/fire_history?areas={areas}&bursts=20"))["current_burst"]
            .as_u64()
            .unwrap();
        let wanted = (round % 5 != 4).then(|| now - 19 + round % 5);
        let since = wanted.map_or_else(String::new, |wanted| format!("&since={wanted}"));
        let reply = get(address, &format!("/v1/burst_engine/fire_history?areas={areas}&bursts=20{since}"));
        for frame in reply["areas"][POWER]["frames"].as_array().unwrap() {
            assert_eq!(frame["voxels"], json!([[0, 0, 0]]), "burst {}", frame["burst"]);
        }
        let driven = frames_in(&reply, &id);
        let at = reply["current_burst"].as_u64().unwrap();
        assert!(
            driven.windows(2).all(|pair| pair[1].0 == pair[0].0 + 1),
            "round {round}: bursts are missing inside: {driven:?}"
        );
        match wanted {
            // Read and copied at one moment, so the newest burst is always there
            None => {
                assert_eq!(driven.last().map(|frame| frame.0), Some(at), "round {round}: {driven:?}");
                assert!(driven[0].0 + 19 >= at, "round {round}: {driven:?}");
            }
            Some(wanted) => {
                // A burst later than every moment the copy may be from
                let after = get(address, &format!("/v1/burst_engine/fire_history?areas={areas}&bursts=1"))["current_burst"]
                    .as_u64()
                    .unwrap();
                let last = at.min(wanted + 19);
                // The record holds the 20 bursts up to the copy. All of the wanted ones may be gone only if the oldest it may hold is past them
                let gone_at_the_latest = wanted.max(after - 19);
                let gone_at_the_earliest = wanted.max(at - 19);
                let what = format!("round {round}: since {wanted}, reply at {at}, next at {after}: {driven:?}");
                if gone_at_the_latest <= last {
                    assert!(!driven.is_empty(), "no frames: {what}");
                }
                if gone_at_the_earliest > last {
                    assert!(driven.is_empty(), "frames that the record no longer holds: {what}");
                }
                if let (Some(first), Some(newest)) = (driven.first(), driven.last()) {
                    // The reply starts with the oldest wanted burst the record held at the copy
                    assert!(
                        first.0 >= gone_at_the_earliest && first.0 <= gone_at_the_latest && newest.0 <= last,
                        "{what}"
                    );
                    assert!(reply["truncated"] == json!(true) || newest.0 == last, "it ends early: {what}");
                }
            }
        }
        for pair in driven.windows(2) {
            assert!(
                pair[1].0 != pair[0].0 + 1 || pair[0].1 > 0 || pair[1].1 > 0,
                "round {round} since '{since}': bursts {} and {} are silent: {driven:?}",
                pair[0].0,
                pair[1].0
            );
        }
    }

    // Power fires every burst, and with it all 1,600 neurons it drives. The bursts stop, so the pages read the same ones
    let (status, paused) = call(address, "POST", "/v1/burst_engine/control", Some(&json!({"action": "pause"})));
    assert_eq!(status, 200, "{paused}");
    // The pause takes effect between bursts, so wait until the count stands still
    let count = || {
        get(address, &format!("/v1/burst_engine/fire_history?areas={areas}&bursts=20"))["current_burst"]
            .as_u64()
            .unwrap()
    };
    let mut current = count();
    loop {
        std::thread::sleep(Duration::from_millis(200));
        let later = count();
        if later == current {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "the bursts did not stop");
        current = later;
    }
    let (all, pages) = all_pages(address, &areas, current - 19, 20);
    println!("{pages} pages for 20 bursts, 10 of them with 1,600 fires");
    assert!(pages >= 10);
    let frames_of = |wanted: &str| all.iter().find(|(area, _)| area == wanted).map(|(_, frames)| frames.clone()).unwrap();
    assert_eq!(frames_of(POWER), (current - 19..=current).map(|burst| (burst, 1)).collect::<Vec<_>>());
    // A neuron rests for the burst after it fired, so they fire in every other burst, all together
    let driven = frames_of(&id);
    let phase = usize::from(driven[0].1 == 0);
    assert_eq!(
        driven,
        (current - 19..=current)
            .enumerate()
            .map(|(place, burst)| (burst, if place % 2 == phase { 1600 } else { 0 }))
            .collect::<Vec<_>>()
    );
    // What `since` near and before the oldest burst of the record shows, with no time in it, as the bursts stand still. The record holds
    // `current - 19..=current`
    for wanted in [current - 30, current - 19, current - 18, current - 17, current - 16, current - 15] {
        let (first, last) = (wanted.max(current - 19), current.min(wanted + 19));
        // Each area by itself: the 1,600 fill a reply, which would leave no room for another area
        for area in [POWER, id.as_str()] {
            let reply = get(
                address,
                &format!("/v1/burst_engine/fire_history?areas={}&bursts=20&since={wanted}", encoded(area)),
            );
            assert_eq!(reply["current_burst"], json!(current), "{reply}");
            let got = frames_in(&reply, area);
            assert_eq!(got.first().map(|frame| frame.0), Some(first), "since {wanted}: {got:?}");
            assert!(got.windows(2).all(|pair| pair[1].0 == pair[0].0 + 1), "since {wanted}: {got:?}");
            assert!(got.last().unwrap().0 <= last, "since {wanted}: {got:?}");
            if area == POWER {
                // Its one neuron fires in every burst, and all of them fit
                assert_eq!(got, (first..=last).map(|burst| (burst, 1)).collect::<Vec<_>>(), "since {wanted}");
                assert_eq!(reply["truncated"], json!(false), "since {wanted}: {reply}");
            } else {
                assert!(
                    reply["truncated"] == json!(true) || got.last().unwrap().0 == last,
                    "since {wanted} ends early: {got:?}"
                );
                // Fired and silent as the pages gave them. A large burst may go on in the next page
                for (burst, fired) in got {
                    let whole = frames_of(area).into_iter().find(|frame| frame.0 == burst).unwrap().1;
                    assert_eq!(fired > 0, whole > 0, "since {wanted}, burst {burst}");
                }
            }
        }
    }
    // All that was wanted is gone
    let gone = get(
        address,
        &format!("/v1/burst_engine/fire_history?areas={areas}&bursts=20&since={}", current - 60),
    );
    assert!(frames_in(&gone, POWER).is_empty() && frames_in(&gone, &id).is_empty(), "{gone}");

    // Without `since`, the newest that fit
    let power = get(address, &format!("/v1/burst_engine/fire_history?areas={}&bursts=20", encoded(POWER)));
    let bursts: Vec<u64> = power["areas"][POWER]["frames"]
        .as_array()
        .unwrap()
        .iter()
        .map(|frame| frame["burst"].as_u64().unwrap())
        .collect();
    assert_eq!(bursts, (current - 19..=current).collect::<Vec<_>>());
    assert_eq!(
        (power["truncated"].clone(), power["areas"][POWER]["frames"][0]["voxels"].clone()),
        (json!(false), json!([[0, 0, 0]]))
    );

    let size_path = format!("/v1/burst_engine/fire_ledger/area/{cortical_idx}/window_size");
    assert_eq!(get(address, &size_path), json!({"window_size": 20}));
    let (status, sized) = call(address, "PUT", &size_path, Some(&json!({"window_size": 7})));
    assert_eq!(
        (status, sized),
        (200, json!({"success": true, "cortical_idx": cortical_idx, "window_size": 7}))
    );
    assert_eq!(get(address, &size_path), json!({"window_size": 7}));

    // The state of all neurons, over the pages
    let (mut skip, mut seen) = (0, 0);
    loop {
        let state = get(address, &format!("/v1/connectome/cortical_area/{id}/neuron_state?skip={skip}"));
        assert_eq!(state["total"], json!(1600), "{state}");
        let count = state["count"].as_u64().unwrap() as usize;
        assert!(count > 0);
        for field in state["fields"].as_object().unwrap().values() {
            assert_eq!(field.as_array().unwrap().len(), count);
        }
        assert_eq!(state["fields"].as_object().unwrap().len(), 17);
        seen += count;
        match state["next_skip"].as_u64() {
            Some(next) => skip = next,
            None => break,
        }
    }
    assert_eq!(seen, 1600);
    // A threshold that is written with many digits makes the longest values
    let body = json!({"cortical_id": id, "neuron_fire_threshold": 0.1});
    let (status, set) = call(address, "PUT", "/v1/cortical_area/cortical_area", Some(&body));
    assert_eq!(status, 200, "{set}");
    // Few fields, so many neurons, and still below the limit (`get` checks it)
    for fields in [
        "threshold",
        "membrane_potential",
        "membrane_potential,threshold",
        "membrane_potential,threshold,rate_ema",
    ] {
        get(
            address,
            &format!("/v1/connectome/cortical_area/{}/neuron_state?fields={fields}", encoded(&id)),
        );
    }
    let few = get(
        address,
        &format!(
            "/v1/connectome/cortical_area/{}/neuron_state?fields=threshold,membrane_potential&limit=3",
            encoded(&id)
        ),
    );
    println!("neuron_state {few}");
    assert_eq!(
        (few["count"].clone(), few["x"].clone(), few["fields"].as_object().unwrap().len()),
        (json!(3), json!([0, 1, 2]), 2),
        "{few}"
    );

    // Power areas have no neuron values, and their neurons are answered all the same
    let state = get(
        address,
        &format!("/v1/connectome/cortical_area/{}/neuron_state?fields=threshold", encoded(POWER)),
    );
    assert_eq!(
        (state["count"].clone(), state["fields"]["threshold"].clone()),
        (json!(1), json!([null])),
        "{state}"
    );

    // A long name counts toward the size of a reply (`get` checks it)
    let body = json!({"cortical_id": id, "cortical_name": "n".repeat(12000)});
    let (status, renamed) = call(address, "PUT", "/v1/cortical_area/cortical_area", Some(&body));
    assert_eq!(status, 200, "{renamed}");
    // The newest burst in which the 1,600 fired. The record holds only the last few by now
    let full = current - u64::from(phase == 0);
    let long = get(
        address,
        &format!("/v1/burst_engine/fire_history?areas={}&bursts=1&since={full}", encoded(&id)),
    );
    assert!(!long["areas"][&id]["frames"].as_array().unwrap().is_empty(), "no frames");

    let (status, deleted) = call(address, "DELETE", &format!("/v1/burst_engine/fire_history?areas={areas}"), None);
    assert_eq!((status, deleted["unsubscribed"].clone()), (200, json!(2)), "{deleted}");
    assert_eq!(get(address, &size_path), json!({"window_size": 0}));

    for (path, wanted) in [
        (
            "/v1/burst_engine/fire_history?areas=&bursts=1".to_string(),
            "areas must name 1 to 64 cortical areas",
        ),
        (
            format!("/v1/burst_engine/fire_history?areas={areas}&bursts=2001"),
            "bursts must be from 1 to 2000",
        ),
        (
            "/v1/burst_engine/fire_history?areas=AQDIAAMEBcg%3D".to_string(),
            "No cortical area has one of the IDs",
        ),
        (
            "/v1/burst_engine/fire_ledger/area/999/window_size".to_string(),
            "No cortical area has this index",
        ),
        (
            format!("/v1/connectome/cortical_area/{id}/neuron_state?fields=colour"),
            "fields names a field there is none of",
        ),
    ] {
        let (status, error) = call(address, "GET", &path, None);
        assert_eq!((status, error["code"].clone()), (400, json!(400)), "{path}: {error}");
        assert!(
            error["message"].as_str().is_some_and(|message| message.starts_with(wanted)),
            "{path}: {error}"
        );
    }

    // A load drops every record
    let power_size = || {
        let idx = get(address, &format!("/v1/burst_engine/fire_history?areas={}&bursts=1", encoded(POWER)))["areas"][POWER]["cortical_idx"].clone();
        format!("/v1/burst_engine/fire_ledger/area/{idx}/window_size")
    };
    let size_path = power_size();
    assert_eq!(get(address, &size_path), json!({"window_size": 1}));
    let (status, loaded) = upload(address, &file);
    assert_eq!(status, 200, "{loaded}");
    assert_eq!(get(address, &size_path), json!({"window_size": 0}));
}
