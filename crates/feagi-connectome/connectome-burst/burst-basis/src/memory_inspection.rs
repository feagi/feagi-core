//! Looking at the memories of a memory area one by one: what each is, what it saw, and what it is linked to. Nothing here changes anything,
//! so bursting does not pause for it. A memory is named by its birth number, which is never given to another one, and never by its slot,
//! which is. Every answer is a page of a fixed size, so it needs no allocation

use crate::connectome_editing::MemoryAreaReport;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::quantization_levels::FeagiIndexQuantization;

/// The most entries in one answer: memories, neurons or links
pub const MOST_PER_MEMORY_PAGE: usize = 32;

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

/// Asks what a memory area holds, with a page of its memories: the one recalled or formed most recently first. An area recalls or forms one
/// memory per burst at the most, so no two have the same place
#[derive(Debug, Clone, Copy)]
pub struct ConnectomeEditQueryMemories<FIQ: FeagiIndexQuantization> {
    pub area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub skip: u32,
    /// At most `MOST_PER_MEMORY_PAGE` are given
    pub most: u32,
}

/// The counts are of the same moment as the page
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoriesPage {
    pub area: MemoryAreaReport,
    pub memories: heapless::Vec<MemoryReport, MOST_PER_MEMORY_PAGE>,
}

/// None: there is no such area, or it is not a memory area
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectomeEditResultantQueryMemories(pub Option<MemoriesPage>);

/// Asks about one memory
#[derive(Debug, Clone, Copy)]
pub struct ConnectomeEditQueryMemory<FIQ: FeagiIndexQuantization> {
    pub area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub birth_number: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConnectomeEditResultantQueryMemory(pub MemoryAnswer<MemoryReport>);

/// Asks which neurons of one source fired in the pattern of a memory
#[derive(Debug, Clone, Copy)]
pub struct ConnectomeEditQueryMemoryNeurons<FIQ: FeagiIndexQuantization> {
    pub area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub birth_number: u32,
    pub source: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub skip: u32,
}

/// A neuron that fired in the pattern of a memory
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryPatternNeuron {
    /// How many bursts before the last one of the pattern it fired
    pub bursts_before_last: u16,
    /// Its index in the source
    pub neuron: u32,
}

/// The earliest burst first, and the lowest neuron first in a burst
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryNeuronsPage {
    /// All of them, not only those of the page. 0 also if the memory is older than the input from this source
    pub total: u32,
    pub neurons: heapless::Vec<MemoryPatternNeuron, MOST_PER_MEMORY_PAGE>,
}

/// None inside: the engine does not keep them for this source. It only does for a source with a twin, as it needs them to play the memory
/// back. Of any other it keeps a fingerprint, from which the neurons can't be told
#[derive(Debug, Clone, PartialEq)]
pub struct ConnectomeEditResultantQueryMemoryNeurons(pub MemoryAnswer<Option<MemoryNeuronsPage>>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryLinkDirection {
    /// From the memory to the other area
    Outgoing,
    /// From the memories of the other area to the memory
    Incoming,
}

/// Asks for the links of a memory in the learned mapping with one other area
#[derive(Debug, Clone, Copy)]
pub struct ConnectomeEditQueryMemoryLinks<FIQ: FeagiIndexQuantization> {
    pub area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub birth_number: u32,
    /// May be the area itself
    pub other: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub direction: MemoryLinkDirection,
    pub skip: u32,
}

/// What is at the other end of a link
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryLinkEnd {
    /// A memory of a memory area, by birth number
    Memory(u32),
    /// A neuron of any other area, by its index in it
    Neuron(u32),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MemoryLink {
    pub other_end: MemoryLinkEnd,
    pub weight: f32,
}

/// The strongest link first
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MemoryLinksPage {
    /// All of them, not only those of the page. A link to a memory that is gone is not counted
    pub total: u32,
    pub links: heapless::Vec<MemoryLink, MOST_PER_MEMORY_PAGE>,
}

/// Empty also if there is no learned mapping with the other area
#[derive(Debug, Clone, PartialEq)]
pub struct ConnectomeEditResultantQueryMemoryLinks(pub MemoryAnswer<MemoryLinksPage>);
