//! The Genome Manager Handles Genome metadata while coordinating burst engines, effectively
//! using the Genome as a check to ensure edit operations toward the NPU are valid


pub mod brain_summary;
pub mod change_hashes;
pub mod brain_access;
pub mod change_log;
pub mod genome_copy;
pub(in crate::feagi_genome) mod burst_metrics;
mod learned_synapse_counts;
pub(in crate::feagi_genome) mod learned_mapping_log;
pub mod requests;
pub mod worker_builder;
pub mod worker_loop;
pub mod response_processing;
pub mod unit_areas;
