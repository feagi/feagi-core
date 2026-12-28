//! What fired in the past bursts of an area, for tools. An engine keeps it only for areas that were asked for, never saves it, and nothing
//! a burst reads depends on it. An age is how many bursts ago: 1 is the burst that ran last. Ages are counted from the burst an answer names,
//! so that the next request reads the same bursts although more have run

use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use core::num::NonZeroU32;
use core::ops::Range;
use crate::basis::BurstIndex;

/// The most fired neurons in one answer
pub const MOST_FIRES_PER_ANSWER: usize = 256;

/// What becomes of the record of an area
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FireRecordingChange {
    /// Holds this many bursts, or as many as there is room for, and keeps the newest of what it held
    Keep(NonZeroU32),
    /// Holds at least this many bursts, or as many as there is room for. A longer record stays as it is
    Grow(NonZeroU32),
    /// Records no longer, and frees what was held
    Drop,
}

/// Starts, resizes or ends the record of an area
#[derive(Debug, Clone, Copy)]
pub struct ConnectomeEditSetFireRecording<FIQ: FeagiIndexQuantization> {
    pub area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub change: FireRecordingChange,
}

/// How many bursts the record holds room for now. None if there is no record: it was dropped, there is no such area, or there is no room
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectomeEditResultantSetFireRecording(pub Option<u32>);

/// Copies a range of every record, so that the queries that follow read the same bursts although more run. A hold replaces the copy before
#[derive(Debug, Clone)]
pub struct ConnectomeEditHoldFireRecords {
    /// The burst the ages are counted from, as an earlier answer named it. None for now
    pub at: Option<BurstIndex>,
    /// All the ages that are wanted
    pub ages: Range<u32>,
    /// The most of them copied for each area, of those its record holds
    pub most: u32,
    /// Copies from the highest age down, so from the oldest burst on, instead of from the lowest up
    pub is_oldest_first: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectomeEditResultantHoldFireRecords {
    /// The burst the ages of the copy are counted from, which a query names to read it
    pub at: BurstIndex,
}

/// Asks what fired in an area in a range of ages
#[derive(Debug, Clone)]
pub struct ConnectomeEditQueryFireRecord<FIQ: FeagiIndexQuantization> {
    pub area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// The burst of the held copy to read, as the hold named it. None asks what the record holds now, and names no fires
    pub at: Option<BurstIndex>,
    pub ages: Range<u32>,
    /// Goes from the highest age down, so from the oldest burst on
    pub is_oldest_first: bool,
    /// Neurons of the first burst walked that are passed over, as `reached` of an earlier answer gave
    pub from_neuron: FIQ::NeuronIndexCountQuant,
}

/// Which ages a record, or the copy of one, can answer
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FireRecordExtent {
    /// The bursts it has room for
    pub window: u32,
    /// The lowest age it can answer, counted from `at`
    pub first: u32,
    /// The highest age it can answer. Below `first` if it can answer none
    pub held: u32,
    /// Of a copy: whether the record held wanted ages of this area that the copy leaves out
    pub is_cut: bool,
}

/// Who fired, as age and neuron, burst after burst in the order walked
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FiredInBursts<FIQ: FeagiIndexQuantization> {
    Neurons(heapless::Vec<(u32, FIQ::NeuronIndexCountQuant), MOST_FIRES_PER_ANSWER>),
    /// Of a memory area: the birth numbers of the memories that fired. One that was gone when the copy was made is left out
    Memories(heapless::Vec<(u32, u32), MOST_FIRES_PER_ANSWER>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectomeEditResultantQueryFireRecord<FIQ: FeagiIndexQuantization> {
    /// The burst the ages are counted from
    pub at: BurstIndex,
    /// None for an area without a record, or without a copy of it at `at`
    pub record: Option<FireRecordExtent>,
    pub fired: FiredInBursts<FIQ>,
    /// Where the walk stopped before the end of the range, as age and neuron to go on from. None if the whole range is answered
    pub reached: Option<(u32, FIQ::NeuronIndexCountQuant)>,
}
