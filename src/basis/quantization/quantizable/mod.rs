//! This module defines various quantizable structs with shared traits.
//! Quantization is the act of representing the same information with varying amounts of bits,
//! with there being a tradeoff between memory usage and precision/representable range.

mod base_traits;
mod data_value_quantization_error;
mod decimal;
mod quantization_level_packing;
mod signed_integer;
mod signed_percentage;
mod unsigned_integer;
mod unsigned_percentage;

pub use data_value_quantization_error::DataValueQuantizationError;

pub use base_traits::QuantizedElementBase;
pub use decimal::{
    DecimalEnum, DecimalQuantizationLevel, QuantizedDecimalTrait, QuantizedDecimalUnwrappedTrait, QuantizedDecimalWrappedTrait,
    WrappedQuantizedDecimalEnum,
};
pub use quantization_level_packing::QuantizationLevelPacking;
pub use signed_integer::{
    QuantizedSignedIntegerTrait, QuantizedSignedIntegerUnwrappedTrait, QuantizedSignedIntegerWrappedTrait, SignedIntegerEnum,
    SignedIntegerQuantizationLevel, WrappedQuantizedSignedIntegerEnum,
};
pub use signed_percentage::{
    PercentageSigned, QuantizedSignedPercentageTrait, QuantizedSignedPercentageUnwrappedTrait, QuantizedSignedPercentageWrappedTrait,
};
pub use unsigned_integer::{
    QuantizedUnsignedIntegerTrait, QuantizedUnsignedIntegerUnwrappedTrait, QuantizedUnsignedIntegerWrappedTrait, UnsignedIntegerEnum,
    UnsignedIntegerQuantizationLevel, WrappedQuantizedUnsignedIntegerEnum,
};
pub use unsigned_percentage::{
    PercentageUnsigned, QuantizedUnsignedPercentageTrait, QuantizedUnsignedPercentageUnwrappedTrait, QuantizedUnsignedPercentageWrappedTrait,
};

pub(crate) use decimal::create_wrapped_quantized_decimal;
pub(crate) use signed_integer::create_wrapped_quantized_signed_integer;
pub(crate) use signed_percentage::create_wrapped_percentage_signed;
pub(crate) use unsigned_integer::create_wrapped_quantized_unsigned_integer;
pub(crate) use unsigned_percentage::create_wrapped_percentage_unsigned;
