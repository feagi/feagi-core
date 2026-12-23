//! This library holds burst engine definitions for the family of ESP32 devices.

#![cfg_attr(not(test), no_std)]

// NOTE: Should NOT be exported by NPU
/// The original ESP32 chip (Why Expressif, did you give this product the same name as the family???)
pub mod esp_32;

/// The ESP32-S3
pub mod esp_32_s3;
