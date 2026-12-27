//! Where input from outside waits for its burst, and what a burst gave back is sent off. Owned by the burst loop, and
//! never makes it wait

use crate::burst_basis::neuron_io::{
    BurstEngineNeuronIo, BurstInput, BurstLoopNeuronIo, BurstLoopState, BurstOutput, BurstOutputArea, BurstOutputChoice, NeuronSignal, WatchedArea,
};
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::target_frequency::TargetFrequency;
use std::time::{Duration, Instant};

/// How long no burst has to run before that is reported, and how often it is from then on. Edits of the connectome pause
/// for less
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

struct StagedArea<FIQ: FeagiIndexQuantization> {
    area: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    is_held_for_a_burst: bool,
    waiting: Waiting,
    signals: Vec<NeuronSignal<FIQ>>,
}

pub(super) struct NeuronIoStage<FIQ: FeagiIndexQuantization> {
    channels: Option<BurstLoopNeuronIo<FIQ>>,
    staged: Vec<StagedArea<FIQ>>,
    /// The areas whose firing is sent. None if nobody listens
    watched: Option<Vec<WatchedArea<FIQ>>>,
    /// Those of them whose charges are sent too
    with_charges: Vec<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>>,
    newest_input: u32,
    burst: u32,
    next_pause_report: Option<Instant>,
}

impl<FIQ: FeagiIndexQuantization> NeuronIoStage<FIQ> {
    pub fn new(channels: Option<BurstLoopNeuronIo<FIQ>>) -> Self {
        Self {
            channels,
            staged: Vec::new(),
            watched: None,
            with_charges: Vec::new(),
            newest_input: 0,
            burst: 0,
            next_pause_report: None,
        }
    }

    /// Gives the engine all input that waits. Must run right before the burst that uses it
    pub fn before_burst(&mut self, engine: &mut impl BurstEngineNeuronIo<FIQ>) {
        self.next_pause_report = None;
        self.receive(engine, true);
        // Every time, as an edit may have changed the areas
        engine.keep_charges(&self.with_charges);
        for staged in &mut self.staged {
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
            for WatchedArea { area, with_charges } in watched {
                let before = output.fired.len();
                // As with input, only fails if the connectome changed since. Nothing fired then
                let _ = if *with_charges {
                    engine.for_each_fired_neuron_with_charge(*area, |neuron, charge| {
                        output.fired.push(neuron);
                        output.charges.push(charge);
                    })
                } else {
                    engine.for_each_fired_neuron(*area, |neuron| output.fired.push(neuron))
                };
                output.areas.push(BurstOutputArea {
                    area: *area,
                    // A neuron fires once in a burst, so the neuron count type holds them
                    number_fired: FIQ::NeuronIndexCountQuant::quant_from_usize_unchecked(output.fired.len() - before),
                    has_charges: *with_charges,
                });
            }
        });
    }

    /// Throws input away, so that nothing old is used once bursts run again. Only forced neurons are kept, by the engine.
    /// Must run often while paused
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

    /// Forgets everything that names an area, as the connectome is gone: input that waits, also what was sent but not taken yet, and the
    /// watched areas
    pub fn forget(&mut self) {
        if let Some(channels) = &mut self.channels {
            // Fails once empty, or if whatever sends is gone
            while channels.input.try_recv_ref().is_ok() {}
        }
        self.staged.clear();
        self.watched = None;
        self.with_charges.clear();
    }

    fn receive(&mut self, engine: &mut impl BurstEngineNeuronIo<FIQ>, is_used: bool) {
        // Taken out while the rest of self is changed
        let Some(channels) = self.channels.take() else { return };
        // Fails once empty, or if whatever sends is gone
        while let Ok(mut input) = channels.input.try_recv_ref() {
            match input.output {
                BurstOutputChoice::Unchanged => {}
                BurstOutputChoice::Nothing => {
                    self.staged.clear();
                    self.watched = None;
                    self.with_charges.clear();
                }
                BurstOutputChoice::Watched => {
                    self.with_charges.clear();
                    self.with_charges
                        .extend(input.watched.iter().filter(|watched| watched.with_charges).map(|watched| watched.area));
                    self.watched = Some(core::mem::take(&mut input.watched));
                }
            }
            force(&input, engine);
            if is_used {
                self.stage(&input);
                self.newest_input = input.number;
            }
        }
        self.channels = Some(channels);
    }

    fn stage(&mut self, input: &BurstInput<FIQ>) {
        let mut signals = input.signals.as_slice();
        for area in &input.areas {
            let Some((of_area, rest)) = usize::try_from(area.number_signals).ok().and_then(|number| signals.split_at_checked(number)) else {
                return;
            };
            signals = rest;
            if area.is_forced {
                continue;
            }
            let index = match self.staged.iter().position(|staged| staged.area == area.area) {
                Some(index) => index,
                None => {
                    self.staged.push(StagedArea {
                        area: area.area,
                        is_held_for_a_burst: false,
                        waiting: Waiting::No,
                        signals: Vec::new(),
                    });
                    self.staged.len() - 1
                }
            };
            let staged = &mut self.staged[index];
            staged.is_held_for_a_burst = area.is_held_for_a_burst;
            staged.waiting = Waiting::New;
            staged.signals.clear();
            staged.signals.extend_from_slice(of_area);
        }
    }

    fn send(&self, state: BurstLoopState, burst_frequency: TargetFrequency, write: impl FnOnce(&[WatchedArea<FIQ>], &mut BurstOutput<FIQ>)) {
        let (Some(channels), Some(watched)) = (&self.channels, &self.watched) else {
            return;
        };
        let Ok(mut output) = channels.output.try_send_ref() else { return };
        let output = &mut *output;
        output.state = state;
        output.burst = self.burst;
        output.newest_input = self.newest_input;
        output.time_between_bursts = burst_frequency.duration_between_ticks();
        output.areas.clear();
        output.fired.clear();
        output.charges.clear();
        write(watched, output);
    }
}

/// Gives the engine the neurons that must fire. Right when they come, as only the engine keeps them through a pause
fn force<FIQ: FeagiIndexQuantization>(input: &BurstInput<FIQ>, engine: &mut impl BurstEngineNeuronIo<FIQ>) {
    let mut signals = input.signals.as_slice();
    for area in &input.areas {
        let Some((of_area, rest)) = usize::try_from(area.number_signals).ok().and_then(|number| signals.split_at_checked(number)) else {
            return;
        };
        signals = rest;
        if area.is_forced {
            // As with other input, only fails if the connectome changed since
            let _ = engine.force_neurons_to_fire(area.area, of_area);
        }
    }
}
