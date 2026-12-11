// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

//! [`GenomeService`] decorator that records successful mutations in the change ledger.

use super::context::current_change_context;
use super::ledger::ChangeLedger;
use super::snapshot::{area_snapshot, areas_snapshot};
use super::types::GenomeChangeOperation;
use crate::traits::{ConnectomeService, GenomeService};
use crate::types::*;
use async_trait::async_trait;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

/// Wraps a genome service; reads and failed calls pass through unrecorded.
pub struct RecordingGenomeService {
    inner: Arc<dyn GenomeService + Send + Sync>,
    /// Unwrapped connectome service, used only to snapshot state around a change.
    reads: Arc<dyn ConnectomeService + Send + Sync>,
    ledger: Arc<ChangeLedger>,
}

impl RecordingGenomeService {
    pub fn new(
        inner: Arc<dyn GenomeService + Send + Sync>,
        reads: Arc<dyn ConnectomeService + Send + Sync>,
        ledger: Arc<ChangeLedger>,
    ) -> Self {
        Self {
            inner,
            reads,
            ledger,
        }
    }
}

impl RecordingGenomeService {
    /// Record one `CreateModulator` entry (instance plus its driver area).
    fn record_modulator_create(
        &self,
        id: String,
        write: feagi_evolutionary::ModulatorWrite,
        created: Value,
    ) -> Value {
        let driver_cortical_id = created
            .get("driver_cortical_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        self.ledger.record(
            GenomeChangeOperation::CreateModulator {
                modulator_id: id,
                write: Box::new(write),
                driver_cortical_id,
            },
            None,
            Some(created.clone()),
            &current_change_context(),
        );
        created
    }
}

#[async_trait]
impl GenomeService for RecordingGenomeService {
    async fn load_genome(&self, params: LoadGenomeParams) -> ServiceResult<GenomeInfo> {
        let info = self.inner.load_genome(params).await?;
        self.ledger.record(
            GenomeChangeOperation::GenomeLoaded {
                genome_id: info.genome_id.clone(),
                genome_title: info.genome_title.clone(),
            },
            None,
            None,
            &current_change_context(),
        );
        Ok(info)
    }

    async fn save_genome(&self, params: SaveGenomeParams) -> ServiceResult<String> {
        self.inner.save_genome(params).await
    }

    async fn export_region_genome(&self, region_id: String) -> ServiceResult<String> {
        self.inner.export_region_genome(region_id).await
    }

    async fn get_genome_info(&self) -> ServiceResult<GenomeInfo> {
        self.inner.get_genome_info().await
    }

    async fn validate_genome(&self, json_str: String) -> ServiceResult<bool> {
        self.inner.validate_genome(json_str).await
    }

    async fn reset_connectome(&self) -> ServiceResult<()> {
        self.inner.reset_connectome().await?;
        self.ledger.record(
            GenomeChangeOperation::ConnectomeReset,
            None,
            None,
            &current_change_context(),
        );
        Ok(())
    }

    async fn update_cortical_area(
        &self,
        cortical_id: &str,
        changes: HashMap<String, Value>,
    ) -> ServiceResult<CorticalAreaInfo> {
        let before = area_snapshot(self.reads.as_ref(), cortical_id).await;
        let info = self
            .inner
            .update_cortical_area(cortical_id, changes.clone())
            .await?;
        let after = area_snapshot(self.reads.as_ref(), &info.cortical_id).await;
        self.ledger.record(
            GenomeChangeOperation::UpdateCorticalArea {
                cortical_id: cortical_id.to_string(),
                changes,
            },
            before,
            after,
            &current_change_context(),
        );
        Ok(info)
    }

    async fn move_io_groups(&self, moves: Vec<IoGroupMove>) -> ServiceResult<Vec<IoGroupRename>> {
        let old_ids: Vec<&str> = moves.iter().map(|m| m.cortical_id.as_str()).collect();
        let before = areas_snapshot(self.reads.as_ref(), &old_ids).await;
        let renamed = self.inner.move_io_groups(moves.clone()).await?;
        let new_ids: Vec<&str> = renamed.iter().map(|r| r.new_id.as_str()).collect();
        let after = areas_snapshot(self.reads.as_ref(), &new_ids).await;
        if !renamed.is_empty() {
            self.ledger.record(
                GenomeChangeOperation::MoveIoGroups { moves },
                before,
                after,
                &current_change_context(),
            );
        }
        Ok(renamed)
    }

    async fn create_cortical_areas(
        &self,
        params: Vec<CreateCorticalAreaParams>,
    ) -> ServiceResult<Vec<CorticalAreaInfo>> {
        let created = self.inner.create_cortical_areas(params.clone()).await?;
        let ids: Vec<&str> = created.iter().map(|a| a.cortical_id.as_str()).collect();
        let after = areas_snapshot(self.reads.as_ref(), &ids).await;
        self.ledger.record(
            GenomeChangeOperation::CreateCorticalAreas { params },
            None,
            after,
            &current_change_context(),
        );
        Ok(created)
    }

    async fn list_modulator_types(&self) -> ServiceResult<Vec<String>> {
        self.inner.list_modulator_types().await
    }

    async fn list_modulators(&self) -> ServiceResult<serde_json::Value> {
        self.inner.list_modulators().await
    }

    async fn get_modulator(&self, id: &str) -> ServiceResult<serde_json::Value> {
        self.inner.get_modulator(id).await
    }

    async fn create_modulator(
        &self,
        id: String,
        write: feagi_evolutionary::ModulatorWrite,
    ) -> ServiceResult<serde_json::Value> {
        let created = self
            .inner
            .create_modulator(id.clone(), write.clone())
            .await?;
        Ok(self.record_modulator_create(id, write, created))
    }

    async fn create_modulator_with_driver(
        &self,
        id: String,
        write: feagi_evolutionary::ModulatorWrite,
        driver_cortical_id: &str,
    ) -> ServiceResult<serde_json::Value> {
        let created = self
            .inner
            .create_modulator_with_driver(id.clone(), write.clone(), driver_cortical_id)
            .await?;
        Ok(self.record_modulator_create(id, write, created))
    }

    async fn update_modulator(
        &self,
        id: &str,
        write: feagi_evolutionary::ModulatorWrite,
    ) -> ServiceResult<serde_json::Value> {
        let before = self.inner.get_modulator(id).await.ok();
        let updated = self.inner.update_modulator(id, write.clone()).await?;
        self.ledger.record(
            GenomeChangeOperation::UpdateModulator {
                modulator_id: id.to_string(),
                write: Box::new(write),
            },
            before,
            Some(updated.clone()),
            &current_change_context(),
        );
        Ok(updated)
    }

    async fn rename_modulator(&self, old_id: &str, new_id: String) -> ServiceResult<()> {
        let before = self.inner.get_modulator(old_id).await.ok();
        self.inner.rename_modulator(old_id, new_id.clone()).await?;
        let after = self.inner.get_modulator(&new_id).await.ok();
        self.ledger.record(
            GenomeChangeOperation::RenameModulator {
                old_id: old_id.to_string(),
                new_id,
            },
            before,
            after,
            &current_change_context(),
        );
        Ok(())
    }

    async fn modulator_usage(&self, id: &str) -> ServiceResult<serde_json::Value> {
        self.inner.modulator_usage(id).await
    }

    async fn delete_modulator(&self, id: &str, force: bool) -> ServiceResult<()> {
        let before = self.inner.get_modulator(id).await.ok();
        self.inner.delete_modulator(id, force).await?;
        self.ledger.record(
            GenomeChangeOperation::DeleteModulator {
                modulator_id: id.to_string(),
                force,
            },
            before,
            None,
            &current_change_context(),
        );
        Ok(())
    }

    async fn set_simulation_timestep(&self, timestep_s: f64) -> ServiceResult<f64> {
        let before = self
            .inner
            .get_genome_info()
            .await
            .ok()
            .map(|info| serde_json::json!({ "simulation_timestep": info.simulation_timestep }));
        let stored = self.inner.set_simulation_timestep(timestep_s).await?;
        self.ledger.record(
            GenomeChangeOperation::SetSimulationTimestep { timestep_s: stored },
            before,
            Some(serde_json::json!({ "simulation_timestep": stored })),
            &current_change_context(),
        );
        Ok(stored)
    }
}
