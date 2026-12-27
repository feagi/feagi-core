//! The burst loop of the ESP32-S3 on a clock that the test moves: its schedule, its messages and its requests. That it fires as
//! `burst-cpu` does is tested in `engine_matches_burst_cpu_tests`
#![cfg(all(feature = "embassy", feature = "allow-reshape-edits"))]

use crate::burst_basis::connectome_editing::{ConnectomeEditCorticalAreaProperties, ConnectomeEditEnum, ConnectomeEditError};
use crate::burst_basis::multi_engine::BurstEngineIndex;
use crate::burst_basis::neuron_io::{BurstEngineNeuronIo, BurstLoopState, BurstOutputChoice, NeuronSignal};
use crate::burst_esp32::esp_32_s3::burst_loop::{run_burst_loop, S3Answer, S3BurstLoopChannels, S3Request};
use crate::burst_esp32::esp_32_s3::engine::S3BurstEngine;
use crate::burst_esp32::esp_32_s3::input_output::{S3BurstInput, S3BurstOutput, S3InputArea, S3OutputArea, S3WaitingInput};
use crate::burst_esp32::esp_32_s3::on_computer::{self, S3ConnectomeFiller};
use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::{NeurogenesisMethod, NeurogenesisStorageOrGenerator};
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationLow};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::projector::ConnectivityRuleMapperProjector;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::VoxelToVoxelSynaptogenesisGenerator;
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use core::future::Future;
use core::pin::Pin;
use core::task::{Context, Waker};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_time::{Duration, MockDriver};
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use crate::basis::parallelism::feagi_channel::base_channels::base_channels::{FeagiChannelReceiver, FeagiChannelTransmitter};
use crate::basis::parallelism::feagi_channel::base_channels::implementations::embassy_channels::{
    FeagiChannelEmbassy, FeagiEmbassyReceiver, FeagiEmbassyTransmitter,
};
use crate::basis::parallelism::feagi_channel::recycling::Recyclable;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::target_frequency::TargetFrequency;
use std::sync::{Mutex, MutexGuard};

#[path = "common/mod.rs"]
mod common;
use common::{add_area, add_mapping};

type Fiq = FeagiIndexQuantizationLow;
type Area = EngineCorticalIndex<<Fiq as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;
type Request = S3Request<Fiq>;
type Answer = S3Answer<Fiq>;
type Engine = S3BurstEngine<Fiq>;

const AREAS: usize = 2;
const SIGNALS: usize = 8;
const FIRED: usize = 12;
const NEURONS: usize = 10;
const SLOTS: usize = 4;
type Input = S3BurstInput<Fiq, AREAS, SIGNALS>;
type Output = S3BurstOutput<Fiq, AREAS, FIRED>;
type Channel<T> = FeagiChannelEmbassy<'static, CriticalSectionRawMutex, T, SLOTS>;

//region A brain

fn layout() -> NeuronLayoutVoxel<Fiq> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([
        NEURONS, 1, 1, 1,
    ]))
}

fn area(index: usize) -> Area {
    Area::quant_from_usize_unchecked(index)
}

/// A neuron fires if it holds 1 or more, and else keeps what it has
fn generator() -> NeurogenesisGeneratorUniformDefault<Fiq, NMFeagiLegacyQuantStandard32Bit> {
    let potential = CorticalAreaNeuronPotential::new;
    NeurogenesisGeneratorUniformDefault {
        universal_properties: NeuronModelUniversalCorticalProperties {
            cortical_level_psp: potential(1.0),
            is_psp_uniform: true,
            is_psp_using_neuron_potential: false,
        },
        neuron_layout: layout(),
        cortical_properties: NMFeagiLegacyDataCorticalProperties {
            refractory_period: Period::new(0.0),
            firing_threshold: potential(1.0),
            leak_coefficient: potential(0.0),
            leak_variability: potential(0.0),
            postsynaptic_current: potential(0.0),
            postsynaptic_current_max: potential(0.0),
            degeneration: potential(0.0),
            firing_threshold_limit: potential(0.0),
            excitability: potential(1.0),
            consecutive_fire_count_max: 0,
            snooze_period: Period::new(0.0),
            is_accumulating_charge: true,
            constant_leak: potential(0.0),
            homeostat: None,
        },
        cortical_internal: Default::default(),
        cortical_variance: NMFeagiLegacyDataCorticalVariance {
            firing_threshold_increment_x: potential(0.0),
            firing_threshold_increment_y: potential(0.0),
            firing_threshold_increment_z: potential(0.0),
        },
        neuron_internal: NMFeagiLegacyDataNeuronInternal {
            refractory_countdown: Period::new(0.0),
        },
    }
}

/// Three areas in a row, one to one
fn engine() -> Engine {
    let mut filler = S3ConnectomeFiller::<Fiq>::default();
    for index in 0..3 {
        let generator = generator();
        let neurogenesis = NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(
            generator,
        )));
        add_area(&mut filler, index, &neurogenesis).unwrap();
    }
    for source in 0..2 {
        let rule = ConnectivityRuleMapperProjector::init_generator(layout(), layout(), ())
            .unwrap()
            .into_enum();
        let generator: VoxelToVoxelSynaptogenesisGenerator<Fiq, _> = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(rule);
        let mapping = SMV2VMultiplierQuantEnum::Float32(generator.into_storage_or_generator_enum()).into();
        add_mapping(&mut filler, area(source), area(source + 1), mapping, SynapticDelay::SHORTEST).unwrap();
    }
    S3BurstEngine::new(filler.finish().unwrap(), 1, BurstEngineIndex(0)).unwrap()
}

fn signal(neuron: usize, potential: f32) -> NeuronSignal<Fiq> {
    NeuronSignal {
        neuron: CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron),
        potential,
    }
}

//endregion

//region The loop, moved on by hand

/// All that is on the other end of the channels
struct Outside {
    requests: FeagiEmbassyTransmitter<'static, 'static, CriticalSectionRawMutex, Request, SLOTS>,
    answers: FeagiEmbassyReceiver<'static, 'static, CriticalSectionRawMutex, Answer, SLOTS>,
    input: FeagiEmbassyTransmitter<'static, 'static, CriticalSectionRawMutex, Input, SLOTS>,
    output: FeagiEmbassyReceiver<'static, 'static, CriticalSectionRawMutex, Output, SLOTS>,
    next_number: u32,
    /// There is one clock for all tests
    _clock: MutexGuard<'static, ()>,
}

fn frequency(hz: f64) -> TargetFrequency {
    TargetFrequency::new_from_frequency(hz).unwrap()
}

fn start(hz: f64) -> (Outside, impl Future<Output = core::convert::Infallible>) {
    start_with(hz, &mut vec![S3WaitingInput::new()].leak()[0])
}

/// One clock for every test that moves it
pub static CLOCK: Mutex<()> = Mutex::new(());

fn start_with(
    hz: f64,
    waiting_input: &mut S3WaitingInput<Fiq, AREAS, SIGNALS>,
) -> (Outside, impl Future<Output = core::convert::Infallible> + use<'_>) {
    fn channel<T: Recyclable>() -> &'static mut Channel<T> {
        let slots = [(); SLOTS].map(|()| &mut vec![T::new_for_recycler()].leak()[0]);
        &mut vec![Channel::new(slots)].leak()[0]
    }
    let clock = CLOCK.lock().unwrap_or_else(|error| error.into_inner());
    MockDriver::get().reset();
    let (requests, for_loop_requests) = channel::<Request>().split();
    let (for_loop_answers, answers) = channel::<Answer>().split();
    let (input, for_loop_input) = channel::<Input>().split();
    let (for_loop_output, output) = channel::<Output>().split();
    let channels = S3BurstLoopChannels {
        requests: for_loop_requests,
        answers: for_loop_answers,
        input: for_loop_input,
        output: for_loop_output,
    };
    let outside = Outside {
        requests,
        answers,
        input,
        output,
        next_number: 1,
        _clock: clock,
    };
    let running = async move { run_burst_loop::<Fiq, _, _, _, _, AREAS, SIGNALS, FIRED>(engine(), frequency(hz), channels, waiting_input).await };
    (outside, running)
}

/// Runs the loop until it waits for the clock. A wait for a time that has passed takes one more try
fn go_on<F: Future<Output = core::convert::Infallible>>(running: &mut Pin<&mut F>) {
    for _ in 0..4 {
        assert!(running.as_mut().poll(&mut Context::from_waker(Waker::noop())).is_pending());
    }
}

fn pass(duration: Duration) {
    MockDriver::get().advance(duration);
}

impl Outside {
    fn send(&mut self, areas: &[(usize, bool, &[NeuronSignal<Fiq>])]) -> u32 {
        let mut input = self.input.try_send_ref().unwrap();
        input.number = self.next_number;
        for (index, is_held_for_a_burst, signals) in areas {
            let of_area = S3InputArea {
                area: area(*index),
                number_signals: signals.len() as u32,
                is_held_for_a_burst: *is_held_for_a_burst,
            };
            assert!(input.areas.push(of_area).is_ok());
            input.signals.extend_from_slice(signals).unwrap();
        }
        self.next_number += 1;
        input.number
    }

    fn watch(&mut self, areas: &[usize]) {
        let mut input = self.input.try_send_ref().unwrap();
        input.number = self.next_number;
        input.output = BurstOutputChoice::Watched;
        for index in areas {
            assert!(input.watched.push(area(*index)).is_ok());
        }
        self.next_number += 1;
    }

    fn ask(&self, request: Request) {
        self.requests.try_send(request).unwrap();
    }

    /// The neurons that fired in the areas that are watched
    fn fired(&self) -> Vec<Vec<usize>> {
        let output = self.output.try_recv().unwrap();
        assert!(output.state == BurstLoopState::Running && !output.is_incomplete);
        fired_in(&output)
    }
}

fn fired_in(output: &Output) -> Vec<Vec<usize>> {
    let mut fired = output.fired.iter().map(|neuron| neuron.quant_to_usize());
    let of_area = |area: &S3OutputArea<Fiq>| fired.by_ref().take(area.number_fired as usize).collect();
    output.areas.iter().map(of_area).collect()
}

//endregion

#[test]
fn the_same_neurons_fire_as_without_the_loop() {
    let (mut outside, running) = start(1000.0);
    let mut running = core::pin::pin!(running);
    let mut by_hand = engine();
    outside.watch(&[1, 2]);
    let mut random = 1u64;
    let mut below = |n: u64| {
        random = random.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(0x1405_7B7E_F767_814F);
        (random >> 33) % n
    };
    let mut total = 0;
    for burst in 1..=2_000u32 {
        let signals: Vec<_> = (0..below(6))
            .map(|_| signal(below(NEURONS as u64) as usize, [0.4, 0.7, 1.0][below(3) as usize]))
            .collect();
        let number = outside.send(&[(0, false, &signals)]);
        by_hand.add_neuron_input(area(0), &signals).unwrap();
        by_hand.run_a_burst();
        go_on(&mut running);

        let output = outside.output.try_recv().unwrap();
        assert_eq!((output.burst, output.newest_input, output.is_incomplete), (burst, Some(number), false));
        assert_eq!(output.time_between_bursts, core::time::Duration::from_millis(1));
        let expected = [1, 2].map(|index| {
            let mut fired = vec![];
            by_hand
                .for_each_fired_neuron(area(index), |neuron| fired.push(neuron.quant_to_usize()))
                .unwrap();
            fired
        });
        assert_eq!(fired_in(&output), expected, "burst {burst}");
        total += output.fired.len();
        assert!(outside.output.is_empty(), "more than one burst ran");
        pass(Duration::from_millis(1));
    }
    assert!(total > 1_000);
}

#[test]
fn new_input_replaces_old_and_can_be_held_for_a_burst() {
    let (mut outside, running) = start(100.0);
    let mut running = core::pin::pin!(running);
    let mut next = |outside: &Outside| {
        go_on(&mut running);
        pass(Duration::from_millis(10));
        outside.fired().remove(0)
    };
    outside.watch(&[0]);
    outside.send(&[(0, false, &[signal(1, 1.0)])]);
    outside.send(&[(0, true, &[signal(2, 1.0)])]);
    // It fires in the same burst that got the input
    assert_eq!(next(&outside), [2]);
    assert_eq!(next(&outside), [2], "it is held");
    assert_eq!(next(&outside), [0usize; 0], "but only once");
}

#[test]
fn what_waited_in_an_earlier_loop_is_gone() {
    let mut waiting_input = S3WaitingInput::new();
    let first_burst = |waiting_input: &mut S3WaitingInput<Fiq, AREAS, SIGNALS>, signals: &[NeuronSignal<Fiq>]| {
        let (mut outside, running) = start_with(100.0, waiting_input);
        let mut running = core::pin::pin!(running);
        outside.watch(&[0]);
        if !signals.is_empty() {
            outside.send(&[(0, true, signals)]);
        }
        go_on(&mut running);
        outside.fired().remove(0)
    };
    assert_eq!(first_burst(&mut waiting_input, &[signal(2, 1.0)]), [2]);
    // The loop ended while its input was held for one more burst
    assert_eq!(first_burst(&mut waiting_input, &[]), [0usize; 0]);
}

#[test]
fn what_doesnt_fit_is_said() {
    let (mut outside, running) = start(100.0);
    let mut running = core::pin::pin!(running);
    outside.watch(&[0, 1]);
    // Three areas get input at once, and there is room for two
    outside.send(&[(0, false, &[signal(1, 1.0)]), (1, false, &[signal(1, 1.0)])]);
    outside.send(&[(2, false, &[signal(1, 1.0)])]);
    go_on(&mut running);
    assert!(outside.output.try_recv().unwrap().is_incomplete);
    pass(Duration::from_millis(10));
    go_on(&mut running);
    assert!(!outside.output.try_recv().unwrap().is_incomplete, "nothing was lost since");
    // 16 neurons fire, and there is room for 12
    let half: Vec<_> = (0..4).map(|neuron| signal(neuron, 1.0)).collect();
    let other_half: Vec<_> = (4..8).map(|neuron| signal(neuron, 1.0)).collect();
    let all: Vec<_> = half.iter().chain(&other_half).copied().collect();
    outside.send(&[(0, false, &all)]);
    outside.send(&[(1, false, &all)]);
    pass(Duration::from_millis(10));
    go_on(&mut running);
    let output = outside.output.try_recv().unwrap();
    assert!(output.is_incomplete);
    assert_eq!(output.areas.iter().map(|area| area.number_fired).collect::<Vec<_>>(), [8, 4]);
}

/// Sends what `write` makes of a message while areas 0 and 1 are watched. Gives if the burst with it and the next one said that
/// something is missing
fn says_that_something_is_missing(write: impl FnOnce(&mut Input)) -> [bool; 2] {
    let (mut outside, running) = start(100.0);
    let mut running = core::pin::pin!(running);
    outside.watch(&[0, 1]);
    let mut input = outside.input.try_send_ref().unwrap();
    input.number = outside.next_number;
    write(&mut input);
    drop(input);
    [(); 2].map(|_| {
        go_on(&mut running);
        pass(Duration::from_millis(10));
        outside.output.try_recv().unwrap().is_incomplete
    })
}

fn write_input(input: &mut Input, index: usize, number_signals: u32, signals: &[NeuronSignal<Fiq>]) {
    let of_area = S3InputArea {
        area: area(index),
        number_signals,
        is_held_for_a_burst: false,
    };
    assert!(input.areas.push(of_area).is_ok());
    input.signals.extend_from_slice(signals).unwrap();
}

#[test]
fn input_that_fits_loses_nothing() {
    assert_eq!(
        says_that_something_is_missing(|input| write_input(input, 0, 1, &[signal(1, 1.0)])),
        [false, false]
    );
}

#[test]
fn input_the_engine_refuses_is_said() {
    let no_such_area = |input: &mut Input| write_input(input, 3, 1, &[signal(1, 1.0)]);
    assert_eq!(says_that_something_is_missing(no_such_area), [true, false]);
    let no_such_neuron = |input: &mut Input| write_input(input, 0, 1, &[signal(NEURONS, 1.0)]);
    assert_eq!(says_that_something_is_missing(no_such_neuron), [true, false]);
}

#[test]
fn a_message_with_other_signals_than_it_says_is_said() {
    let too_few = |input: &mut Input| write_input(input, 0, 2, &[signal(1, 1.0)]);
    assert_eq!(says_that_something_is_missing(too_few), [true, false]);
    let too_many = |input: &mut Input| write_input(input, 0, 1, &[signal(1, 1.0), signal(2, 1.0)]);
    assert_eq!(says_that_something_is_missing(too_many), [true, false]);
}

/// In every burst, as it is watched until something else is
#[test]
fn a_watched_area_that_isnt_there_is_said() {
    let watch = |input: &mut Input| {
        input.output = BurstOutputChoice::Watched;
        assert!(input.watched.push(area(3)).is_ok());
    };
    assert_eq!(says_that_something_is_missing(watch), [true, true]);
}

#[test]
fn bursts_keep_to_the_clock() {
    let (mut outside, running) = start(3.0);
    let mut running = core::pin::pin!(running);
    outside.watch(&[]);
    let period = 333_333;
    // Seen every 1,111 µs. Burst n comes n periods after the first, whenever the loop was looked at before
    let mut bursts = 0;
    for step in 0..60_000u64 {
        go_on(&mut running);
        while outside.output.try_recv().is_ok() {
            let due = bursts * period;
            assert!((due..due + 1_111).contains(&(step * 1_111)), "burst {bursts} came at {}", step * 1_111);
            bursts += 1;
        }
        pass(Duration::from_micros(1_111));
    }
    assert_eq!(bursts, 60_000 * 1_111 / period + 1);
    // Late by ten periods: the one that is late, one right after it, then the schedule from now
    go_on(&mut running);
    pass(Duration::from_micros(10 * period));
    go_on(&mut running);
    assert_eq!(outside.output.len(), 2);
}

#[test]
fn a_full_output_stops_no_burst() {
    let (mut outside, running) = start(100.0);
    let mut running = core::pin::pin!(running);
    outside.watch(&[0]);
    for _ in 0..20 {
        go_on(&mut running);
        pass(Duration::from_millis(10));
    }
    let taken: Vec<u32> = core::iter::from_fn(|| outside.output.try_recv().ok().map(|output| output.burst)).collect();
    assert_eq!(taken, [1, 2, 3, 4]);
    go_on(&mut running);
    assert_eq!(outside.output.try_recv().unwrap().burst, 21);
}

#[test]
fn requests_are_answered_in_order_and_take_effect() {
    let (mut outside, running) = start(100.0);
    let mut running = core::pin::pin!(running);
    outside.watch(&[0]);
    outside.ask(S3Request::BurstRate(frequency(50.0)));
    outside.ask(S3Request::Nothing);
    outside.ask(S3Request::Pause);
    go_on(&mut running);
    assert!(matches!(outside.answers.try_recv(), Ok(S3Answer::BurstRate)));
    assert!(matches!(outside.answers.try_recv(), Ok(S3Answer::Nothing)));
    assert!(matches!(outside.answers.try_recv(), Ok(S3Answer::Paused)));

    // Paused: no bursts, input is thrown away, and every 100 ms it says so
    outside.send(&[(0, false, &[signal(3, 1.0)])]);
    let mut reports = 0;
    for _ in 0..350 {
        go_on(&mut running);
        while let Ok(output) = outside.output.try_recv() {
            assert_eq!((output.state, output.burst, output.newest_input), (BurstLoopState::Paused, 0, None));
            reports += 1;
        }
        pass(Duration::from_millis(1));
    }
    assert_eq!(reports, 3);

    outside.ask(S3Request::Resume);
    go_on(&mut running);
    assert!(matches!(outside.answers.try_recv(), Ok(S3Answer::Resumed)));
    assert_eq!(outside.fired(), [[0usize; 0]], "input from the pause was used");
    // At the new rate
    pass(Duration::from_millis(19));
    go_on(&mut running);
    assert!(outside.output.is_empty());
    pass(Duration::from_millis(1));
    go_on(&mut running);
    assert_eq!(outside.output.try_recv().unwrap().burst, 2);
}

#[test]
fn an_edit_pauses_until_resumed() {
    let (mut outside, running) = start(100.0);
    let mut running = core::pin::pin!(running);
    outside.watch(&[0]);
    let mut properties = generator().copy_editable_cortical_properties();
    properties.cortical_properties.firing_threshold = CorticalAreaNeuronPotential::new(5.0);
    let edit = |index| ConnectomeEditCorticalAreaProperties {
        engine_cortical_index: area(index),
        new_properties: NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(properties.clone())),
    };
    assert!(
        ConnectomeEditEnum::<Fiq>::from(edit(0)).pauses_bursting(),
        "the core says so for every engine"
    );
    // The last area isn't there, so that edit is refused, which pauses too
    for (index, is_done) in [(3, false), (0, true)] {
        outside.ask(S3Request::CorticalAreaProperties(edit(index)));
        go_on(&mut running);
        let Ok(S3Answer::CorticalAreaProperties(done)) = outside.answers.try_recv() else {
            panic!("no answer to the edit")
        };
        match done {
            Ok(done) => assert!(is_done && done.engine_cortical_index == area(index)),
            Err(error) => assert!(!is_done && matches!(error, ConnectomeEditError::InvalidCorticalAreaIndex(refused) if refused == area(index))),
        }
        assert!(outside.output.is_empty());
        outside.ask(S3Request::Resume);
        pass(Duration::from_millis(1));
        go_on(&mut running);
        assert!(matches!(outside.answers.try_recv(), Ok(S3Answer::Resumed)));
        assert_eq!(outside.fired(), [[0usize; 0]]);
        pass(Duration::from_millis(10));
    }
    outside.send(&[(0, false, &[signal(1, 4.0), signal(2, 5.0)])]);
    go_on(&mut running);
    assert_eq!(outside.fired(), [[2]], "the new threshold isn't used");
}

/// Fills the channel with answers that nobody takes
fn leave_answers<F: Future<Output = core::convert::Infallible>>(outside: &Outside, running: &mut Pin<&mut F>) {
    (0..SLOTS).for_each(|_| outside.ask(S3Request::Nothing));
    go_on(running);
    assert!(outside.answers.is_full() && outside.requests.is_empty());
    assert_eq!(outside.output.try_recv().unwrap().state, BurstLoopState::Running);
    pass(Duration::from_millis(10));
}

#[test]
fn answers_that_nobody_takes_delay_no_pause() {
    let (mut outside, running) = start(100.0);
    let mut running = core::pin::pin!(running);
    outside.watch(&[0]);
    leave_answers(&outside, &mut running);
    outside.ask(S3Request::Pause);
    for _ in 0..1_000 {
        go_on(&mut running);
        while let Ok(output) = outside.output.try_recv() {
            assert_eq!(
                (output.state, output.burst),
                (BurstLoopState::Paused, 1),
                "a burst ran after the pause was asked for"
            );
        }
        pass(Duration::from_millis(1));
    }
    // Its answer comes once there is room
    (0..SLOTS).for_each(|_| assert!(matches!(outside.answers.try_recv(), Ok(S3Answer::Nothing))));
    go_on(&mut running);
    assert!(matches!(outside.answers.try_recv(), Ok(S3Answer::Paused)));
    outside.ask(S3Request::Resume);
    pass(Duration::from_millis(1));
    go_on(&mut running);
    assert!(matches!(outside.answers.try_recv(), Ok(S3Answer::Resumed)));
    while outside.output.len() > 1 {
        assert_eq!(outside.output.try_recv().unwrap().state, BurstLoopState::Paused);
    }
    assert_eq!(outside.output.try_recv().unwrap().burst, 2);
}

#[test]
fn a_pause_behind_a_resume_is_not_missed() {
    let (mut outside, running) = start(100.0);
    let mut running = core::pin::pin!(running);
    outside.watch(&[0]);
    outside.ask(S3Request::Pause);
    go_on(&mut running);
    outside.ask(S3Request::Resume);
    outside.ask(S3Request::Pause);
    for _ in 0..50 {
        pass(Duration::from_millis(1));
        go_on(&mut running);
    }
    assert_eq!(outside.answers.len(), 3);
    assert!(outside.output.is_empty(), "a burst ran");
}

/// One request more than there is room for answers changes nothing for the bursts. Behind it a pause could wait, so then none run
#[test]
fn a_request_that_cant_be_handled_yet_stops_bursts() {
    let (mut outside, running) = start(100.0);
    let mut running = core::pin::pin!(running);
    outside.watch(&[0]);
    leave_answers(&outside, &mut running);
    outside.ask(S3Request::BurstRate(frequency(50.0)));
    go_on(&mut running);
    assert!(outside.requests.is_empty(), "it waits for room for its answer");
    assert_eq!(outside.output.try_recv().unwrap().burst, 2);

    outside.ask(S3Request::Nothing);
    outside.ask(S3Request::Pause);
    for _ in 0..1_000 {
        pass(Duration::from_millis(1));
        go_on(&mut running);
        while let Ok(output) = outside.output.try_recv() {
            assert_eq!((output.state, output.burst), (BurstLoopState::Paused, 2));
        }
    }
    assert_eq!(outside.requests.len(), 2);
    // With room for all answers it is paused by the pause
    let mut answers = vec![];
    for _ in 0..10 {
        answers.extend(core::iter::from_fn(|| outside.answers.try_recv().ok()));
        pass(Duration::from_millis(1));
        go_on(&mut running);
    }
    assert!(matches!(
        answers.as_slice(),
        [.., S3Answer::Nothing, S3Answer::BurstRate, S3Answer::Nothing, S3Answer::Paused]
    ));
    assert_eq!(answers.len(), SLOTS + 3);
    assert!(outside.output.try_recv().map_or(true, |output| output.state == BurstLoopState::Paused));
}

/// The same without a pause behind it: bursts go on by themselves once there is room
#[test]
fn bursts_go_on_once_answers_are_taken() {
    let (mut outside, running) = start(100.0);
    let mut running = core::pin::pin!(running);
    outside.watch(&[0]);
    leave_answers(&outside, &mut running);
    (0..2).for_each(|_| outside.ask(S3Request::Nothing));
    go_on(&mut running);
    assert!(outside.output.is_empty() && outside.requests.len() == 1);
    (0..2).for_each(|_| assert!(outside.answers.try_recv().is_ok()));
    pass(Duration::from_millis(1));
    go_on(&mut running);
    assert!(outside.requests.is_empty());
    assert_eq!(outside.fired(), [[0usize; 0]]);
}

/// Watches area 0 and gives it input that would be used in two bursts. Then either `requests` come with room for no answer, or
/// `more_input` after them. Gives if the next burst said that something is missing, and the one after it
fn says_that_input_is_missing(requests: Vec<Request>, more_input: bool) -> [bool; 2] {
    let (mut outside, running) = start(100.0);
    let mut running = core::pin::pin!(running);
    outside.watch(&[0]);
    if !more_input {
        outside.send(&[(0, true, &[signal(1, 1.0)])]);
    }
    leave_answers(&outside, &mut running);
    let pauses = requests.iter().any(|request| matches!(request, S3Request::Pause));
    requests.into_iter().for_each(|request| outside.ask(request));
    if more_input {
        outside.send(&[(0, false, &[signal(1, 1.0)])]);
    }
    go_on(&mut running);
    assert!(outside.output.is_empty(), "a burst ran");
    assert!(outside.input.is_empty(), "the input still waits");
    while outside.answers.try_recv().is_ok() {}
    if pauses {
        go_on(&mut running);
        outside.ask(S3Request::Resume);
    }
    [(); 2].map(|_| {
        pass(Duration::from_millis(10));
        go_on(&mut running);
        let output = outside.output.try_recv().unwrap();
        assert!(output.state == BurstLoopState::Running);
        output.is_incomplete
    })
}

#[test]
fn input_that_is_lost_while_an_answer_has_no_room_is_said() {
    let two = || vec![S3Request::Nothing, S3Request::Nothing];
    assert_eq!(says_that_input_is_missing(two(), true), [true, false], "it came while no burst ran");
    assert_eq!(says_that_input_is_missing(two(), false), [true, false], "it waited for its second burst");
    // Whoever pauses knows that input is thrown away
    assert_eq!(says_that_input_is_missing(vec![S3Request::Pause], true), [false, false]);
    assert_eq!(says_that_input_is_missing(vec![S3Request::Pause], false), [false, false]);
}

/// What a firmware would set aside for 8 areas, 64 signals and 128 fired neurons. Counted here, not on a chip
#[test]
fn how_much_memory_messages_take() {
    let (input, output) = (size_of::<S3BurstInput<Fiq, 8, 64>>(), size_of::<S3BurstOutput<Fiq, 8, 128>>());
    println!("an input takes {input} bytes, an output {output}, 4 of each {}", 4 * (input + output));
    println!("a request {}, an answer {}", size_of::<Request>(), size_of::<Answer>());
    assert!(4 * (input + output) < 8 * 1024);
}
