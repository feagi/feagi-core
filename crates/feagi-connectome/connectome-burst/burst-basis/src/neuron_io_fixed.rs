//! What goes to and comes from a burst loop on a chip: the messages of `neuron_io` with room for a fixed number of areas and neurons,
//! which the program chooses. Charges aren't sent

use crate::neuron_io::{BurstInputArea, BurstLoopState, BurstOutputArea, BurstOutputChoice, NeuronSignal, WatchedArea};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
use feagi_basis::parallelism::feagi_channel::recycling::Recyclable;
use heapless::Vec;

/// See `BurstInput`
pub struct FixedBurstInput<FIQ: FeagiIndexQuantization, const AREAS: usize, const SIGNALS: usize> {
    /// Goes up with every message. [`FixedBurstOutput::newest_input`] gives it back
    pub number: u32,
    pub output: BurstOutputChoice,
    /// Only means something with [`BurstOutputChoice::Watched`]
    pub watched: Vec<WatchedArea<FIQ>, AREAS>,
    /// The signals of the areas follow each other in `signals`, in this order. An area replaces what came for it before and wasn't
    /// used yet
    pub areas: Vec<BurstInputArea<FIQ>, AREAS>,
    pub signals: Vec<NeuronSignal<FIQ>, SIGNALS>,
}

/// See `BurstOutput`. Comes after every burst, also if no area is watched. So whatever moves a body can stop it when none comes for a
/// while
pub struct FixedBurstOutput<FIQ: FeagiIndexQuantization, const AREAS: usize, const FIRED: usize> {
    pub state: BurstLoopState,
    /// Goes up with every burst and wraps around, so it only tells bursts apart
    pub burst: u32,
    /// The newest input that was used in this burst or before. 0 if there was none
    pub newest_input: u32,
    pub time_between_bursts: core::time::Duration,
    /// The neurons of the areas follow each other in `fired`, in this order
    pub areas: Vec<BurstOutputArea<FIQ>, AREAS>,
    pub fired: Vec<CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>, FIRED>,
    /// If more neurons fired than there was room for, or input came for more areas at once than there was room for
    pub is_incomplete: bool,
}

impl<FIQ: FeagiIndexQuantization, const AREAS: usize, const SIGNALS: usize> Recyclable for FixedBurstInput<FIQ, AREAS, SIGNALS> {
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
        *self = Self::new_for_recycler();
    }
}

impl<FIQ: FeagiIndexQuantization, const AREAS: usize, const FIRED: usize> Recyclable for FixedBurstOutput<FIQ, AREAS, FIRED> {
    fn new_for_recycler() -> Self {
        Self {
            state: BurstLoopState::Running,
            burst: 0,
            newest_input: 0,
            time_between_bursts: core::time::Duration::ZERO,
            areas: Vec::new(),
            fired: Vec::new(),
            is_incomplete: false,
        }
    }

    fn recycle_self(&mut self) {
        *self = Self::new_for_recycler();
    }
}
