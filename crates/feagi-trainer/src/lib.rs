//! # feagi-trainer
//!
//! Open-source (Apache-2.0) train / evaluate / benchmark **engine** for FEAGI spiking
//! neural brains. This crate is the engine/library and its public contracts only; it
//! contains no UI and makes no Composer/cloud calls. The closed-source "FEAGI Trainer" app
//! consumes it one-way (ADR-006).
//!
//! This vertical slice exposes the public [`contracts`] (v1) and the pure data-pipeline
//! plugin axes — [`plugins`] interfaces with concrete [`adapters`], [`samplers`], and
//! [`metrics`] implementations (the IRIS tabular-classification path). The FEAGI binding
//! selectors and run execution (behind a runtime abstraction, a live FEAGI first) land next.

pub mod adapters;
pub mod arrangement_copy;
pub mod attempt_loop;
pub mod audio_imitation;
pub mod audio_imitation_session;
pub mod balance_feet;
pub mod balance_recovery;
pub mod binding;
pub mod contracts;
pub mod control;
pub mod cued_recall;
pub mod error;
pub mod executor;
pub mod executor_stream;
pub mod genome_changes;
pub mod grasp_hold;
pub mod memory_counters;
pub mod metrics;
pub mod planned_samples;
pub mod plasticity_freeze;
pub mod plugins;
pub mod pole_balance;
pub mod push_tracker;
pub mod reach_hold;
pub mod resume;
pub mod run_actions;
pub mod run_config;
pub mod run_data;
pub mod samplers;
pub mod stats;
pub mod vibration_tracker;
