//! Where input from outside waits for its burst, and what a burst gave back is sent off, by the same rules as `neuron_io_stage` but
//! without a heap. Owned by the burst loop, and never makes it wait

use burst_basis::neuron_io::{BurstEngineNeuronIo, BurstLoopState, BurstOutputArea, BurstOutputChoice, NeuronSignal, WatchedArea};
use burst_basis::neuron_io_fixed::{FixedBurstInput, FixedBurstOutput};
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use embassy_time::{Duration, Instant};
use feagi_basis::parallelism::feagi_channel::base_channels::base_channels::{FeagiChannelReceiver, FeagiChannelTransmitter};
use feagi_basis::target_frequency::TargetFrequency;
use heapless::Vec;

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
pub struct WaitingInput<FIQ: FeagiIndexQuantization, const AREAS: usize, const SIGNALS: usize> {
    areas: Vec<StagedArea<FIQ, SIGNALS>, AREAS>,
}

impl<FIQ: FeagiIndexQuantization, const AREAS: usize, const SIGNALS: usize> WaitingInput<FIQ, AREAS, SIGNALS> {
    pub const fn new() -> Self {
        Self { areas: Vec::new() }
    }
}

impl<FIQ: FeagiIndexQuantization, const AREAS: usize, const SIGNALS: usize> Default for WaitingInput<FIQ, AREAS, SIGNALS> {
    fn default() -> Self {
        Self::new()
    }
}

pub(super) struct EmbassyNeuronIoStage<'w, FIQ, Input, Output, const AREAS: usize, const SIGNALS: usize, const FIRED: usize>
where
    FIQ: FeagiIndexQuantization,
    Input: FeagiChannelReceiver<FixedBurstInput<FIQ, AREAS, SIGNALS>>,
    Output: FeagiChannelTransmitter<FixedBurstOutput<FIQ, AREAS, FIRED>>,
{
    input: Input,
    output: Output,
    staged: &'w mut Vec<StagedArea<FIQ, SIGNALS>, AREAS>,
    /// The areas whose firing is sent. None if nobody listens
    watched: Option<Vec<WatchedArea<FIQ>, AREAS>>,
    newest_input: u32,
    /// If there was no room for input since the last output
    has_lost_input: bool,
    burst: u32,
    next_pause_report: Option<Instant>,
}

impl<'w, FIQ, Input, Output, const AREAS: usize, const SIGNALS: usize, const FIRED: usize>
    EmbassyNeuronIoStage<'w, FIQ, Input, Output, AREAS, SIGNALS, FIRED>
where
    FIQ: FeagiIndexQuantization,
    Input: FeagiChannelReceiver<FixedBurstInput<FIQ, AREAS, SIGNALS>>,
    Output: FeagiChannelTransmitter<FixedBurstOutput<FIQ, AREAS, FIRED>>,
{
    pub fn new(input: Input, output: Output, waiting_input: &'w mut WaitingInput<FIQ, AREAS, SIGNALS>) -> Self {
        waiting_input.areas.clear();
        Self {
            input,
            output,
            staged: &mut waiting_input.areas,
            watched: None,
            newest_input: 0,
            has_lost_input: false,
            burst: 0,
            next_pause_report: None,
        }
    }

    /// Gives the engine all input that waits. Must run right before the burst that uses it
    pub fn before_burst(&mut self, engine: &mut impl BurstEngineNeuronIo<FIQ>) {
        self.next_pause_report = None;
        self.receive(engine, true);
        for staged in self.staged.iter_mut() {
            if staged.waiting == Waiting::No {
                continue;
            }
            // Input is checked where it comes from, so this only fails if the connectome changed since. It can't be used then
            let _ = engine.add_neuron_input(staged.area, &staged.signals);
            staged.waiting = if staged.waiting == Waiting::New && staged.is_held_for_a_burst {
                Waiting::Again
            } else {
                Waiting::No
            };
        }
    }

    /// Sends what the burst that just ran gave back. Skipped if nobody took the earlier ones
    pub fn after_burst(&mut self, engine: &impl BurstEngineNeuronIo<FIQ>, burst_frequency: TargetFrequency) {
        self.burst = self.burst.wrapping_add(1);
        self.send(BurstLoopState::Running, burst_frequency, |watched, output| {
            for WatchedArea { area, .. } in watched {
                let before = output.fired.len();
                // As with input, only fails if the connectome changed since. Nothing fired then
                let _ = engine.for_each_fired_neuron(*area, |neuron| output.is_incomplete |= output.fired.push(neuron).is_err());
                // Has room for as many areas as can be watched
                let _ = output.areas.push(BurstOutputArea {
                    area: *area,
                    number_fired: (output.fired.len() - before) as u64,
                    has_charges: false,
                });
            }
        });
    }

    /// Throws input away, so that nothing old is used once bursts run again. Must run often while paused
    pub fn while_paused(&mut self, engine: &mut impl BurstEngineNeuronIo<FIQ>, burst_frequency: TargetFrequency) {
        self.receive(engine, false);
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

    fn receive(&mut self, engine: &mut impl BurstEngineNeuronIo<FIQ>, is_used: bool) {
        while let Ok(mut input) = self.input.try_recv() {
            match input.output {
                BurstOutputChoice::Unchanged => {}
                BurstOutputChoice::Nothing => {
                    self.staged.clear();
                    self.watched = None;
                }
                BurstOutputChoice::Watched => self.watched = Some(core::mem::take(&mut input.watched)),
            }
            self.stage(&input, engine, is_used);
            if is_used {
                self.newest_input = input.number;
            }
        }
    }

    fn stage(&mut self, input: &FixedBurstInput<FIQ, AREAS, SIGNALS>, engine: &mut impl BurstEngineNeuronIo<FIQ>, is_used: bool) {
        let mut signals = input.signals.as_slice();
        for area in &input.areas {
            let Some((of_area, rest)) = usize::try_from(area.number_signals)
                .ok()
                .and_then(|number| signals.split_at_checked(number))
            else {
                return;
            };
            signals = rest;
            if area.is_forced {
                // Right when it comes, as only the engine keeps it through a pause. As with other input, only fails if the connectome
                // changed since, or if the engine doesn't offer it
                let _ = engine.force_neurons_to_fire(area.area, of_area);
            } else if is_used {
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
    }

    /// Where the area waits already, or a free place. None if as many others wait as there is room for
    fn place_for(&mut self, area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>) -> Option<&mut StagedArea<FIQ, SIGNALS>> {
        let mut index = self.staged.iter().position(|staged| staged.area == area);
        if index.is_none() && !self.staged.is_full() {
            let empty = StagedArea {
                area,
                is_held_for_a_burst: false,
                waiting: Waiting::No,
                signals: Vec::new(),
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
        write: impl FnOnce(&[WatchedArea<FIQ>], &mut FixedBurstOutput<FIQ, AREAS, FIRED>),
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
