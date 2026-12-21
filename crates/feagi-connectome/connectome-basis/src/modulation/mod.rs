//! Modulators: signals that change how neurons, synapses, learning and memory act
//!
//! A modulator is a separate object that watches a driver area. When the driver fires in one
//! burst, the signal of the modulator acts from the next one on, for a set number of bursts. Then
//! the modulator pauses, and after that the next fire starts it again. Fires in between count for
//! nothing, and the modulator never tells its driver anything.
//!
//! Once per burst the engine works out the signal of every modulator. After that, everything only
//! reads them. How it does that is up to the engine. Here is what all of them store.
//!
//! A list is a set of modulators that one or more targets share: a mapping entry, the neurons of an
//! area, or a memory area. Each target holds the index of its list, and goes through it where it
//! needs the signals. List 0 holds no modulators.
//!
//! Everything here is `Copy`, needs only `core` and no heap.

mod firing;
mod settings;
mod state;
mod strength;

use feagi_basis::create_wrapped_quantized_unsigned_integer;
use feagi_basis::quantization::quantizable::QuantizedUnsignedIntegerUnwrappedTrait;

pub use firing::FiringFactors;
pub use settings::{
    ModulatorKind, ModulatorSettings, ModulatorSettingsError, ModulatorStrength, ModulatorTarget,
    ModulatorTiming,
};
pub use state::ModulatorState;
pub use strength::ModulatedStrength;

create_wrapped_quantized_unsigned_integer!(
    /// Position of a modulator in the table of modulators
    pub ModulatorIndex
);

create_wrapped_quantized_unsigned_integer!(
    /// Which list of modulators a target uses. 0 is no modulators
    pub ModulatorListIndex
);

impl<Q: QuantizedUnsignedIntegerUnwrappedTrait> ModulatorListIndex<Q> {
    /// The list that holds no modulators
    pub const NONE: Self = Self::QUANT_ZERO;
}
