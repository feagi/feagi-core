//! Read-only inspection of what memory areas hold, by range, with no pause or allocation. A memory is named by its never reused birth number,
//! not its slot

use crate::burst_basis::connectome_editing::MemoryAreaReport;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticDefinition;
use core::ops::Range;
use crate::basis::prelude::{QuantizedDecimalUnwrappedTrait, QuantizedUnsignedIntegerTrait};

/// The most slots of a memory area whose memories one reply holds
pub const MEMORIES_REPLY_CAPACITY: usize = 128;

/// The most neurons of the pattern of a memory in one reply
pub const MEMORY_NEURONS_REPLY_CAPACITY: usize = 256;

/// The most places whose learned links one reply holds
pub const MEMORY_LINKS_REPLY_CAPACITY: usize = 256;

/// What was asked of one memory, or why there is no answer
#[derive(Debug, Clone, PartialEq)]
pub enum MemoryAnswer<T> {
    Found(T),
    /// It expired, made room for another, or was cleared
    Forgotten,
    /// The area never gave this birth number to a memory
    NeverFormed,
    NotMemoryArea,
}

/// One memory, with its ages in bursts of its area
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryReport {
    pub birth_number: u32,
    /// How often its pattern came again after the burst that formed it. Not counted while learning is stopped
    pub recalls: u32,
    /// None if it was never recalled
    pub since_last_recall: Option<u32>,
    pub since_formed: u32,
    /// The bursts until it is forgotten if it is not recalled. None if it is long-term, which is never forgotten by age
    pub bursts_left: Option<u32>,
}

/// Asks for the memories in a range of the slots of a memory area
#[derive(Debug, Clone)]
pub struct ConnectomeEditQueryMemories<FIQ: FeagiIndexQuantization> {
    pub area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// At most [`MEMORIES_REPLY_CAPACITY`] of them
    pub slots: Range<FIQ::NeuronIndexCountQuant>,
}

/// The memories in a range of slots, in the order of their slots. A slot without a memory has no entry
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoriesInSlots {
    /// Of the same moment as the memories
    pub area: MemoryAreaReport,
    /// The area's own time in bursts, which wraps. It makes the ages in replies of different bursts comparable
    pub clock: u32,
    /// No slot from here on holds a memory
    pub places: u32,
    pub memories: heapless::Vec<MemoryReport, MEMORIES_REPLY_CAPACITY>,
}

/// None: there is no such area, or it is not a memory area
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectomeEditResultantQueryMemories(pub Option<MemoriesInSlots>);

/// Asks about one memory
#[derive(Debug, Clone, Copy)]
pub struct ConnectomeEditQueryMemory<FIQ: FeagiIndexQuantization> {
    pub area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub birth_number: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConnectomeEditResultantQueryMemory(pub MemoryAnswer<MemoryReport>);

/// Asks which neurons of one source fired in the pattern of a memory
#[derive(Debug, Clone)]
pub struct ConnectomeEditQueryMemoryNeurons<FIQ: FeagiIndexQuantization> {
    pub area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub birth_number: u32,
    pub source: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    /// Places among them, at most [`MEMORY_NEURONS_REPLY_CAPACITY`]. A fixed type: a neuron can have fired in several bursts, so their
    /// number has no quantization type
    pub neurons: Range<u32>,
}

/// A neuron that fired in the pattern of a memory. `N` counts neurons
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryPatternNeuron<N: QuantizedUnsignedIntegerTrait> {
    /// How many bursts before the last one of the pattern it fired
    pub bursts_before_last: u16,
    /// Its index in the source
    pub neuron: N,
}

/// The neurons in a range of places. Their order is not specified, and stays the same as long as the memory is there
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryNeuronsInRange<N: QuantizedUnsignedIntegerTrait> {
    /// How many places there are. 0 also if the memory is older than the input from this source
    pub places: u32,
    pub neurons: heapless::Vec<MemoryPatternNeuron<N>, MEMORY_NEURONS_REPLY_CAPACITY>,
}

/// None inside: the engine does not keep them for this source. It only does for a source with a twin, as it needs them to play the memory
/// back. Of any other it keeps a fingerprint, from which the neurons can't be told
#[derive(Debug, Clone, PartialEq)]
pub struct ConnectomeEditResultantQueryMemoryNeurons<FIQ: FeagiIndexQuantization>(
    pub MemoryAnswer<Option<MemoryNeuronsInRange<FIQ::NeuronIndexCountQuant>>>,
);

/// Which links of a memory are asked for, at most [`MEMORY_LINKS_REPLY_CAPACITY`] places
#[derive(Debug, Clone)]
pub enum MemoryLinkRange<FIQ: FeagiIndexQuantization> {
    /// From the memory to the other area, by their places among these links. Learning can add and free links between two bursts, which
    /// moves the places of others. `u32`, as the engine counts learned links: they are kept apart from the synapses a quantization numbers
    Outgoing(Range<u32>),
    /// To the memory, by the slots of the other area that hold the memories they come from. A memory has one link to another at the most
    Incoming(Range<FIQ::NeuronIndexCountQuant>),
}

/// Asks for the links of a memory in the learned mapping with one other area
#[derive(Debug, Clone)]
pub struct ConnectomeEditQueryMemoryLinks<FIQ: FeagiIndexQuantization> {
    pub area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub birth_number: u32,
    /// May be the area itself
    pub other: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub links: MemoryLinkRange<FIQ>,
}

/// What is at the other end of a link
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryLinkEnd<N: QuantizedUnsignedIntegerTrait> {
    /// A memory of a memory area, by birth number
    Memory(u32),
    /// A neuron of any other area, by its index in it
    Neuron(N),
}

/// `N` counts neurons, and `W` is the weight
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MemoryLink<N: QuantizedUnsignedIntegerTrait, W: QuantizedDecimalUnwrappedTrait> {
    pub other_end: MemoryLinkEnd<N>,
    pub weight: W,
}

/// The links in a range of places. A place without a link, or with one to a memory that is gone, has no entry
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MemoryLinksInRange<N: QuantizedUnsignedIntegerTrait, W: QuantizedDecimalUnwrappedTrait> {
    /// No place from here on has a link
    pub places: u32,
    pub links: heapless::Vec<MemoryLink<N, W>, MEMORY_LINKS_REPLY_CAPACITY>,
}

/// Links with the weights as the connectome holds them: one variant per quantization of the plastic synapse model
#[derive(Debug, Clone, PartialEq)]
pub enum MemoryLinksQuantEnum<N: QuantizedUnsignedIntegerTrait> {
    Float32(MemoryLinksInRange<N, <SMV2VPlasticFloat32Definition as SMV2VPlasticDefinition>::Weight>),
}

/// None inside: there is no learned mapping with the other area
#[derive(Debug, Clone, PartialEq)]
pub struct ConnectomeEditResultantQueryMemoryLinks<FIQ: FeagiIndexQuantization>(
    pub MemoryAnswer<Option<MemoryLinksQuantEnum<FIQ::NeuronIndexCountQuant>>>,
);
