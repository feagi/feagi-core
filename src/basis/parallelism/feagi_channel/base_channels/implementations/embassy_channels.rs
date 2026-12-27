//! Channels between Embassy tasks, also on different cores. They live in memory the program sets aside, so they need no heap

use crate::basis::parallelism::feagi_channel::base_channels::base_channels::{FeagiChannelReceiver, FeagiChannelTransmitter};
use crate::basis::parallelism::feagi_channel::base_channels::base_errors::{FeagiChannelReceiveError, FeagiChannelTransmitError};
use crate::basis::parallelism::feagi_channel::recycling::Recyclable;
use core::ops::{Deref, DerefMut};
use embassy_sync::blocking_mutex::raw::RawMutex;
use embassy_sync::channel::Channel;

/// Usually in a `StaticCell`, so that its ends can be given to tasks. `M` is the lock for its few steps at a time, between two cores
/// one that holds on both. It never reports `ChannelClosed`: whoever receives waits forever if the transmitter is gone
pub struct FeagiChannelEmbassy<'s, M: RawMutex, T, const CAPACITY: usize> {
    /// Only references to the slots go through the queues, the values stay where they are
    filled: Channel<M, &'s mut T, CAPACITY>,
    free: Channel<M, &'s mut T, CAPACITY>,
}

impl<'s, M: RawMutex, T, const CAPACITY: usize> FeagiChannelEmbassy<'s, M, T, CAPACITY> {
    /// What is in the slots is recycled before it is sent
    pub fn new(slots: [&'s mut T; CAPACITY]) -> Self {
        let free = Channel::new();
        for slot in slots {
            // Has room for all of them
            let _ = free.try_send(slot);
        }
        Self {
            filled: Channel::new(),
            free,
        }
    }

    /// Its only transmitter and receiver
    pub fn split(
        &mut self,
    ) -> (
        FeagiEmbassyTransmitter<'_, 's, M, T, CAPACITY>,
        FeagiEmbassyReceiver<'_, 's, M, T, CAPACITY>,
    ) {
        let channel = &*self;
        (FeagiEmbassyTransmitter { channel }, FeagiEmbassyReceiver { channel })
    }
}

/// A slot in its place. When dropped, one to send is sent, and a received one is free again. So values arrive in the order in which
/// their guards were dropped. One that is forgotten is lost for good
pub struct FeagiEmbassyGuard<'c, 's, M: RawMutex, T, const CAPACITY: usize> {
    /// None only once it was passed on, while the guard is dropped
    slot: Option<&'s mut T>,
    passes_on_to: &'c Channel<M, &'s mut T, CAPACITY>,
}

impl<M: RawMutex, T, const CAPACITY: usize> Drop for FeagiEmbassyGuard<'_, '_, M, T, CAPACITY> {
    fn drop(&mut self) {
        if let Some(slot) = self.slot.take() {
            let has_room = self.passes_on_to.try_send(slot).is_ok();
            debug_assert!(has_room, "there are more slots than places in a queue");
        }
    }
}

impl<M: RawMutex, T, const CAPACITY: usize> Deref for FeagiEmbassyGuard<'_, '_, M, T, CAPACITY> {
    type Target = T;

    fn deref(&self) -> &T {
        self.slot.as_deref().expect("the guard was dropped")
    }
}

impl<M: RawMutex, T, const CAPACITY: usize> DerefMut for FeagiEmbassyGuard<'_, '_, M, T, CAPACITY> {
    fn deref_mut(&mut self) -> &mut T {
        self.slot.as_deref_mut().expect("the guard was dropped")
    }
}

//region Transmitter

/// Tasks that wait for room at once wake each other until one gets it, which costs computing time. So do those that wait in a receiver
pub struct FeagiEmbassyTransmitter<'c, 's, M: RawMutex, T, const CAPACITY: usize> {
    channel: &'c FeagiChannelEmbassy<'s, M, T, CAPACITY>,
}

impl<'c, 's, M: RawMutex, T: Recyclable, const CAPACITY: usize> FeagiEmbassyTransmitter<'c, 's, M, T, CAPACITY> {
    fn recycled(&self, slot: &'s mut T) -> FeagiEmbassyGuard<'c, 's, M, T, CAPACITY> {
        slot.recycle_self();
        FeagiEmbassyGuard {
            slot: Some(slot),
            passes_on_to: &self.channel.filled,
        }
    }
}

impl<'s, M: RawMutex, T: Recyclable, const CAPACITY: usize> FeagiChannelTransmitter<T> for FeagiEmbassyTransmitter<'_, 's, M, T, CAPACITY> {
    type SendGuard<'a>
        = FeagiEmbassyGuard<'a, 's, M, T, CAPACITY>
    where
        Self: 'a;

    async fn async_send(&self, value: T) -> Result<(), FeagiChannelTransmitError> {
        *self.async_send_ref().await? = value;
        Ok(())
    }

    fn try_send(&self, value: T) -> Result<(), FeagiChannelTransmitError> {
        *self.try_send_ref()? = value;
        Ok(())
    }

    async fn async_send_ref(&self) -> Result<Self::SendGuard<'_>, FeagiChannelTransmitError> {
        let slot = self.channel.free.receive().await;
        Ok(self.recycled(slot))
    }

    fn try_send_ref(&self) -> Result<Self::SendGuard<'_>, FeagiChannelTransmitError> {
        let slot = self.channel.free.try_receive().map_err(|_| FeagiChannelTransmitError::ChannelFull)?;
        Ok(self.recycled(slot))
    }

    fn capacity(&self) -> usize {
        CAPACITY
    }

    fn remaining(&self) -> usize {
        self.channel.free.len()
    }

    fn len(&self) -> usize {
        self.channel.filled.len()
    }

    fn is_empty(&self) -> bool {
        self.channel.filled.is_empty()
    }

    fn is_full(&self) -> bool {
        self.channel.free.is_empty()
    }
}

//endregion

//region Receiver

pub struct FeagiEmbassyReceiver<'c, 's, M: RawMutex, T, const CAPACITY: usize> {
    channel: &'c FeagiChannelEmbassy<'s, M, T, CAPACITY>,
}

impl<'c, 's, M: RawMutex, T, const CAPACITY: usize> FeagiEmbassyReceiver<'c, 's, M, T, CAPACITY> {
    fn received(&self, slot: &'s mut T) -> FeagiEmbassyGuard<'c, 's, M, T, CAPACITY> {
        FeagiEmbassyGuard {
            slot: Some(slot),
            passes_on_to: &self.channel.free,
        }
    }
}

impl<'s, M: RawMutex, T: Recyclable, const CAPACITY: usize> FeagiChannelReceiver<T> for FeagiEmbassyReceiver<'_, 's, M, T, CAPACITY> {
    type RecvGuard<'a>
        = FeagiEmbassyGuard<'a, 's, M, T, CAPACITY>
    where
        Self: 'a;

    async fn async_recv(&self) -> Result<T, FeagiChannelReceiveError> {
        let mut value = self.async_recv_ref().await?;
        Ok(core::mem::replace(&mut *value, T::new_for_recycler()))
    }

    fn try_recv(&self) -> Result<T, FeagiChannelReceiveError> {
        let mut value = self.try_recv_ref()?;
        Ok(core::mem::replace(&mut *value, T::new_for_recycler()))
    }

    async fn async_recv_ref(&self) -> Result<Self::RecvGuard<'_>, FeagiChannelReceiveError> {
        let slot = self.channel.filled.receive().await;
        Ok(self.received(slot))
    }

    fn try_recv_ref(&self) -> Result<Self::RecvGuard<'_>, FeagiChannelReceiveError> {
        let slot = self.channel.filled.try_receive().map_err(|_| FeagiChannelReceiveError::ChannelEmpty)?;
        Ok(self.received(slot))
    }

    fn capacity(&self) -> usize {
        CAPACITY
    }

    fn remaining(&self) -> usize {
        self.channel.free.len()
    }

    fn len(&self) -> usize {
        self.channel.filled.len()
    }

    fn is_empty(&self) -> bool {
        self.channel.filled.is_empty()
    }

    fn is_full(&self) -> bool {
        self.channel.free.is_empty()
    }
}

//endregion
