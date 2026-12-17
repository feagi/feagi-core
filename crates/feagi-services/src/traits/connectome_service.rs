// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*!
Connectome management service trait.

Defines the stable interface for cortical area and brain region operations.

Copyright 2025 Neuraville Inc.
Licensed under the Apache License, Version 2.0
*/

use crate::types::*;
use async_trait::async_trait;
use std::collections::HashMap;

/// Connectome management service (transport-agnostic)
/// Learning-freeze switches of a brain instance (base64 cortical ids).
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LearningFrozenState {
    pub memory_areas: Vec<String>,
    pub mappings: Vec<(String, String)>,
}

#[async_trait]
pub trait ConnectomeService: Send + Sync {
    // ========================================================================
    // CORTICAL AREA OPERATIONS
    // ========================================================================

    /// Create a cortical area
    ///
    /// ⚠️ INTERNAL USE ONLY - DO NOT CALL FROM API ENDPOINTS ⚠️
    ///
    /// ARCHITECTURE VIOLATION WARNING:
    /// This method directly modifies ConnectomeManager and bypasses:
    /// - Runtime genome updates (source of truth)
    /// - Neuroembryogenesis process
    /// - Neuron and synapse creation
    ///
    /// PROPER FLOW: API endpoints MUST use GenomeService::create_cortical_areas()
    /// which follows: genome update → neuroembryogenesis → connectome → NPU
    ///
    /// This method should ONLY be called by:
    /// - Neuroembryogenesis (during genome loading)
    /// - GenomeService internal implementation
    ///
    /// # Arguments
    /// * `params` - Cortical area creation parameters
    ///
    /// # Returns
    /// * `CorticalAreaInfo` - Information about the created area
    ///
    /// # Errors
    /// * `ServiceError::AlreadyExists` - Cortical area ID already exists
    /// * `ServiceError::InvalidInput` - Invalid parameters
    ///
    async fn create_cortical_area(
        &self,
        params: CreateCorticalAreaParams,
    ) -> ServiceResult<CorticalAreaInfo>;

    /// Update a cortical area
    ///
    /// ⚠️ DEPRECATED - Use GenomeService::update_cortical_area() instead ⚠️
    ///
    /// This method is blocked and returns NotImplemented.
    /// All cortical area updates MUST go through GenomeService for proper
    /// genome synchronization and change classification.
    ///
    /// # Arguments
    /// * `cortical_id` - Cortical area identifier
    /// * `params` - Update parameters
    ///
    /// # Errors
    /// * `ServiceError::NotFound` - Cortical area not found
    /// * `ServiceError::InvalidInput` - Invalid parameters
    /// * `ServiceError::NotImplemented` - Always returned (use GenomeService)
    ///
    async fn update_cortical_area(
        &self,
        cortical_id: &str,
        params: UpdateCorticalAreaParams,
    ) -> ServiceResult<CorticalAreaInfo>;

    /// Delete a cortical area
    ///
    /// ⚠️ ARCHITECTURE WARNING - Should use GenomeService ⚠️
    ///
    /// This method directly modifies ConnectomeManager without:
    /// - Updating runtime genome (source of truth)
    /// - Proper cleanup of neurons/synapses
    ///
    /// Consider adding GenomeService::delete_cortical_areas() for proper flow.
    ///
    /// # Arguments
    /// * `cortical_id` - Cortical area identifier
    ///
    /// # Errors
    /// * `ServiceError::NotFound` - Cortical area not found
    ///
    async fn delete_cortical_area(&self, cortical_id: &str) -> ServiceResult<()>;

    /// Get cortical area information
    ///
    /// # Arguments
    /// * `cortical_id` - Cortical area identifier
    ///
    /// # Returns
    /// * `CorticalAreaInfo` - Information about the cortical area
    ///
    /// # Errors
    /// * `ServiceError::NotFound` - Cortical area not found
    ///
    async fn get_cortical_area(&self, cortical_id: &str) -> ServiceResult<CorticalAreaInfo>;

    /// List all cortical areas
    ///
    /// # Returns
    /// * `Vec<CorticalAreaInfo>` - List of all cortical areas
    ///
    async fn list_cortical_areas(&self) -> ServiceResult<Vec<CorticalAreaInfo>>;

    /// Get cortical area IDs
    ///
    /// # Returns
    /// * `Vec<String>` - List of cortical area IDs
    ///
    async fn get_cortical_area_ids(&self) -> ServiceResult<Vec<String>>;

    /// Map every cortical ID (base64) to the area's name, read under one lock acquisition and
    /// without building full area info (no neuron or synapse counting).
    async fn get_cortical_id_name_map(&self) -> ServiceResult<HashMap<String, String>> {
        let ids = self.get_cortical_area_ids().await?;
        let mut map = HashMap::with_capacity(ids.len());
        for id in ids {
            if let Ok(area) = self.get_cortical_area(&id).await {
                map.insert(id, area.name);
            }
        }
        Ok(map)
    }

    /// Map every cortical ID (base64) to its non-empty `cortical_mapping_dst` object.
    ///
    /// Cheap (no neuron or synapse counting). The default goes through `list_cortical_areas`.
    async fn get_cortical_mapping_dst_map(
        &self,
    ) -> ServiceResult<HashMap<String, serde_json::Value>> {
        let mut map = HashMap::new();
        for area in self.list_cortical_areas().await? {
            if let Some(dst) = area.properties.get("cortical_mapping_dst") {
                if dst.as_object().is_some_and(|obj| !obj.is_empty()) {
                    map.insert(area.cortical_id.clone(), dst.clone());
                }
            }
        }
        Ok(map)
    }

    /// Map every `cortical_idx` to its base64 cortical ID.
    ///
    /// Cheap (no per-area neuron or synapse counting), for callers that only translate
    /// indices from the burst engine. The default goes through `list_cortical_areas`.
    async fn get_cortical_idx_to_id_map(&self) -> ServiceResult<HashMap<u32, String>> {
        Ok(self
            .list_cortical_areas()
            .await?
            .into_iter()
            .map(|a| (a.cortical_idx, a.cortical_id))
            .collect())
    }

    /// Check if a cortical area exists
    ///
    /// # Arguments
    /// * `cortical_id` - Cortical area identifier
    ///
    /// # Returns
    /// * `bool` - True if cortical area exists
    ///
    async fn cortical_area_exists(&self, cortical_id: &str) -> ServiceResult<bool>;

    /// Get cortical area properties as a flat HashMap
    ///
    /// # Arguments
    /// * `cortical_id` - Cortical area identifier
    ///
    /// # Returns
    /// * `HashMap<String, serde_json::Value>` - Flattened properties of the cortical area
    ///
    /// # Errors
    /// * `ServiceError::NotFound` - Cortical area not found
    ///
    async fn get_cortical_area_properties(
        &self,
        cortical_id: &str,
    ) -> ServiceResult<std::collections::HashMap<String, serde_json::Value>>;

    /// Get properties of all cortical areas
    ///
    /// # Returns
    /// * `Vec<HashMap<String, serde_json::Value>>` - List of property maps for all areas
    ///
    async fn get_all_cortical_area_properties(
        &self,
    ) -> ServiceResult<Vec<std::collections::HashMap<String, serde_json::Value>>>;

    // ========================================================================
    // NEURON INSPECTION (DEBUG/INTROSPECTION)
    // ========================================================================

    /// Get a neuron's live properties/state snapshot (for visualization/debugging).
    ///
    /// This surfaces runtime state like membrane potential, threshold, refractory countdown,
    /// and consecutive fire tracking.
    async fn get_neuron_properties(
        &self,
        neuron_id: u64,
    ) -> ServiceResult<HashMap<String, serde_json::Value>>;

    // ========================================================================
    // BRAIN REGION OPERATIONS
    // ========================================================================

    /// Create a brain region
    ///
    /// # Arguments
    /// * `params` - Brain region creation parameters
    ///
    /// # Returns
    /// * `BrainRegionInfo` - Information about the created region
    ///
    /// # Errors
    /// * `ServiceError::AlreadyExists` - Brain region ID already exists
    /// * `ServiceError::InvalidInput` - Invalid parameters
    /// * `ServiceError::NotFound` - Parent region not found
    ///
    async fn create_brain_region(
        &self,
        params: CreateBrainRegionParams,
    ) -> ServiceResult<BrainRegionInfo>;

    /// Delete a brain region together with all descendant regions and every cortical area inside them
    ///
    /// # Arguments
    /// * `region_id` - Brain region identifier
    ///
    /// # Errors
    /// * `ServiceError::NotFound` - Brain region not found
    ///
    async fn delete_brain_region(&self, region_id: &str) -> ServiceResult<()>;

    /// Delete only a brain region record and raise its members to its parent
    ///
    /// The region's direct cortical areas and direct child regions move to the deleted
    /// region's parent. No cortical area or child region is deleted.
    ///
    /// # Arguments
    /// * `region_id` - Brain region identifier
    ///
    /// # Errors
    /// * `ServiceError::NotFound` - Brain region not found
    /// * `ServiceError::InvalidInput` - Region is the root region
    ///
    async fn delete_brain_region_raise_members(&self, region_id: &str) -> ServiceResult<()>;

    /// Move cortical areas and/or whole regions into `to_region`, keeping every mapping.
    ///
    /// Checked by the board rule: moved ports are re-marked on the new region with a notice, and
    /// the move is refused (`ServiceError::Conflict`) when it would add violations that
    /// designation cannot fix.
    async fn change_region_membership(
        &self,
        areas: Vec<String>,
        regions: Vec<String>,
        to_region: &str,
    ) -> ServiceResult<MembershipReport>;

    /// Update a brain region
    ///
    /// # Arguments
    /// * `region_id` - Brain region identifier
    /// * `properties` - Map of property names to new values
    ///
    /// # Returns
    /// * `BrainRegionInfo` - Updated brain region information
    ///
    /// # Errors
    /// * `ServiceError::NotFound` - Brain region not found
    /// * `ServiceError::InvalidInput` - Invalid parameters
    ///
    async fn update_brain_region(
        &self,
        region_id: &str,
        properties: std::collections::HashMap<String, serde_json::Value>,
    ) -> ServiceResult<BrainRegionInfo>;

    /// Get brain region information
    ///
    /// # Arguments
    /// * `region_id` - Brain region identifier
    ///
    /// # Returns
    /// * `BrainRegionInfo` - Information about the brain region
    ///
    /// # Errors
    /// * `ServiceError::NotFound` - Brain region not found
    ///
    async fn get_brain_region(&self, region_id: &str) -> ServiceResult<BrainRegionInfo>;

    /// List all brain regions
    ///
    /// # Returns
    /// * `Vec<BrainRegionInfo>` - List of all brain regions
    ///
    async fn list_brain_regions(&self) -> ServiceResult<Vec<BrainRegionInfo>>;

    /// Get brain region IDs
    ///
    /// # Returns
    /// * `Vec<String>` - List of brain region IDs
    ///
    async fn get_brain_region_ids(&self) -> ServiceResult<Vec<String>>;

    /// Check if a brain region exists
    ///
    /// # Arguments
    /// * `region_id` - Brain region identifier
    ///
    /// # Returns
    /// * `bool` - True if brain region exists
    ///
    async fn brain_region_exists(&self, region_id: &str) -> ServiceResult<bool>;

    /// Get brain region ID of the root region (no parent).
    ///
    /// # Returns
    /// * `Option<String>` - Root region ID if one exists
    ///
    async fn get_root_region_id(&self) -> ServiceResult<Option<String>>;

    // ========================================================================
    // MORPHOLOGY OPERATIONS
    // ========================================================================

    /// Get all morphologies from the loaded genome
    ///
    /// # Returns
    /// * `HashMap<String, MorphologyInfo>` - All morphology definitions
    ///
    async fn get_morphologies(
        &self,
    ) -> ServiceResult<std::collections::HashMap<String, MorphologyInfo>>;

    /// Create a new morphology definition.
    ///
    /// This mutates the currently loaded RuntimeGenome (source of truth) and the in-memory
    /// morphology registry used by ConnectomeManager.
    ///
    /// # Errors
    /// * `ServiceError::InvalidState` - No genome loaded
    /// * `ServiceError::AlreadyExists` - Morphology already exists
    /// * `ServiceError::InvalidInput` - Invalid morphology payload
    async fn create_morphology(
        &self,
        morphology_id: String,
        morphology: feagi_evolutionary::Morphology,
    ) -> ServiceResult<()>;

    /// Update an existing morphology definition.
    ///
    /// This mutates the currently loaded RuntimeGenome (source of truth) and the in-memory
    /// morphology registry used by ConnectomeManager.
    ///
    /// # Errors
    /// * `ServiceError::InvalidState` - No genome loaded
    /// * `ServiceError::NotFound` - Morphology does not exist
    /// * `ServiceError::InvalidInput` - Invalid morphology payload
    async fn update_morphology(
        &self,
        morphology_id: String,
        morphology: feagi_evolutionary::Morphology,
    ) -> ServiceResult<()>;

    /// Delete a morphology definition by ID.
    ///
    /// This mutates the currently loaded RuntimeGenome (source of truth) and the in-memory
    /// morphology registry used by ConnectomeManager.
    ///
    /// # Errors
    /// * `ServiceError::InvalidState` - No genome loaded
    /// * `ServiceError::NotFound` - Morphology does not exist
    async fn delete_morphology(&self, morphology_id: &str) -> ServiceResult<()>;

    /// Rename a morphology definition.
    ///
    /// Updates the morphology registry and all references in cortical mappings
    /// (cortical_mapping_dst rules) across the loaded genome.
    ///
    /// # Errors
    /// * `ServiceError::InvalidState` - No genome loaded
    /// * `ServiceError::NotFound` - Old morphology does not exist
    /// * `ServiceError::AlreadyExists` - New morphology ID already exists
    /// * `ServiceError::InvalidInput` - Invalid old_id or new_id
    async fn rename_morphology(&self, old_id: &str, new_id: &str) -> ServiceResult<()>;

    // ========================================================================
    // CORTICAL MAPPING OPERATIONS
    // ========================================================================

    /// Update cortical mapping between two cortical areas
    ///
    /// # Arguments
    /// * `src_area_id` - Source cortical area ID
    /// * `dst_area_id` - Destination cortical area ID
    /// * `mapping_data` - List of connection specifications
    ///
    /// # Returns
    /// * `usize` - Number of synapses the mapping holds after the call: the freshly generated
    ///   count when the mapping was rebuilt, or the existing count when the rules are unchanged
    ///   or only plasticity settings changed (applied in place, nothing rebuilt)
    ///
    /// # Errors
    /// * `ServiceError::NotFound` - Source or destination area not found
    /// * `ServiceError::InvalidInput` - Invalid mapping data
    ///
    async fn update_cortical_mapping(
        &self,
        src_area_id: String,
        dst_area_id: String,
        mapping_data: Vec<serde_json::Value>,
    ) -> ServiceResult<usize> {
        Ok(self
            .update_cortical_mapping_with_mode(src_area_id, dst_area_id, mapping_data)
            .await?
            .synapse_count)
    }

    /// Designate exactly the ports a mapping `src -> dst` needs to cross region edges (the
    /// source as output port and the destination as input port of the regions whose edge it
    /// crosses). A mapping that crosses no edge designates nothing. Returns one plain-words
    /// notice per port designated.
    async fn designate_ports_for_mapping(
        &self,
        _src_area_id: &str,
        _dst_area_id: &str,
    ) -> ServiceResult<Vec<String>> {
        Ok(Vec::new())
    }

    /// Write one mapping of a genome import. Same as [`Self::update_cortical_mapping`] except the
    /// board rule is not enforced: loading or importing a genome never fails on mappings that
    /// cross a region edge outside its ports (the genome lint reports them).
    async fn update_cortical_mapping_for_import(
        &self,
        src_area_id: String,
        dst_area_id: String,
        mapping_data: Vec<serde_json::Value>,
    ) -> ServiceResult<usize> {
        self.update_cortical_mapping(src_area_id, dst_area_id, mapping_data)
            .await
    }

    /// Same as [`Self::update_cortical_mapping`], and also reports how the change was applied:
    /// `InPlace` (rules unchanged, or plasticity-only change applied to the existing synapses)
    /// or `Rebuilt` (synapses regenerated; array-format rules are always rebuilt).
    async fn update_cortical_mapping_with_mode(
        &self,
        src_area_id: String,
        dst_area_id: String,
        mapping_data: Vec<serde_json::Value>,
    ) -> ServiceResult<MappingUpdateOutcome>;

    /// Freeze (`true`) or resume (`false`) weight commits and associative synapse
    /// synthesis on `src -> dst`, keeping the rule and learned weights in place.
    /// Brain-instance runtime state (NPU, saved with the connectome); not stored in the genome.
    async fn set_mapping_plasticity_frozen(
        &self,
        _src_area_id: &str,
        _dst_area_id: &str,
        _frozen: bool,
    ) -> ServiceResult<()> {
        Err(ServiceError::NotImplemented(
            "set_mapping_plasticity_frozen is not available on this transport".to_string(),
        ))
    }

    /// Freeze (`true`) or resume (`false`) learning in one memory area: mappings into and out of
    /// it do not learn and its memory neurons keep their snapshot. Brain-instance runtime state.
    ///
    /// # Errors
    /// * `ServiceError::InvalidInput` - Unknown area id or the area is not a memory area
    async fn set_memory_area_learning_frozen(
        &self,
        _area_id: &str,
        _frozen: bool,
    ) -> ServiceResult<()> {
        Err(ServiceError::NotImplemented(
            "set_memory_area_learning_frozen is not available on this transport".to_string(),
        ))
    }

    /// Every learning-freeze switch that is on right now (base64 cortical ids).
    async fn learning_frozen_state(&self) -> ServiceResult<LearningFrozenState> {
        Err(ServiceError::NotImplemented(
            "learning_frozen_state is not available on this transport".to_string(),
        ))
    }

    // ========================================================================
    // CONNECTOME I/O OPERATIONS
    // ========================================================================

    /// Export the current connectome as a snapshot
    ///
    /// Captures regular neurons, synapses (including plastic and associative
    /// weight changes), and long-term memory neurons with synapses to/from them.
    /// Short-term memory and fire-ledger contents are not persisted.
    ///
    /// # Returns
    /// * `ConnectomeSnapshot` - Complete connectome state snapshot
    ///
    /// # Errors
    /// * `ServiceError::Backend` - Failed to export connectome from NPU
    /// * `ServiceError::NotImplemented` - Connectome I/O not available (feature disabled)
    ///
    #[cfg(feature = "connectome-io")]
    async fn export_connectome(
        &self,
        mode: feagi_npu_neural::types::connectome::ConnectomePersistMode,
    ) -> ServiceResult<feagi_npu_neural::types::connectome::ConnectomeSnapshot>;

    /// Import a connectome snapshot
    ///
    /// Replaces the entire NPU state with data from a saved connectome.
    /// This is the service layer interface for connectome import.
    ///
    /// # Arguments
    /// * `snapshot` - The connectome snapshot to import
    ///
    /// # Errors
    /// * `ServiceError::Backend` - Failed to import connectome into NPU
    /// * `ServiceError::InvalidInput` - Invalid snapshot data
    /// * `ServiceError::NotImplemented` - Connectome I/O not available (feature disabled)
    ///
    /// # Returns
    /// The import outcome, which reports memory neurons left out of the load because they no
    /// longer fit their area's pattern shape.
    #[cfg(feature = "connectome-io")]
    async fn import_connectome(
        &self,
        snapshot: feagi_npu_neural::types::connectome::ConnectomeSnapshot,
    ) -> ServiceResult<crate::types::ConnectomeImportOutcome>;

    /// Persist a first-class classifier assembly on the live connectome and genome.
    async fn upsert_classifier(
        &self,
        classifier: feagi_structures::genomic::classifiers::Classifier,
    ) -> ServiceResult<()>;

    /// Import stored `port_encoding` entries onto a region, keeping each entry's `source`.
    ///
    /// Service-level only (region import); the public region update stores `author` entries
    /// alone. Keys must be designated ports of the region (`Conflict` otherwise). The live
    /// region and the RuntimeGenome both receive the entries, and `wiring` entries are then
    /// re-derived from the current wiring like after any other change.
    async fn import_region_port_encoding(
        &self,
        region_id: &str,
        entries: serde_json::Map<String, serde_json::Value>,
    ) -> ServiceResult<()>;

    async fn list_classifiers(&self) -> ServiceResult<Vec<ClassifierInfo>>;

    /// Put IPU/OPU areas on the IO plate of `owner_agent_uuid` (a UUIDv7), creating the plate
    /// (new plate id, next free anchor) when the owner has none. Returns the plate id.
    ///
    /// # Errors
    /// * `InvalidInput` - owner is not a UUIDv7, or an area is not an IPU/OPU area
    /// * `NotFound` - an area does not exist
    /// * `Conflict` - an area sits on another owner's plate (the message names that owner)
    async fn assign_io_areas(
        &self,
        owner_agent_uuid: &str,
        label: &str,
        area_ids: Vec<String>,
    ) -> ServiceResult<String>;

    /// Delete the plate record and clear `io_plate_id` on its areas. Every mapping into and out
    /// of those areas is deleted with its synapses; the areas, their neurons and positions stay.
    ///
    /// Returns the unlocked area ids and how many mappings were removed.
    async fn unlock_io_plate(&self, plate_id: &str) -> ServiceResult<IoPlateUnlockResult>;

    /// Merge entries into the index map of the plate owned by `owner_agent_uuid`
    /// (`io_index_key` -> assigned unit index).
    ///
    /// # Errors
    /// * `NotFound` - the owner has no plate
    async fn set_io_plate_index_map(
        &self,
        owner_agent_uuid: &str,
        entries: std::collections::BTreeMap<String, u16>,
    ) -> ServiceResult<()>;

    /// Move a plate anchor (root-region space). Real area coordinates do not change.
    async fn move_io_plate(&self, plate_id: &str, anchor: [i32; 3]) -> ServiceResult<()>;

    /// Change a plate label.
    async fn set_io_plate_label(&self, plate_id: &str, label: &str) -> ServiceResult<()>;

    /// Set the current IO plate reservation scope (an opaque string; `None` fails open) and
    /// re-apply the rule to the live plates: plates whose scope is missing or differs are
    /// dropped and their areas set Unassigned and unwired. Returns the dropped plate ids. Setting the old
    /// scope back does not restore them.
    async fn set_io_plate_reservation_scope(
        &self,
        scope: Option<String>,
    ) -> ServiceResult<Vec<String>>;

    /// The current IO plate reservation scope.
    async fn get_io_plate_reservation_scope(&self) -> ServiceResult<Option<String>>;

    /// Every plate, sorted by plate id.
    async fn list_io_plates(&self) -> ServiceResult<Vec<IoPlateInfo>>;

    /// The plate owned by an agent, if any.
    async fn get_io_plate_for_owner(
        &self,
        owner_agent_uuid: &str,
    ) -> ServiceResult<Option<IoPlateInfo>>;

    /// The plate an area is assigned to; `None` when the area is Unassigned.
    async fn get_io_plate_for_area(&self, area_id: &str) -> ServiceResult<Option<IoPlateInfo>>;

    async fn get_classifier(&self, classifier_id: &str) -> ServiceResult<ClassifierInfo>;

    /// Move scan-twin ownership from one field source to another without deleting the stamp.
    async fn rekey_memory_twin_source(
        &self,
        memory_area_id: &str,
        old_src_area_id: &str,
        new_src_area_id: &str,
    ) -> ServiceResult<()>;

    /// Remove the classifier record and delete its owned internals.
    async fn delete_classifier(&self, classifier_id: &str) -> ServiceResult<()>;

    /// Reset learned synapse weights of the mapping `src -> dst` to the weight synaptogenesis
    /// assigns for it (the rule's `postSynapticCurrent_multiplier`) and clear per-synapse
    /// plasticity state (eligibility traces). Genome and neuron membrane state are untouched.
    ///
    /// # Errors
    /// * `ServiceError::NotFound` - source/destination area or the mapping does not exist
    /// * `ServiceError::InvalidInput` - rules of the mapping disagree on the initial weight
    async fn reset_mapping_weights(
        &self,
        src_area_id: &str,
        dst_area_id: &str,
    ) -> ServiceResult<MappingWeightsResetInfo>;

    /// Reset learned weights of every mapping whose destination is `dst_area_id`.
    ///
    /// # Errors
    /// * `ServiceError::NotFound` - the area does not exist
    async fn reset_area_incoming_weights(
        &self,
        dst_area_id: &str,
    ) -> ServiceResult<AreaIncomingWeightsResetInfo>;
}
