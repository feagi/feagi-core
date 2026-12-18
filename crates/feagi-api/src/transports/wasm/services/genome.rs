// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

//! WASM Genome Service (stub - read-only)

use async_trait::async_trait;
use feagi_evolutionary::RuntimeGenome;
use feagi_services::traits::genome_service::GenomeService;
use feagi_services::types::errors::{ServiceError, ServiceResult};
use feagi_services::types::*;
use std::sync::Arc;

pub struct WasmGenomeService {
    genome: Arc<RuntimeGenome>,
}

impl WasmGenomeService {
    pub fn new(genome: Arc<RuntimeGenome>) -> Self {
        Self { genome }
    }
}

#[async_trait]
impl GenomeService for WasmGenomeService {
    async fn load_genome(&self, _params: LoadGenomeParams) -> ServiceResult<GenomeInfo> {
        Err(ServiceError::NotImplemented(
            "WASM mode genome loading handled by FeagiEngine".to_string(),
        ))
    }

    async fn save_genome(&self, _params: SaveGenomeParams) -> ServiceResult<String> {
        // TODO: Serialize RuntimeGenome to JSON
        Err(ServiceError::NotImplemented(
            "WASM mode genome saving not yet implemented".to_string(),
        ))
    }

    async fn export_region_genome(&self, region_id: String) -> ServiceResult<String> {
        let subset = feagi_evolutionary::subset_runtime_genome_for_region_branch(
            &self.genome,
            &region_id,
            // This transport has no connectome to count synapses in.
            |_| 0,
        )
        .map_err(|e| match e {
            feagi_evolutionary::EvoError::InvalidRegion(msg) => ServiceError::InvalidInput(msg),
            other => ServiceError::Internal(other.to_string()),
        })?;
        feagi_evolutionary::save_genome_to_json(&subset).map_err(|e| {
            ServiceError::Internal(format!("Failed to serialize region genome: {}", e))
        })
    }

    async fn get_genome_info(&self) -> ServiceResult<GenomeInfo> {
        Ok(GenomeInfo {
            genome_id: self.genome.metadata.genome_id.clone(),
            genome_title: self.genome.metadata.genome_title.clone(),
            version: self.genome.metadata.version.clone(),
            cortical_area_count: self.genome.cortical_areas.len(),
            brain_region_count: self.genome.brain_regions.len(),
            simulation_timestep: 0.0, // TODO: Extract from physiology config
            genome_num: None,
            genome_timestamp: Some(self.genome.metadata.timestamp as i64),
            genome_loaded: true, // the wasm genome is not optional
        })
    }

    async fn validate_genome(&self, _json_str: String) -> ServiceResult<bool> {
        Err(ServiceError::NotImplemented(
            "WASM mode genome validation not yet implemented".to_string(),
        ))
    }

    async fn reset_connectome(&self) -> ServiceResult<()> {
        Err(ServiceError::NotImplemented(
            "WASM mode is read-only".to_string(),
        ))
    }

    async fn update_cortical_area(
        &self,
        _cortical_id: &str,
        _changes: std::collections::HashMap<String, serde_json::Value>,
    ) -> ServiceResult<CorticalAreaInfo> {
        Err(ServiceError::NotImplemented(
            "WASM mode is read-only".to_string(),
        ))
    }

    async fn create_cortical_areas(
        &self,
        _params: Vec<CreateCorticalAreaParams>,
    ) -> ServiceResult<Vec<CorticalAreaInfo>> {
        Err(ServiceError::NotImplemented(
            "WASM mode is read-only".to_string(),
        ))
    }

    async fn list_modulator_types(&self) -> ServiceResult<Vec<String>> {
        Ok(feagi_structures::genomic::ModulatorKind::all()
            .iter()
            .map(|kind| kind.as_str().to_string())
            .collect())
    }

    async fn list_modulators(&self) -> ServiceResult<serde_json::Value> {
        Ok(self.genome.modulators.to_json())
    }

    async fn get_modulator(&self, id: &str) -> ServiceResult<serde_json::Value> {
        self.genome
            .modulators
            .get(id)
            .map(|instance| instance.to_json())
            .ok_or_else(|| ServiceError::NotFound {
                resource: "modulator".to_string(),
                id: id.to_string(),
            })
    }

    async fn create_modulator(
        &self,
        _id: String,
        _write: feagi_evolutionary::ModulatorWrite,
    ) -> ServiceResult<serde_json::Value> {
        Err(ServiceError::NotImplemented(
            "WASM mode is read-only".to_string(),
        ))
    }

    async fn update_modulator(
        &self,
        _id: &str,
        _write: feagi_evolutionary::ModulatorWrite,
    ) -> ServiceResult<serde_json::Value> {
        Err(ServiceError::NotImplemented(
            "WASM mode is read-only".to_string(),
        ))
    }

    async fn rename_modulator(&self, _old_id: &str, _new_id: String) -> ServiceResult<()> {
        Err(ServiceError::NotImplemented(
            "WASM mode is read-only".to_string(),
        ))
    }

    async fn modulator_usage(&self, id: &str) -> ServiceResult<serde_json::Value> {
        if !self.genome.modulators.contains(id) {
            return Err(ServiceError::NotFound {
                resource: "modulator".to_string(),
                id: id.to_string(),
            });
        }
        Ok(serde_json::json!({ "areas": [], "mappings": [] }))
    }

    async fn delete_modulator(&self, _id: &str, _force: bool) -> ServiceResult<()> {
        Err(ServiceError::NotImplemented(
            "WASM mode is read-only".to_string(),
        ))
    }

    async fn set_simulation_timestep(&self, _timestep_s: f64) -> ServiceResult<f64> {
        Err(ServiceError::NotImplemented(
            "WASM mode is read-only".to_string(),
        ))
    }
}
