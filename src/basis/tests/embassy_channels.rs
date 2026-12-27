//! The channels between Embassy tasks behave as FEAGI's channel traits say, also with several slots claimed at once

use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::base_channels::base_channels::{FeagiChannelReceiver, FeagiChannelTransmitter};
use crate::basis::parallelism::feagi_channel::base_channels::base_errors::{FeagiChannelReceiveError, FeagiChannelTransmitError};
use crate::basis::parallelism::feagi_channel::base_channels::implementations::embassy_channels::FeagiChannelEmbassy;
use crate::basis::parallelism::feagi_channel::recycling::Recyclable;
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Waker};
use std::time::Duration;

#[derive(Debug, PartialEq)]
struct Number(u32);

impl Recyclable for Number {
    fn new_for_recycler() -> Self {
        Self(0)
    }
}

type Channel<'s, const CAPACITY: usize> = FeagiChannelEmbassy<'s, CriticalSectionRawMutex, Number, CAPACITY>;

fn slots<T: Recyclable, const CAPACITY: usize>() -> [T; CAPACITY] {
    core::array::from_fn(|_| T::new_for_recycler())
}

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
    let mut slots = slots();
    let mut channel = Channel::<2>::new(slots.each_mut());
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
    let mut slots = slots();
    let mut channel = Channel::<2>::new(slots.each_mut());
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

/// Its values are never moved, and a slot is recycled before it is written into again
#[test]
fn a_slot_is_written_read_and_recycled_in_place() {
    struct Text(String);
    impl Recyclable for Text {
        fn new_for_recycler() -> Self {
            Self(String::new())
        }
        fn recycle_self(&mut self) {
            self.0.clear();
        }
    }
    let mut slots = slots();
    let mut channel = FeagiChannelEmbassy::<CriticalSectionRawMutex, Text, 1>::new(slots.each_mut());
    let (transmitter, receiver) = channel.split();
    let mut sent = transmitter.try_send_ref().unwrap();
    sent.0.push_str("the first message");
    let (slot, heap) = (&raw const *sent, sent.0.as_ptr());
    drop(sent);

    let received = receiver.try_recv_ref().unwrap();
    assert_eq!(received.0, "the first message");
    assert_eq!((&raw const *received, received.0.as_ptr()), (slot, heap));
    // Whoever reads it still has it
    assert!(transmitter.is_full() && receiver.is_empty());
    assert!(matches!(transmitter.try_send_ref().err(), Some(FeagiChannelTransmitError::ChannelFull)));
    drop(received);

    let again = transmitter.try_send_ref().unwrap();
    assert_eq!((&raw const *again, again.0.as_ptr(), again.0.as_str()), (slot, heap, ""));
}

/// Two tasks may wait for room at once
#[test]
fn both_senders_that_wait_are_woken() {
    must_end(|| {
        let mut slots = slots();
        let mut channel = Channel::<1>::new(slots.each_mut());
        let (transmitter, receiver) = channel.split();
        transmitter.try_send(Number(0)).unwrap();
        std::thread::scope(|scope| {
            for number in 1..=2 {
                let transmitter = &transmitter;
                scope.spawn(move || block_on_thread(transmitter.async_send(Number(number))).unwrap());
            }
            std::thread::sleep(Duration::from_millis(100));
            let mut received = [(); 3].map(|()| block_on_thread(receiver.async_recv()).unwrap().0);
            received.sort_unstable();
            assert_eq!(received, [0, 1, 2]);
        });
    });
}

#[test]
fn a_sender_that_waits_for_a_claimed_slot_is_woken() {
    must_end(|| {
        let mut slots = slots();
        let mut channel = Channel::<2>::new(slots.each_mut());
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

/// Asks a future once and then cancels it, as `select` does with the ones that weren't first
fn is_ready_at_once<F: Future>(future: F) -> bool {
    pin!(future).poll(&mut Context::from_waker(Waker::noop())).is_ready()
}

/// Nothing is sent, received or lost by it, whether it waited or was already done
#[test]
fn a_wait_that_is_cancelled_changes_nothing() {
    let mut slots = slots();
    let mut channel = Channel::<1>::new(slots.each_mut());
    let (transmitter, receiver) = channel.split();
    assert!(!is_ready_at_once(receiver.async_recv()));
    assert!(!is_ready_at_once(receiver.async_recv_ref()));
    assert!(receiver.is_empty() && transmitter.remaining() == 1);

    transmitter.try_send(Number(1)).unwrap();
    assert!(!is_ready_at_once(transmitter.async_send(Number(2))));
    assert!(!is_ready_at_once(transmitter.async_send_ref()));
    assert_eq!(receiver.try_recv().unwrap(), Number(1));
    assert!(receiver.is_empty() && transmitter.remaining() == 1);

    // With something there it doesn't wait at all, so a cancelled one can't have taken it
    assert!(is_ready_at_once(transmitter.async_send(Number(3))));
    assert!(is_ready_at_once(receiver.async_recv()));
    assert!(receiver.is_empty() && transmitter.remaining() == 1);
}

/// Its slot is lost, whether it was to be sent or received. The others go on
#[test]
fn a_guard_that_is_forgotten_costs_only_its_slot() {
    let mut slots = slots();
    let mut channel = Channel::<3>::new(slots.each_mut());
    let (transmitter, receiver) = channel.split();
    core::mem::forget(transmitter.try_send_ref().unwrap());
    assert!(receiver.is_empty() && transmitter.remaining() == 2);
    transmitter.try_send(Number(1)).unwrap();
    core::mem::forget(receiver.try_recv_ref().unwrap());
    assert!(receiver.is_empty() && transmitter.remaining() == 1);
    for number in 2..5 {
        transmitter.try_send(Number(number)).unwrap();
        assert!(transmitter.is_full());
        assert_eq!(receiver.try_recv().unwrap(), Number(number));
    }
}

#[test]
fn nothing_is_lost_between_threads() {
    const NUMBERS: u32 = 100_000;
    must_end(|| {
        let mut slots = slots();
        let mut channel = Channel::<3>::new(slots.each_mut());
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
