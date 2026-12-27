//! Values that hold some sort of decimal (float) value. Note that yes, different hardwares support
//! different values types

// TODO Equal check with epsilon

use crate::basis::quantization::prelude::{QuantizedSignedIntegerTrait, QuantizedUnsignedIntegerTrait};
use crate::basis::quantization::quantizable::base_traits::sealed::QuantizedUnwrappedSeal;
use crate::basis::quantization::quantizable::data_value_quantization_error::DataValueQuantizationError;
use crate::basis::quantization::quantizable::quantization_level_packing::QuantizationLevelPacking;
use crate::basis::quantization::quantizable::{PercentageUnsigned, QuantizedElementBase, QuantizedUnsignedPercentageTrait};
use half::{bf16, f16};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Represents a value that is represented as a decimal number, main backbone for computations
#[repr(u8)]
#[derive(Clone, Copy, Debug, Hash, PartialEq, Serialize, Deserialize)]
pub enum DecimalQuantizationLevel {
    F16 = 0,
    BF16 = 1,
    F32 = 2,
    F64 = 3,
    StorageF8 = 4,
    // We can support a max of 16 quants
}

impl Into<u8> for DecimalQuantizationLevel {
    fn into(self) -> u8 {
        self as u8
    }
}

impl TryFrom<u8> for DecimalQuantizationLevel {
    type Error = ();

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(DecimalQuantizationLevel::F16),
            1 => Ok(DecimalQuantizationLevel::BF16),
            2 => Ok(DecimalQuantizationLevel::F32),
            3 => Ok(DecimalQuantizationLevel::F64),
            4 => Ok(DecimalQuantizationLevel::StorageF8),
            _ => Err(()),
        }
    }
}

impl QuantizationLevelPacking for DecimalQuantizationLevel {
    const NUMBER_BITS: usize = 4; // 16 quants ( we will need more custom types later)

    unsafe fn from_unpacked_byte(byte: u8) -> Self {
        core::mem::transmute(byte)
    }
}

/// Shared decimal quantization semantics for both raw and wrapped values.
///
/// Use this as a generic bound when a function should accept either an unwrapped primitive
/// (`f16`, `f32`, …) or a wrapped newtype implementing [`QuantizedDecimalWrappedTrait`].
///
/// Note: because the underlying types are floats, `Eq`, `Ord`, and `Hash` are intentionally not
/// required.
pub trait QuantizedDecimalTrait:
    QuantizedElementBase
    + core::cmp::PartialOrd
    + core::ops::Add<Output = Self>
    + core::ops::Sub<Output = Self>
    + core::ops::Mul<Output = Self>
    + core::ops::Div<Output = Self>
    + core::ops::AddAssign
    + core::ops::SubAssign
    + core::ops::MulAssign
    + core::ops::DivAssign
    + core::iter::Sum
    + core::iter::Product
{
    /// Defines the quantization type. Is simply Self for unwrapped, but for wrapped is the quant type.
    /// This allows universal compatibility checking between wrapped and unwrapped that the quantization level
    /// is the same
    type QuantType: QuantizedDecimalUnwrappedTrait;

    const LEVEL: DecimalQuantizationLevel;

    const QUANT_NEGATIVE_ONE: Self;

    fn quant_clamp(&self, min: Self, max: Self) -> Self;

    /// Converts this value to a [`DecimalEnum`].
    fn quant_to_enum(self) -> DecimalEnum;

    fn quant_to_f16(self) -> f16;

    fn quant_to_bf16(self) -> bf16;

    fn quant_to_f32(self) -> f32;

    fn quant_to_f64(self) -> f64;

    /// Creates from a decimal of another quantization.
    fn from_quantization<FromQuant: QuantizedDecimalTrait>(value: FromQuant) -> Self;

    fn from_quantized_unsigned_integer<FromQuant: QuantizedUnsignedIntegerTrait>(value: FromQuant) -> Self;

    fn from_quantized_signed_integer<FromQuant: QuantizedSignedIntegerTrait>(value: FromQuant) -> Self;

    /// Converts to a decimal of another quantization.
    fn to_quantization<ToQuant: QuantizedDecimalTrait>(self) -> ToQuant {
        ToQuant::from_quantization(self)
    }

    /// Tries to create from a decimal of another quantization, returns an error if the result is
    /// infinite or NaN (such as from overflowing a smaller quantization)
    fn try_from_quantization<FromQuant: QuantizedDecimalTrait>(value: FromQuant) -> Result<Self, DataValueQuantizationError> {
        let converted = Self::from_quantization(value);
        // Widening to f64 keeps infinities and NaN, so this works for every quantization
        if !converted.quant_to_f64().is_finite() {
            return Err(DataValueQuantizationError::NonFiniteDecimal);
        }
        Ok(converted)
    }

    /// Tries to convert to a decimal of another quantization, returns an error if the result is
    /// infinite or NaN (such as from overflowing a smaller quantization)
    fn try_to_quantization<ToQuant: QuantizedDecimalTrait>(self) -> Result<ToQuant, DataValueQuantizationError> {
        ToQuant::try_from_quantization(self)
    }

    fn scale_by_unsigned_percentage<OTHER: QuantizedDecimalTrait>(self, p: PercentageUnsigned<OTHER>) -> Self {
        // percentages will always be in valid range, we dont need a checked conversion
        self * Self::from_quantization::<OTHER>(QuantizedUnsignedPercentageTrait::get_decimal(p))
    }

    fn scale_by_same_quant_unsigned_percentage(self, p: &PercentageUnsigned<Self>) -> Self {
        self * QuantizedUnsignedPercentageTrait::get_decimal(*p)
    }

    /// Gets the reciprocal
    fn reciprocal(self) -> Self {
        Self::QUANT_ONE / self
    }
}

/// Marker trait for raw decimal quantization types (`f16`, `bf16`, `f32`, `f64`, [`StorageF8`]).
pub trait QuantizedDecimalUnwrappedTrait: QuantizedDecimalTrait + QuantizedUnwrappedSeal {
    /// The largest whole number up to which every whole number is stored exactly (16,777,216 for `f32`). A value counted
    /// in steps of 1, such as a lifespan, must not go above it: beyond it, adding or taking 1 may change nothing
    const MAX_CONSECUTIVE_INTEGER: Self;
}

impl QuantizedUnwrappedSeal for f16 {}

impl QuantizedDecimalTrait for f16 {
    type QuantType = Self;

    const LEVEL: DecimalQuantizationLevel = DecimalQuantizationLevel::F16;

    const QUANT_NEGATIVE_ONE: Self = f16::NEG_ONE;

    fn quant_clamp(&self, min: Self, max: Self) -> Self {
        self.clamp(min, max)
    }

    fn quant_to_enum(self) -> DecimalEnum {
        DecimalEnum::F16(self)
    }

    fn quant_to_f16(self) -> f16 {
        self
    }

    fn quant_to_bf16(self) -> bf16 {
        bf16::from_f32(self.to_f32())
    }

    fn quant_to_f32(self) -> f32 {
        f16::to_f32(self)
    }

    fn quant_to_f64(self) -> f64 {
        f16::to_f64(self)
    }

    fn from_quantization<FromQuant: QuantizedDecimalTrait>(value: FromQuant) -> Self {
        value.quant_to_f16()
    }

    fn from_quantized_unsigned_integer<FromQuant: QuantizedUnsignedIntegerTrait>(value: FromQuant) -> Self {
        (value.quant_to_usize() as f32).quant_to_f16()
    }

    fn from_quantized_signed_integer<FromQuant: QuantizedSignedIntegerTrait>(value: FromQuant) -> Self {
        (value.quant_to_isize() as f32).quant_to_f16()
    }
}

impl QuantizedDecimalUnwrappedTrait for f16 {
    const MAX_CONSECUTIVE_INTEGER: Self = f16::from_f32_const((1u32 << f16::MANTISSA_DIGITS) as f32);
}

impl QuantizedUnwrappedSeal for bf16 {}

impl QuantizedDecimalTrait for bf16 {
    type QuantType = Self;

    const QUANT_NEGATIVE_ONE: Self = bf16::NEG_ONE;

    const LEVEL: DecimalQuantizationLevel = DecimalQuantizationLevel::BF16;

    fn quant_clamp(&self, min: Self, max: Self) -> Self {
        self.clamp(min, max)
    }

    fn quant_to_enum(self) -> DecimalEnum {
        DecimalEnum::BF16(self)
    }

    fn quant_to_f16(self) -> f16 {
        f16::from_f32(self.to_f32())
    }

    fn quant_to_bf16(self) -> bf16 {
        self
    }

    fn quant_to_f32(self) -> f32 {
        bf16::to_f32(self)
    }

    fn quant_to_f64(self) -> f64 {
        bf16::to_f64(self)
    }

    fn from_quantization<FromQuant: QuantizedDecimalTrait>(value: FromQuant) -> Self {
        value.quant_to_bf16()
    }

    fn from_quantized_unsigned_integer<FromQuant: QuantizedUnsignedIntegerTrait>(value: FromQuant) -> Self {
        (value.quant_to_usize() as f32).quant_to_bf16()
    }

    fn from_quantized_signed_integer<FromQuant: QuantizedSignedIntegerTrait>(value: FromQuant) -> Self {
        (value.quant_to_isize() as f32).quant_to_bf16()
    }
}

impl QuantizedDecimalUnwrappedTrait for bf16 {
    const MAX_CONSECUTIVE_INTEGER: Self = bf16::from_f32_const((1u32 << bf16::MANTISSA_DIGITS) as f32);
}

impl QuantizedDecimalTrait for f32 {
    type QuantType = Self;

    const LEVEL: DecimalQuantizationLevel = DecimalQuantizationLevel::F32;

    const QUANT_NEGATIVE_ONE: Self = -1.0;

    fn quant_clamp(&self, min: Self, max: Self) -> Self {
        self.clamp(min, max)
    }

    fn quant_to_enum(self) -> DecimalEnum {
        DecimalEnum::F32(self)
    }

    fn quant_to_f16(self) -> f16 {
        f16::from_f32(self)
    }

    fn quant_to_bf16(self) -> bf16 {
        bf16::from_f32(self)
    }

    fn quant_to_f32(self) -> f32 {
        self
    }

    fn quant_to_f64(self) -> f64 {
        self as f64
    }

    fn from_quantization<FromQuant: QuantizedDecimalTrait>(value: FromQuant) -> Self {
        value.quant_to_f32()
    }

    fn from_quantized_unsigned_integer<FromQuant: QuantizedUnsignedIntegerTrait>(value: FromQuant) -> Self {
        value.quant_to_usize() as f32
    }

    fn from_quantized_signed_integer<FromQuant: QuantizedSignedIntegerTrait>(value: FromQuant) -> Self {
        value.quant_to_isize() as f32
    }
}

impl QuantizedUnwrappedSeal for f32 {}

impl QuantizedDecimalUnwrappedTrait for f32 {
    const MAX_CONSECUTIVE_INTEGER: Self = (1u32 << f32::MANTISSA_DIGITS) as f32;
}

impl QuantizedDecimalTrait for f64 {
    type QuantType = Self;

    const LEVEL: DecimalQuantizationLevel = DecimalQuantizationLevel::F64;

    const QUANT_NEGATIVE_ONE: Self = -1.0;

    fn quant_clamp(&self, min: Self, max: Self) -> Self {
        self.clamp(min, max)
    }

    fn quant_to_enum(self) -> DecimalEnum {
        DecimalEnum::F64(self)
    }

    fn quant_to_f16(self) -> f16 {
        f16::from_f64(self)
    }

    fn quant_to_bf16(self) -> bf16 {
        bf16::from_f64(self)
    }

    fn quant_to_f32(self) -> f32 {
        self as f32
    }

    fn quant_to_f64(self) -> f64 {
        self
    }

    fn from_quantization<FromQuant: QuantizedDecimalTrait>(value: FromQuant) -> Self {
        value.quant_to_f64()
    }

    fn from_quantized_unsigned_integer<FromQuant: QuantizedUnsignedIntegerTrait>(value: FromQuant) -> Self {
        value.quant_to_usize() as f64
    }

    fn from_quantized_signed_integer<FromQuant: QuantizedSignedIntegerTrait>(value: FromQuant) -> Self {
        value.quant_to_isize() as f64
    }
}

impl QuantizedUnwrappedSeal for f64 {}

impl QuantizedDecimalUnwrappedTrait for f64 {
    const MAX_CONSECUTIVE_INTEGER: Self = (1u64 << f64::MANTISSA_DIGITS) as f64;
}

/// Allows storing all quantized decimal types under a single enum
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum DecimalEnum {
    F16(f16),
    BF16(bf16),
    F32(f32),
    F64(f64),
}

impl DecimalEnum {
    pub fn new_from_quantized<FromQuant: QuantizedDecimalTrait>(value: FromQuant) -> Self {
        value.quant_to_enum()
    }

    pub fn into_quant<Quant: QuantizedDecimalUnwrappedTrait>(self) -> Quant {
        match self {
            DecimalEnum::F16(value) => value.to_quantization(),
            DecimalEnum::BF16(value) => value.to_quantization(),
            DecimalEnum::F32(value) => value.to_quantization(),
            DecimalEnum::F64(value) => value.to_quantization(),
        }
    }
}

/// Shared behaviour implemented by every strongly-typed wrapper generated by
/// [`create_wrapped_quantized_decimal`].
///
/// Wrapper-specific behaviour is limited to [`Self::new`] and [`Self::dewrap`]; the macro must
/// also supply the `Self`-typed constants. Arithmetic and iterator semantics come from
/// [`QuantizedDecimalTrait`].
pub trait QuantizedDecimalWrappedTrait: QuantizedDecimalTrait + From<Self::QuantType> + AsRef<Self::QuantType> + AsMut<Self::QuantType> {
    /// The quantization level of the underlying value.
    const LEVEL: DecimalQuantizationLevel = <Self::QuantType as QuantizedDecimalTrait>::LEVEL;

    /// Wraps a raw quantized value into this wrapper type.
    fn new(value: Self::QuantType) -> Self;

    /// Extracts the inner quantized decimal.
    fn dewrap(self) -> Self::QuantType;
}

/// Shared behaviour implemented by every wrapped enum generated by
/// [`create_wrapped_quantized_decimal`].
///
/// These enums hide the generic wrapped decimal type behind concrete variants
/// (`F16`, `BF16`, `F32`, `F64`, `StorageF8`) while preserving wrapper-family semantics.
pub trait WrappedQuantizedDecimalEnum:
    Copy + Clone + Send + Sync + core::fmt::Debug + core::cmp::PartialEq + Serialize + DeserializeOwned + Sized + 'static
{
    fn get_level(&self) -> DecimalQuantizationLevel;

    fn into_quant<Quant: QuantizedDecimalUnwrappedTrait>(self) -> Quant;

    fn to_f64(self) -> f64;
}

/// Creates a wrapper for quantized decimal values
macro_rules! create_wrapped_quantized_decimal {
    (
        $(#[$meta:meta])*
        $vis:vis $struct_name:ident
    ) => {
        $(#[$meta])*
        #[repr(transparent)]
        #[derive(Debug, Clone, Copy, PartialEq, PartialOrd, ::serde::Serialize, ::serde::Deserialize)]
        #[serde(bound(deserialize = "Q: ::serde::de::DeserializeOwned"))]
        $vis struct $struct_name<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait>(Q);

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait> $struct_name<Q> {

            pub const LEVEL: $crate::basis::quantization::quantizable::DecimalQuantizationLevel = Q::LEVEL;
            pub const QUANT_ZERO: Self = Self::const_new(Q::QUANT_ZERO);
            pub const QUANT_ONE: Self = Self::const_new(Q::QUANT_ONE);

            pub const fn const_new(value: Q) -> Self {
                Self(value)
            }

            pub const fn const_dewrap(self) -> Q {
                self.0
            }

            pub fn new(v: Q) -> Self {
                Self(v)
            }

            /// Extracts the inner quantized decimal.
            pub fn dewrap(self) -> Q {
                self.0
            }

            /// Alias for [`Self::dewrap`].
            pub fn deref(self) -> Q {
                self.dewrap()
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait>
            $crate::basis::quantization::quantizable::QuantizedElementBase for $struct_name<Q>
        {
            const QUANT_ZERO: Self = Self::const_new(Q::QUANT_ZERO);
            const QUANT_ONE: Self = Self::const_new(Q::QUANT_ONE);
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait>
            $crate::basis::quantization::quantizable::QuantizedDecimalTrait for $struct_name<Q>
        {
            type QuantType = Q;
            const LEVEL: $crate::basis::quantization::quantizable::DecimalQuantizationLevel = Q::LEVEL;
            const QUANT_NEGATIVE_ONE: Self = Self::const_new(Q::QUANT_NEGATIVE_ONE);

            fn quant_clamp(&self, min: Self, max: Self) -> Self {
                Self::const_new(self.0.quant_clamp(min.0, max.0))
            }

            fn quant_to_enum(self) -> $crate::basis::quantization::quantizable::DecimalEnum {
                self.0.quant_to_enum()
            }

            fn quant_to_f16(self) -> half::f16 {
                self.0.quant_to_f16()
            }

            fn quant_to_bf16(self) -> half::bf16 {
                self.0.quant_to_bf16()
            }

            fn quant_to_f32(self) -> f32 {
                self.0.quant_to_f32()
            }

            fn quant_to_f64(self) -> f64 {
                self.0.quant_to_f64()
            }

            fn from_quantization<FromQuant: $crate::basis::quantization::quantizable::QuantizedDecimalTrait>(
                value: FromQuant,
            ) -> Self {
                Self::const_new(Q::from_quantization(value))
            }

            fn from_quantized_unsigned_integer<FromQuant: $crate::basis::quantization::quantizable::QuantizedUnsignedIntegerTrait>(value: FromQuant) -> Self {
                Self::const_new(Q::from_quantized_unsigned_integer(value))
            }

            fn from_quantized_signed_integer<FromQuant: $crate::basis::quantization::quantizable::QuantizedSignedIntegerTrait>(value: FromQuant) -> Self {
                Self::const_new(Q::from_quantized_signed_integer(value))
            }

            fn scale_by_unsigned_percentage<OTHER: $crate::basis::quantization::quantizable::QuantizedDecimalTrait>(
                self,
                p: $crate::basis::quantization::quantizable::PercentageUnsigned<OTHER>,
            ) -> Self {
                Self::const_new(self.0.scale_by_unsigned_percentage(p))
            }

            fn scale_by_same_quant_unsigned_percentage(
                self,
                p: &$crate::basis::quantization::quantizable::PercentageUnsigned<Self>,
            ) -> Self {
                self * $crate::basis::quantization::quantizable::QuantizedUnsignedPercentageTrait::get_decimal(*p)
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait>
            $crate::basis::quantization::quantizable::QuantizedDecimalWrappedTrait for $struct_name<Q>
        {
            fn new(value: Q) -> Self {
                Self(value)
            }

            fn dewrap(self) -> Q {
                self.0
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait> From<Q> for $struct_name<Q> {
            fn from(value: Q) -> Self {
                Self(value)
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait> From<&Q> for &$struct_name<Q> {
            fn from(value: &Q) -> Self {
                // tRust me bro
                unsafe { &*(value as *const Q as *const $struct_name<Q>) }
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait> From<&mut Q> for &mut $struct_name<Q> {
            fn from(value: &mut Q) -> Self {
                // tRust me bro
                unsafe { &mut *(value as *mut Q as *mut $struct_name<Q>) }
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait> AsRef<Q> for $struct_name<Q> {
            fn as_ref(&self) -> &Q {
                &self.0
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait> AsMut<Q> for $struct_name<Q> {
            fn as_mut(&mut self) -> &mut Q {
                &mut self.0
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait> core::fmt::Display for $struct_name<Q> {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                core::fmt::Display::fmt(&self.0, f)
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait> core::ops::Add for $struct_name<Q> {
            type Output = Self;
            fn add(self, rhs: Self) -> Self::Output {
                Self(self.0 + rhs.0)
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait> core::ops::Sub for $struct_name<Q> {
            type Output = Self;
            fn sub(self, rhs: Self) -> Self::Output {
                Self(self.0 - rhs.0)
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait> core::ops::Mul for $struct_name<Q> {
            type Output = Self;
            fn mul(self, rhs: Self) -> Self::Output {
                Self(self.0 * rhs.0)
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait> core::ops::Div for $struct_name<Q> {
            type Output = Self;
            fn div(self, rhs: Self) -> Self::Output {
                Self(self.0 / rhs.0)
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait> core::ops::AddAssign for $struct_name<Q> {
            fn add_assign(&mut self, rhs: Self) {
                self.0 += rhs.0;
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait> core::ops::SubAssign for $struct_name<Q> {
            fn sub_assign(&mut self, rhs: Self) {
                self.0 -= rhs.0;
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait> core::ops::MulAssign for $struct_name<Q> {
            fn mul_assign(&mut self, rhs: Self) {
                self.0 *= rhs.0;
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait> core::ops::DivAssign for $struct_name<Q> {
            fn div_assign(&mut self, rhs: Self) {
                self.0 /= rhs.0;
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait> core::iter::Sum for $struct_name<Q> {
            fn sum<I: Iterator<Item = Self>>(iter: I) -> Self {
                Self(
                    iter.map($crate::basis::quantization::quantizable::QuantizedDecimalWrappedTrait::dewrap)
                        .sum(),
                )
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait> core::iter::Product for $struct_name<Q> {
            fn product<I: Iterator<Item = Self>>(iter: I) -> Self {
                Self(
                    iter.map($crate::basis::quantization::quantizable::QuantizedDecimalWrappedTrait::dewrap)
                        .product(),
                )
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait> Default for $struct_name<Q> {
            fn default() -> Self {
                Self(Q::default())
            }
        }

        ::paste::paste! {
            #[derive(Clone, Copy, Debug, PartialEq, ::serde::Serialize, ::serde::Deserialize)]
            $vis enum [<$struct_name Enum>] {
                F16($struct_name<half::f16>),
                BF16($struct_name<half::bf16>),
                F32($struct_name<f32>),
                F64($struct_name<f64>),
            }

            impl [<$struct_name Enum>] {
                pub fn new_from_quantized<FromQuant: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait>(
                    value: $struct_name<FromQuant>
                ) -> Self {
                    match FromQuant::LEVEL {
                        $crate::basis::quantization::quantizable::DecimalQuantizationLevel::F16 => {
                            Self::F16($struct_name::<half::f16>::new(<half::f16 as $crate::basis::quantization::quantizable::QuantizedDecimalTrait>::from_quantization(value.deref())))
                        }
                        $crate::basis::quantization::quantizable::DecimalQuantizationLevel::BF16 => {
                            Self::BF16($struct_name::<half::bf16>::new(<half::bf16 as $crate::basis::quantization::quantizable::QuantizedDecimalTrait>::from_quantization(value.deref())))
                        }
                        $crate::basis::quantization::quantizable::DecimalQuantizationLevel::F32 => {
                            Self::F32($struct_name::<f32>::new(<f32 as $crate::basis::quantization::quantizable::QuantizedDecimalTrait>::from_quantization(value.deref())))
                        }
                        $crate::basis::quantization::quantizable::DecimalQuantizationLevel::F64 => {
                            Self::F64($struct_name::<f64>::new(<f64 as $crate::basis::quantization::quantizable::QuantizedDecimalTrait>::from_quantization(value.deref())))
                        }
                        $crate::basis::quantization::quantizable::DecimalQuantizationLevel::StorageF8 => {
                            panic!("StorageF8 is not supported by wrapped decimal macro generation")
                        }
                    }
                }

                pub fn from_decimal_enum(value: $crate::basis::quantization::quantizable::DecimalEnum) -> Self {
                    match value {
                        $crate::basis::quantization::quantizable::DecimalEnum::F16(v) => {
                            Self::F16($struct_name::<half::f16>::new(v))
                        }
                        $crate::basis::quantization::quantizable::DecimalEnum::BF16(v) => {
                            Self::BF16($struct_name::<half::bf16>::new(v))
                        }
                        $crate::basis::quantization::quantizable::DecimalEnum::F32(v) => {
                            Self::F32($struct_name::<f32>::new(v))
                        }
                        $crate::basis::quantization::quantizable::DecimalEnum::F64(v) => {
                            Self::F64($struct_name::<f64>::new(v))
                        }
                    }
                }

                pub fn into_decimal_enum(self) -> $crate::basis::quantization::quantizable::DecimalEnum {
                    match self {
                        Self::F16(v) => $crate::basis::quantization::quantizable::DecimalEnum::F16(v.deref()),
                        Self::BF16(v) => $crate::basis::quantization::quantizable::DecimalEnum::BF16(v.deref()),
                        Self::F32(v) => $crate::basis::quantization::quantizable::DecimalEnum::F32(v.deref()),
                        Self::F64(v) => $crate::basis::quantization::quantizable::DecimalEnum::F64(v.deref()),
                    }
                }

                pub fn into_wrapped_quant<Quant: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait>(
                    self
                ) -> $struct_name<Quant> {
                    $struct_name::<Quant>::new(
                        <Self as $crate::basis::quantization::quantizable::WrappedQuantizedDecimalEnum>::into_quant::<Quant>(self)
                    )
                }
            }

            impl $crate::basis::quantization::quantizable::WrappedQuantizedDecimalEnum for [<$struct_name Enum>] {
                fn get_level(&self) -> $crate::basis::quantization::quantizable::DecimalQuantizationLevel {
                    match self {
                        Self::F16(_) => $crate::basis::quantization::quantizable::DecimalQuantizationLevel::F16,
                        Self::BF16(_) => $crate::basis::quantization::quantizable::DecimalQuantizationLevel::BF16,
                        Self::F32(_) => $crate::basis::quantization::quantizable::DecimalQuantizationLevel::F32,
                        Self::F64(_) => $crate::basis::quantization::quantizable::DecimalQuantizationLevel::F64,
                    }
                }

                fn into_quant<Quant: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait>(self) -> Quant {
                    match self {
                        Self::F16(value) => Quant::from_quantization(value.deref()),
                        Self::BF16(value) => Quant::from_quantization(value.deref()),
                        Self::F32(value) => Quant::from_quantization(value.deref()),
                        Self::F64(value) => Quant::from_quantization(value.deref()),
                    }
                }

                fn to_f64(self) -> f64 {
                    match self {
                        Self::F16(value) => {
                            <half::f16 as $crate::basis::quantization::quantizable::QuantizedDecimalTrait>::quant_to_f64(value.dewrap())
                        }
                        Self::BF16(value) => {
                            <half::bf16 as $crate::basis::quantization::quantizable::QuantizedDecimalTrait>::quant_to_f64(value.dewrap())
                        }
                        Self::F32(value) => {
                            <f32 as $crate::basis::quantization::quantizable::QuantizedDecimalTrait>::quant_to_f64(value.dewrap())
                        }
                        Self::F64(value) => value.dewrap(),
                    }
                }
            }
        }
    };
}

pub(crate) use create_wrapped_quantized_decimal;
