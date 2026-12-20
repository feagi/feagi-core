//! Modulators: signals that change how neurons, synapses, learning and memory act
//!
//! A modulator is a separate object that points at a driver area. When the driver fires in one
//! burst, the signal of the modulator acts in the next one. Once per burst, one short step
//! ([`step_modulators`]) combines the signals into the levels of every list. After that, everything
//! only reads them.
//!
//! A list is a set of modulators that one or more targets share: a mapping entry, the neurons of an
//! area, or a memory area. Each target holds the index of its list. Index 0 always holds `NONE`.
//!
//! Everything here is `Copy`, needs only `core` and no heap, and works on slices.

mod levels;
mod settings;
mod step;

use feagi_basis::create_wrapped_quantized_unsigned_integer;
use feagi_basis::quantization::quantizable::QuantizedUnsignedIntegerUnwrappedTrait;

pub use levels::{
    MappingModulation, MemoryForget, MemoryModulation, ModulatedStrength, ModulationLevels,
    NeuronModulation,
};
pub use settings::{
    ModulatorKind, ModulatorSettings, ModulatorSettingsError, ModulatorStrength, ModulatorTarget,
    ModulatorTiming,
};
pub use step::{
    check_subscriptions, refresh_levels, reset_modulators, step_modulators, DriverCommand, DriverFiring, LevelsMut,
    ModulatorState, Subscription, SubscriptionError,
};

create_wrapped_quantized_unsigned_integer!(
    /// Position of a modulator in the table of modulators
    pub ModulatorIndex
);

create_wrapped_quantized_unsigned_integer!(
    /// Which list of modulators a mapping entry uses. 0 is no modulators
    pub MappingModulationIndex
);

create_wrapped_quantized_unsigned_integer!(
    /// Which list of modulators the neurons of an area use. 0 is no modulators
    pub NeuronModulationIndex
);

create_wrapped_quantized_unsigned_integer!(
    /// Which list of modulators a memory area uses. 0 is no modulators
    pub MemoryModulationIndex
);

impl<Q: QuantizedUnsignedIntegerUnwrappedTrait> MappingModulationIndex<Q> {
    /// The list that holds no modulators
    pub const NONE: Self = Self::QUANT_ZERO;
}

impl<Q: QuantizedUnsignedIntegerUnwrappedTrait> NeuronModulationIndex<Q> {
    /// The list that holds no modulators
    pub const NONE: Self = Self::QUANT_ZERO;
}

impl<Q: QuantizedUnsignedIntegerUnwrappedTrait> MemoryModulationIndex<Q> {
    /// The list that holds no modulators
    pub const NONE: Self = Self::QUANT_ZERO;
}
