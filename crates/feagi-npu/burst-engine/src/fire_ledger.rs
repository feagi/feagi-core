// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*
 * Copyright 2025 Neuraville Inc.
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 */

//! FireLedger - Dense, burst-aligned firing history for memory + STDP.
//!
//! Key semantics:
//! - Dense: tracked areas receive a frame every burst (explicit empty frames when silent).
//! - Burst-aligned: windows are defined by timestep range, not "last N firing events".
//! - Tracked-only: history is stored only for explicitly tracked cortical areas.
//! - Deterministic: no implicit defaults; errors are explicit.

use ahash::AHashMap;
use roaring::RoaringBitmap;
use std::collections::VecDeque;

use crate::fire_structures::{FireQueue, FIRE_KIND_STDP_ELIGIBLE};

type MembranePotentialMap = AHashMap<u32, f32>;
type TimestampedMembranePotentialFrame = (u64, MembranePotentialMap);
type MembranePotentialHistory = VecDeque<TimestampedMembranePotentialFrame>;

/// Fired ids of one frame that carry a non-default fire kind, one bitmap per kind.
/// Empty for a frame in which every fire has the default kind ([`FIRE_KIND_STDP_ELIGIBLE`]).
pub type FrameKinds = Vec<(u8, RoaringBitmap)>;

/// One ledger frame with the fire kind of its fired ids.
#[derive(Debug, Clone, PartialEq)]
pub struct LedgerFrame {
    pub timestep: u64,
    /// Every neuron id that fired in this timestep.
    pub fired: RoaringBitmap,
    /// Ids with a non-default kind, one bitmap per kind (each a subset of `fired`).
    pub kinds: FrameKinds,
}

impl LedgerFrame {
    /// Fire kind of `neuron_id` in this frame; the default kind when it has no stored kind.
    pub fn kind_of(&self, neuron_id: u32) -> u8 {
        self.kinds
            .iter()
            .find(|(_, ids)| ids.contains(neuron_id))
            .map(|(kind, _)| *kind)
            .unwrap_or(FIRE_KIND_STDP_ELIGIBLE)
    }
}

#[derive(Debug, Clone, thiserror::Error)]
pub enum FireLedgerError {
    #[error("window size must be > 0")]
    InvalidWindowSize,

    #[error("depth must be > 0")]
    InvalidDepth,

    #[error("non-monotonic timestep: current={current}, requested={requested}")]
    NonMonotonicTimestep { current: u64, requested: u64 },

    #[error("area {cortical_idx} is not tracked")]
    AreaNotTracked { cortical_idx: u32 },

    #[error("requested end_timestep={end_timestep} exceeds current_timestep={current_timestep}")]
    EndTimestepInFuture {
        end_timestep: u64,
        current_timestep: u64,
    },

    #[error(
        "insufficient history for area {cortical_idx}: need [{start}..{end}], but have [{have_start}..{have_end}]"
    )]
    InsufficientHistory {
        cortical_idx: u32,
        start: u64,
        end: u64,
        have_start: u64,
        have_end: u64,
    },

    #[error(
        "requested depth {depth} exceeds tracked window size {window_size} for area {cortical_idx}"
    )]
    DepthExceedsWindow {
        cortical_idx: u32,
        depth: usize,
        window_size: usize,
    },
}

/// Dense, tracked-area firing history.
#[derive(Debug, Clone)]
pub struct FireLedger {
    tracked: AHashMap<u32, TrackedAreaHistory>,
    current_timestep: u64,
    capacity_hint: usize,
    /// Areas for which membrane potentials are also archived (MP-aware memory encoding).
    mp_enabled_areas: AHashMap<u32, bool>,
    /// Per-area MP history: cortical_idx -> ring of (timestep, neuron_id -> MP at fire time).
    mp_history: AHashMap<u32, MembranePotentialHistory>,
}

#[derive(Debug, Clone)]
struct TrackedAreaHistory {
    window_size: usize,
    frames: VecDeque<(u64, RoaringBitmap)>, // oldest -> newest
    /// Non-default fire kinds, index-aligned with `frames` (same length, pushed and popped together).
    kinds: VecDeque<FrameKinds>,
}

/// Why a `memory.forget` recall read could not stamp `last_recall_burst`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForgetRecallRead {
    /// The area has no fire-ledger window. [`ensure_forget_recall_ledger`] is what prevents this
    /// for a subscribed area; a plasticity pass that still sees it logs the error.
    AreaNotTracked { cortical_idx: u32 },
    /// The ledger could not be read, or the current burst's frame is not in it.
    Unavailable(String),
}

impl std::fmt::Display for ForgetRecallRead {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AreaNotTracked { cortical_idx } => {
                write!(f, "area {cortical_idx} is not tracked")
            }
            Self::Unavailable(message) => f.write_str(message),
        }
    }
}

/// Guarantee each `memory.forget` subscriber has a fire-ledger window of at least one frame.
///
/// Call this immediately before [`FireLedger::archive_burst`] of the current burst. An area
/// that is already tracked keeps its window (this never shrinks one), and the archive that
/// follows stores this burst so the plasticity pass can read the recall kinds. Areas that are
/// not tracked are tracked at one frame. Errors are returned for the caller to log; this
/// function does not skip them silently.
pub fn ensure_forget_recall_ledger(ledger: &mut FireLedger, areas: &[u32]) -> Vec<FireLedgerError> {
    let mut errors = Vec::new();
    for &area in areas {
        match ledger.get_tracked_window(area) {
            Ok(_) => {}
            Err(FireLedgerError::AreaNotTracked { cortical_idx }) => {
                if let Err(err) = ledger.track_area(cortical_idx, 1) {
                    errors.push(err);
                }
            }
            Err(err) => errors.push(err),
        }
    }
    errors
}

impl FireLedger {
    /// Create a new FireLedger.
    ///
    /// `capacity_hint` is used only for internal allocations.
    pub fn new(capacity_hint: usize) -> Self {
        Self {
            tracked: AHashMap::new(),
            current_timestep: 0,
            capacity_hint,
            mp_enabled_areas: AHashMap::new(),
            mp_history: AHashMap::new(),
        }
    }

    pub fn current_timestep(&self) -> u64 {
        self.current_timestep
    }

    /// Track a cortical area with an explicit window size.
    ///
    /// This is an exact setting (not max/merge). If multiple subsystems depend on the same area,
    /// the caller must pass the final resolved requirement.
    pub fn track_area(
        &mut self,
        cortical_idx: u32,
        window_size: usize,
    ) -> Result<(), FireLedgerError> {
        if window_size == 0 {
            return Err(FireLedgerError::InvalidWindowSize);
        }

        match self.tracked.get_mut(&cortical_idx) {
            Some(hist) => hist.resize_window(window_size),
            None => {
                let mut hist = TrackedAreaHistory::new(window_size, self.capacity_hint);
                // Deterministic initialization: if we already have a current_timestep, prefill a dense
                // empty window ending at current_timestep so queries can succeed immediately.
                if self.current_timestep > 0 {
                    let start = self
                        .current_timestep
                        .saturating_sub(window_size as u64)
                        .saturating_add(1);
                    for t in start..=self.current_timestep {
                        hist.push_frame(t, RoaringBitmap::new(), Vec::new());
                    }
                }
                self.tracked.insert(cortical_idx, hist);
            }
        }

        Ok(())
    }

    pub fn untrack_area(&mut self, cortical_idx: u32) -> bool {
        self.mp_enabled_areas.remove(&cortical_idx);
        self.mp_history.remove(&cortical_idx);
        self.tracked.remove(&cortical_idx).is_some()
    }

    /// Empty recorded spikes for one tracked area without dropping its window.
    ///
    /// The area stays tracked so later bursts still archive dense frames. Memory
    /// reset uses this so a plasticity window cannot treat deleted neurons as
    /// recent co-activation and rebuild their synapses.
    pub fn clear_recorded_activity(&mut self, cortical_idx: u32) -> bool {
        let Some(hist) = self.tracked.get_mut(&cortical_idx) else {
            return false;
        };
        for (_, bitmap) in hist.frames.iter_mut() {
            bitmap.clear();
        }
        for kinds in hist.kinds.iter_mut() {
            kinds.clear();
        }
        if let Some(mp_ring) = self.mp_history.get_mut(&cortical_idx) {
            for (_, potentials) in mp_ring.iter_mut() {
                potentials.clear();
            }
        }
        true
    }

    /// Drop specific neuron ids from one area's recorded activity.
    ///
    /// Per-neuron counterpart of [`Self::clear_recorded_activity`]: a plasticity window
    /// must not see a removed memory neuron as recently co-active and rebuild its synapses.
    /// The ledger frames and tracked windows stay in place.
    pub fn forget_neuron_ids(&mut self, cortical_idx: u32, neuron_ids: &[u32]) {
        if neuron_ids.is_empty() {
            return;
        }
        if let Some(hist) = self.tracked.get_mut(&cortical_idx) {
            for (_, bitmap) in hist.frames.iter_mut() {
                for &neuron_id in neuron_ids {
                    bitmap.remove(neuron_id);
                }
            }
            for kinds in hist.kinds.iter_mut() {
                for (_, ids) in kinds.iter_mut() {
                    for &neuron_id in neuron_ids {
                        ids.remove(neuron_id);
                    }
                }
                kinds.retain(|(_, ids)| !ids.is_empty());
            }
        }
        if let Some(mp_ring) = self.mp_history.get_mut(&cortical_idx) {
            for (_, potentials) in mp_ring.iter_mut() {
                for neuron_id in neuron_ids {
                    potentials.remove(neuron_id);
                }
            }
        }
    }

    /// Get the tracked window size for a cortical area.
    pub fn get_tracked_window(&self, cortical_idx: u32) -> Result<usize, FireLedgerError> {
        self.tracked
            .get(&cortical_idx)
            .map(|h| h.window_size)
            .ok_or(FireLedgerError::AreaNotTracked { cortical_idx })
    }

    /// Tracked windows (sorted for deterministic output).
    pub fn get_tracked_windows(&self) -> Vec<(u32, usize)> {
        let mut out: Vec<(u32, usize)> = self
            .tracked
            .iter()
            .map(|(&idx, hist)| (idx, hist.window_size))
            .collect();
        out.sort_unstable_by_key(|(idx, _)| *idx);
        out
    }

    /// Enable membrane potential archival for a tracked area.
    /// The area must already be tracked. MP history shares the same window size.
    pub fn enable_mp_archival(&mut self, cortical_idx: u32) -> Result<(), FireLedgerError> {
        if !self.tracked.contains_key(&cortical_idx) {
            return Err(FireLedgerError::AreaNotTracked { cortical_idx });
        }
        self.mp_enabled_areas.insert(cortical_idx, true);
        self.mp_history
            .entry(cortical_idx)
            .or_insert_with(|| VecDeque::with_capacity(self.capacity_hint.max(1)));
        Ok(())
    }

    /// Check if MP archival is enabled for an area.
    pub fn is_mp_archival_enabled(&self, cortical_idx: u32) -> bool {
        self.mp_enabled_areas
            .get(&cortical_idx)
            .copied()
            .unwrap_or(false)
    }

    /// Get dense MP window for a tracked area.
    /// Returns (timestep, neuron_id -> membrane_potential) for each frame in the window.
    pub fn get_dense_window_mp(
        &self,
        cortical_idx: u32,
        end_timestep: u64,
        depth: usize,
    ) -> Result<Vec<TimestampedMembranePotentialFrame>, FireLedgerError> {
        if depth == 0 {
            return Err(FireLedgerError::InvalidDepth);
        }
        if !self
            .mp_enabled_areas
            .get(&cortical_idx)
            .copied()
            .unwrap_or(false)
        {
            return Err(FireLedgerError::AreaNotTracked { cortical_idx });
        }
        let mp_ring = self
            .mp_history
            .get(&cortical_idx)
            .ok_or(FireLedgerError::AreaNotTracked { cortical_idx })?;

        let start = end_timestep.saturating_sub(depth as u64).saturating_add(1);
        let mut result = Vec::with_capacity(depth);
        for target_t in start..=end_timestep {
            let mp_map = mp_ring
                .iter()
                .find(|(t, _)| *t == target_t)
                .map(|(_, m)| m.clone())
                .unwrap_or_default();
            result.push((target_t, mp_map));
        }
        Ok(result)
    }

    /// Archive firing data for a burst.
    ///
    /// Dense semantics:
    /// - For each tracked area, a frame is written for every timestep.
    /// - Gaps in timesteps are filled with empty frames.
    pub fn archive_burst(
        &mut self,
        timestep: u64,
        fire_queue: &FireQueue,
    ) -> Result<(), FireLedgerError> {
        if self.current_timestep != 0 && timestep <= self.current_timestep {
            return Err(FireLedgerError::NonMonotonicTimestep {
                current: self.current_timestep,
                requested: timestep,
            });
        }

        if self.tracked.is_empty() {
            self.current_timestep = timestep;
            return Ok(());
        }

        // Build bitmaps only for tracked areas that fired this timestep.
        let mut fired_bitmaps: AHashMap<u32, RoaringBitmap> =
            AHashMap::with_capacity(self.tracked.len());
        // Also build MP maps for MP-enabled areas.
        let mut fired_mps: AHashMap<u32, AHashMap<u32, f32>> = AHashMap::new();
        // Non-default fire kinds of this timestep, per tracked area.
        let mut fired_kinds: AHashMap<u32, FrameKinds> = AHashMap::new();

        for (&cortical_idx, neurons) in &fire_queue.neurons_by_area {
            if self.tracked.contains_key(&cortical_idx) {
                let bitmap: RoaringBitmap = neurons.iter().map(|n| n.neuron_id.0).collect();
                if self
                    .mp_enabled_areas
                    .get(&cortical_idx)
                    .copied()
                    .unwrap_or(false)
                {
                    let mp_map: MembranePotentialMap = neurons
                        .iter()
                        .map(|n| (n.neuron_id.0, n.membrane_potential))
                        .collect();
                    fired_mps.insert(cortical_idx, mp_map);
                }
                let mut kinds: FrameKinds = Vec::new();
                for n in neurons
                    .iter()
                    .filter(|n| n.fire_kind != FIRE_KIND_STDP_ELIGIBLE)
                {
                    match kinds.iter_mut().find(|(k, _)| *k == n.fire_kind) {
                        Some((_, ids)) => {
                            ids.insert(n.neuron_id.0);
                        }
                        None => {
                            let mut ids = RoaringBitmap::new();
                            ids.insert(n.neuron_id.0);
                            kinds.push((n.fire_kind, ids));
                        }
                    }
                }
                if !kinds.is_empty() {
                    kinds.sort_unstable_by_key(|(k, _)| *k);
                    fired_kinds.insert(cortical_idx, kinds);
                }
                fired_bitmaps.insert(cortical_idx, bitmap);
            }
        }

        // Fill missing timesteps with empty frames for all tracked areas.
        if self.current_timestep > 0 && timestep > self.current_timestep + 1 {
            for missing_t in (self.current_timestep + 1)..timestep {
                for hist in self.tracked.values_mut() {
                    hist.push_frame(missing_t, RoaringBitmap::new(), Vec::new());
                }
                for (&area_idx, mp_ring) in self.mp_history.iter_mut() {
                    if self
                        .mp_enabled_areas
                        .get(&area_idx)
                        .copied()
                        .unwrap_or(false)
                    {
                        mp_ring.push_back((missing_t, AHashMap::new()));
                        let window_size = self
                            .tracked
                            .get(&area_idx)
                            .map(|h| h.window_size)
                            .unwrap_or(1);
                        while mp_ring.len() > window_size {
                            mp_ring.pop_front();
                        }
                    }
                }
            }
        }

        // Write this timestep.
        for (&cortical_idx, hist) in self.tracked.iter_mut() {
            let bitmap = fired_bitmaps.remove(&cortical_idx).unwrap_or_default();
            let kinds = fired_kinds.remove(&cortical_idx).unwrap_or_default();
            hist.push_frame(timestep, bitmap, kinds);
        }

        // Write MP data for this timestep.
        for (&area_idx, mp_ring) in self.mp_history.iter_mut() {
            if self
                .mp_enabled_areas
                .get(&area_idx)
                .copied()
                .unwrap_or(false)
            {
                let mp_map = fired_mps.remove(&area_idx).unwrap_or_default();
                mp_ring.push_back((timestep, mp_map));
                let window_size = self
                    .tracked
                    .get(&area_idx)
                    .map(|h| h.window_size)
                    .unwrap_or(1);
                while mp_ring.len() > window_size {
                    mp_ring.pop_front();
                }
            }
        }

        self.current_timestep = timestep;
        Ok(())
    }

    /// The most recent frames of a tracked area, oldest first, at most `max_depth` of them.
    ///
    /// Unlike [`Self::get_dense_window_bitmaps`] this never fails for short history: a freshly
    /// tracked area simply returns fewer frames (possibly none). `max_depth` is clamped to the
    /// area's window.
    pub fn get_recent_frames(
        &self,
        cortical_idx: u32,
        max_depth: usize,
    ) -> Result<Vec<(u64, RoaringBitmap)>, FireLedgerError> {
        if max_depth == 0 {
            return Err(FireLedgerError::InvalidDepth);
        }
        let hist = self
            .tracked
            .get(&cortical_idx)
            .ok_or(FireLedgerError::AreaNotTracked { cortical_idx })?;
        let take = max_depth.min(hist.window_size).min(hist.frames.len());
        let skip = hist.frames.len() - take;
        Ok(hist.frames.iter().skip(skip).cloned().collect())
    }

    /// Like [`Self::get_recent_frames`], with each frame's stored fire kinds.
    ///
    /// Use [`LedgerFrame::kind_of`] for the kind of one fired id (default when absent).
    pub fn get_recent_frames_with_kinds(
        &self,
        cortical_idx: u32,
        max_depth: usize,
    ) -> Result<Vec<LedgerFrame>, FireLedgerError> {
        if max_depth == 0 {
            return Err(FireLedgerError::InvalidDepth);
        }
        let hist = self
            .tracked
            .get(&cortical_idx)
            .ok_or(FireLedgerError::AreaNotTracked { cortical_idx })?;
        let take = max_depth.min(hist.window_size).min(hist.frames.len());
        let skip = hist.frames.len() - take;
        Ok(hist
            .frames
            .iter()
            .zip(hist.kinds.iter())
            .skip(skip)
            .map(|((timestep, fired), kinds)| LedgerFrame {
                timestep: *timestep,
                fired: fired.clone(),
                kinds: kinds.clone(),
            })
            .collect())
    }

    /// Get a dense, burst-aligned window of bitmaps for a tracked area.
    ///
    /// Returns exactly `depth` frames covering `[end_timestep - depth + 1 .. end_timestep]`.
    pub fn get_dense_window_bitmaps(
        &self,
        cortical_idx: u32,
        end_timestep: u64,
        depth: usize,
    ) -> Result<Vec<(u64, RoaringBitmap)>, FireLedgerError> {
        if depth == 0 {
            return Err(FireLedgerError::InvalidDepth);
        }
        if end_timestep > self.current_timestep {
            return Err(FireLedgerError::EndTimestepInFuture {
                end_timestep,
                current_timestep: self.current_timestep,
            });
        }

        let hist = self
            .tracked
            .get(&cortical_idx)
            .ok_or(FireLedgerError::AreaNotTracked { cortical_idx })?;

        if depth > hist.window_size {
            return Err(FireLedgerError::DepthExceedsWindow {
                cortical_idx,
                depth,
                window_size: hist.window_size,
            });
        }

        let start = end_timestep.saturating_sub(depth as u64).saturating_add(1);
        let (have_start, have_end) =
            hist.range_bounds()
                .ok_or(FireLedgerError::InsufficientHistory {
                    cortical_idx,
                    start,
                    end: end_timestep,
                    have_start: 0,
                    have_end: 0,
                })?;

        if start < have_start || end_timestep > have_end {
            return Err(FireLedgerError::InsufficientHistory {
                cortical_idx,
                start,
                end: end_timestep,
                have_start,
                have_end,
            });
        }

        let start_idx = (start - have_start) as usize;
        let end_idx = start_idx + depth - 1;

        let mut out = Vec::with_capacity(depth);
        for idx in start_idx..=end_idx {
            let Some((t, bm)) = hist.frames.get(idx) else {
                return Err(FireLedgerError::InsufficientHistory {
                    cortical_idx,
                    start,
                    end: end_timestep,
                    have_start,
                    have_end,
                });
            };
            out.push((*t, bm.clone()));
        }
        Ok(out)
    }
}

impl TrackedAreaHistory {
    fn new(window_size: usize, capacity_hint: usize) -> Self {
        let cap = window_size.max(1).min(capacity_hint.max(1));
        Self {
            window_size,
            frames: VecDeque::with_capacity(cap),
            kinds: VecDeque::with_capacity(cap),
        }
    }

    fn resize_window(&mut self, new_size: usize) {
        self.window_size = new_size;
        while self.frames.len() > new_size {
            self.frames.pop_front();
            self.kinds.pop_front();
        }
    }

    fn range_bounds(&self) -> Option<(u64, u64)> {
        let (start, _) = self.frames.front()?;
        let (end, _) = self.frames.back()?;
        Some((*start, *end))
    }

    fn push_frame(&mut self, timestep: u64, bitmap: RoaringBitmap, kinds: FrameKinds) {
        self.frames.push_back((timestep, bitmap));
        self.kinds.push_back(kinds);
        while self.frames.len() > self.window_size {
            self.frames.pop_front();
            self.kinds.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fire_structures::{FireQueue, FiringNeuron, FIRE_KIND_STDP_ELIGIBLE};
    use feagi_npu_neural::types::NeuronId;

    #[test]
    fn test_recent_frames_are_bounded_by_history_and_window() {
        let mut ledger = FireLedger::new(16);
        ledger.track_area(3, 4).unwrap();
        assert!(ledger.get_recent_frames(3, 10).unwrap().is_empty());
        assert!(matches!(
            ledger.get_recent_frames(9, 1),
            Err(FireLedgerError::AreaNotTracked { cortical_idx: 9 })
        ));
        assert!(matches!(
            ledger.get_recent_frames(3, 0),
            Err(FireLedgerError::InvalidDepth)
        ));

        for t in 1..=6u64 {
            let mut fq = FireQueue::new();
            if t % 2 == 0 {
                fq.add_neuron(FiringNeuron {
                    neuron_id: NeuronId(t as u32),
                    membrane_potential: 1.0,
                    cortical_idx: 3,
                    x: 0,
                    y: 0,
                    z: 0,
                    fire_kind: FIRE_KIND_STDP_ELIGIBLE,
                });
            }
            ledger.archive_burst(t, &fq).unwrap();
        }
        // Window is 4, so bursts 3..=6 are kept; asking for 10 gives those 4.
        let frames = ledger.get_recent_frames(3, 10).unwrap();
        assert_eq!(
            frames.iter().map(|(t, _)| *t).collect::<Vec<_>>(),
            vec![3, 4, 5, 6]
        );
        assert!(frames[0].1.is_empty());
        assert!(frames[1].1.contains(4));
        // Asking for 2 gives the newest 2.
        let frames = ledger.get_recent_frames(3, 2).unwrap();
        assert_eq!(
            frames.iter().map(|(t, _)| *t).collect::<Vec<_>>(),
            vec![5, 6]
        );
    }

    #[test]
    fn test_dense_history_includes_silence() {
        let mut ledger = FireLedger::new(16);
        ledger.track_area(1, 5).unwrap();

        // t=1: fired {100,200}
        let mut fq1 = FireQueue::new();
        fq1.add_neuron(FiringNeuron {
            neuron_id: NeuronId(100),
            membrane_potential: 1.5,
            cortical_idx: 1,
            x: 0,
            y: 0,
            z: 0,
            fire_kind: FIRE_KIND_STDP_ELIGIBLE,
        });
        fq1.add_neuron(FiringNeuron {
            neuron_id: NeuronId(200),
            membrane_potential: 1.2,
            cortical_idx: 1,
            x: 1,
            y: 0,
            z: 0,
            fire_kind: FIRE_KIND_STDP_ELIGIBLE,
        });
        ledger.archive_burst(1, &fq1).unwrap();

        // t=2: silent (empty fire queue)
        let fq2 = FireQueue::new();
        ledger.archive_burst(2, &fq2).unwrap();

        // t=3: fired {200}
        let mut fq3 = FireQueue::new();
        fq3.add_neuron(FiringNeuron {
            neuron_id: NeuronId(200),
            membrane_potential: 1.0,
            cortical_idx: 1,
            x: 0,
            y: 0,
            z: 0,
            fire_kind: FIRE_KIND_STDP_ELIGIBLE,
        });
        ledger.archive_burst(3, &fq3).unwrap();

        let window = ledger.get_dense_window_bitmaps(1, 3, 3).unwrap();
        assert_eq!(window.len(), 3);
        assert_eq!(window[0].0, 1);
        assert_eq!(window[1].0, 2);
        assert_eq!(window[2].0, 3);
        assert_eq!(window[0].1.len(), 2);
        assert_eq!(window[1].1.len(), 0);
        assert_eq!(window[2].1.len(), 1);
    }

    #[test]
    fn test_gap_fill_with_empty_frames() {
        let mut ledger = FireLedger::new(16);
        ledger.track_area(1, 5).unwrap();

        let mut fq1 = FireQueue::new();
        fq1.add_neuron(FiringNeuron {
            neuron_id: NeuronId(1),
            membrane_potential: 1.0,
            cortical_idx: 1,
            x: 0,
            y: 0,
            z: 0,
            fire_kind: FIRE_KIND_STDP_ELIGIBLE,
        });
        ledger.archive_burst(1, &fq1).unwrap();

        // Jump to t=4 (gap fill t=2..3)
        let fq4 = FireQueue::new();
        ledger.archive_burst(4, &fq4).unwrap();

        let window = ledger.get_dense_window_bitmaps(1, 4, 4).unwrap();
        assert_eq!(
            window.iter().map(|(t, _)| *t).collect::<Vec<_>>(),
            vec![1, 2, 3, 4]
        );
        assert_eq!(window[1].1.len(), 0);
        assert_eq!(window[2].1.len(), 0);
    }

    #[test]
    fn test_insufficient_history_errors() {
        let mut ledger = FireLedger::new(16);
        ledger.track_area(1, 3).unwrap();
        let fq1 = FireQueue::new();
        ledger.archive_burst(1, &fq1).unwrap();

        let err = ledger.get_dense_window_bitmaps(1, 1, 3).unwrap_err();
        assert!(matches!(err, FireLedgerError::InsufficientHistory { .. }));
    }

    #[test]
    fn test_mp_archival_stores_membrane_potentials() {
        let mut ledger = FireLedger::new(16);
        ledger.track_area(1, 5).unwrap();
        ledger.enable_mp_archival(1).unwrap();

        let mut fq = FireQueue::new();
        fq.add_neuron(FiringNeuron {
            neuron_id: NeuronId(100),
            membrane_potential: 7.5,
            cortical_idx: 1,
            x: 0,
            y: 0,
            z: 0,
            fire_kind: FIRE_KIND_STDP_ELIGIBLE,
        });
        fq.add_neuron(FiringNeuron {
            neuron_id: NeuronId(200),
            membrane_potential: 3.2,
            cortical_idx: 1,
            x: 1,
            y: 0,
            z: 0,
            fire_kind: FIRE_KIND_STDP_ELIGIBLE,
        });
        ledger.archive_burst(1, &fq).unwrap();

        let mp_window = ledger.get_dense_window_mp(1, 1, 1).unwrap();
        assert_eq!(mp_window.len(), 1);
        let (ts, mp_map) = &mp_window[0];
        assert_eq!(*ts, 1);
        assert!((mp_map.get(&100).copied().unwrap() - 7.5).abs() < 0.001);
        assert!((mp_map.get(&200).copied().unwrap() - 3.2).abs() < 0.001);
    }

    #[test]
    fn test_mp_archival_not_enabled_returns_error() {
        let mut ledger = FireLedger::new(16);
        ledger.track_area(1, 5).unwrap();

        let err = ledger.get_dense_window_mp(1, 1, 1).unwrap_err();
        assert!(matches!(err, FireLedgerError::AreaNotTracked { .. }));
    }

    #[test]
    fn test_clear_recorded_activity_keeps_the_window_and_drops_ids() {
        let mut ledger = FireLedger::new(16);
        ledger.track_area(1, 4).unwrap();
        ledger.track_area(2, 4).unwrap();
        ledger.enable_mp_archival(1).unwrap();

        let mut both = FireQueue::new();
        both.add_neuron(FiringNeuron {
            neuron_id: NeuronId(50_000_000),
            membrane_potential: 4.0,
            cortical_idx: 1,
            x: 0,
            y: 0,
            z: 0,
            fire_kind: FIRE_KIND_STDP_ELIGIBLE,
        });
        both.add_neuron(FiringNeuron {
            neuron_id: NeuronId(7),
            membrane_potential: 1.0,
            cortical_idx: 2,
            x: 0,
            y: 0,
            z: 0,
            fire_kind: FIRE_KIND_STDP_ELIGIBLE,
        });
        ledger.archive_burst(1, &both).unwrap();

        assert!(ledger.clear_recorded_activity(1));
        let cleared = ledger.get_dense_window_bitmaps(1, 1, 1).unwrap();
        assert!(cleared[0].1.is_empty(), "reset area history must be empty");
        let mp = ledger.get_dense_window_mp(1, 1, 1).unwrap();
        assert!(mp[0].1.is_empty());
        assert_eq!(ledger.get_tracked_window(1).unwrap(), 4);
        let other = ledger.get_dense_window_bitmaps(2, 1, 1).unwrap();
        assert!(other[0].1.contains(7));
        assert!(!ledger.clear_recorded_activity(99));
    }

    fn queue_with_kinds(area: u32, fires: &[(u32, u8)]) -> FireQueue {
        let mut fq = FireQueue::new();
        for &(id, kind) in fires {
            fq.add_neuron(FiringNeuron {
                neuron_id: NeuronId(id),
                membrane_potential: 1.0,
                cortical_idx: area,
                x: 0,
                y: 0,
                z: 0,
                fire_kind: kind,
            });
        }
        fq
    }

    const KIND_X: u8 = 7;

    #[test]
    fn test_fire_kinds_are_stored_per_frame_and_default_when_absent() {
        let mut ledger = FireLedger::new(16);
        ledger.track_area(1, 4).unwrap();
        let fq = queue_with_kinds(1, &[(10, 0), (11, 1), (12, KIND_X), (13, 1)]);
        ledger.archive_burst(1, &fq).unwrap();
        ledger
            .archive_burst(2, &queue_with_kinds(1, &[(10, 0)]))
            .unwrap();

        let frames = ledger.get_recent_frames_with_kinds(1, 4).unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].timestep, 1);
        assert_eq!(frames[0].fired.len(), 4);
        assert_eq!(frames[0].kinds.len(), 2, "one bitmap per non-default kind");
        assert_eq!(frames[0].kind_of(10), FIRE_KIND_STDP_ELIGIBLE);
        assert_eq!(frames[0].kind_of(11), 1);
        assert_eq!(frames[0].kind_of(12), KIND_X);
        assert_eq!(frames[0].kind_of(13), 1);
        assert_eq!(frames[0].kind_of(999), FIRE_KIND_STDP_ELIGIBLE);
        assert!(
            frames[1].kinds.is_empty(),
            "default-only frame stores nothing"
        );
        assert!(matches!(
            ledger.get_recent_frames_with_kinds(5, 1),
            Err(FireLedgerError::AreaNotTracked { cortical_idx: 5 })
        ));
    }

    #[test]
    fn test_fire_kinds_gap_frames_are_empty_and_aligned() {
        let mut ledger = FireLedger::new(16);
        ledger.track_area(1, 8).unwrap();
        ledger
            .archive_burst(1, &queue_with_kinds(1, &[(1, 1)]))
            .unwrap();
        ledger
            .archive_burst(4, &queue_with_kinds(1, &[(2, KIND_X)]))
            .unwrap();
        let frames = ledger.get_recent_frames_with_kinds(1, 8).unwrap();
        let steps: Vec<u64> = frames.iter().map(|f| f.timestep).collect();
        assert_eq!(steps, vec![1, 2, 3, 4]);
        assert_eq!(frames[0].kind_of(1), 1);
        assert!(frames[1].kinds.is_empty() && frames[2].kinds.is_empty());
        assert_eq!(frames[3].kind_of(2), KIND_X);
    }

    #[test]
    fn test_fire_kinds_forget_neuron_ids() {
        let mut ledger = FireLedger::new(16);
        ledger.track_area(1, 4).unwrap();
        ledger.track_area(2, 4).unwrap();
        ledger
            .archive_burst(1, &queue_with_kinds(1, &[(10, 1), (11, 1), (12, KIND_X)]))
            .unwrap();
        ledger.forget_neuron_ids(1, &[10, 12]);
        let frames = ledger.get_recent_frames_with_kinds(1, 4).unwrap();
        assert!(!frames[0].fired.contains(10) && !frames[0].fired.contains(12));
        assert_eq!(frames[0].kind_of(11), 1);
        assert_eq!(
            frames[0].kinds.len(),
            1,
            "a kind left with no ids is dropped"
        );
        for (_, ids) in &frames[0].kinds {
            assert!(ids.is_subset(&frames[0].fired));
        }
        assert_eq!(frames[0].kind_of(10), FIRE_KIND_STDP_ELIGIBLE);
    }

    #[test]
    fn test_fire_kinds_clear_recorded_activity() {
        let mut ledger = FireLedger::new(16);
        ledger.track_area(1, 4).unwrap();
        ledger.track_area(2, 4).unwrap();
        let mut fq = queue_with_kinds(1, &[(10, 1)]);
        for n in queue_with_kinds(2, &[(20, 1)])
            .neurons_by_area
            .remove(&2)
            .unwrap()
        {
            fq.add_neuron(n);
        }
        ledger.archive_burst(1, &fq).unwrap();
        assert!(ledger.clear_recorded_activity(1));
        let cleared = ledger.get_recent_frames_with_kinds(1, 4).unwrap();
        assert!(cleared[0].fired.is_empty() && cleared[0].kinds.is_empty());
        let other = ledger.get_recent_frames_with_kinds(2, 4).unwrap();
        assert_eq!(other[0].kind_of(20), 1, "other areas keep their kinds");
        // Later bursts still archive kinds.
        ledger
            .archive_burst(2, &queue_with_kinds(1, &[(11, KIND_X)]))
            .unwrap();
        let after = ledger.get_recent_frames_with_kinds(1, 4).unwrap();
        assert_eq!(after.len(), 2);
        assert_eq!(after[1].kind_of(11), KIND_X);
    }

    #[test]
    fn test_fire_kinds_resize_keeps_frames_and_kinds_aligned() {
        let mut ledger = FireLedger::new(16);
        ledger.track_area(1, 4).unwrap();
        for t in 1..=4u64 {
            let kind = if t % 2 == 0 { 1 } else { KIND_X };
            ledger
                .archive_burst(t, &queue_with_kinds(1, &[(t as u32, kind)]))
                .unwrap();
        }
        ledger.track_area(1, 2).unwrap();
        let frames = ledger.get_recent_frames_with_kinds(1, 4).unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].timestep, 3);
        assert_eq!(frames[0].kind_of(3), KIND_X);
        assert_eq!(frames[1].kind_of(4), 1);
        // Growing keeps working and new frames push in step.
        ledger.track_area(1, 3).unwrap();
        ledger
            .archive_burst(5, &queue_with_kinds(1, &[(5, KIND_X)]))
            .unwrap();
        ledger
            .archive_burst(6, &queue_with_kinds(1, &[(6, 1)]))
            .unwrap();
        let frames = ledger.get_recent_frames_with_kinds(1, 3).unwrap();
        let steps: Vec<u64> = frames.iter().map(|f| f.timestep).collect();
        assert_eq!(steps, vec![4, 5, 6]);
        assert_eq!(frames[0].kind_of(4), 1);
        assert_eq!(frames[1].kind_of(5), KIND_X);
        assert_eq!(frames[2].kind_of(6), 1);
    }

    #[test]
    fn test_fire_kinds_untrack_then_retrack_starts_clean() {
        let mut ledger = FireLedger::new(16);
        ledger.track_area(1, 4).unwrap();
        ledger
            .archive_burst(1, &queue_with_kinds(1, &[(10, 1)]))
            .unwrap();
        assert!(ledger.untrack_area(1));
        assert!(matches!(
            ledger.get_recent_frames_with_kinds(1, 1),
            Err(FireLedgerError::AreaNotTracked { cortical_idx: 1 })
        ));
        ledger.track_area(1, 4).unwrap();
        let frames = ledger.get_recent_frames_with_kinds(1, 4).unwrap();
        assert!(frames
            .iter()
            .all(|f| f.fired.is_empty() && f.kinds.is_empty()));
        ledger
            .archive_burst(2, &queue_with_kinds(1, &[(10, FIRE_KIND_STDP_ELIGIBLE)]))
            .unwrap();
        let frames = ledger.get_recent_frames_with_kinds(1, 4).unwrap();
        assert_eq!(frames.last().unwrap().kind_of(10), FIRE_KIND_STDP_ELIGIBLE);
    }

    #[test]
    fn ensure_forget_recall_ledger_tracks_at_least_one_frame_without_shrinking() {
        let mut ledger = FireLedger::new(4);
        let mut wide = FireLedger::new(4);
        wide.track_area(3, 8).unwrap();
        let errors = ensure_forget_recall_ledger(&mut ledger, &[9]);
        assert!(errors.is_empty());
        assert_eq!(ledger.get_tracked_window(9).unwrap(), 1);
        let errors = ensure_forget_recall_ledger(&mut wide, &[3]);
        assert!(errors.is_empty());
        assert_eq!(wide.get_tracked_window(3).unwrap(), 8, "does not shrink");

        let mut queue = FireQueue::new();
        queue.add_neuron(FiringNeuron {
            neuron_id: feagi_npu_neural::types::NeuronId(50_000_010),
            membrane_potential: 1.0,
            cortical_idx: 9,
            x: 0,
            y: 0,
            z: 0,
            fire_kind: 2,
        });
        ledger.archive_burst(4, &queue).unwrap();
        let frames = ledger.get_recent_frames_with_kinds(9, 1).unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(
            frames[0].timestep, 4,
            "the archived burst is the current frame"
        );
        assert!(frames[0].kind_of(50_000_010) == 2);
    }
}
