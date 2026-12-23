use burst_basis::connectome_editing::{ConnectomeEditEnum, ConnectomeEditError, ConnectomeEditResultantEnum};
use burst_basis::multi_engine::{EngineIndexingType};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_basis::parallelism::feagi_channel::recycling::Recyclable;
#[cfg(feature = "alloc")]
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::{FeagiRequesterAlloc, FeagiResponderAlloc};
use feagi_basis::target_frequency::TargetFrequency;



/// Makes requests of a NPU. Held by whatever edits the connectome
#[cfg(feature = "alloc")]
pub type ConnectomeRequester<FIQ, BEI> = FeagiRequesterAlloc<NeuralProcessingUnitRequest<FIQ, BEI>, NeuralProcessingUnitResultant<FIQ, BEI>>;

/// Answers the requests of `ConnectomeRequester`s. Held by the NPU worker
#[cfg(feature = "alloc")]
pub type ConnectomeResponder<FIQ, BEI> = FeagiResponderAlloc<NeuralProcessingUnitRequest<FIQ, BEI>, NeuralProcessingUnitResultant<FIQ, BEI>>;

/// Requests for a NPU. Sent over its connectome channel, not its worker command channel
pub enum NeuralProcessingUnitRequest<FIQ: FeagiIndexQuantization, BEI: EngineIndexingType> {
    /// Do nothing, no effect. Also the value of an unused channel slot
    Nothing,
    /// Set the rate the burst loop ticks at. Applies from the next tick
    BurstRate(TargetFrequency),
    /// Set the rate bursts send visualization at. Bursts never run faster than the burst rate, so
    /// a visualization rate above it means every burst sends visualization
    VisualizationRate(TargetFrequency),
    /// Stop bursting until resumed. While paused the worker only waits for and handles requests,
    /// so its requester can edit the connectome and update its own state before bursting continues
    Pause,
    /// Continue bursting after a pause
    Resume,
    /// Sends connectome edit a specific burst engine
    ConnectomeEdit(BEI, ConnectomeEditEnum<FIQ>),
    /// Drops the whole connectome, so that another brain can be loaded. Pauses like an edit. What waits as input and which areas are watched is
    /// forgotten
    Clear,
    
    // TODO vectorization
    /*
    #[cfg(feature = "alloc")]
    /// Sends connectome edits to burst engines in a batch for faster processing
    ConnectomeEdits(Vec<(BEI, ConnectomeEditEnum<FIQ>)>)
     */
}

/// Responses of a NPU
pub enum NeuralProcessingUnitResultant<FIQ: FeagiIndexQuantization, BEI: EngineIndexingType> {
    /// Nothing was done. Also the value of an unused channel slot
    Nothing,
    /// The burst rate was set
    BurstRate,
    /// The visualization rate was set
    VisualizationRate,
    /// Bursting is paused. Also the reply if it already was paused
    Paused,
    /// Bursting has resumed. Also the reply if it was already resumed
    Resumed,
    /// What a single connectome edit returned
    ConnectomeEdit(BEI, Result<ConnectomeEditResultantEnum<FIQ>, ConnectomeEditError<FIQ>>),
    /// The connectome is gone, and bursting is paused
    Cleared,
    /// This engine can't drop its connectome. Nothing changed
    CannotClear,
    // TODO Vectorization
    /*
    #[cfg(feature = "alloc")]
    /// What a batch of connectome edits returned. If any of them error, the batch will stop. 
    /// completed steps will and the errored step will return
    ConnectomeEdits(Result<Vec<ConnectomeEditResultantEnum<FIQ>>, ConnectomeEditError<FIQ>>), // TODO the offending burst engine index must return too!
     */
}

impl<FIQ: FeagiIndexQuantization, BEI: EngineIndexingType> Recyclable for NeuralProcessingUnitRequest<FIQ, BEI> {
    fn new_for_recycler() -> Self {
        Self::Nothing
    }

    fn recycle_self(&mut self) {
        *self = Self::Nothing;
    }
}

impl<FIQ: FeagiIndexQuantization, BEI: EngineIndexingType> Recyclable for NeuralProcessingUnitResultant<FIQ, BEI> {
    fn new_for_recycler() -> Self {
        Self::Nothing
    }

    fn recycle_self(&mut self) {
        *self = Self::Nothing;
    }
}
