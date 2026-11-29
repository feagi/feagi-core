// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

//! Burst-indexed stimulus schedules.
//!
//! A schedule is a list of entries, each pinned to an ABSOLUTE burst index. The burst loop
//! drains every entry that is due at the start of a burst (inside the NPU lock, before
//! `process_burst`) and injects it through the manual-stimulation (force-fire) path, so all
//! areas of one entry land on the same burst.
//!
//! A repeating schedule may be bounded: `repeat_until_burst` (absolute, inclusive) stops the
//! replays, enforced inside [`StimulusScheduleStore::take_due`] so no burst past the end fires.
//! A bounded schedule can be extended with [`StimulusScheduleStore::renew`]. Schedules may carry
//! a label so a client can cancel or renew a group of them without tracking ids.

use feagi_structures::genomic::cortical_area::CorticalID;
use std::fmt;
use std::sync::Mutex;

/// Force-fire voxels for one cortical area: `(x, y, z, potential)`.
pub type StimulusVoxels = Vec<(u32, u32, u32, f32)>;

/// Longest accepted schedule label, in characters (after trimming).
pub const MAX_LABEL_CHARS: usize = 64;

/// One scheduled injection: every area fires on `burst`.
#[derive(Debug, Clone)]
pub struct ScheduledStimulus {
    /// Absolute burst index the entry fires on.
    pub burst: u64,
    pub areas: Vec<(CorticalID, StimulusVoxels)>,
}

/// How a repeating schedule ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepeatEnd {
    /// Last burst a replay may fire on (absolute, INCLUSIVE).
    UntilBurst(u64),
    /// Window of `n` bursts starting at the first entry's burst: the end is
    /// `first_burst + n - 1`, so a period-1 single-entry schedule fires exactly `n` bursts.
    ForBursts(u64),
}

/// Caps applied when a schedule is added (read from the central config by the caller).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StimulusScheduleLimits {
    /// Most schedules active at once.
    pub max_schedules: usize,
    /// Most voxels one schedule may carry, summed over its entries and areas.
    pub max_voxels_per_schedule: usize,
}

/// A schedule to add.
#[derive(Debug, Clone)]
pub struct NewStimulusSchedule {
    pub entries: Vec<ScheduledStimulus>,
    /// Replay period in bursts; `None` for a one-shot schedule.
    pub repeat_period: Option<u64>,
    /// End of a repeating schedule; `None` repeats until cancelled. Requires `repeat_period`.
    pub repeat_end: Option<RepeatEnd>,
    /// Optional label (trimmed, 1..=[`MAX_LABEL_CHARS`] characters).
    pub label: Option<String>,
}

/// Why a schedule was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StimulusScheduleError {
    EmptyEntries,
    /// Period is 0 or not greater than the span between the first and last entry.
    InvalidRepeatPeriod {
        period: u64,
        min_exclusive: u64,
    },
    /// A repeat end was given without a repeat period.
    RepeatEndWithoutRepeat,
    /// `UntilBurst` is before the first entry.
    RepeatEndBeforeStart {
        end: u64,
        start: u64,
    },
    /// `ForBursts(0)`.
    ZeroRepeatBursts,
    InvalidLabel(String),
    TooManySchedules {
        max: usize,
    },
    TooManyVoxels {
        count: usize,
        max: usize,
    },
}

impl fmt::Display for StimulusScheduleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyEntries => write!(f, "stimulus schedule needs at least one entry"),
            Self::InvalidRepeatPeriod {
                period,
                min_exclusive,
            } => write!(
                f,
                "repeat period_bursts ({period}) must be greater than the span of the entries \
                 ({min_exclusive})"
            ),
            Self::RepeatEndWithoutRepeat => write!(
                f,
                "'repeat_until_burst' and 'repeat_bursts' require 'repeat'"
            ),
            Self::RepeatEndBeforeStart { end, start } => write!(
                f,
                "repeat_until_burst ({end}) must be at least the first entry's burst ({start})"
            ),
            Self::ZeroRepeatBursts => write!(f, "'repeat_bursts' must be at least 1"),
            Self::InvalidLabel(reason) => write!(f, "invalid label: {reason}"),
            Self::TooManySchedules { max } => write!(
                f,
                "too many active stimulus schedules (limit {max}); cancel one first \
                 (config: burst_engine.stimulus_schedule_max_schedules)"
            ),
            Self::TooManyVoxels { count, max } => write!(
                f,
                "stimulus schedule carries {count} voxels (limit {max} per schedule; config: \
                 burst_engine.stimulus_schedule_max_voxels_per_schedule)"
            ),
        }
    }
}

impl std::error::Error for StimulusScheduleError {}

/// Why a renew did not apply to one schedule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenewError {
    /// No active schedule has that id.
    NotFound,
    /// The schedule is one-shot or repeats without an end; there is nothing to move.
    NotBounded,
}

impl fmt::Display for RenewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => write!(f, "schedule is not active"),
            Self::NotBounded => write!(
                f,
                "schedule has no repeat end (only a repeating schedule with repeat_until_burst \
                 or repeat_bursts can be renewed)"
            ),
        }
    }
}

/// Renew outcome of one schedule: `(schedule_id, new inclusive end or why it was not renewed)`.
pub type RenewOutcome = (u64, Result<u64, RenewError>);

/// Trim a label and check its length. Returns the stored form.
pub fn normalize_label(label: &str) -> Result<String, StimulusScheduleError> {
    let trimmed = label.trim();
    let chars = trimmed.chars().count();
    if chars == 0 {
        return Err(StimulusScheduleError::InvalidLabel(
            "label must not be empty".to_string(),
        ));
    }
    if chars > MAX_LABEL_CHARS {
        return Err(StimulusScheduleError::InvalidLabel(format!(
            "label is {chars} characters (limit {MAX_LABEL_CHARS})"
        )));
    }
    Ok(trimmed.to_string())
}

/// What `add_schedule` registered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddedSchedule {
    pub schedule_id: u64,
    pub start_burst: u64,
    /// Last burst the schedule can fire on: the last entry of a one-shot schedule, the repeat
    /// end of a bounded repeat, `None` for a repeat that runs until cancelled.
    pub end_burst: Option<u64>,
    /// Inclusive repeat end; `None` unless the repeat is bounded.
    pub repeat_until_burst: Option<u64>,
    pub label: Option<String>,
}

/// Summary of one active schedule (for listing).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StimulusScheduleSummary {
    pub schedule_id: u64,
    pub start_burst: u64,
    /// Last burst the schedule can fire on (see [`AddedSchedule::end_burst`]); `None` for a
    /// repeating schedule that runs until cancelled.
    pub end_burst: Option<u64>,
    /// Entries that can still fire (for a repeating schedule: entries per cycle).
    pub remaining_entries: usize,
    pub next_burst: Option<u64>,
    /// Replay period in bursts for a repeating schedule.
    pub repeat_period_bursts: Option<u64>,
    /// Inclusive repeat end; `None` unless the repeat is bounded.
    pub repeat_until_burst: Option<u64>,
    pub label: Option<String>,
}

#[derive(Debug)]
struct ActiveSchedule {
    start_burst: u64,
    end_burst: Option<u64>,
    /// When set, fired entries are re-queued `period` bursts later until cancelled or past
    /// `repeat_until`.
    repeat_period: Option<u64>,
    /// Inclusive end of a bounded repeat; entries past it never fire.
    repeat_until: Option<u64>,
    label: Option<String>,
    /// Remaining entries, sorted by ascending burst. A bounded repeat keeps re-queued entries
    /// that fall past the end so a renew can bring them back into range.
    entries: Vec<ScheduledStimulus>,
}

impl ActiveSchedule {
    /// Entries that can still fire (burst within the repeat end).
    fn live_entries(&self) -> impl Iterator<Item = &ScheduledStimulus> {
        let until = self.repeat_until;
        self.entries
            .iter()
            .filter(move |e| until.is_none_or(|end| e.burst <= end))
    }
}

#[derive(Debug, Default)]
struct Inner {
    next_id: u64,
    schedules: Vec<(u64, ActiveSchedule)>,
}

/// Shared store of active stimulus schedules.
#[derive(Debug, Default)]
pub struct StimulusScheduleStore {
    inner: Mutex<Inner>,
}

impl StimulusScheduleStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a one-shot schedule. Returns `(schedule_id, start_burst, end_burst)` (first and
    /// last entry burst), or `None` when `entries` is empty. No caps are applied; the API path
    /// uses [`Self::add_schedule`].
    pub fn add(&self, entries: Vec<ScheduledStimulus>) -> Option<(u64, u64, u64)> {
        let (id, start, end) = self.add_with_repeat(entries, None)?;
        Some((id, start, end.unwrap_or(start)))
    }

    /// Register a schedule that, when `repeat_period` is `Some(p)`, replays every `p` bursts
    /// until cancelled (`end_burst` is then `None`). Returns `(schedule_id, start_burst,
    /// end_burst)`, or `None` when `entries` is empty or `p` is 0 or not greater than the span
    /// between the first and last entry (cycles must not overlap). No caps are applied; the API
    /// path uses [`Self::add_schedule`].
    pub fn add_with_repeat(
        &self,
        entries: Vec<ScheduledStimulus>,
        repeat_period: Option<u64>,
    ) -> Option<(u64, u64, Option<u64>)> {
        let mut inner = self.inner.lock().unwrap();
        let added = Self::insert(
            &mut inner,
            NewStimulusSchedule {
                entries,
                repeat_period,
                repeat_end: None,
                label: None,
            },
            None,
        )
        .ok()?;
        Some((added.schedule_id, added.start_burst, added.end_burst))
    }

    /// Register a schedule after validating it and applying `limits`. Everything is checked
    /// under the store lock, so the schedule cap cannot be overshot by concurrent adds.
    pub fn add_schedule(
        &self,
        spec: NewStimulusSchedule,
        limits: &StimulusScheduleLimits,
    ) -> Result<AddedSchedule, StimulusScheduleError> {
        let mut inner = self.inner.lock().unwrap();
        Self::insert(&mut inner, spec, Some(limits))
    }

    fn insert(
        inner: &mut Inner,
        spec: NewStimulusSchedule,
        limits: Option<&StimulusScheduleLimits>,
    ) -> Result<AddedSchedule, StimulusScheduleError> {
        let NewStimulusSchedule {
            mut entries,
            repeat_period,
            repeat_end,
            label,
        } = spec;
        if entries.is_empty() {
            return Err(StimulusScheduleError::EmptyEntries);
        }
        let label = label.as_deref().map(normalize_label).transpose()?;
        entries.sort_by_key(|e| e.burst);
        let start_burst = entries[0].burst;
        let last_burst = entries[entries.len() - 1].burst;
        if let Some(p) = repeat_period {
            let span = last_burst - start_burst;
            if p == 0 || p <= span {
                return Err(StimulusScheduleError::InvalidRepeatPeriod {
                    period: p,
                    min_exclusive: span,
                });
            }
        }
        let repeat_until = match (repeat_period, repeat_end) {
            (None, Some(_)) => return Err(StimulusScheduleError::RepeatEndWithoutRepeat),
            (_, None) => None,
            (Some(_), Some(RepeatEnd::UntilBurst(end))) => {
                if end < start_burst {
                    return Err(StimulusScheduleError::RepeatEndBeforeStart {
                        end,
                        start: start_burst,
                    });
                }
                Some(end)
            }
            (Some(_), Some(RepeatEnd::ForBursts(n))) => {
                if n == 0 {
                    return Err(StimulusScheduleError::ZeroRepeatBursts);
                }
                Some(start_burst.saturating_add(n - 1))
            }
        };
        if let Some(limits) = limits {
            if inner.schedules.len() >= limits.max_schedules {
                return Err(StimulusScheduleError::TooManySchedules {
                    max: limits.max_schedules,
                });
            }
            let count: usize = entries
                .iter()
                .flat_map(|e| e.areas.iter())
                .map(|(_, voxels)| voxels.len())
                .sum();
            if count > limits.max_voxels_per_schedule {
                return Err(StimulusScheduleError::TooManyVoxels {
                    count,
                    max: limits.max_voxels_per_schedule,
                });
            }
        }
        let end_burst = match (repeat_period, repeat_until) {
            (None, _) => Some(last_burst),
            (Some(_), until) => until,
        };
        inner.next_id += 1;
        let id = inner.next_id;
        inner.schedules.push((
            id,
            ActiveSchedule {
                start_burst,
                end_burst,
                repeat_period,
                repeat_until,
                label: label.clone(),
                entries,
            },
        ));
        Ok(AddedSchedule {
            schedule_id: id,
            start_burst,
            end_burst,
            repeat_until_burst: repeat_until,
            label,
        })
    }

    /// Cancel a schedule; returns whether it existed.
    pub fn cancel(&self, schedule_id: u64) -> bool {
        let mut inner = self.inner.lock().unwrap();
        let before = inner.schedules.len();
        inner.schedules.retain(|(id, _)| *id != schedule_id);
        inner.schedules.len() != before
    }

    /// Cancel every schedule with `label` (compared after trimming). Returns the cancelled ids
    /// in ascending order.
    pub fn cancel_by_label(&self, label: &str) -> Result<Vec<u64>, StimulusScheduleError> {
        let label = normalize_label(label)?;
        let mut inner = self.inner.lock().unwrap();
        let mut cancelled = Vec::new();
        inner.schedules.retain(|(id, s)| {
            if s.label.as_deref() == Some(label.as_str()) {
                cancelled.push(*id);
                false
            } else {
                true
            }
        });
        Ok(cancelled)
    }

    /// Move a bounded repeating schedule's end to `base + bursts` (inclusive), where `base` is
    /// `current_burst`, or one before the schedule's first burst when it has not started yet.
    /// A running schedule fires on the next `bursts` bursts after `current_burst`; a pending one
    /// fires `bursts` bursts from its start. Returns the new end.
    pub fn renew(
        &self,
        schedule_id: u64,
        current_burst: u64,
        bursts: u64,
    ) -> Result<u64, RenewError> {
        let mut inner = self.inner.lock().unwrap();
        let (_, s) = inner
            .schedules
            .iter_mut()
            .find(|(id, _)| *id == schedule_id)
            .ok_or(RenewError::NotFound)?;
        Self::renew_one(s, current_burst, bursts)
    }

    /// [`Self::renew`] for every schedule with `label`. One result per matching schedule, in
    /// ascending id order; empty when no schedule has the label.
    pub fn renew_by_label(
        &self,
        label: &str,
        current_burst: u64,
        bursts: u64,
    ) -> Result<Vec<RenewOutcome>, StimulusScheduleError> {
        let label = normalize_label(label)?;
        let mut inner = self.inner.lock().unwrap();
        Ok(inner
            .schedules
            .iter_mut()
            .filter(|(_, s)| s.label.as_deref() == Some(label.as_str()))
            .map(|(id, s)| (*id, Self::renew_one(s, current_burst, bursts)))
            .collect())
    }

    fn renew_one(
        s: &mut ActiveSchedule,
        current_burst: u64,
        bursts: u64,
    ) -> Result<u64, RenewError> {
        if s.repeat_period.is_none() || s.repeat_until.is_none() {
            return Err(RenewError::NotBounded);
        }
        // A schedule that has not started yet counts its window from its first burst, so a
        // renew can never end it before it starts.
        let base = current_burst.max(s.start_burst.saturating_sub(1));
        let end = base.saturating_add(bursts);
        s.repeat_until = Some(end);
        s.end_burst = Some(end);
        Ok(end)
    }

    /// Summaries of all active schedules.
    pub fn list(&self) -> Vec<StimulusScheduleSummary> {
        let inner = self.inner.lock().unwrap();
        inner
            .schedules
            .iter()
            .map(|(id, s)| StimulusScheduleSummary {
                schedule_id: *id,
                start_burst: s.start_burst,
                end_burst: s.end_burst,
                remaining_entries: s.live_entries().count(),
                next_burst: s.live_entries().next().map(|e| e.burst),
                repeat_period_bursts: s.repeat_period,
                repeat_until_burst: s.repeat_until,
                label: s.label.clone(),
            })
            .collect()
    }

    /// Remove and return every entry with `burst <= burst_index` that may still fire. Finished
    /// one-shot schedules are dropped; repeating schedules re-queue each fired entry at its
    /// next slot (`burst + k * period`, the first one after `burst_index`). An entry that was
    /// enqueued too late fires on the next burst, never earlier.
    ///
    /// A bounded repeat never fires an entry whose scheduled burst is past `repeat_until`, and
    /// the schedule is removed once `burst_index` reaches that end.
    pub fn take_due(&self, burst_index: u64) -> Vec<ScheduledStimulus> {
        let mut inner = self.inner.lock().unwrap();
        if inner.schedules.is_empty() {
            return Vec::new();
        }
        let mut due = Vec::new();
        for (_, s) in inner.schedules.iter_mut() {
            let split = s.entries.partition_point(|e| e.burst <= burst_index);
            if split == 0 {
                continue;
            }
            let drained: Vec<ScheduledStimulus> = s.entries.drain(..split).collect();
            let fired: Vec<ScheduledStimulus> = match s.repeat_until {
                Some(end) => drained.into_iter().filter(|e| e.burst <= end).collect(),
                None => drained,
            };
            if let Some(period) = s.repeat_period {
                for e in &fired {
                    let behind = burst_index - e.burst;
                    let k = behind / period + 1;
                    let mut next = e.clone();
                    next.burst = e.burst.saturating_add(k.saturating_mul(period));
                    s.entries.push(next);
                }
                s.entries.sort_by_key(|e| e.burst);
            }
            due.extend(fired);
        }
        inner.schedules.retain(|(_, s)| {
            if s.entries.is_empty() {
                return false;
            }
            // A bounded repeat ends when its last burst has been processed.
            s.repeat_until.is_none_or(|end| end > burst_index)
        });
        due
    }

    /// Cancel every schedule (genome reload / connectome reset / engine stop).
    pub fn clear_all(&self) {
        self.inner.lock().unwrap().schedules.clear();
    }

    /// Re-key pending injections when areas change id (`(old, new)` pairs, applied together,
    /// so swaps work). Entries keep their burst and voxels.
    pub fn rename_areas(&self, renames: &[(CorticalID, CorticalID)]) {
        if renames.is_empty() {
            return;
        }
        let map: std::collections::HashMap<CorticalID, CorticalID> =
            renames.iter().copied().collect();
        let mut inner = self.inner.lock().unwrap();
        for (_, s) in inner.schedules.iter_mut() {
            for e in s.entries.iter_mut() {
                for (id, _) in e.areas.iter_mut() {
                    if let Some(new_id) = map.get(id) {
                        *id = *new_id;
                    }
                }
            }
        }
    }

    /// Drop every scheduled injection that targets `area` (area deleted). Entries left without
    /// areas are removed, and schedules left without entries are cancelled.
    pub fn clear_area(&self, area: &CorticalID) {
        let mut inner = self.inner.lock().unwrap();
        for (_, s) in inner.schedules.iter_mut() {
            for e in s.entries.iter_mut() {
                e.areas.retain(|(id, _)| id != area);
            }
            s.entries.retain(|e| !e.areas.is_empty());
        }
        inner.schedules.retain(|(_, s)| !s.entries.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(burst: u64) -> ScheduledStimulus {
        ScheduledStimulus {
            burst,
            areas: Vec::new(),
        }
    }

    #[test]
    fn drains_due_entries_and_drops_finished_schedules() {
        let store = StimulusScheduleStore::new();
        let (id, start, end) = store.add(vec![entry(7), entry(5)]).unwrap();
        assert_eq!((start, end), (5, 7));
        assert!(store.take_due(4).is_empty());
        assert_eq!(store.take_due(5).len(), 1);
        assert_eq!(store.list()[0].remaining_entries, 1);
        assert_eq!(store.take_due(9).len(), 1);
        assert!(store.list().is_empty());
        assert!(!store.cancel(id));
    }

    #[test]
    fn cancel_removes_remaining_entries() {
        let store = StimulusScheduleStore::new();
        let (id, _, _) = store.add(vec![entry(1), entry(2)]).unwrap();
        assert!(store.cancel(id));
        assert!(store.take_due(10).is_empty());
    }

    fn area_entry(burst: u64, id: &CorticalID) -> ScheduledStimulus {
        ScheduledStimulus {
            burst,
            areas: vec![(*id, vec![(0, 0, 0, 1.0)])],
        }
    }

    #[test]
    fn clear_all_drops_every_schedule() {
        let store = StimulusScheduleStore::new();
        store.add(vec![entry(1)]).unwrap();
        store.add_with_repeat(vec![entry(1)], Some(5)).unwrap();
        store.clear_all();
        assert!(store.list().is_empty());
        assert!(store.take_due(100).is_empty());
    }

    #[test]
    fn clear_area_drops_only_that_area_and_empty_entries() {
        let a = CorticalID::try_from_bytes(b"cstm0001").unwrap();
        let b = CorticalID::try_from_bytes(b"cstm0002").unwrap();
        let store = StimulusScheduleStore::new();
        store.add(vec![area_entry(3, &a)]).unwrap();
        store
            .add(vec![ScheduledStimulus {
                burst: 4,
                areas: vec![(a, vec![(0, 0, 0, 1.0)]), (b, vec![(0, 0, 0, 1.0)])],
            }])
            .unwrap();
        store.clear_area(&a);
        assert_eq!(store.list().len(), 1);
        let due = store.take_due(10);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].areas.len(), 1);
        assert_eq!(due[0].areas[0].0, b);
    }

    #[test]
    fn rename_areas_rekeys_pending_entries_and_allows_swaps() {
        let a = CorticalID::try_from_bytes(b"cstm0001").unwrap();
        let b = CorticalID::try_from_bytes(b"cstm0002").unwrap();
        let store = StimulusScheduleStore::new();
        store
            .add(vec![ScheduledStimulus {
                burst: 4,
                areas: vec![(a, vec![(0, 0, 0, 1.0)]), (b, vec![(1, 0, 0, 1.0)])],
            }])
            .unwrap();
        store.rename_areas(&[(a, b), (b, a)]);
        let due = store.take_due(10);
        assert_eq!(due[0].areas[0], (b, vec![(0, 0, 0, 1.0)]));
        assert_eq!(due[0].areas[1], (a, vec![(1, 0, 0, 1.0)]));
    }

    #[test]
    fn repeating_schedule_fires_every_period_until_cancelled() {
        let store = StimulusScheduleStore::new();
        let (id, start, end) = store
            .add_with_repeat(vec![entry(10), entry(12)], Some(5))
            .unwrap();
        assert_eq!((start, end), (10, None));
        let mut fired = Vec::new();
        for burst in 10..=26 {
            for d in store.take_due(burst) {
                fired.push((burst, d.burst));
            }
        }
        let bursts: Vec<u64> = fired.iter().map(|(b, _)| *b).collect();
        assert_eq!(bursts, vec![10, 12, 15, 17, 20, 22, 25]);
        assert!(fired.iter().all(|(b, e)| b == e));
        let info = &store.list()[0];
        assert_eq!(info.end_burst, None);
        assert_eq!(info.repeat_period_bursts, Some(5));
        assert_eq!(info.next_burst, Some(27));
        assert!(store.cancel(id));
        assert!(store.take_due(40).is_empty());
    }

    #[test]
    fn repeating_late_entry_skips_missed_slots() {
        let store = StimulusScheduleStore::new();
        store.add_with_repeat(vec![entry(10)], Some(5)).unwrap();
        assert_eq!(store.take_due(23).len(), 1);
        assert_eq!(store.list()[0].next_burst, Some(25));
    }

    #[test]
    fn repeat_period_must_exceed_entry_span() {
        let store = StimulusScheduleStore::new();
        assert!(store
            .add_with_repeat(vec![entry(0), entry(4)], Some(0))
            .is_none());
        assert!(store
            .add_with_repeat(vec![entry(0), entry(4)], Some(4))
            .is_none());
        assert!(store
            .add_with_repeat(vec![entry(0), entry(4)], Some(5))
            .is_some());
    }

    fn limits() -> StimulusScheduleLimits {
        StimulusScheduleLimits {
            max_schedules: 4,
            max_voxels_per_schedule: 8,
        }
    }

    fn spec(
        entries: Vec<ScheduledStimulus>,
        period: Option<u64>,
        end: Option<RepeatEnd>,
        label: Option<&str>,
    ) -> NewStimulusSchedule {
        NewStimulusSchedule {
            entries,
            repeat_period: period,
            repeat_end: end,
            label: label.map(str::to_string),
        }
    }

    /// Bursts in `from..=to` on which the store fires something.
    fn fire_bursts(store: &StimulusScheduleStore, from: u64, to: u64) -> Vec<u64> {
        (from..=to)
            .filter(|b| !store.take_due(*b).is_empty())
            .collect()
    }

    #[test]
    fn bounded_repeat_end_is_inclusive_and_removes_the_schedule() {
        let store = StimulusScheduleStore::new();
        let added = store
            .add_schedule(
                spec(
                    vec![entry(10)],
                    Some(2),
                    Some(RepeatEnd::UntilBurst(16)),
                    None,
                ),
                &limits(),
            )
            .unwrap();
        assert_eq!(added.end_burst, Some(16));
        assert_eq!(added.repeat_until_burst, Some(16));
        // 10, 12, 14, 16 fire; 18 would be past the end.
        assert_eq!(fire_bursts(&store, 10, 30), vec![10, 12, 14, 16]);
        assert!(store.list().is_empty());
    }

    #[test]
    fn end_between_slots_does_not_fire_an_extra_burst() {
        let store = StimulusScheduleStore::new();
        store
            .add_schedule(
                spec(
                    vec![entry(10)],
                    Some(4),
                    Some(RepeatEnd::UntilBurst(17)),
                    None,
                ),
                &limits(),
            )
            .unwrap();
        // Slots 10, 14 fire; 18 is past the end 17.
        assert_eq!(fire_bursts(&store, 10, 40), vec![10, 14]);
        assert!(store.list().is_empty());
    }

    #[test]
    fn repeat_bursts_n_fires_exactly_n_bursts() {
        for n in [1u64, 2, 7, 100] {
            let store = StimulusScheduleStore::new();
            let added = store
                .add_schedule(
                    spec(vec![entry(5)], Some(1), Some(RepeatEnd::ForBursts(n)), None),
                    &limits(),
                )
                .unwrap();
            assert_eq!(added.repeat_until_burst, Some(5 + n - 1));
            let fired = fire_bursts(&store, 5, 5 + n + 20);
            assert_eq!(fired.len() as u64, n, "n={n}");
            assert_eq!(fired.first(), Some(&5));
            assert_eq!(fired.last(), Some(&(5 + n - 1)));
            assert!(store.list().is_empty());
        }
    }

    #[test]
    fn late_take_due_never_fires_past_the_end() {
        let store = StimulusScheduleStore::new();
        store
            .add_schedule(
                spec(
                    vec![entry(10)],
                    Some(1),
                    Some(RepeatEnd::UntilBurst(12)),
                    None,
                ),
                &limits(),
            )
            .unwrap();
        // The loop skipped to burst 20: the due entry fires once, nothing is queued past 12.
        assert_eq!(store.take_due(20).len(), 1);
        assert!(store.list().is_empty());
        assert!(store.take_due(21).is_empty());
    }

    #[test]
    fn repeat_end_validation() {
        let store = StimulusScheduleStore::new();
        let add = |s| store.add_schedule(s, &limits());
        assert_eq!(
            add(spec(
                vec![entry(3)],
                None,
                Some(RepeatEnd::UntilBurst(9)),
                None
            ))
            .unwrap_err(),
            StimulusScheduleError::RepeatEndWithoutRepeat
        );
        assert_eq!(
            add(spec(
                vec![entry(3)],
                None,
                Some(RepeatEnd::ForBursts(2)),
                None
            ))
            .unwrap_err(),
            StimulusScheduleError::RepeatEndWithoutRepeat
        );
        assert_eq!(
            add(spec(
                vec![entry(3)],
                Some(1),
                Some(RepeatEnd::UntilBurst(2)),
                None
            ))
            .unwrap_err(),
            StimulusScheduleError::RepeatEndBeforeStart { end: 2, start: 3 }
        );
        assert_eq!(
            add(spec(
                vec![entry(3)],
                Some(1),
                Some(RepeatEnd::ForBursts(0)),
                None
            ))
            .unwrap_err(),
            StimulusScheduleError::ZeroRepeatBursts
        );
        // End equal to the first entry is allowed (one firing).
        assert!(add(spec(
            vec![entry(3)],
            Some(1),
            Some(RepeatEnd::UntilBurst(3)),
            None
        ))
        .is_ok());
        assert_eq!(
            add(spec(vec![], None, None, None)).unwrap_err(),
            StimulusScheduleError::EmptyEntries
        );
        assert!(matches!(
            add(spec(
                vec![entry(0), entry(4)],
                Some(4),
                Some(RepeatEnd::ForBursts(3)),
                None
            ))
            .unwrap_err(),
            StimulusScheduleError::InvalidRepeatPeriod { .. }
        ));
    }

    #[test]
    fn label_is_trimmed_and_bounded() {
        assert_eq!(normalize_label("  hold-a \n").unwrap(), "hold-a");
        assert!(normalize_label("   ").is_err());
        assert!(normalize_label("").is_err());
        assert!(normalize_label(&"x".repeat(MAX_LABEL_CHARS)).is_ok());
        assert!(normalize_label(&"x".repeat(MAX_LABEL_CHARS + 1)).is_err());
        // Characters, not bytes.
        assert!(normalize_label(&"\u{e9}".repeat(MAX_LABEL_CHARS)).is_ok());

        let store = StimulusScheduleStore::new();
        let added = store
            .add_schedule(spec(vec![entry(1)], None, None, Some("  a  ")), &limits())
            .unwrap();
        assert_eq!(added.label.as_deref(), Some("a"));
        assert_eq!(store.list()[0].label.as_deref(), Some("a"));
        assert!(matches!(
            store.add_schedule(spec(vec![entry(1)], None, None, Some(" ")), &limits()),
            Err(StimulusScheduleError::InvalidLabel(_))
        ));
    }

    #[test]
    fn cancel_by_label_cancels_only_matching_schedules() {
        let store = StimulusScheduleStore::new();
        let add = |label: Option<&str>| {
            store
                .add_schedule(spec(vec![entry(5)], Some(1), None, label), &limits())
                .unwrap()
                .schedule_id
        };
        let a1 = add(Some("a"));
        let b = add(Some("b"));
        let a2 = add(Some(" a "));
        let none = add(None);
        assert_eq!(store.cancel_by_label("a").unwrap(), vec![a1, a2]);
        let left: Vec<u64> = store.list().iter().map(|s| s.schedule_id).collect();
        assert_eq!(left, vec![b, none]);
        assert!(store.cancel_by_label("a").unwrap().is_empty());
        assert!(store.cancel_by_label("").is_err());
    }

    #[test]
    fn renew_moves_the_end_to_current_plus_bursts() {
        let store = StimulusScheduleStore::new();
        let id = store
            .add_schedule(
                spec(
                    vec![entry(1)],
                    Some(1),
                    Some(RepeatEnd::UntilBurst(5)),
                    Some("hold"),
                ),
                &limits(),
            )
            .unwrap()
            .schedule_id;
        assert_eq!(fire_bursts(&store, 1, 3), vec![1, 2, 3]);
        // Burst 3 is done; renew for 4 more: fires 4, 5, 6, 7.
        assert_eq!(store.renew(id, 3, 4), Ok(7));
        assert_eq!(store.list()[0].repeat_until_burst, Some(7));
        assert_eq!(store.list()[0].end_burst, Some(7));
        assert_eq!(fire_bursts(&store, 4, 20), vec![4, 5, 6, 7]);
        assert!(store.list().is_empty());
        assert_eq!(store.renew(id, 8, 4), Err(RenewError::NotFound));
    }

    #[test]
    fn renew_brings_back_entries_that_were_requeued_past_the_old_end() {
        let store = StimulusScheduleStore::new();
        // Two entries per cycle (offsets 0 and 3), period 5, end 11: slots 10,13,15,18 ...
        let id = store
            .add_schedule(
                spec(
                    vec![entry(10), entry(13)],
                    Some(5),
                    Some(RepeatEnd::UntilBurst(16)),
                    None,
                ),
                &limits(),
            )
            .unwrap()
            .schedule_id;
        assert_eq!(fire_bursts(&store, 10, 14), vec![10, 13]);
        // The entry re-queued at 18 is past the old end (16) but was kept, so the renew to 21
        // brings it back together with the one at 15.
        assert_eq!(store.renew(id, 14, 7), Ok(21));
        assert_eq!(fire_bursts(&store, 15, 40), vec![15, 18, 20]);
    }

    #[test]
    fn renew_reports_an_error_for_unbounded_and_one_shot_schedules() {
        let store = StimulusScheduleStore::new();
        let unbounded = store
            .add_schedule(spec(vec![entry(5)], Some(1), None, Some("u")), &limits())
            .unwrap()
            .schedule_id;
        let one_shot = store
            .add_schedule(spec(vec![entry(5)], None, None, Some("u")), &limits())
            .unwrap()
            .schedule_id;
        let bounded = store
            .add_schedule(
                spec(
                    vec![entry(5)],
                    Some(1),
                    Some(RepeatEnd::ForBursts(3)),
                    Some("u"),
                ),
                &limits(),
            )
            .unwrap()
            .schedule_id;
        assert_eq!(store.renew(unbounded, 4, 10), Err(RenewError::NotBounded));
        assert_eq!(store.renew(one_shot, 4, 10), Err(RenewError::NotBounded));
        let results = store.renew_by_label(" u ", 4, 10).unwrap();
        assert_eq!(
            results,
            vec![
                (unbounded, Err(RenewError::NotBounded)),
                (one_shot, Err(RenewError::NotBounded)),
                (bounded, Ok(14)),
            ]
        );
        assert!(store.renew_by_label("missing", 4, 10).unwrap().is_empty());
        assert!(store.renew_by_label("", 4, 10).is_err());
    }

    #[test]
    fn caps_reject_extra_schedules_and_oversized_schedules() {
        let store = StimulusScheduleStore::new();
        let area = CorticalID::try_from_bytes(b"cstm0001").unwrap();
        let big = |n: usize| ScheduledStimulus {
            burst: 1,
            areas: vec![(area, vec![(0, 0, 0, 1.0); n])],
        };
        // Voxel cap counts every entry and area of the schedule.
        assert_eq!(
            store
                .add_schedule(spec(vec![big(5), big(4)], None, None, None), &limits())
                .unwrap_err(),
            StimulusScheduleError::TooManyVoxels { count: 9, max: 8 }
        );
        assert!(store
            .add_schedule(spec(vec![big(4), big(4)], None, None, None), &limits())
            .is_ok());
        for _ in 0..3 {
            store
                .add_schedule(spec(vec![entry(1)], None, None, None), &limits())
                .unwrap();
        }
        assert_eq!(
            store
                .add_schedule(spec(vec![entry(1)], None, None, None), &limits())
                .unwrap_err(),
            StimulusScheduleError::TooManySchedules { max: 4 }
        );
        // Freed slot is usable again.
        assert!(store.cancel(1));
        assert!(store
            .add_schedule(spec(vec![entry(1)], None, None, None), &limits())
            .is_ok());
        // Errors name the config key to change.
        let msg = StimulusScheduleError::TooManySchedules { max: 4 }.to_string();
        assert!(msg.contains("stimulus_schedule_max_schedules"), "{msg}");
    }

    /// Period-1 hold that starts `delay` bursts after burst 1 (an offset on the first entry).
    fn delayed_hold(start: u64, n: u64) -> NewStimulusSchedule {
        spec(
            vec![entry(start)],
            Some(1),
            Some(RepeatEnd::ForBursts(n)),
            Some("delayed"),
        )
    }

    #[test]
    fn delayed_period_one_entry_fires_exactly_start_to_start_plus_n_minus_1() {
        let store = StimulusScheduleStore::new();
        let added = store.add_schedule(delayed_hold(20, 6), &limits()).unwrap();
        assert_eq!(added.start_burst, 20);
        assert_eq!(added.repeat_until_burst, Some(25));
        // Nothing before the start, exactly six bursts from it, nothing after.
        assert_eq!(fire_bursts(&store, 1, 19), Vec::<u64>::new());
        assert_eq!(store.list()[0].next_burst, Some(20));
        assert_eq!(fire_bursts(&store, 20, 60), vec![20, 21, 22, 23, 24, 25]);
        assert!(store.list().is_empty());
    }

    #[test]
    fn period_must_exceed_the_span_of_the_offsets() {
        let store = StimulusScheduleStore::new();
        let add = |period| {
            store.add_schedule(
                spec(
                    vec![entry(5), entry(7)],
                    Some(period),
                    Some(RepeatEnd::UntilBurst(11)),
                    None,
                ),
                &limits(),
            )
        };
        assert!(matches!(
            add(1),
            Err(StimulusScheduleError::InvalidRepeatPeriod {
                period: 1,
                min_exclusive: 2
            })
        ));
        assert!(add(2).is_err());
        // Span 2, period 3: cycles at 5,7 / 8,10 / 11,13 (the last past the end).
        assert!(add(3).is_ok());
        assert_eq!(fire_bursts(&store, 1, 30), vec![5, 7, 8, 10, 11]);
    }

    #[test]
    fn renew_on_a_pending_schedule_counts_from_its_start() {
        let store = StimulusScheduleStore::new();
        let id = store
            .add_schedule(delayed_hold(50, 3), &limits())
            .unwrap()
            .schedule_id;
        assert_eq!(store.list()[0].repeat_until_burst, Some(52));
        // Burst 10 is current: the window runs 4 bursts from the start, not from burst 10.
        assert_eq!(store.renew(id, 10, 4), Ok(53));
        assert_eq!(store.list()[0].end_burst, Some(53));
        assert_eq!(fire_bursts(&store, 1, 49), Vec::<u64>::new());
        assert_eq!(fire_bursts(&store, 50, 80), vec![50, 51, 52, 53]);
        // A renew with a tiny window still keeps the schedule alive for its first burst.
        let id = store
            .add_schedule(delayed_hold(90, 3), &limits())
            .unwrap()
            .schedule_id;
        assert_eq!(store.renew(id, 5, 1), Ok(90));
        assert_eq!(fire_bursts(&store, 1, 120), vec![90]);
    }

    #[test]
    fn pending_schedules_count_toward_the_cap() {
        let store = StimulusScheduleStore::new();
        for _ in 0..4 {
            store
                .add_schedule(delayed_hold(1_000, 5), &limits())
                .unwrap();
        }
        assert_eq!(
            store
                .add_schedule(delayed_hold(1_000, 5), &limits())
                .unwrap_err(),
            StimulusScheduleError::TooManySchedules { max: 4 }
        );
    }

    #[test]
    fn pending_schedules_are_dropped_by_clear_all_area_delete_and_rename() {
        let a = CorticalID::try_from_bytes(b"cstm0001").unwrap();
        let b = CorticalID::try_from_bytes(b"cstm0002").unwrap();
        let pending = |area: &CorticalID| {
            spec(
                vec![area_entry(40, area)],
                Some(1),
                Some(RepeatEnd::ForBursts(3)),
                None,
            )
        };

        let store = StimulusScheduleStore::new();
        store.add_schedule(pending(&a), &limits()).unwrap();
        store.add_schedule(pending(&b), &limits()).unwrap();
        store.clear_all();
        assert!(store.list().is_empty());
        assert!(fire_bursts(&store, 1, 60).is_empty());

        store.add_schedule(pending(&a), &limits()).unwrap();
        store.add_schedule(pending(&b), &limits()).unwrap();
        store.clear_area(&a);
        assert_eq!(store.list().len(), 1);
        let due = store.take_due(40);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].areas[0].0, b);

        let store = StimulusScheduleStore::new();
        store.add_schedule(pending(&a), &limits()).unwrap();
        store.rename_areas(&[(a, b)]);
        assert!(store.take_due(39).is_empty());
        let due = store.take_due(40);
        assert_eq!(due[0].areas[0].0, b);
    }
}
