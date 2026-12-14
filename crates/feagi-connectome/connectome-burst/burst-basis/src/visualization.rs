#[cfg(feature = "alloc")]
use connectome_basis::quantization_levels::FeagiIndexQuantization;
#[cfg(feature = "alloc")]
use connectome_basis::visualization::BurstVisualizationData;
#[cfg(feature = "alloc")]
use feagi_basis::parallelism::feagi_channel::base_channels::base_channels::{FeagiChannelBuilder, FeagiChannelTransmitter};
#[cfg(feature = "alloc")]
use feagi_basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;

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
