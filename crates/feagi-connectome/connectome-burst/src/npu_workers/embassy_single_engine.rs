//! The burst loop of a single engine as part of an Embassy task, for chips. Does the same in the same order as `std_single_engine`,
//! without a thread, a heap or STD

use crate::npu_workers::embassy_neuron_io_stage::EmbassyNeuronIoStage;
pub use crate::npu_workers::embassy_neuron_io_stage::WaitingInput;
use crate::timing::embassy_impls::EmbassyNPUTimings;
use crate::worker_commands::{NeuralProcessingUnitRequest, NeuralProcessingUnitResultant};
use burst_basis::burst_engine::BurstEngine;
use burst_basis::connectome_editing::ConnectomeEditTimeBudget;
use burst_basis::multi_engine::SingleEngineIndexing;
use burst_basis::neuron_io::BurstEngineNeuronIo;
use burst_basis::neuron_io_fixed::{FixedBurstInput, FixedBurstOutput};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use embassy_time::{Duration, Timer};
use feagi_basis::parallelism::feagi_channel::base_channels::base_channels::{FeagiChannelReceiver, FeagiChannelTransmitter};
use feagi_basis::target_frequency::TargetFrequency;

/// How long the loop waits while paused when no request is waiting. Bounds how late one is handled while paused
const PAUSED_POLL_INTERVAL: Duration = Duration::from_millis(1);

/// The ends that the burst loop holds. Whatever asks for something gets one answer per request, in the order of the requests
pub struct EmbassyBurstLoopChannels<Requests, Answers, Input, Output> {
    pub requests: Requests,
    /// While it is full, requests wait
    pub answers: Answers,
    pub input: Input,
    /// While it is full, bursts run on without sending what they gave back
    pub output: Output,
}

/// Runs bursts for as long as the chip does. Embassy tasks can't be generic, so the program declares a task that only awaits this.
///
/// `AREAS` is how many areas can get input and be watched, `SIGNALS` how many signals a message holds, `FIRED` how many neurons
pub async fn run_burst_loop<FIQ, Engine, Requests, Answers, Input, Output, const AREAS: usize, const SIGNALS: usize, const FIRED: usize>(
    burst_engine: Engine,
    burst_frequency: TargetFrequency,
    visualization_frequency: TargetFrequency,
    channels: EmbassyBurstLoopChannels<Requests, Answers, Input, Output>,
    waiting_input: &mut WaitingInput<FIQ, AREAS, SIGNALS>,
) -> !
where
    FIQ: FeagiIndexQuantization,
    Engine: BurstEngine<FIQ, ()> + BurstEngineNeuronIo<FIQ>,
    Requests: FeagiChannelReceiver<NeuralProcessingUnitRequest<FIQ, SingleEngineIndexing>>,
    Answers: FeagiChannelTransmitter<NeuralProcessingUnitResultant<FIQ, SingleEngineIndexing>>,
    Input: FeagiChannelReceiver<FixedBurstInput<FIQ, AREAS, SIGNALS>>,
    Output: FeagiChannelTransmitter<FixedBurstOutput<FIQ, AREAS, FIRED>>,
{
    let EmbassyBurstLoopChannels {
        requests,
        answers,
        input,
        output,
    } = channels;
    let mut neuron_io = EmbassyNeuronIoStage::new(input, output, waiting_input);
    let mut processor = Processor {
        burst_frequency,
        visualization_frequency,
        paused: false,
        burst_engine,
    };
    let mut timings = EmbassyNPUTimings::new();
    // The rate the engine was last told its time budget for, so it is only told again when that changes
    let mut told_rate: Option<TargetFrequency> = None;

    loop {
        // Scheduled from the previous tick so the rate does not drift
        timings.schedule_next_burst(processor.burst_frequency);
        tell_time_budget::<FIQ, _>(&mut processor.burst_engine, processor.burst_frequency, &mut told_rate, false).await;

        while processor.try_handle_next(&requests, &answers).await {}

        if processor.paused {
            while processor.paused {
                neuron_io.while_paused(&mut processor.burst_engine, processor.burst_frequency);
                if !processor.try_handle_next(&requests, &answers).await {
                    Timer::after(PAUSED_POLL_INTERVAL).await;
                }
            }
            // Resumed. Burst now, and schedule the next tick from now rather than catching up
            timings.schedule_next_burst_from_now(processor.burst_frequency);
            tell_time_budget::<FIQ, _>(&mut processor.burst_engine, processor.burst_frequency, &mut told_rate, true).await;
        }

        let send_visualization = timings.take_visualization_due(processor.visualization_frequency);
        neuron_io.before_burst(&mut processor.burst_engine);
        processor.burst_engine.run_burst(send_visualization).await;
        neuron_io.after_burst(&processor.burst_engine, processor.burst_frequency);

        timings.wait_for_next_burst().await;
    }
}

/// What requests act upon
struct Processor<Engine> {
    burst_frequency: TargetFrequency,
    visualization_frequency: TargetFrequency,
    /// While paused, no bursts run
    paused: bool,
    burst_engine: Engine,
}

impl<Engine> Processor<Engine> {
    /// Handles up to one request, never waits. Gives if there was one
    async fn try_handle_next<FIQ: FeagiIndexQuantization>(
        &mut self,
        requests: &impl FeagiChannelReceiver<NeuralProcessingUnitRequest<FIQ, SingleEngineIndexing>>,
        answers: &impl FeagiChannelTransmitter<NeuralProcessingUnitResultant<FIQ, SingleEngineIndexing>>,
    ) -> bool
    where
        Engine: BurstEngine<FIQ, ()>,
    {
        if answers.is_full() {
            return false;
        }
        let Ok(request) = requests.try_recv() else { return false };
        let answer = self.handle_connectome_request(request).await;
        // There is room, as nothing else sends answers
        let _ = answers.try_send(answer);
        true
    }

    async fn handle_connectome_request<FIQ: FeagiIndexQuantization>(
        &mut self,
        request: NeuralProcessingUnitRequest<FIQ, SingleEngineIndexing>,
    ) -> NeuralProcessingUnitResultant<FIQ, SingleEngineIndexing>
    where
        Engine: BurstEngine<FIQ, ()>,
    {
        match request {
            NeuralProcessingUnitRequest::Nothing => NeuralProcessingUnitResultant::Nothing,
            NeuralProcessingUnitRequest::BurstRate(burst_rate) => {
                self.burst_frequency = burst_rate;
                NeuralProcessingUnitResultant::BurstRate
            }
            NeuralProcessingUnitRequest::VisualizationRate(visualization_rate) => {
                self.visualization_frequency = visualization_rate;
                NeuralProcessingUnitResultant::VisualizationRate
            }
            NeuralProcessingUnitRequest::Pause => {
                self.paused = true;
                NeuralProcessingUnitResultant::Paused
            }
            NeuralProcessingUnitRequest::Resume => {
                self.paused = false;
                NeuralProcessingUnitResultant::Resumed
            }
            NeuralProcessingUnitRequest::ConnectomeEdit(index, edit) => {
                // Edits that change something pause, and whoever sent them resumes
                if edit.pauses_bursting() {
                    self.paused = true;
                }
                NeuralProcessingUnitResultant::ConnectomeEdit(index, self.burst_engine.run_connectome_edit(edit).await)
            }
        }
    }
}

/// Tells the engine the burst time budget when the rate changed or `always`. The rate is remembered only after the engine answered
/// without error
async fn tell_time_budget<FIQ, Engine>(engine: &mut Engine, burst_frequency: TargetFrequency, told_rate: &mut Option<TargetFrequency>, always: bool)
where
    FIQ: FeagiIndexQuantization,
    Engine: BurstEngine<FIQ, ()>,
{
    if !always && *told_rate == Some(burst_frequency) {
        return;
    }
    let edit = ConnectomeEditTimeBudget(burst_frequency.duration_between_ticks());
    *told_rate = engine.run_connectome_edit(edit.into()).await.is_ok().then_some(burst_frequency);
}
