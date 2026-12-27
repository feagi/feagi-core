use crate::basis::quantization::quantizable::data_value_quantization_error::DataValueQuantizationError;
use crate::basis::quantization::quantizable::{QuantizedDecimalTrait, QuantizedDecimalUnwrappedTrait};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Shared unsigned-percentage semantics for both [`PercentageUnsigned`] and wrapped newtypes.
///
/// Use this as a generic bound when a function should accept either
/// [`PercentageUnsigned`] or a wrapped newtype implementing
/// [`QuantizedUnsignedPercentageWrappedTrait`].
pub trait QuantizedUnsignedPercentageTrait:
    Copy
    + Clone
    + Send
    + Sync
    + Default
    + core::fmt::Debug
    + core::fmt::Display
    + core::cmp::PartialEq
    + core::cmp::PartialOrd
    + core::ops::Mul<Output = Self>
    + core::ops::Div<Output = Self>
    + core::ops::MulAssign
    + core::ops::DivAssign
    + Sized
    + Serialize
    + DeserializeOwned
    + 'static
{
    /// The underlying decimal quantization type this percentage stores.
    type DecimalQuant: QuantizedDecimalTrait;

    const ZERO_PERCENT: Self;
    const HUNDRED_PERCENT: Self;

    /// Checks value is between 0.0 - 1.0 before creating itself as such.
    fn new_checked(value: Self::DecimalQuant) -> Result<Self, DataValueQuantizationError>;

    /// Enforces value is within range before returning.
    fn new_clamped(value: Self::DecimalQuant) -> Self;

    /// Creates percentage without checking if the value is within 0.0 - 1.0. Faster, but risks
    /// undefined behavior if used incorrectly!
    fn new_unchecked(value: Self::DecimalQuant) -> Self;

    /// Creates from a percentage using another decimal quantization.
    fn from_quantization<FromQuant: QuantizedDecimalTrait>(value: PercentageUnsigned<FromQuant>) -> Self;

    /// Converts to a percentage using another decimal quantization.
    fn to_quantization<ToQuant: QuantizedDecimalTrait>(self) -> PercentageUnsigned<ToQuant>;

    /// Returns the inner 0.0 - 1.0 decimal contained.
    fn get_decimal(self) -> Self::DecimalQuant;
}

/// Marker trait for unwrapped [`QuantizedUnsignedPercentageTrait`] values.
pub trait QuantizedUnsignedPercentageUnwrappedTrait: QuantizedUnsignedPercentageTrait {}

/// Internally uses a quantized decimal, but exposes methods to treat the value as a percentage
/// from 0–100% (0.0–1.0).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Copy, Serialize, Deserialize)]
#[serde(bound(deserialize = "D: QuantizedDecimalTrait"))]
pub struct PercentageUnsigned<D: QuantizedDecimalTrait>(D);

impl<D: QuantizedDecimalTrait> QuantizedUnsignedPercentageTrait for PercentageUnsigned<D> {
    type DecimalQuant = D;

    const ZERO_PERCENT: Self = Self(D::QUANT_ZERO);
    const HUNDRED_PERCENT: Self = Self(D::QUANT_ONE);

    fn new_checked(value: D) -> Result<Self, DataValueQuantizationError> {
        // Written so that values that cannot be compared (not a number) are rejected
        if !(value >= D::QUANT_ZERO && value <= D::QUANT_ONE) {
            return Err(DataValueQuantizationError::PercentageOutOfRange);
        }
        Ok(Self(value))
    }

    fn new_clamped(value: D) -> Self {
        Self(value.quant_clamp(D::QUANT_ZERO, D::QUANT_ONE))
    }

    fn new_unchecked(value: D) -> Self {
        debug_assert!(
            value >= D::QUANT_ZERO && value <= D::QUANT_ONE,
            "Attempted to store out of range percentage!"
        );
        Self(value)
    }

    fn from_quantization<FromQuant: QuantizedDecimalTrait>(value: PercentageUnsigned<FromQuant>) -> Self {
        Self(value.get_decimal().to_quantization::<D>())
    }

    fn to_quantization<ToQuant: QuantizedDecimalTrait>(self) -> PercentageUnsigned<ToQuant> {
        PercentageUnsigned(self.0.to_quantization::<ToQuant>())
    }

    fn get_decimal(self) -> D {
        self.0
    }
}

impl<D: QuantizedDecimalUnwrappedTrait> QuantizedUnsignedPercentageUnwrappedTrait for PercentageUnsigned<D> {}

impl<D: QuantizedDecimalTrait> Default for PercentageUnsigned<D> {
    fn default() -> Self {
        Self::ZERO_PERCENT
    }
}

impl<D: QuantizedDecimalTrait> core::ops::Mul for PercentageUnsigned<D> {
    type Output = Self;

    fn mul(self, rhs: Self) -> Self::Output {
        Self::new_clamped(self.0 * rhs.0)
    }
}

impl<D: QuantizedDecimalTrait> core::ops::Div for PercentageUnsigned<D> {
    type Output = Self;

    fn div(self, rhs: Self) -> Self::Output {
        Self::new_clamped(self.0 / rhs.0)
    }
}

impl<D: QuantizedDecimalTrait> core::ops::MulAssign for PercentageUnsigned<D> {
    fn mul_assign(&mut self, rhs: Self) {
        *self = Self::new_clamped(self.0 * rhs.0);
    }
}

impl<D: QuantizedDecimalTrait> core::ops::DivAssign for PercentageUnsigned<D> {
    fn div_assign(&mut self, rhs: Self) {
        *self = Self::new_clamped(self.0 / rhs.0);
    }
}

impl<D: QuantizedDecimalTrait> core::fmt::Display for PercentageUnsigned<D> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}%", &self.0)
    }
}

/// Shared behaviour implemented by every strongly-typed wrapper generated by
/// [`create_wrapped_percentage_unsigned`].
///
/// Wrapper-specific behaviour is limited to [`Self::new`] and [`Self::dewrap`]; arithmetic and
/// conversion semantics come from [`QuantizedUnsignedPercentageTrait`].
pub trait QuantizedUnsignedPercentageWrappedTrait:
    QuantizedUnsignedPercentageTrait
    + From<PercentageUnsigned<Self::Quant>>
    + AsRef<PercentageUnsigned<Self::Quant>>
    + AsMut<PercentageUnsigned<Self::Quant>>
{
    /// The underlying unwrapped decimal quantization type.
    type Quant: QuantizedDecimalUnwrappedTrait;

    /// Wraps a raw percentage value into this wrapper type.
    fn new(value: PercentageUnsigned<Self::Quant>) -> Self;

    /// Extracts the inner percentage value.
    fn dewrap(self) -> PercentageUnsigned<Self::Quant>;
}

/// Creates a wrapper for unsigned percentage values.
macro_rules! create_wrapped_percentage_unsigned {
    (
        $(#[$meta:meta])*
        $vis:vis $struct_name:ident
    ) => {
        $(#[$meta])*
        #[repr(transparent)]
        #[derive(Debug, Clone, Copy, PartialEq, PartialOrd, ::serde::Serialize, ::serde::Deserialize)]
        #[serde(bound(deserialize = "Q: ::serde::de::DeserializeOwned"))]
        $vis struct $struct_name<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait>(
            $crate::basis::quantization::quantizable::PercentageUnsigned<Q>
        );

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait> $struct_name<Q> {
            pub const ZERO_PERCENT: Self =
                Self::const_new($crate::basis::quantization::quantizable::PercentageUnsigned::<Q>::ZERO_PERCENT);
            pub const HUNDRED_PERCENT: Self =
                Self::const_new($crate::basis::quantization::quantizable::PercentageUnsigned::<Q>::HUNDRED_PERCENT);

            pub const fn const_new(value: $crate::basis::quantization::quantizable::PercentageUnsigned<Q>) -> Self {
                Self(value)
            }

            pub const fn const_dewrap(self) -> $crate::basis::quantization::quantizable::PercentageUnsigned<Q> {
                self.0
            }

            pub fn new(v: $crate::basis::quantization::quantizable::PercentageUnsigned<Q>) -> Self {
                Self(v)
            }

            /// Extracts the inner percentage.
            pub fn dewrap(self) -> $crate::basis::quantization::quantizable::PercentageUnsigned<Q> {
                self.0
            }

            /// Alias for [`Self::dewrap`].
            pub fn deref(self) -> $crate::basis::quantization::quantizable::PercentageUnsigned<Q> {
                self.dewrap()
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait>
            $crate::basis::quantization::quantizable::QuantizedUnsignedPercentageTrait for $struct_name<Q>
        {
            type DecimalQuant = Q;

            const ZERO_PERCENT: Self =
                Self::const_new($crate::basis::quantization::quantizable::PercentageUnsigned::<Q>::ZERO_PERCENT);
            const HUNDRED_PERCENT: Self =
                Self::const_new($crate::basis::quantization::quantizable::PercentageUnsigned::<Q>::HUNDRED_PERCENT);

            fn new_checked(value: Q) -> Result<Self, $crate::basis::quantization::quantizable::DataValueQuantizationError> {
                Ok(Self::const_new(
                    $crate::basis::quantization::quantizable::PercentageUnsigned::new_checked(value)?,
                ))
            }

            fn new_clamped(value: Q) -> Self {
                Self::const_new($crate::basis::quantization::quantizable::PercentageUnsigned::new_clamped(value))
            }

            fn new_unchecked(value: Q) -> Self {
                Self::const_new($crate::basis::quantization::quantizable::PercentageUnsigned::new_unchecked(value))
            }

            fn from_quantization<FromQuant: $crate::basis::quantization::quantizable::QuantizedDecimalTrait>(
                value: $crate::basis::quantization::quantizable::PercentageUnsigned<FromQuant>,
            ) -> Self {
                Self::const_new($crate::basis::quantization::quantizable::PercentageUnsigned::from_quantization(value))
            }

            fn to_quantization<ToQuant: $crate::basis::quantization::quantizable::QuantizedDecimalTrait>(
                self,
            ) -> $crate::basis::quantization::quantizable::PercentageUnsigned<ToQuant> {
                self.0.to_quantization()
            }

            fn get_decimal(self) -> Q {
                self.0.get_decimal()
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait>
            $crate::basis::quantization::quantizable::QuantizedUnsignedPercentageWrappedTrait for $struct_name<Q>
        {
            type Quant = Q;

            fn new(value: $crate::basis::quantization::quantizable::PercentageUnsigned<Q>) -> Self {
                Self(value)
            }

            fn dewrap(self) -> $crate::basis::quantization::quantizable::PercentageUnsigned<Q> {
                self.0
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait>
            From<$crate::basis::quantization::quantizable::PercentageUnsigned<Q>> for $struct_name<Q>
        {
            fn from(value: $crate::basis::quantization::quantizable::PercentageUnsigned<Q>) -> Self {
                Self(value)
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait>
            From<&$crate::basis::quantization::quantizable::PercentageUnsigned<Q>> for &$struct_name<Q>
        {
            fn from(value: &$crate::basis::quantization::quantizable::PercentageUnsigned<Q>) -> Self {
                unsafe {
                    &*(value as *const $crate::basis::quantization::quantizable::PercentageUnsigned<Q> as *const $struct_name<Q>)
                }
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait>
            AsRef<$crate::basis::quantization::quantizable::PercentageUnsigned<Q>> for $struct_name<Q>
        {
            fn as_ref(&self) -> &$crate::basis::quantization::quantizable::PercentageUnsigned<Q> {
                &self.0
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait>
            AsMut<$crate::basis::quantization::quantizable::PercentageUnsigned<Q>> for $struct_name<Q>
        {
            fn as_mut(&mut self) -> &mut $crate::basis::quantization::quantizable::PercentageUnsigned<Q> {
                &mut self.0
            }
        }

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait> core::fmt::Display for $struct_name<Q> {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                core::fmt::Display::fmt(&self.0, f)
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

        impl<Q: $crate::basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait> Default for $struct_name<Q> {
            fn default() -> Self {
                Self($crate::basis::quantization::quantizable::PercentageUnsigned::<Q>::default())
            }
        }
    };
}

pub(crate) use create_wrapped_percentage_unsigned;
