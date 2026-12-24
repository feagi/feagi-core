//! The burst engine of the ESP32-S3. The program must switch on the units for decimals and vectors on its core (`CPENABLE`, bits
//! 0 and 3). Nothing else there may use the vector unit, no interrupt either: its registers aren't saved, so numbers would go wrong

pub mod connectome;
pub mod neuron_block;
pub mod neuron_model_dynamics;
#[cfg(feature = "alloc")]
pub mod on_computer;
pub mod potential_loops;
pub mod seeded_random;
pub mod spike_train;
pub mod synapse_dynamics;
#[cfg(esp_32_s3_vector_instructions)]
mod vector_instructions;
