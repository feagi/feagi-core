use crate::basis::quantization::quantizable::{
    DataValueQuantizationError, PercentageSigned, PercentageUnsigned, QuantizedSignedPercentageTrait, QuantizedUnsignedPercentageTrait,
};
use half::{bf16, f16};

fn is_out_of_range<T>(result: Result<T, DataValueQuantizationError>) -> bool {
    matches!(result, Err(DataValueQuantizationError::PercentageOutOfRange))
}

// $ty: decimal type, $sign: the sign bit
macro_rules! percentage_tests {
    ($module:ident, $ty:ty, $from_bits:path, $to_bits:ident, $sign:expr, $nan:expr, $inf:expr, $neg_inf:expr, $one:expr, $zero:expr) => {
        mod $module {
            use super::*;

            // The value one step further from zero, and one step closer
            fn away(v: $ty) -> $ty {
                $from_bits(v.$to_bits() + 1)
            }
            fn toward(v: $ty) -> $ty {
                $from_bits(v.$to_bits() - 1)
            }
            fn negated(v: $ty) -> $ty {
                $from_bits(v.$to_bits() ^ $sign)
            }

            #[test]
            fn unsigned_checked_accepts_limits_and_inside() {
                assert!(PercentageUnsigned::<$ty>::new_checked($zero).is_ok());
                assert!(PercentageUnsigned::<$ty>::new_checked($one).is_ok());
                assert!(PercentageUnsigned::<$ty>::new_checked(toward($one)).is_ok());
                assert!(PercentageUnsigned::<$ty>::new_checked(away($zero)).is_ok());
                assert!(PercentageUnsigned::<$ty>::new_checked(negated($zero)).is_ok());
            }

            #[test]
            fn unsigned_checked_rejects_outside_infinite_and_nan() {
                assert!(is_out_of_range(PercentageUnsigned::<$ty>::new_checked(away($one))));
                assert!(is_out_of_range(PercentageUnsigned::<$ty>::new_checked(negated(away($zero)))));
                assert!(is_out_of_range(PercentageUnsigned::<$ty>::new_checked(negated($one))));
                assert!(is_out_of_range(PercentageUnsigned::<$ty>::new_checked($inf)));
                assert!(is_out_of_range(PercentageUnsigned::<$ty>::new_checked($neg_inf)));
                assert!(is_out_of_range(PercentageUnsigned::<$ty>::new_checked($nan)));
            }

            #[test]
            fn signed_checked_accepts_limits_and_inside() {
                assert!(PercentageSigned::<$ty>::new_checked(negated($one)).is_ok());
                assert!(PercentageSigned::<$ty>::new_checked($one).is_ok());
                assert!(PercentageSigned::<$ty>::new_checked($zero).is_ok());
                assert!(PercentageSigned::<$ty>::new_checked(toward($one)).is_ok());
                assert!(PercentageSigned::<$ty>::new_checked(negated(toward($one))).is_ok());
            }

            #[test]
            fn signed_checked_rejects_outside_infinite_and_nan() {
                assert!(is_out_of_range(PercentageSigned::<$ty>::new_checked(away($one))));
                assert!(is_out_of_range(PercentageSigned::<$ty>::new_checked(negated(away($one)))));
                assert!(is_out_of_range(PercentageSigned::<$ty>::new_checked($inf)));
                assert!(is_out_of_range(PercentageSigned::<$ty>::new_checked($neg_inf)));
                assert!(is_out_of_range(PercentageSigned::<$ty>::new_checked($nan)));
            }

            #[test]
            fn signed_unchecked_allows_negative_range() {
                // Would panic in debug builds if the range check required at least zero
                let low = PercentageSigned::<$ty>::new_unchecked(negated($one));
                assert_eq!(low.get_decimal(), negated($one));
                let mid = PercentageSigned::<$ty>::new_unchecked(negated(toward($one)));
                assert_eq!(mid.get_decimal(), negated(toward($one)));
                let high = PercentageSigned::<$ty>::new_unchecked($one);
                assert_eq!(high.get_decimal(), $one);
            }

            #[test]
            #[cfg(debug_assertions)]
            #[should_panic]
            fn signed_unchecked_rejects_above_one_in_debug() {
                let _ = PercentageSigned::<$ty>::new_unchecked(away($one));
            }
        }
    };
}

percentage_tests!(f16_tests, f16, f16::from_bits, to_bits, 0x8000u16, f16::NAN, f16::INFINITY, f16::NEG_INFINITY, f16::ONE, f16::ZERO);
percentage_tests!(bf16_tests, bf16, bf16::from_bits, to_bits, 0x8000u16, bf16::NAN, bf16::INFINITY, bf16::NEG_INFINITY, bf16::ONE, bf16::ZERO);
percentage_tests!(f32_tests, f32, f32::from_bits, to_bits, 0x8000_0000u32, f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1.0f32, 0.0f32);
percentage_tests!(f64_tests, f64, f64::from_bits, to_bits, 0x8000_0000_0000_0000u64, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1.0f64, 0.0f64);
