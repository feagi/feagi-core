// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*!
Runtime control service trait.

Defines the stable interface for controlling the FEAGI burst engine runtime.

Copyright 2025 Neuraville Inc.
Licensed under the Apache License, Version 2.0
*/

use crate::types::*;
use async_trait::async_trait;

/// Manual stimulation injection behavior.
///
/// - `Candidate`: inject into FCL candidates (normal dynamics path)
/// - `ForceFire`: stage neurons to be emitted in next burst fire queue
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManualStimulationMode {
    Candidate,
    ForceFire,
}

/// Idle time after which a fire-history subscription is dropped on the next read.
pub const FIRE_HISTORY_SUBSCRIPTION_TTL: std::time::Duration = std::time::Duration::from_secs(300);

/// Per-area fire-queue sample: `(neuron_ids, x, y, z, membrane_potentials)`.
pub type FireQueueAreaSample = (Vec<u32>, Vec<u32>, Vec<u32>, Vec<u32>, Vec<f32>);

/// A fire-queue sample together with the burst it was taken from.
///
/// `areas` is empty when that burst fired nothing; `burst` still names it.
#[derive(Debug, Clone, Default)]
pub struct FireQueueSnapshot {
    /// Burst number the sample belongs to.
    pub burst: u64,
    /// Fired neurons per cortical index.
    pub areas: std::collections::HashMap<u32, FireQueueAreaSample>,
}

/// Force-fire voxels of one area: `(x, y, z, potential)`.
pub type StimulusVoxels = Vec<(u32, u32, u32, f32)>;

/// One scheduled force-fire injection: all `areas` fire on the same burst.
#[derive(Debug, Clone)]
pub struct StimulusScheduleEntry {
    /// Burst offset from the next burst (0 = next burst).
    pub burst_offset: u64,
    /// `(base64 cortical id, [(x, y, z, potential)])` per area.
    pub areas: Vec<(String, StimulusVoxels)>,
}

/// How a repeating stimulus schedule ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StimulusRepeatEnd {
    /// Last burst a replay may fire on (absolute, inclusive).
    UntilBurst(u64),
    /// Window of `n` bursts starting at the first entry's burst (a period-1 single-entry
    /// schedule fires exactly `n` bursts).
    ForBursts(u64),
}

/// Caps applied to a new stimulus schedule; the caller reads them from the central config.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StimulusScheduleLimits {
    /// Most schedules active at once.
    pub max_schedules: usize,
    /// Most voxels one schedule may carry, summed over its entries and areas.
    pub max_voxels_per_schedule: usize,
}

/// A stimulus schedule to register.
#[derive(Debug, Clone)]
pub struct StimulusScheduleRequest {
    pub entries: Vec<StimulusScheduleEntry>,
    /// Replay period in bursts; must be greater than the span of the offsets (last minus first
    /// `burst_offset`).
    pub repeat_period_bursts: Option<u64>,
    /// End of the repeat; `None` repeats until cancelled. Requires `repeat_period_bursts`.
    pub repeat_end: Option<StimulusRepeatEnd>,
    /// Optional label (trimmed, 1..=64 characters).
    pub label: Option<String>,
    pub limits: StimulusScheduleLimits,
}

/// Receipt for an accepted stimulus schedule (absolute burst indexes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StimulusScheduleReceipt {
    pub schedule_id: u64,
    pub start_burst: u64,
    /// Last burst the schedule can fire on; `None` for a repeat that runs until cancelled.
    pub end_burst: Option<u64>,
    /// Inclusive repeat end; `None` unless the repeat is bounded.
    pub repeat_until_burst: Option<u64>,
    pub label: Option<String>,
}

/// An active stimulus schedule with its not-yet-fired entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StimulusScheduleStatus {
    pub schedule_id: u64,
    pub start_burst: u64,
    /// Last burst the schedule can fire on; `None` for a repeat that runs until cancelled.
    pub end_burst: Option<u64>,
    pub remaining_entries: usize,
    /// Absolute burst of the next entry still to fire.
    pub next_burst: Option<u64>,
    /// Replay period in bursts when the schedule repeats.
    pub repeat_period_bursts: Option<u64>,
    /// Inclusive repeat end; `None` unless the repeat is bounded.
    pub repeat_until_burst: Option<u64>,
    pub label: Option<String>,
}

/// Which stimulus schedules a renew applies to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StimulusRenewTarget {
    Id(u64),
    Label(String),
}

/// Renew outcome for one schedule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StimulusRenewResult {
    pub schedule_id: u64,
    /// `Ok(new inclusive end burst)`, or why this schedule was not renewed.
    pub outcome: Result<u64, String>,
}

/// Runtime control service (transport-agnostic)
#[async_trait]
pub trait RuntimeService: Send + Sync {
    /// Start the burst engine
    ///
    /// Begins executing neural bursts at the configured frequency.
    ///
    /// # Errors
    /// * `ServiceError::InvalidState` - Already running
    /// * `ServiceError::Backend` - Failed to start burst engine
    ///
    async fn start(&self) -> ServiceResult<()>;

    /// Stop the burst engine
    ///
    /// Gracefully stops burst execution.
    ///
    /// # Errors
    /// * `ServiceError::Backend` - Failed to stop burst engine
    ///
    async fn stop(&self) -> ServiceResult<()>;

    /// Pause the burst engine
    ///
    /// Temporarily pauses burst execution without stopping the thread.
    ///
    /// # Errors
    /// * `ServiceError::InvalidState` - Not running
    /// * `ServiceError::Backend` - Failed to pause
    ///
    async fn pause(&self) -> ServiceResult<()>;

    /// Resume the burst engine
    ///
    /// Resumes burst execution after pause.
    ///
    /// # Errors
    /// * `ServiceError::InvalidState` - Not paused
    /// * `ServiceError::Backend` - Failed to resume
    ///
    async fn resume(&self) -> ServiceResult<()>;

    /// Run `n` bursts while the engine is held (paused), then stay held.
    ///
    /// The bursts run back to back with no pacing sleep. The newest sensory frame received
    /// while held is injected in the first stepped burst. Returns after burst `n`'s motor
    /// publish, with the burst counter.
    ///
    /// # Returns
    /// * `u64` - The burst counter after burst `n`
    ///
    /// # Errors
    /// * `ServiceError::InvalidState` - Engine is not held, `n` is 0, or the step was
    ///   interrupted (resume or stop)
    ///
    async fn step(&self, n: u32) -> ServiceResult<u64>;

    /// Get runtime status
    ///
    /// Returns the current state of the burst engine.
    ///
    /// # Returns
    /// * `RuntimeStatus` - Current runtime status
    ///
    async fn get_status(&self) -> ServiceResult<RuntimeStatus>;

    /// Set burst frequency
    ///
    /// Changes the burst execution frequency (Hz).
    ///
    /// # Arguments
    /// * `frequency_hz` - New frequency in Hz (e.g., 30.0)
    ///
    /// # Errors
    /// * `ServiceError::InvalidInput` - Invalid frequency (must be > 0)
    ///
    async fn set_frequency(&self, frequency_hz: f64) -> ServiceResult<()>;

    /// Get current burst count
    ///
    /// Returns the total number of bursts executed since start.
    ///
    /// # Returns
    /// * `u64` - Total burst count
    ///
    async fn get_burst_count(&self) -> ServiceResult<u64>;

    /// Reset burst count
    ///
    /// Resets the burst counter to zero.
    ///
    async fn reset_burst_count(&self) -> ServiceResult<()>;

    /// Get FCL (Fire Candidate List) snapshot for monitoring
    ///
    /// Returns vector of (neuron_id, potential) pairs from last burst
    ///
    /// # Returns
    /// * `Vec<(u64, f32)>` - Neuron IDs and their membrane potentials
    ///
    async fn get_fcl_snapshot(&self) -> ServiceResult<Vec<(u64, f32)>>;

    /// Get Fire Candidate List snapshot with cortical area information
    ///
    /// Returns the last FCL snapshot with cortical_idx for each neuron.
    /// This avoids the need to query cortical_area for each neuron separately.
    ///
    /// # Returns
    /// * `Vec<(u64, u32, f32)>` - (neuron_id, cortical_idx, membrane_potential) tuples
    ///
    async fn get_fcl_snapshot_with_cortical_idx(&self) -> ServiceResult<Vec<(u64, u32, f32)>>;

    /// Get Fire Queue sample for monitoring
    ///
    /// Returns neurons that actually fired in the last burst, organized by cortical area
    ///
    /// # Returns
    /// * `HashMap<u32, (Vec<u32>, Vec<u32>, Vec<u32>, Vec<u32>, Vec<f32>)>` - Area data
    ///
    async fn get_fire_queue_sample(
        &self,
    ) -> ServiceResult<
        std::collections::HashMap<u32, (Vec<u32>, Vec<u32>, Vec<u32>, Vec<u32>, Vec<f32>)>,
    >;

    /// Fire Queue sample labelled with the burst it came from.
    ///
    /// Returns `None` when no burst is cached (before the first burst, or after a genome
    /// load cleared the cache). An empty `areas` map means that burst fired nothing.
    ///
    /// The default pairs `get_fire_queue_sample` with a separate `get_burst_count` read, so
    /// the label can be off by a burst. Implementations that own the cache must override
    /// it and return the number stored with the sample.
    async fn get_fire_queue_snapshot(&self) -> ServiceResult<Option<FireQueueSnapshot>> {
        let areas = self.get_fire_queue_sample().await?;
        let burst = self.get_burst_count().await?;
        Ok(Some(FireQueueSnapshot { burst, areas }))
    }

    /// Fired-neuron count per cortical area in the last burst, as
    /// `(cortical_idx, fired_count)` pairs. For monitors that need counts only.
    /// The default derives them from `get_fire_queue_sample`; implementations
    /// should override it to avoid copying neuron data.
    async fn get_fire_queue_counts(&self) -> ServiceResult<Vec<(u32, u32)>> {
        Ok(self
            .get_fire_queue_sample()
            .await?
            .into_iter()
            .map(|(cortical_idx, (neuron_ids, _, _, _, _))| (cortical_idx, neuron_ids.len() as u32))
            .collect())
    }

    /// Get Fire Ledger window configurations for all cortical areas
    ///
    /// # Returns
    /// * `Vec<(u32, usize)>` - (cortical_idx, window_size) pairs
    ///
    async fn get_fire_ledger_configs(&self) -> ServiceResult<Vec<(u32, usize)>>;

    /// Configure Fire Ledger window size for a cortical area
    ///
    /// # Arguments
    /// * `cortical_idx` - Cortical area index
    /// * `window_size` - Number of bursts to retain in history
    ///
    async fn configure_fire_ledger_window(
        &self,
        cortical_idx: u32,
        window_size: usize,
    ) -> ServiceResult<()>;

    /// Get FCL/FQ sampler configuration
    ///
    /// # Returns
    /// * `(f64, u32)` - (frequency_hz, consumer_type) where consumer: 1=viz, 2=motor, 3=both
    ///
    /// Subscribe to burst-aligned fire history for `areas` (cortical indices), keeping at
    /// least `bursts` frames per area in the Fire Ledger. Ledger tracking that exists for
    /// plasticity or memory is only ever grown, never shrunk. Idempotent; refreshes the
    /// subscription's idle timer. Returns `(cortical_idx, window_now)` per area.
    async fn subscribe_fire_history(
        &self,
        _areas: &[u32],
        _bursts: usize,
    ) -> ServiceResult<Vec<(u32, usize)>> {
        Err(ServiceError::NotImplemented(
            "fire history is not available on this transport".to_string(),
        ))
    }

    /// Drop fire-history subscriptions for `areas`, restoring the ledger window each area had
    /// before (untracking areas that were not tracked). Returns how many were dropped.
    async fn unsubscribe_fire_history(&self, _areas: &[u32]) -> ServiceResult<usize> {
        Err(ServiceError::NotImplemented(
            "fire history is not available on this transport".to_string(),
        ))
    }

    /// The last `bursts` frames of each area in `areas`. Subscribes the areas first (see
    /// [`Self::subscribe_fire_history`]), so the first read after a subscription returns
    /// only the frames recorded since. Subscriptions idle for longer than the service's
    /// TTL are dropped on the next read.
    async fn get_fire_history(&self, _areas: &[u32], _bursts: usize) -> ServiceResult<FireHistory> {
        Err(ServiceError::NotImplemented(
            "fire history is not available on this transport".to_string(),
        ))
    }

    async fn get_fcl_sampler_config(&self) -> ServiceResult<(f64, u32)>;

    /// Set FCL/FQ sampler configuration
    ///
    /// # Arguments
    /// * `frequency` - Optional sampling frequency in Hz
    /// * `consumer` - Optional consumer type (1=viz, 2=motor, 3=both)
    ///
    async fn set_fcl_sampler_config(
        &self,
        frequency: Option<f64>,
        consumer: Option<u32>,
    ) -> ServiceResult<()>;

    /// Get FCL sample rate for a specific cortical area
    ///
    /// # Arguments
    /// * `area_id` - Cortical area ID (cortical_idx)
    ///
    /// # Returns
    /// * `f64` - Sample rate in Hz
    ///
    async fn get_area_fcl_sample_rate(&self, area_id: u32) -> ServiceResult<f64>;

    /// Set FCL sample rate for a specific cortical area
    ///
    /// # Arguments
    /// * `area_id` - Cortical area ID (cortical_idx)
    /// * `sample_rate` - Sample rate in Hz
    ///
    async fn set_area_fcl_sample_rate(&self, area_id: u32, sample_rate: f64) -> ServiceResult<()>;

    /// Inject sensory data by cortical area ID and coordinates
    ///
    /// Takes cortical ID (base64 string) and coordinates with potential values,
    /// converts coordinates to neuron IDs, and injects them into FCL.
    ///
    /// # Arguments
    /// * `cortical_id` - Base64 encoded cortical area ID
    /// * `xyzp_data` - Vector of (x, y, z, potential) tuples
    ///
    /// # Returns
    /// * Number of neurons successfully injected
    ///
    /// # Errors
    /// * `ServiceError::NotFound` - Cortical area not found
    /// * `ServiceError::InvalidInput` - Invalid cortical ID format
    ///
    async fn inject_sensory_by_coordinates(
        &self,
        cortical_id: &str,
        xyzp_data: &[(u32, u32, u32, f32)],
        mode: ManualStimulationMode,
    ) -> ServiceResult<usize>;

    /// Schedule force-fire injections at burst offsets, resolved to absolute burst indexes now
    /// (offset 0 = next burst). Injection reuses the manual-stimulation force-fire path.
    /// With `repeat_period_bursts` the entries replay every period (greater than the span of the
    /// `burst_offset` values, last minus first) until cancelled, or until `repeat_end` when one is given.
    ///
    /// # Errors
    /// * `ServiceError::InvalidInput` - invalid schedule, label or repeat end, or a cap in
    ///   `limits` would be exceeded
    async fn schedule_stimulus(
        &self,
        _request: StimulusScheduleRequest,
    ) -> ServiceResult<StimulusScheduleReceipt> {
        Err(ServiceError::NotImplemented(
            "stimulus schedules are not supported by this runtime service".to_string(),
        ))
    }

    /// Cancel a stimulus schedule; returns whether it was active.
    async fn cancel_stimulus_schedule(&self, _schedule_id: u64) -> ServiceResult<bool> {
        Err(ServiceError::NotImplemented(
            "stimulus schedules are not supported by this runtime service".to_string(),
        ))
    }

    /// Cancel every stimulus schedule with `label`; returns the cancelled ids (empty when none
    /// matched).
    async fn cancel_stimulus_schedules_by_label(&self, _label: &str) -> ServiceResult<Vec<u64>> {
        Err(ServiceError::NotImplemented(
            "stimulus schedules are not supported by this runtime service".to_string(),
        ))
    }

    /// Move the end of bounded repeating schedules to the current burst plus `bursts`
    /// (inclusive). One result per matching schedule; a schedule that cannot be renewed
    /// reports an error entry instead of failing the call. Empty when nothing matched.
    async fn renew_stimulus_schedules(
        &self,
        _target: StimulusRenewTarget,
        _bursts: u64,
    ) -> ServiceResult<Vec<StimulusRenewResult>> {
        Err(ServiceError::NotImplemented(
            "stimulus schedules are not supported by this runtime service".to_string(),
        ))
    }

    /// List active stimulus schedules.
    async fn list_stimulus_schedules(&self) -> ServiceResult<Vec<StimulusScheduleStatus>> {
        Err(ServiceError::NotImplemented(
            "stimulus schedules are not supported by this runtime service".to_string(),
        ))
    }

    /// Register motor subscriptions with per-agent rate limits.
    ///
    /// Output is event-based: the agent gets a frame only when a subscribed area fired, plus one
    /// trailing empty frame when firing stops. `rate_hz` caps frames per second; firing in skipped
    /// bursts is merged into the next frame.
    ///
    /// # Arguments
    /// * `agent_id` - Unique agent identifier
    /// * `cortical_ids` - List of cortical IDs to subscribe to
    /// * `rate_hz` - Motor publish rate (Hz)
    ///
    async fn register_motor_subscriptions(
        &self,
        agent_id: &str,
        cortical_ids: Vec<String>,
        rate_hz: f64,
    ) -> ServiceResult<()>;

    /// Register visualization subscriptions with per-agent rate limits.
    ///
    /// # Arguments
    /// * `agent_id` - Unique agent identifier
    /// * `rate_hz` - Visualization publish rate (Hz)
    ///
    async fn register_visualization_subscriptions(
        &self,
        agent_id: &str,
        rate_hz: f64,
    ) -> ServiceResult<()>;

    /// Unregister motor subscriptions for a disconnected agent.
    ///
    /// Called when an agent is deregistered (e.g. descriptor replacement, timeout).
    fn unregister_motor_subscriptions(&self, agent_id: &str);

    /// Unregister visualization subscriptions for a disconnected agent.
    ///
    /// Called when an agent is deregistered (e.g. descriptor replacement, timeout).
    fn unregister_visualization_subscriptions(&self, agent_id: &str);

    /// Reset live neural state for cortical areas by **cortical index** (NPU internal index).
    ///
    /// Clears membrane potentials, refractory state, consecutive fire counters, and removes
    /// matching neurons from the fire-candidate list for each area.
    ///
    /// # Returns
    /// `(cortical_idx, neurons_reset)` per requested index.
    async fn reset_cortical_area_states(
        &self,
        cortical_indices: &[u32],
    ) -> ServiceResult<Vec<(u32, usize)>>;

    /// Delete specific memory neurons of one memory area by global neuron id.
    ///
    /// Every id must be an active memory neuron of `cortical_idx`, otherwise nothing is
    /// deleted and the error names the offending ids. Removes the neurons' synapses, replay
    /// frames and runtime state; other neurons of the area are untouched.
    ///
    /// # Returns
    /// Number of memory neurons deleted.
    async fn delete_memory_neurons(
        &self,
        _cortical_idx: u32,
        _neuron_ids: &[u32],
    ) -> ServiceResult<usize> {
        Err(ServiceError::NotImplemented(
            "delete_memory_neurons is not supported by this runtime service".to_string(),
        ))
    }

    /// Remove all motor subscriptions.
    ///
    /// Used by strict genome transitions to ensure no stale agent-session
    /// subscriptions remain after genome replacement.
    fn clear_all_motor_subscriptions(&self);

    /// Remove all visualization subscriptions.
    ///
    /// Used by strict genome transitions to ensure no stale visualization
    /// subscribers remain after genome replacement.
    fn clear_all_visualization_subscriptions(&self);
}
