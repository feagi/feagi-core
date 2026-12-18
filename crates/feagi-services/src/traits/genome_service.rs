// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*!
Genome management service trait.

Defines the stable interface for genome operations (genotype I/O).

Copyright 2025 Neuraville Inc.
Licensed under the Apache License, Version 2.0
*/

use crate::types::*;
use async_trait::async_trait;

/// Genome management service (transport-agnostic)
#[async_trait]
pub trait GenomeService: Send + Sync {
    /// Load a genome from JSON
    ///
    /// Parses genome JSON and creates cortical areas and brain regions in the connectome.
    ///
    /// # Arguments
    /// * `params` - Load parameters (JSON string)
    ///
    /// # Returns
    /// * `GenomeInfo` - Metadata about the loaded genome
    ///
    /// # Errors
    /// * `ServiceError::InvalidInput` - Invalid JSON or malformed genome
    /// * `ServiceError::Backend` - Failed to create connectome from genome
    ///
    async fn load_genome(&self, params: LoadGenomeParams) -> ServiceResult<GenomeInfo>;

    /// Save the current connectome as a genome JSON
    ///
    /// Serializes the current brain state (cortical areas, brain regions) to genome format.
    ///
    /// # Arguments
    /// * `params` - Save parameters (optional genome_id and title)
    ///
    /// # Returns
    /// * `String` - Genome JSON
    ///
    /// # Errors
    /// * `ServiceError::Backend` - Failed to serialize genome
    ///
    async fn save_genome(&self, params: SaveGenomeParams) -> ServiceResult<String>;

    /// Export the subtree rooted at `region_id` as a standalone genome JSON (flat format 3.0).
    async fn export_region_genome(&self, region_id: String) -> ServiceResult<String>;

    /// Get information about the currently loaded genome
    ///
    /// # Returns
    /// * `GenomeInfo` - Metadata about the current genome
    ///
    async fn get_genome_info(&self) -> ServiceResult<GenomeInfo>;

    /// Validate a genome JSON without loading it
    ///
    /// # Arguments
    /// * `json_str` - Genome JSON string
    ///
    /// # Returns
    /// * `bool` - True if valid
    ///
    /// # Errors
    /// * `ServiceError::InvalidInput` - Invalid JSON or malformed genome
    ///
    async fn validate_genome(&self, json_str: String) -> ServiceResult<bool>;

    /// Reset the connectome (clear all cortical areas and brain regions)
    ///
    /// # Errors
    /// * `ServiceError::Backend` - Failed to reset connectome
    ///
    async fn reset_connectome(&self) -> ServiceResult<()>;

    /// Update a cortical area with intelligent routing for optimal performance
    ///
    /// ARCHITECTURE: This is the proper entry point for cortical area updates.
    /// It updates the genome FIRST (source of truth), then syncs to NPU/ConnectomeManager.
    ///
    /// PERFORMANCE OPTIMIZATION: Intelligently routes updates based on change type:
    /// - Parameter changes: Direct neuron updates (~2-5ms, NO synapse rebuild)
    /// - Metadata changes: Simple property updates (~1ms)
    /// - Structural changes: Localized synapse rebuild (~100-200ms)
    ///
    /// # Arguments
    /// * `cortical_id` - Cortical area identifier
    /// * `changes` - Map of property_name -> new_value
    ///
    /// # Returns
    /// * `CorticalAreaInfo` - Updated area information
    ///
    /// # Errors
    /// * `ServiceError::NotFound` - Cortical area not found
    /// * `ServiceError::InvalidInput` - Invalid parameters
    /// * `ServiceError::Backend` - Update failed
    ///
    async fn update_cortical_area(
        &self,
        cortical_id: &str,
        changes: std::collections::HashMap<String, serde_json::Value>,
    ) -> ServiceResult<CorticalAreaInfo>;

    /// Move IO cortical areas to new group (unit) numbers as one atomic batch.
    ///
    /// Every source must exist and be an IO area, and every new id must be free once the
    /// batch's own sources are removed (a swap is allowed). Any failed check changes nothing.
    /// Neuron indices stay, so synapses, weights and learned state are kept. Returns the id
    /// change of each area that moved. Agents that feed or read a moved area must re-register.
    ///
    /// # Errors
    /// * `ServiceError::Conflict` - a source is missing or not an IO area, or a target is taken
    /// * `ServiceError::InvalidInput` - a cortical id is malformed
    async fn move_io_groups(&self, _moves: Vec<IoGroupMove>) -> ServiceResult<Vec<IoGroupRename>> {
        Err(crate::types::ServiceError::NotImplemented(
            "move_io_groups".to_string(),
        ))
    }

    /// Create new cortical areas and add them to the genome
    ///
    /// ARCHITECTURE: This is the proper entry point for creating new cortical areas.
    /// It follows the correct flow:
    /// 1. Updates runtime genome (source of truth)
    /// 2. Calls neuroembryogenesis to create structures in ConnectomeManager
    /// 3. Creates neurons and synapses via NPU
    /// 4. Returns created area information
    ///
    /// # Arguments
    /// * `params` - Vector of cortical area creation parameters
    ///
    /// # Returns
    /// * `Vec<CorticalAreaInfo>` - Information about all created areas
    ///
    /// # Errors
    /// * `ServiceError::InvalidInput` - Invalid parameters
    /// * `ServiceError::Backend` - Creation failed
    ///
    async fn create_cortical_areas(
        &self,
        params: Vec<CreateCorticalAreaParams>,
    ) -> ServiceResult<Vec<CorticalAreaInfo>>;

    /// Built-in modulator types. Instances are created separately.
    async fn list_modulator_types(&self) -> ServiceResult<Vec<String>>;

    /// Every modulator instance in the loaded genome.
    async fn list_modulators(&self) -> ServiceResult<serde_json::Value>;

    /// One modulator instance.
    async fn get_modulator(&self, id: &str) -> ServiceResult<serde_json::Value>;

    /// Create an instance and its 1x1x1 root driver area.
    async fn create_modulator(
        &self,
        id: String,
        write: feagi_evolutionary::ModulatorWrite,
    ) -> ServiceResult<serde_json::Value>;

    /// Like `create_modulator` for a new driver, but the driver area gets `driver_cortical_id`
    /// (used by replay so the id matches the recorded one).
    ///
    /// # Errors
    /// * `ServiceError::Conflict` - the id is already taken on this instance
    async fn create_modulator_with_driver(
        &self,
        _id: String,
        _write: feagi_evolutionary::ModulatorWrite,
        _driver_cortical_id: &str,
    ) -> ServiceResult<serde_json::Value> {
        Err(ServiceError::NotImplemented(
            "create_modulator_with_driver".to_string(),
        ))
    }

    /// Rewrite an instance and the locked fields of its driver.
    /// Changing type is rejected while subscribers exist.
    async fn update_modulator(
        &self,
        id: &str,
        write: feagi_evolutionary::ModulatorWrite,
    ) -> ServiceResult<serde_json::Value>;

    /// Rename an instance and every subscriber reference.
    async fn rename_modulator(&self, old_id: &str, new_id: String) -> ServiceResult<()>;

    /// Areas and mapping rules that subscribe to this instance.
    async fn modulator_usage(&self, id: &str) -> ServiceResult<serde_json::Value>;

    /// Delete the instance and its driver. Without `force`, subscribers reject the delete.
    async fn delete_modulator(&self, id: &str, force: bool) -> ServiceResult<()>;

    /// Write `physiology.simulation_timestep` (seconds) into the stored in-memory genome so a
    /// later save, download or connectome export carries it. Does not touch the running burst
    /// engine; the caller applies the rate. Returns the stored value.
    ///
    /// # Errors
    /// * `ServiceError::InvalidInput` - not finite, not > 0, or no genome is loaded
    async fn set_simulation_timestep(&self, timestep_s: f64) -> ServiceResult<f64>;
}
