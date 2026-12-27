//! The burst loop of the ESP32-S3, as part of an Embassy task. Works as `std_single_engine` does, but without visualization, a time
//! budget, forced firing, and edits other than those of an area's properties. And no burst runs while a pause waits

use super::engine::S3BurstEngine;
use super::input_output::{S3BurstInput, S3BurstOutput, S3InputOutput, S3WaitingInput};
use super::schedule::BurstSchedule;
use crate::burst_basis::connectome_editing::{
    ConnectomeEditCorticalAreaProperties, ConnectomeEditError, ConnectomeEditHandler, ConnectomeEditResultantCorticalAreaProperties,
};
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use embassy_time::{Duration, Timer};
use crate::basis::parallelism::feagi_channel::base_channels::base_channels::{FeagiChannelReceiver, FeagiChannelTransmitter};
use crate::basis::parallelism::feagi_channel::recycling::Recyclable;
use crate::basis::target_frequency::TargetFrequency;

/// How long the loop waits while paused when there is no request it can handle. Bounds how late one is handled while paused
const PAUSED_POLL_INTERVAL: Duration = Duration::from_millis(1);

//region Requests

pub enum S3Request<FIQ: FeagiIndexQuantization> {
    /// Do nothing, no effect. Also the value of an unused channel slot
    Nothing,
    /// Set the rate the burst loop ticks at. Applies from the next tick
    BurstRate(TargetFrequency),
    /// Stop bursting until resumed. While paused, input is thrown away
    Pause,
    /// Continue bursting after a pause
    Resume,
    /// Pauses bursting too, also if it is refused. Whoever sent it resumes
    CorticalAreaProperties(ConnectomeEditCorticalAreaProperties<FIQ>),
}

/// There is one for every request, in the same order
pub enum S3Answer<FIQ: FeagiIndexQuantization> {
    /// Nothing was done. Also the value of an unused channel slot
    Nothing,
    /// The burst rate was set
    BurstRate,
    /// Bursting is paused. Also the reply if it already was paused
    Paused,
    /// Bursting has resumed. Also the reply if it was already resumed
    Resumed,
    /// An error changed nothing in the brain
    CorticalAreaProperties(Result<ConnectomeEditResultantCorticalAreaProperties<FIQ>, ConnectomeEditError<FIQ>>),
}

impl<FIQ: FeagiIndexQuantization> Recyclable for S3Request<FIQ> {
    fn new_for_recycler() -> Self {
        Self::Nothing
    }

    fn recycle_self(&mut self) {
        *self = Self::Nothing;
    }
}

impl<FIQ: FeagiIndexQuantization> Recyclable for S3Answer<FIQ> {
    fn new_for_recycler() -> Self {
        Self::Nothing
    }

    fn recycle_self(&mut self) {
        *self = Self::Nothing;
    }
}

//endregion

/// The ends that the burst loop holds
pub struct S3BurstLoopChannels<Requests, Answers, Input, Output> {
    pub requests: Requests,
    /// A request takes effect whether there is room for its answer or not. While one answer has no room, the next request has to wait,
    /// and as that can be a pause, no burst runs either. Input that comes meanwhile is lost, and that is marked
    pub answers: Answers,
    pub input: Input,
    /// While it is full, bursts run on without sending what they gave back
    pub output: Output,
}

/// Runs bursts for as long as the chip does. Embassy tasks can't be generic, so the program declares a task that only awaits this.
/// `AREAS` is how many areas can get input and be watched, `SIGNALS` how many signals a message holds, `FIRED` how many neurons
pub async fn run_burst_loop<FIQ, Requests, Answers, Input, Output, const AREAS: usize, const SIGNALS: usize, const FIRED: usize>(
    engine: S3BurstEngine<FIQ>,
    burst_frequency: TargetFrequency,
    channels: S3BurstLoopChannels<Requests, Answers, Input, Output>,
    waiting_input: &mut S3WaitingInput<FIQ, AREAS, SIGNALS>,
) -> !
where
    FIQ: FeagiIndexQuantization,
    Requests: FeagiChannelReceiver<S3Request<FIQ>>,
    Answers: FeagiChannelTransmitter<S3Answer<FIQ>>,
    Input: FeagiChannelReceiver<S3BurstInput<FIQ, AREAS, SIGNALS>>,
    Output: FeagiChannelTransmitter<S3BurstOutput<FIQ, AREAS, FIRED>>,
{
    let S3BurstLoopChannels {
        requests,
        answers,
        input,
        output,
    } = channels;
    let mut input_output = S3InputOutput::new(input, output, waiting_input);
    let mut processor = Processor {
        burst_frequency,
        paused: false,
        unsent_answer: None,
        engine,
    };
    let mut schedule = BurstSchedule::new();

    loop {
        // Scheduled from the previous tick so the rate does not drift
        schedule.schedule_next_burst(processor.burst_frequency);

        while processor.try_handle_next(&requests, &answers).await {}

        if processor.must_not_burst(&requests) {
            while processor.must_not_burst(&requests) {
                input_output.while_no_burst_runs(processor.paused, processor.burst_frequency);
                // All of them, as a pause can wait behind the one that ends this
                while processor.try_handle_next(&requests, &answers).await {}
                if processor.must_not_burst(&requests) {
                    Timer::after(PAUSED_POLL_INTERVAL).await;
                }
            }
            // Burst now, and schedule the next tick from now rather than catching up
            schedule.schedule_next_burst_from_now(processor.burst_frequency);
        }

        input_output.before_burst(&mut processor.engine);
        processor.engine.run_a_burst();
        input_output.after_burst(&processor.engine, processor.burst_frequency);

        schedule.wait_for_next_burst().await;
    }
}

/// What requests act upon
struct Processor<FIQ: FeagiIndexQuantization> {
    burst_frequency: TargetFrequency,
    /// While paused, no bursts run
    paused: bool,
    /// To the newest request, if there was no room for it yet
    unsent_answer: Option<S3Answer<FIQ>>,
    engine: S3BurstEngine<FIQ>,
}

impl<FIQ: FeagiIndexQuantization> Processor<FIQ> {
    /// If bursting is paused, or a request waits that could pause it
    fn must_not_burst(&self, requests: &impl FeagiChannelReceiver<S3Request<FIQ>>) -> bool {
        self.paused || (self.unsent_answer.is_some() && !requests.is_empty())
    }

    /// Handles up to one request, never waits. Gives if it did
    async fn try_handle_next(
        &mut self,
        requests: &impl FeagiChannelReceiver<S3Request<FIQ>>,
        answers: &impl FeagiChannelTransmitter<S3Answer<FIQ>>,
    ) -> bool {
        self.send_answer(answers);
        if self.unsent_answer.is_some() {
            return false;
        }
        let Ok(request) = requests.try_recv() else { return false };
        self.unsent_answer = Some(self.handle_request(request).await);
        self.send_answer(answers);
        true
    }

    fn send_answer(&mut self, answers: &impl FeagiChannelTransmitter<S3Answer<FIQ>>) {
        if answers.is_full() {
            return;
        }
        if let Some(answer) = self.unsent_answer.take() {
            // There is room, as nothing else sends answers
            let _ = answers.try_send(answer);
        }
    }

    async fn handle_request(&mut self, request: S3Request<FIQ>) -> S3Answer<FIQ> {
        match request {
            S3Request::Nothing => S3Answer::Nothing,
            S3Request::BurstRate(burst_rate) => {
                self.burst_frequency = burst_rate;
                S3Answer::BurstRate
            }
            S3Request::Pause => {
                self.paused = true;
                S3Answer::Paused
            }
            S3Request::Resume => {
                self.paused = false;
                S3Answer::Resumed
            }
            S3Request::CorticalAreaProperties(edit) => {
                self.paused = true;
                let S3BurstEngine {
                    connectome,
                    connectome_allocator,
                    ..
                } = &mut self.engine;
                S3Answer::CorticalAreaProperties(connectome_allocator.handle_edit(edit, connectome).await)
            }
        }
    }
}
