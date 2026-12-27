use crate::basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelReceiver;
use crate::basis::parallelism::feagi_channel::recycling::Recyclable;

/// A channel the zenoh worker publishes everything from, given to it when it is built. Meant for data
/// where only the latest matters: when several items are waiting only the newest is published, and items
/// are dropped if the network can't keep up
pub struct ZenohPublishedStream {
    pub(super) key: String,
    /// Empties the channel, giving the payload of the newest item if there was any
    pub(super) take_newest: Box<dyn FnMut() -> Option<Vec<u8>> + Send>,
}

impl ZenohPublishedStream {
    /// Publishes what `receiver` gets on `key`, as the payload `encode` makes of it
    pub fn new<T, Receiver>(key: String, receiver: Receiver, encode: impl Fn(&T) -> Vec<u8> + Send + 'static) -> Self
    where
        T: Recyclable + 'static,
        Receiver: FeagiChannelReceiver<T> + Send + 'static,
    {
        let take_newest = move || {
            let mut newest = None;
            // Fails once empty, or if whatever sends is gone
            while let Ok(item) = receiver.try_recv_ref() {
                newest = Some(encode(&item));
            }
            newest
        };
        Self { key, take_newest: Box::new(take_newest) }
    }
}
