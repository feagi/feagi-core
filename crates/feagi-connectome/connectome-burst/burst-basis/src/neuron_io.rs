//! Input into neurons from outside of the brain, such as from sensors, and the firing of chosen cortical areas
//! back out, such as to motors. What the neurons stand for is known by whatever is on the other end, not here

use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
#[cfg(feature = "alloc")]
use feagi_basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelBuilder;
#[cfg(feature = "alloc")]
use feagi_basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
#[cfg(feature = "alloc")]
use feagi_basis::parallelism::feagi_channel::recycling::Recyclable;

/// A neuron of a cortical area, and the potential it gets
#[derive(Debug, PartialEq)]
pub struct NeuronSignal<FIQ: FeagiIndexQuantization> {
    pub neuron: CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
    pub potential: f32,
}

impl<FIQ: FeagiIndexQuantization> Clone for NeuronSignal<FIQ> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<FIQ: FeagiIndexQuantization> Copy for NeuronSignal<FIQ> {}

/// How a burst engine lets bodies be connected to it. All of it happens between bursts, in place. An engine that
/// doesn't offer it leaves the functions as they are
pub trait BurstEngineNeuronIo<FIQ: FeagiIndexQuantization> {
    /// Adds to what neurons of an area start the next burst with, by the same rules as input through
    /// synapses: a potential of 0 is no input, and the model decides if a negative one counts. The same neuron
    /// given twice gets both. Changes nothing on an error
    fn add_neuron_input(
        &mut self,
        _area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        _input: &[NeuronSignal<FIQ>],
    ) -> Result<(), NeuronIoError> {
        Err(NeuronIoError::NotOffered)
    }

    /// Makes neurons of an area fire in the next burst, whatever their model says, and send this potential. It takes the
    /// place of the charge they had. A neuron something already forced for that burst stays as it is. Changes nothing on
    /// an error
    fn force_neurons_to_fire(
        &mut self,
        _area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        _neurons: &[NeuronSignal<FIQ>],
    ) -> Result<(), NeuronIoError> {
        Err(NeuronIoError::NotOffered)
    }

    /// Gives every neuron of an area that fired in the last burst
    // TODO the potential it fired with, which pictures and sound need. It is gone after the burst, so a burst has to
    //  keep it
    fn for_each_fired_neuron(
        &self,
        _area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        _read: impl FnMut(CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>),
    ) -> Result<(), NeuronIoError> {
        Err(NeuronIoError::NotOffered)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NeuronIoError {
    #[error("The burst engine can't be reached from outside")]
    NotOffered,
    #[error("The burst engine has no such cortical area")]
    UnknownArea,
    #[error("The cortical area has no such neuron")]
    UnknownNeuron,
    #[error("Neurons of this model can't be reached from outside")]
    UnsupportedNeuronModel,
}

//region Messages

/// What goes to the burst loop. All that waits at the start of a burst is used in it
#[cfg(feature = "alloc")]
pub struct BurstInput<FIQ: FeagiIndexQuantization> {
    /// Goes up with every message. [`BurstOutput::newest_input`] gives it back
    pub number: u32,
    pub output: BurstOutputChoice,
    /// Only means something with [`BurstOutputChoice::Watched`]
    pub watched: Vec<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>>,
    /// The signals of the areas follow each other in `signals`, in this order. An area replaces what came for it
    /// before and wasn't used yet
    pub areas: Vec<BurstInputArea<FIQ>>,
    pub signals: Vec<NeuronSignal<FIQ>>,
}

#[cfg(feature = "alloc")]
#[derive(Debug, Clone, Copy)]
pub struct BurstInputArea<FIQ: FeagiIndexQuantization> {
    pub area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub number_signals: usize,
    /// In a burst nothing new came for, the area gets the same once more
    pub is_held_for_a_burst: bool,
    /// The neurons fire in the next burst whatever their model says. If the burst loop is paused, that is the first one
    /// after it. Replaces nothing that came for the area
    pub is_forced: bool,
}

/// What the burst loop sends after every burst
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BurstOutputChoice {
    /// What it sent so far
    Unchanged,
    /// Nothing, as nobody is connected
    Nothing,
    /// A [`BurstOutput`] with the areas in [`BurstInput::watched`]. Also sent if there are none
    Watched,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BurstLoopState {
    /// A burst ran
    Running,
    /// No burst ran for a while, as the burst loop is paused
    Paused,
}

/// What comes from the burst loop
#[cfg(feature = "alloc")]
pub struct BurstOutput<FIQ: FeagiIndexQuantization> {
    pub state: BurstLoopState,
    /// Goes up with every burst and wraps around, so it only tells bursts apart
    pub burst: u32,
    /// The newest input that was used in this burst or before. 0 if there was none
    pub newest_input: u32,
    pub time_between_bursts: core::time::Duration,
    /// The chosen areas and how many of their neurons fired. Those follow each other in `fired`
    pub areas: Vec<(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, usize)>,
    pub fired: Vec<CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>>,
}

// Both keep their allocations between uses

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> Recyclable for BurstInput<FIQ> {
    fn new_for_recycler() -> Self {
        Self {
            number: 0,
            output: BurstOutputChoice::Unchanged,
            watched: Vec::new(),
            areas: Vec::new(),
            signals: Vec::new(),
        }
    }

    fn recycle_self(&mut self) {
        self.number = 0;
        self.output = BurstOutputChoice::Unchanged;
        self.watched.clear();
        self.areas.clear();
        self.signals.clear();
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> Recyclable for BurstOutput<FIQ> {
    fn new_for_recycler() -> Self {
        Self {
            state: BurstLoopState::Running,
            burst: 0,
            newest_input: 0,
            time_between_bursts: core::time::Duration::ZERO,
            areas: Vec::new(),
            fired: Vec::new(),
        }
    }

    fn recycle_self(&mut self) {
        self.areas.clear();
        self.fired.clear();
    }
}

//endregion

//region Channels

/// How many inputs can wait for a burst
#[cfg(feature = "alloc")]
pub const BURST_INPUT_CHANNEL_SLOTS: usize = 64;

/// How many outputs can wait to be read. When full, the output of a burst is skipped
#[cfg(feature = "alloc")]
pub const BURST_OUTPUT_CHANNEL_SLOTS: usize = 32;

#[cfg(feature = "alloc")]
pub type BurstInputTransmitter<FIQ> = <FeagiChannelAllocBuilder<BurstInput<FIQ>> as FeagiChannelBuilder<BurstInput<FIQ>>>::Transmitter;
#[cfg(feature = "alloc")]
pub type BurstInputReceiver<FIQ> = <FeagiChannelAllocBuilder<BurstInput<FIQ>> as FeagiChannelBuilder<BurstInput<FIQ>>>::Receiver;
#[cfg(feature = "alloc")]
pub type BurstOutputTransmitter<FIQ> = <FeagiChannelAllocBuilder<BurstOutput<FIQ>> as FeagiChannelBuilder<BurstOutput<FIQ>>>::Transmitter;
#[cfg(feature = "alloc")]
pub type BurstOutputReceiver<FIQ> = <FeagiChannelAllocBuilder<BurstOutput<FIQ>> as FeagiChannelBuilder<BurstOutput<FIQ>>>::Receiver;

/// The end a burst loop holds
#[cfg(feature = "alloc")]
pub struct BurstLoopNeuronIo<FIQ: FeagiIndexQuantization> {
    pub input: BurstInputReceiver<FIQ>,
    pub output: BurstOutputTransmitter<FIQ>,
}

/// The end of whatever connects bodies
#[cfg(feature = "alloc")]
pub struct PeripheralNeuronIo<FIQ: FeagiIndexQuantization> {
    pub input: BurstInputTransmitter<FIQ>,
    pub output: BurstOutputReceiver<FIQ>,
}

#[cfg(feature = "alloc")]
pub fn create_neuron_io_channels<FIQ: FeagiIndexQuantization>() -> (PeripheralNeuronIo<FIQ>, BurstLoopNeuronIo<FIQ>) {
    let (input_transmitter, input_receiver) = FeagiChannelAllocBuilder::create_channels(BURST_INPUT_CHANNEL_SLOTS);
    let (output_transmitter, output_receiver) = FeagiChannelAllocBuilder::create_channels(BURST_OUTPUT_CHANNEL_SLOTS);
    (
        PeripheralNeuronIo {
            input: input_transmitter,
            output: output_receiver,
        },
        BurstLoopNeuronIo {
            input: input_receiver,
            output: output_transmitter,
        },
    )
}

//endregion
