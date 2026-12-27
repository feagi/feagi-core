#[cfg(feature = "alloc")]
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
#[cfg(feature = "alloc")]
use crate::connectome_basis::visualization::BurstVisualizationData;
#[cfg(feature = "alloc")]
use crate::basis::parallelism::feagi_channel::base_channels::base_channels::{FeagiChannelBuilder, FeagiChannelTransmitter};
#[cfg(feature = "alloc")]
use crate::basis::parallelism::feagi_channel::base_channels::base_errors::FeagiChannelTransmitError;
#[cfg(feature = "alloc")]
use crate::basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;

/// Used by a burst engine to indicate visualization support. Only a marker; it never crosses
/// threads itself, but its transmitter is moved into whatever worker runs the engine
pub trait BurstEngineVisualizationSupport {
    /// True if visualization is supported
    const VISUALIZATION_SUPPORTED: bool;

    /// Define the transmitter to use (or none if no visualization)
    type VisualizationTransmitter: Send + 'static;
}

/// No visualization support possible on this burst engine

impl BurstEngineVisualizationSupport for () {
    const VISUALIZATION_SUPPORTED: bool = false;
    type VisualizationTransmitter = ();
}

/// How a burst engine that outputs [`BurstVisualizationData`] sends it, whichever visualization support
/// it is given
#[cfg(feature = "alloc")]
pub trait BurstEngineVisualizationWriter<FIQ: FeagiIndexQuantization>: BurstEngineVisualizationSupport {
    /// Has `write` fill in a channel slot, then sends it. The slot may still hold older visualization,
    /// so everything must be overwritten. Never waits: without visualization support, a free slot, or
    /// anything listening, `write` isn't called. Says why it wasn't: `ChannelFull` is a skipped visualization,
    /// `ChannelClosed` means nobody is watching. Without visualization support it is always `Ok(())`
    fn try_write_visualization(
        transmitter: &Self::VisualizationTransmitter,
        write: impl FnOnce(&mut BurstVisualizationData<FIQ>),
    ) -> Result<(), FeagiChannelTransmitError>;
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> BurstEngineVisualizationWriter<FIQ> for () {
    fn try_write_visualization(_transmitter: &(), _write: impl FnOnce(&mut BurstVisualizationData<FIQ>)) -> Result<(), FeagiChannelTransmitError> {
        Ok(())
    }
}

/// Full visualization features are supported by this burst engine
#[cfg(feature = "alloc")]
#[derive(Default)]
pub struct BurstEngineVisualizationFull<FIQ, Tx>
where
    FIQ: FeagiIndexQuantization,
    Tx: FeagiChannelTransmitter<BurstVisualizationData<FIQ>>
{
    _p: core::marker::PhantomData<fn() -> (FIQ, Tx)>
}


#[cfg(feature = "alloc")]
impl<FIQ, Tx> BurstEngineVisualizationSupport for BurstEngineVisualizationFull<FIQ, Tx>
where
    FIQ: FeagiIndexQuantization,
    Tx: FeagiChannelTransmitter<BurstVisualizationData<FIQ>> + Send + 'static
{
    const VISUALIZATION_SUPPORTED: bool = true;
    type VisualizationTransmitter = Tx;
}

#[cfg(feature = "alloc")]
impl<FIQ, Tx> BurstEngineVisualizationWriter<FIQ> for BurstEngineVisualizationFull<FIQ, Tx>
where
    FIQ: FeagiIndexQuantization,
    Tx: FeagiChannelTransmitter<BurstVisualizationData<FIQ>> + Send + 'static
{
    fn try_write_visualization(transmitter: &Tx, write: impl FnOnce(&mut BurstVisualizationData<FIQ>)) -> Result<(), FeagiChannelTransmitError> {
        // Sent once the slot is dropped
        let mut slot = transmitter.try_send_ref()?;
        write(&mut slot);
        Ok(())
    }
}

#[cfg(feature = "alloc")]
/// Sending half of the visualization channel, owned by the burst engine
pub type AllocVisualizationTransmitter<FIQ> =
<FeagiChannelAllocBuilder<BurstVisualizationData<FIQ>> as FeagiChannelBuilder<BurstVisualizationData<FIQ>>>::Transmitter;

#[cfg(feature = "alloc")]
/// Receiving half of the visualization channel, for whatever listens to the burst engine's
/// visualization
pub type AllocVisualizationReceiver<FIQ> =
<FeagiChannelAllocBuilder<BurstVisualizationData<FIQ>> as FeagiChannelBuilder<BurstVisualizationData<FIQ>>>::Receiver;


// NOTE: Actual Visualization Data lives on `connectome-basis` intentionally! This is because
// clients need to be able to parse it and thus need access to it, and we don't want to require
// clients to import all of the connectome burst system in order to access it!
