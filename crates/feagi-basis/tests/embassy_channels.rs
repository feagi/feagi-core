//! The channels between Embassy tasks behave as FEAGI's channel traits say, also with several slots claimed at once

use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::parallelism::feagi_channel::base_channels::base_channels::{FeagiChannelReceiver, FeagiChannelTransmitter};
use feagi_basis::parallelism::feagi_channel::base_channels::base_errors::{FeagiChannelReceiveError, FeagiChannelTransmitError};
use feagi_basis::parallelism::feagi_channel::base_channels::implementations::embassy_channels::FeagiChannelEmbassy;
use feagi_basis::parallelism::feagi_channel::recycling::Recyclable;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_embassy::FeagiEmbassySpawner;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::FeagiWorkerSpawnError;
use std::time::Duration;

#[derive(Debug, PartialEq)]
struct Number(u32);

impl Recyclable for Number {
    fn new_for_recycler() -> Self {
        Self(0)
    }
}

type Channel<const CAPACITY: usize> = FeagiChannelEmbassy<CriticalSectionRawMutex, Number, CAPACITY>;

/// Fails instead of waiting forever for something that never wakes
fn must_end(run: impl FnOnce() + Send + 'static) {
    let (done, is_done) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        run();
        let _ = done.send(());
    });
    if let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = is_done.recv_timeout(Duration::from_secs(30)) {
        panic!("it waits forever");
    }
    thread.join().unwrap();
}

#[test]
fn values_come_in_order_until_it_is_full() {
    let mut channel = Channel::<2>::new();
    let (transmitter, receiver) = channel.split();
    assert!(matches!(receiver.try_recv(), Err(FeagiChannelReceiveError::ChannelEmpty)));
    transmitter.try_send(Number(1)).unwrap();
    transmitter.try_send(Number(2)).unwrap();
    assert!(transmitter.is_full() && receiver.is_full());
    assert!(matches!(transmitter.try_send(Number(3)), Err(FeagiChannelTransmitError::ChannelFull)));
    assert_eq!(receiver.try_recv().unwrap(), Number(1));
    assert_eq!(*receiver.try_recv_ref().unwrap(), Number(2));
    assert!(receiver.is_empty() && transmitter.remaining() == 2);
}

#[test]
fn a_claimed_slot_is_kept_and_sent_when_its_guard_goes() {
    let mut channel = Channel::<2>::new();
    let (transmitter, receiver) = channel.split();
    let mut first = transmitter.try_send_ref().unwrap();
    let mut second = transmitter.try_send_ref().unwrap();
    assert_eq!(first.0, 0);
    assert!(transmitter.is_full() && receiver.is_empty());
    assert!(matches!(transmitter.try_send_ref().err(), Some(FeagiChannelTransmitError::ChannelFull)));
    assert!(matches!(transmitter.try_send(Number(3)), Err(FeagiChannelTransmitError::ChannelFull)));
    first.0 = 1;
    second.0 = 2;
    drop(second);
    drop(first);
    assert_eq!(receiver.try_recv().unwrap(), Number(2));
    assert_eq!(receiver.try_recv().unwrap(), Number(1));
    assert_eq!(transmitter.remaining(), 2);
}

/// Embassy itself only wakes a sender that found the queue full. Here it is half full, and the other half is claimed
#[test]
fn a_sender_that_waits_for_a_claimed_slot_is_woken() {
    must_end(|| {
        let mut channel = Channel::<2>::new();
        let (transmitter, receiver) = channel.split();
        std::thread::scope(|scope| {
            transmitter.try_send(Number(1)).unwrap();
            let guard = transmitter.try_send_ref().unwrap();
            scope.spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                assert_eq!(receiver.try_recv().unwrap(), Number(1));
                std::thread::sleep(Duration::from_millis(100));
                assert_eq!(receiver.try_recv().unwrap(), Number(2));
            });
            block_on_thread(transmitter.async_send(Number(2))).unwrap();
            drop(guard);
        });
    });
}

#[test]
fn nothing_is_lost_between_threads() {
    const NUMBERS: u32 = 100_000;
    must_end(|| {
        let mut channel = Channel::<3>::new();
        let (transmitter, receiver) = channel.split();
        std::thread::scope(|scope| {
            // A transmitter can move to another thread, as to a task on another core
            scope.spawn(move || {
                block_on_thread(async {
                    for number in 0..NUMBERS {
                        match number % 3 {
                            0 => transmitter.async_send(Number(number)).await.unwrap(),
                            1 => transmitter.async_send_ref().await.unwrap().0 = number,
                            _ => {
                                while transmitter.is_full() {
                                    std::thread::yield_now();
                                }
                                transmitter.try_send(Number(number)).unwrap();
                            }
                        }
                    }
                })
            });
            block_on_thread(async {
                for number in 0..NUMBERS {
                    let received = if number % 2 == 0 {
                        receiver.async_recv().await.unwrap()
                    } else {
                        Number(receiver.async_recv_ref().await.unwrap().0)
                    };
                    assert_eq!(received, Number(number));
                }
            });
            assert!(receiver.is_empty());
        });
    });
}

#[embassy_executor::task]
async fn worker(is_running: std::sync::mpsc::Sender<()>) {
    is_running.send(()).unwrap();
}

#[test]
fn a_worker_runs_as_a_task_if_there_is_room() {
    let (is_running, runs) = std::sync::mpsc::channel();
    let (results, spawned) = std::sync::mpsc::channel();
    // An executor never ends, so neither does this thread
    std::thread::spawn(move || {
        let executor = vec![embassy_executor::Executor::new()].leak();
        executor[0].run(|spawner| {
            let spawner = FeagiEmbassySpawner(spawner);
            results.send(spawner.spawn_worker(worker(is_running.clone()))).unwrap();
            results.send(spawner.spawn_worker(worker(is_running))).unwrap();
        })
    });
    let next = || spawned.recv_timeout(Duration::from_secs(30)).unwrap();
    assert!(next().is_ok());
    assert!(
        matches!(next(), Err(FeagiWorkerSpawnError::NoCapacity)),
        "the first one still has its place"
    );
    runs.recv_timeout(Duration::from_secs(30)).unwrap();
}
