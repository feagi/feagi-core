//! Input and output of the burst loop: the messages, where input waits for its burst, and how what a burst gave back is sent. Has room
//! for a fixed number of areas and neurons, which the program chooses. Never makes the burst loop wait

use super::engine::S3BurstEngine;
use crate::burst_basis::neuron_io::{BurstEngineNeuronIo, BurstLoopState, BurstOutputChoice, NeuronSignal};
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use embassy_time::{Duration, Instant};
use crate::basis::neurons::CorticalAreaNeuronLocalIndex;
use crate::basis::parallelism::feagi_channel::base_channels::base_channels::{FeagiChannelReceiver, FeagiChannelTransmitter};
use crate::basis::parallelism::feagi_channel::recycling::Recyclable;
use crate::basis::target_frequency::TargetFrequency;
use heapless::Vec;

//region Messages

/// What goes to the burst loop. All that waits at the start of a burst is used in it
pub struct S3BurstInput<FIQ: FeagiIndexQuantization, const AREAS: usize, const SIGNALS: usize> {
    /// Goes up with every message. [`S3BurstOutput::newest_input`] gives it back
    pub number: u32,
    pub output: BurstOutputChoice,
    /// The areas whose firing is sent after every burst. Only means something with [`BurstOutputChoice::Watched`]
    pub watched: Vec<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, AREAS>,
    /// The signals of the areas follow each other in `signals`, in this order. An area replaces what came for it before and wasn't
    /// used yet
    pub areas: Vec<S3InputArea<FIQ>, AREAS>,
    pub signals: Vec<NeuronSignal<FIQ>, SIGNALS>,
}

#[derive(Debug, Clone, Copy)]
pub struct S3InputArea<FIQ: FeagiIndexQuantization> {
    pub area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub number_signals: u32,
    /// In a burst nothing new came for, the area gets the same once more
    pub is_held_for_a_burst: bool,
}

/// What comes from the burst loop once the program chose what it watches, be that no area: after every burst that finds room for it, and
/// now and then while paused. So whatever moves a body can stop it when none with [`BurstLoopState::Running`] comes for a while
pub struct S3BurstOutput<FIQ: FeagiIndexQuantization, const AREAS: usize, const FIRED: usize> {
    pub state: BurstLoopState,
    /// Goes up with every burst and wraps around, so it only tells bursts apart
    pub burst: u32,
    /// The newest input that was used in this burst or before
    pub newest_input: Option<u32>,
    pub time_between_bursts: core::time::Duration,
    /// The neurons of the areas follow each other in `fired`, in this order
    pub areas: Vec<S3OutputArea<FIQ>, AREAS>,
    pub fired: Vec<CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>, FIRED>,
    /// If neurons that fired are missing (no room, or no such area), or input was lost since the last output: no room, no such area or
    /// neuron, other signals than its areas say, or no burst ran because nobody took the answers
    pub is_incomplete: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct S3OutputArea<FIQ: FeagiIndexQuantization> {
    pub area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    pub number_fired: u32,
}

impl<FIQ: FeagiIndexQuantization, const AREAS: usize, const SIGNALS: usize> Recyclable for S3BurstInput<FIQ, AREAS, SIGNALS> {
    fn new_for_recycler() -> Self {
        Self {
            number: 0,
            output: BurstOutputChoice::Unchanged,
            watched: heapless::Vec::new(),
            areas: heapless::Vec::new(),
            signals: heapless::Vec::new(),
        }
    }

    fn recycle_self(&mut self) {
        *self = Self::new_for_recycler();
    }
}

impl<FIQ: FeagiIndexQuantization, const AREAS: usize, const FIRED: usize> Recyclable for S3BurstOutput<FIQ, AREAS, FIRED> {
    fn new_for_recycler() -> Self {
        Self {
            state: BurstLoopState::Running,
            burst: 0,
            newest_input: None,
            time_between_bursts: core::time::Duration::ZERO,
            areas: heapless::Vec::new(),
            fired: heapless::Vec::new(),
            is_incomplete: false,
        }
    }

    fn recycle_self(&mut self) {
        *self = Self::new_for_recycler();
    }
}

//endregion

/// How long no burst has to run before that is reported, and how often it is from then on
const PAUSE_REPORT_INTERVAL: Duration = Duration::from_millis(100);

/// If an area gets its signals in the next burst
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Waiting {
    No,
    /// They came since the last burst
    New,
    /// They were used in the last burst, and are once more if nothing new comes
    Again,
}

struct StagedArea<FIQ: FeagiIndexQuantization, const SIGNALS: usize> {
    area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    is_held_for_a_burst: bool,
    waiting: Waiting,
    signals: Vec<NeuronSignal<FIQ>, SIGNALS>,
}

/// Where input waits for its burst. By far the largest part of the burst loop, so the program sets memory aside for it, usually in a
/// `ConstStaticCell`. As a part of the loop it would first be put on the stack of the task, which has no room for it on a chip
pub struct S3WaitingInput<FIQ: FeagiIndexQuantization, const AREAS: usize, const SIGNALS: usize> {
    areas: Vec<StagedArea<FIQ, SIGNALS>, AREAS>,
}

impl<FIQ: FeagiIndexQuantization, const AREAS: usize, const SIGNALS: usize> S3WaitingInput<FIQ, AREAS, SIGNALS> {
    pub const fn new() -> Self {
        Self { areas: heapless::Vec::new() }
    }
}

impl<FIQ: FeagiIndexQuantization, const AREAS: usize, const SIGNALS: usize> Default for S3WaitingInput<FIQ, AREAS, SIGNALS> {
    fn default() -> Self {
        Self::new()
    }
}

pub(super) struct S3InputOutput<'w, FIQ, Input, Output, const AREAS: usize, const SIGNALS: usize, const FIRED: usize>
where
    FIQ: FeagiIndexQuantization,
    Input: FeagiChannelReceiver<S3BurstInput<FIQ, AREAS, SIGNALS>>,
    Output: FeagiChannelTransmitter<S3BurstOutput<FIQ, AREAS, FIRED>>,
{
    input: Input,
    output: Output,
    staged: &'w mut Vec<StagedArea<FIQ, SIGNALS>, AREAS>,
    /// The areas whose firing is sent. None if nobody listens
    watched: Option<Vec<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, AREAS>>,
    newest_input: Option<u32>,
    /// If input that should have been used wasn't, since the last output
    has_lost_input: bool,
    burst: u32,
    next_pause_report: Option<Instant>,
}

impl<'w, FIQ, Input, Output, const AREAS: usize, const SIGNALS: usize, const FIRED: usize>
    S3InputOutput<'w, FIQ, Input, Output, AREAS, SIGNALS, FIRED>
where
    FIQ: FeagiIndexQuantization,
    Input: FeagiChannelReceiver<S3BurstInput<FIQ, AREAS, SIGNALS>>,
    Output: FeagiChannelTransmitter<S3BurstOutput<FIQ, AREAS, FIRED>>,
{
    pub fn new(input: Input, output: Output, waiting_input: &'w mut S3WaitingInput<FIQ, AREAS, SIGNALS>) -> Self {
        waiting_input.areas.clear();
        Self {
            input,
            output,
            staged: &mut waiting_input.areas,
            watched: None,
            newest_input: None,
            has_lost_input: false,
            burst: 0,
            next_pause_report: None,
        }
    }

    /// Gives the engine all input that waits. Must run right before the burst that uses it
    pub fn before_burst(&mut self, engine: &mut S3BurstEngine<FIQ>) {
        self.next_pause_report = None;
        self.receive(true);
        for staged in self.staged.iter_mut() {
            if staged.waiting == Waiting::No {
                continue;
            }
            self.has_lost_input |= engine.add_neuron_input(staged.area, &staged.signals).is_err();
            staged.waiting = if staged.waiting == Waiting::New && staged.is_held_for_a_burst {
                Waiting::Again
            } else {
                Waiting::No
            };
        }
    }

    /// Sends what the burst that just ran gave back. Skipped if nobody took the earlier ones
    pub fn after_burst(&mut self, engine: &S3BurstEngine<FIQ>, burst_frequency: TargetFrequency) {
        self.burst = self.burst.wrapping_add(1);
        self.send(BurstLoopState::Running, burst_frequency, |watched, output| {
            for area in watched {
                let before = output.fired.len();
                let mut has_room = true;
                let is_there = engine.for_each_fired_neuron(*area, |neuron| has_room &= output.fired.push(neuron).is_ok());
                output.is_incomplete |= !has_room || is_there.is_err();
                // Has room for as many areas as can be watched
                let _ = output.areas.push(S3OutputArea {
                    area: *area,
                    number_fired: (output.fired.len() - before) as u32,
                });
            }
        });
    }

    /// Throws input away, so that nothing old is used once bursts run again. Must run often while none runs. In a pause that is as it
    /// should be. If the loop only waits for room for an answer, nobody asked for it, so the input counts as lost
    pub fn while_no_burst_runs(&mut self, is_paused: bool, burst_frequency: TargetFrequency) {
        let had_input = self.receive(false) || self.staged.iter().any(|staged| staged.waiting != Waiting::No);
        self.has_lost_input |= had_input && !is_paused;
        self.staged.clear();
        if self.watched.is_none() {
            return;
        }
        let now = Instant::now();
        let due = *self.next_pause_report.get_or_insert(now + PAUSE_REPORT_INTERVAL);
        if now >= due {
            self.next_pause_report = Some(now + PAUSE_REPORT_INTERVAL);
            self.send(BurstLoopState::Paused, burst_frequency, |_, _| {});
        }
    }

    /// Gives if any signals came
    fn receive(&mut self, is_used: bool) -> bool {
        let mut had_signals = false;
        while let Ok(mut input) = self.input.try_recv() {
            match input.output {
                BurstOutputChoice::Unchanged => {}
                BurstOutputChoice::Nothing => {
                    self.staged.clear();
                    self.watched = None;
                }
                BurstOutputChoice::Watched => self.watched = Some(core::mem::take(&mut input.watched)),
            }
            had_signals |= !input.signals.is_empty() || input.areas.iter().any(|area| area.number_signals > 0);
            self.stage(&input, is_used);
            if is_used {
                self.newest_input = Some(input.number);
            }
        }
        had_signals
    }

    fn stage(&mut self, input: &S3BurstInput<FIQ, AREAS, SIGNALS>, is_used: bool) {
        // If input that is thrown away is lost, `while_no_burst_runs` says so
        let mut signals = input.signals.as_slice();
        for area in &input.areas {
            let Some((of_area, rest)) = signals.split_at_checked(area.number_signals as usize) else {
                self.has_lost_input |= is_used;
                return;
            };
            signals = rest;
            if is_used {
                match self.place_for(area.area) {
                    Some(staged) => {
                        staged.is_held_for_a_burst = area.is_held_for_a_burst;
                        staged.waiting = Waiting::New;
                        staged.signals.clear();
                        // Has room for all signals of a message
                        let _ = staged.signals.extend_from_slice(of_area);
                    }
                    None => self.has_lost_input = true,
                }
            }
        }
        self.has_lost_input |= is_used && !signals.is_empty();
    }

    /// Where the area waits already, or a free place. None if as many others wait as there is room for
    fn place_for(&mut self, area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) -> Option<&mut StagedArea<FIQ, SIGNALS>> {
        let mut index = self.staged.iter().position(|staged| staged.area == area);
        if index.is_none() && !self.staged.is_full() {
            let empty = StagedArea {
                area,
                is_held_for_a_burst: false,
                waiting: Waiting::No,
                signals: heapless::Vec::new(),
            };
            let _ = self.staged.push(empty);
            index = Some(self.staged.len() - 1);
        }
        let index = index.or_else(|| self.staged.iter().position(|staged| staged.waiting == Waiting::No))?;
        let staged = &mut self.staged[index];
        staged.area = area;
        Some(staged)
    }

    fn send(
        &mut self,
        state: BurstLoopState,
        burst_frequency: TargetFrequency,
        write: impl FnOnce(&[EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>], &mut S3BurstOutput<FIQ, AREAS, FIRED>),
    ) {
        let Some(watched) = &self.watched else { return };
        let Ok(mut output) = self.output.try_send_ref() else { return };
        let output = &mut *output;
        output.state = state;
        output.burst = self.burst;
        output.newest_input = self.newest_input;
        output.time_between_bursts = burst_frequency.duration_between_ticks();
        output.areas.clear();
        output.fired.clear();
        output.is_incomplete = core::mem::take(&mut self.has_lost_input);
        write(watched, output);
    }
}
