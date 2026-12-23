//! Channels between Embassy tasks, also on different cores. They live in memory the program sets aside, so they need no heap

use crate::parallelism::feagi_channel::base_channels::base_channels::{FeagiChannelReceiver, FeagiChannelTransmitter};
use crate::parallelism::feagi_channel::base_channels::base_errors::{FeagiChannelReceiveError, FeagiChannelTransmitError};
use crate::parallelism::feagi_channel::recycling::Recyclable;
use core::cell::Cell;
use core::future::poll_fn;
use core::ops::{Deref, DerefMut};
use core::task::Poll;
use embassy_sync::blocking_mutex::raw::RawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::waitqueue::AtomicWaker;

/// Usually in a `StaticCell`, so that its ends can be given to tasks. `M` is the lock for its few steps at a time: between two cores
/// one that holds on both.
///
/// Unlike the other channels it is never reported as closed, as Embassy tasks don't end, and values are moved in and out of it. It
/// has no `FeagiChannelBuilder`, which makes channels out of nothing
pub struct FeagiChannelEmbassy<M: RawMutex, T, const CAPACITY: usize> {
    queue: Channel<M, T, CAPACITY>,
    /// Embassy only wakes a sender that found the queue full. Here one also waits for slots that are claimed
    slot_was_freed: AtomicWaker,
}

impl<M: RawMutex, T: Recyclable, const CAPACITY: usize> FeagiChannelEmbassy<M, T, CAPACITY> {
    pub const fn new() -> Self {
        Self {
            queue: Channel::new(),
            slot_was_freed: AtomicWaker::new(),
        }
    }

    /// Its only transmitter and receiver
    pub fn split(&mut self) -> (FeagiEmbassyTransmitter<'_, M, T, CAPACITY>, FeagiEmbassyReceiver<'_, M, T, CAPACITY>) {
        let channel = &*self;
        let claimed = Cell::new(0);
        (FeagiEmbassyTransmitter { channel, claimed }, FeagiEmbassyReceiver { channel })
    }
}

impl<M: RawMutex, T: Recyclable, const CAPACITY: usize> Default for FeagiChannelEmbassy<M, T, CAPACITY> {
    fn default() -> Self {
        Self::new()
    }
}

//region Transmitter

pub struct FeagiEmbassyTransmitter<'c, M: RawMutex, T: Recyclable, const CAPACITY: usize> {
    channel: &'c FeagiChannelEmbassy<M, T, CAPACITY>,
    /// Slots that are free, but kept for guards. As nothing else sends, what claimed one can always send
    claimed: Cell<usize>,
}

impl<M: RawMutex, T: Recyclable, const CAPACITY: usize> FeagiEmbassyTransmitter<'_, M, T, CAPACITY> {
    fn try_claim(&self) -> Result<(), FeagiChannelTransmitError> {
        if self.remaining() == 0 {
            return Err(FeagiChannelTransmitError::ChannelFull);
        }
        self.claimed.update(|claimed| claimed + 1);
        Ok(())
    }

    async fn claim(&self) {
        poll_fn(|context| {
            // Before looking, so that a slot freed in between isn't missed
            self.channel.slot_was_freed.register(context.waker());
            self.try_claim().map_or(Poll::Pending, Poll::Ready)
        })
        .await
    }

    fn send_claimed(&self, value: T) {
        self.claimed.update(|claimed| claimed - 1);
        let is_sent = self.channel.queue.try_send(value).is_ok();
        debug_assert!(is_sent, "a claimed slot was taken");
    }

    fn guard(&self) -> FeagiEmbassySendGuard<'_, M, T, CAPACITY> {
        FeagiEmbassySendGuard {
            transmitter: self,
            value: T::new_for_recycler(),
        }
    }
}

impl<M: RawMutex, T: Recyclable, const CAPACITY: usize> FeagiChannelTransmitter<T> for FeagiEmbassyTransmitter<'_, M, T, CAPACITY> {
    type SendGuard<'a>
        = FeagiEmbassySendGuard<'a, M, T, CAPACITY>
    where
        Self: 'a;

    async fn async_send(&self, value: T) -> Result<(), FeagiChannelTransmitError> {
        self.claim().await;
        self.send_claimed(value);
        Ok(())
    }

    fn try_send(&self, value: T) -> Result<(), FeagiChannelTransmitError> {
        self.try_claim()?;
        self.send_claimed(value);
        Ok(())
    }

    async fn async_send_ref(&self) -> Result<Self::SendGuard<'_>, FeagiChannelTransmitError> {
        self.claim().await;
        Ok(self.guard())
    }

    fn try_send_ref(&self) -> Result<Self::SendGuard<'_>, FeagiChannelTransmitError> {
        self.try_claim()?;
        Ok(self.guard())
    }

    fn capacity(&self) -> usize {
        CAPACITY
    }

    fn remaining(&self) -> usize {
        self.channel.queue.free_capacity() - self.claimed.get()
    }

    fn len(&self) -> usize {
        self.channel.queue.len()
    }

    fn is_empty(&self) -> bool {
        self.channel.queue.is_empty()
    }

    fn is_full(&self) -> bool {
        self.remaining() == 0
    }
}

/// Sends its value when it is dropped. One that is forgotten instead keeps its slot for good
pub struct FeagiEmbassySendGuard<'a, M: RawMutex, T: Recyclable, const CAPACITY: usize> {
    transmitter: &'a FeagiEmbassyTransmitter<'a, M, T, CAPACITY>,
    value: T,
}

impl<M: RawMutex, T: Recyclable, const CAPACITY: usize> Deref for FeagiEmbassySendGuard<'_, M, T, CAPACITY> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

impl<M: RawMutex, T: Recyclable, const CAPACITY: usize> DerefMut for FeagiEmbassySendGuard<'_, M, T, CAPACITY> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.value
    }
}

impl<M: RawMutex, T: Recyclable, const CAPACITY: usize> Drop for FeagiEmbassySendGuard<'_, M, T, CAPACITY> {
    fn drop(&mut self) {
        self.transmitter.send_claimed(core::mem::replace(&mut self.value, T::new_for_recycler()));
    }
}

//endregion

//region Receiver

pub struct FeagiEmbassyReceiver<'c, M: RawMutex, T: Recyclable, const CAPACITY: usize> {
    channel: &'c FeagiChannelEmbassy<M, T, CAPACITY>,
}

impl<M: RawMutex, T: Recyclable, const CAPACITY: usize> FeagiChannelReceiver<T> for FeagiEmbassyReceiver<'_, M, T, CAPACITY> {
    type RecvGuard<'a>
        = FeagiEmbassyRecvGuard<T>
    where
        Self: 'a;

    async fn async_recv(&self) -> Result<T, FeagiChannelReceiveError> {
        let value = self.channel.queue.receive().await;
        self.channel.slot_was_freed.wake();
        Ok(value)
    }

    fn try_recv(&self) -> Result<T, FeagiChannelReceiveError> {
        let value = self.channel.queue.try_receive().map_err(|_| FeagiChannelReceiveError::ChannelEmpty)?;
        self.channel.slot_was_freed.wake();
        Ok(value)
    }

    async fn async_recv_ref(&self) -> Result<Self::RecvGuard<'_>, FeagiChannelReceiveError> {
        self.async_recv().await.map(FeagiEmbassyRecvGuard)
    }

    fn try_recv_ref(&self) -> Result<Self::RecvGuard<'_>, FeagiChannelReceiveError> {
        self.try_recv().map(FeagiEmbassyRecvGuard)
    }

    fn capacity(&self) -> usize {
        CAPACITY
    }

    fn remaining(&self) -> usize {
        self.channel.queue.free_capacity()
    }

    fn len(&self) -> usize {
        self.channel.queue.len()
    }

    fn is_empty(&self) -> bool {
        self.channel.queue.is_empty()
    }

    fn is_full(&self) -> bool {
        self.channel.queue.is_full()
    }
}

/// Holds a value that was taken out of the channel, whose slot is free again
pub struct FeagiEmbassyRecvGuard<T>(T);

impl<T> Deref for FeagiEmbassyRecvGuard<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T> DerefMut for FeagiEmbassyRecvGuard<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.0
    }
}

//endregion
