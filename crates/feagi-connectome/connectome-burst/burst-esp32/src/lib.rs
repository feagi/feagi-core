//! This library holds burst engine definitions for the family of ESP32 devices.

#![cfg_attr(not(test), no_std)]
// Rust has no stable way to write instructions of these chips
#![cfg_attr(all(feature = "esp-32-s3-vector-instructions", target_arch = "xtensa"), feature(asm_experimental_arch))]

// NOTE: Should NOT be exported by NPU
/// The original ESP32 chip (Why Expressif, did you give this product the same name as the family???)
pub mod esp_32;

/// The ESP32-S3
pub mod esp_32_s3;
