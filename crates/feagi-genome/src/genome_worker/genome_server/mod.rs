//! The Genome Manager Handles Genome metadata while coordinating burst engines, effectively
//! using the Genome as a check to ensure edit operations toward the NPU are valid


pub mod brain_summary;
pub mod change_hashes;
pub mod change_log;
pub mod genome_file;
pub(crate) mod genome_file_answers;
pub mod genome_load;
pub(crate) mod burst_metrics;
pub(crate) mod learned_mapping_log;
pub mod requests;
pub mod worker_builder;
pub mod worker_loop;
pub mod response_processing;
pub mod unit_areas;
