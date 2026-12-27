pub(super) mod bit_packed_bool;
#[cfg(all(feature = "std", feature = "embassy"))]
pub(super) mod embassy_channels;
pub(super) mod exported_quant_macros_tests;
pub(super) mod exported_spatial_macros_tests;
pub(super) mod feagi_id;
pub(super) mod generic_data;
pub(super) mod log_macros;
pub(super) mod parallelism;
pub(super) mod percentages;
pub(super) mod request_category_group;
pub(super) mod request_message_category;
pub(super) mod target_frequency;
