//! Modulators: a driver area fire starts a signal in the next burst for a set number of bursts, then a pause; fires in between are ignored.
//! Targets share lists of modulators by list index; list 0 is empty. Everything is `Copy`, `core` only, no heap.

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
