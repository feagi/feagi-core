//! What is kept of a memory neuron and of its area
//!
//! The rules of their life (created for a new pattern, grown when seen again, long-term, expired or removed to make room) belong
//! to each burst engine.
use crate::neuron_models::neuron_models::memory_fire_hashing::pattern::PatternId;
use crate::neuron_models::neuron_models::memory_fire_hashing::{wrapped, NMMemoryFireHashingTrait};
use feagi_basis::quantization::quantizable::{DataValueQuantizationError, QuantizedDecimalTrait, QuantizedDecimalUnwrappedTrait};
use serde::{Deserialize, Serialize};

/// A lifespan, a growth or a long-term threshold at the quantization of `To`. An error if it is above what `To` counts exactly
pub(super) fn requantize_lifespan<NM: NMMemoryFireHashingTrait, To: NMMemoryFireHashingTrait>(
    lifespan: wrapped::Period<NM::Period>,
) -> Result<wrapped::Period<To::Period>, DataValueQuantizationError> {
    if lifespan.quant_to_f64() > <To::Period as QuantizedDecimalUnwrappedTrait>::MAX_CONSECUTIVE_INTEGER.quant_to_f64() {
        return Err(DataValueQuantizationError::QuantizationOutOfRange);
    }
    lifespan.try_to_quantization()
}

/// The state of a slot
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryNeuronState {
    /// The slot holds no neuron
    #[default]
    Free,
    /// Loses 1 of its lifespan in every burst it isn't matched
    ShortTerm,
    /// Stays until it is removed to make room, or by request
    LongTerm,
}

/// A memory neuron: what is saved with the brain. 40 bytes with `f32` lifespans. Charge and refractory time for recall come with the neuron
/// model, not here
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(bound = "")] // only the number types of `NM` are written
pub struct MemoryNeuron<NM: NMMemoryFireHashingTrait> {
    /// The pattern the neuron stands for
    pub pattern: PatternId,
    /// Counts up per area and is never reused, so it tells a neuron from an earlier one in the same slot
    pub birth_number: u32,
    /// Bursts left before it expires. Frozen once long-term
    pub lifespan: wrapped::Period<NM::Period>,
    /// The area's clock when the pattern was last seen
    pub last_match: u32,
    /// How often its pattern was seen, counting the first time
    pub matches: u32,
    /// The area's clock at creation
    pub created: u32,
    /// Added to the lifespan at each match, as set when the neuron was created, like the old core
    pub lifespan_growth: wrapped::Period<NM::Period>,
    /// The lifespan it started with. Needed by memory.forget
    pub initial_lifespan: wrapped::Period<NM::Period>,
    pub state: MemoryNeuronState,
    /// Bit 0: fires in this burst. Bit `n`: in `n` bursts. Moves down once per burst
    pub due_fires: u8,
}

impl<NM: NMMemoryFireHashingTrait> Default for MemoryNeuron<NM> {
    /// A slot without a neuron
    fn default() -> Self {
        Self {
            pattern: PatternId::default(),
            birth_number: 0,
            lifespan: wrapped::Period::QUANT_ZERO,
            last_match: 0,
            matches: 0,
            created: 0,
            lifespan_growth: wrapped::Period::QUANT_ZERO,
            initial_lifespan: wrapped::Period::QUANT_ZERO,
            state: MemoryNeuronState::Free,
            due_fires: 0,
        }
    }
}

impl<NM: NMMemoryFireHashingTrait> MemoryNeuron<NM> {
    /// Converts to the quantization of `To`. Returns an error if a lifespan is above what `To` counts
    pub fn requantize<To: NMMemoryFireHashingTrait>(&self) -> Result<MemoryNeuron<To>, DataValueQuantizationError> {
        Ok(MemoryNeuron {
            pattern: self.pattern,
            birth_number: self.birth_number,
            lifespan: requantize_lifespan::<NM, To>(self.lifespan)?,
            last_match: self.last_match,
            matches: self.matches,
            created: self.created,
            lifespan_growth: requantize_lifespan::<NM, To>(self.lifespan_growth)?,
            initial_lifespan: requantize_lifespan::<NM, To>(self.initial_lifespan)?,
            state: self.state,
            due_fires: self.due_fires,
        })
    }

    /// True if the slot holds a neuron
    pub const fn is_in_use(&self) -> bool {
        !matches!(self.state, MemoryNeuronState::Free)
    }

    /// True if the neuron is long-term
    pub const fn is_long_term(&self) -> bool {
        matches!(self.state, MemoryNeuronState::LongTerm)
    }

    /// False if the neuron was created in `burst` (a clock value of the area) or in one of the 65,535 bursts after it, which is as far as
    /// a window can reach back. A neuron may only replay fires from after its creation: the slot may have held another neuron when the
    /// fire happened. Asks for "recently created" rather than "older", as a long-term neuron can live for more
    /// bursts than half the clock holds
    pub const fn was_created_before(&self, burst: u32) -> bool {
        self.created.wrapping_sub(burst) > u16::MAX as u32
    }
}

/// What the area decides on, and what only the step changes. Not a defaults struct: the old core's defaults (20, 3 and 100) belong to
/// the converter
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MemorySettings<NM: NMMemoryFireHashingTrait> {
    /// The lifespan of a new neuron
    pub initial_lifespan: wrapped::Period<NM::Period>,
    /// What a match adds to the lifespan of a short-term neuron, taken over by the neuron when it is created
    pub lifespan_growth: wrapped::Period<NM::Period>,
    /// A short-term neuron with at least this lifespan becomes long-term
    pub longterm_threshold: wrapped::Period<NM::Period>,
    /// The most neurons the area may hold. None: as many as there are slots
    pub most_neurons: Option<NM::NeuronCount>,
    /// If false, a full area drops the new pattern. If true it removes one neuron
    pub makes_room: bool,
}

/// Counters of an area, next to the slots. Everything but the totals could be found from the slots (see `rebuild`), but a rebuild doesn't
/// know the clock or the birth numbers. The totals stop at the highest value instead of starting over
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryCounters {
    /// The birth number the next new neuron gets
    pub next_birth_number: u32,
    /// Steps taken, which is the area's own time. Wraps
    pub clock: u32,
    /// Neurons in the area
    pub in_use: u32,
    /// Long-term neurons
    pub long_term: u32,
    /// Entries in the list of short-term slots
    pub short_term_listed: u32,
    /// No slot below this is free
    pub lowest_free_slot: u32,
    /// Every slot from here on is free: the highest slot ever in use, plus 1
    pub slots_high_water: u32,
    /// Neurons removed to make room, in total
    pub evicted: u32,
    /// New patterns dropped because there was no room, in total
    pub no_room: u32,
    /// New patterns dropped because the area was frozen or formation was blocked, in total
    pub blocked: u32,
    /// Known patterns seen, in total
    pub matched: u32,
}
