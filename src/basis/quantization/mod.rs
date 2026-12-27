/// Easy Import
pub mod prelude {
    pub use crate::basis::quantization::quantizable::{
        QuantizedDecimalTrait, QuantizedDecimalUnwrappedTrait, QuantizedElementBase, QuantizedSignedIntegerTrait,
        QuantizedSignedIntegerUnwrappedTrait, QuantizedUnsignedIntegerTrait, QuantizedUnsignedIntegerUnwrappedTrait,
    };

    pub(in crate::basis) use super::{
        create_wrapped_percentage_unsigned, create_wrapped_quantized_decimal, create_wrapped_quantized_signed_integer,
        create_wrapped_quantized_unsigned_integer,
    };
}

/// Quantizable base elements
pub mod quantizable;


pub use quantization_error::QuantizationError;

mod quantization_error;

pub(crate) use quantizable::create_wrapped_quantized_decimal;
pub(crate) use quantizable::create_wrapped_quantized_signed_integer;
pub(crate) use quantizable::create_wrapped_percentage_signed;
pub(crate) use quantizable::create_wrapped_quantized_unsigned_integer;
pub(crate) use quantizable::create_wrapped_percentage_unsigned;
