//! When the burst loop uses input from outside, and what it says about its bursts

#![cfg(feature = "burst-cpu")]

use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
use crate::connectome_burst::burst_basis::burst_engine::BurstEngine;
use crate::connectome_burst::burst_basis::connectome_editing::{ConnectomeEditEnum, ConnectomeEditError, ConnectomeEditResultantEnum};
#[cfg(feature = "allow-reshape-edits")]
use crate::connectome_burst::burst_basis::connectome_reshaping::ConnectomeReshapeStepClear;
use crate::connectome_burst::burst_basis::multi_engine::{BurstEngineIndex, SingleEngineIndexing};
use crate::connectome_burst::burst_basis::neuron_io::{
    create_neuron_io_channels, BurstEngineNeuronIo, BurstInputArea, BurstLoopState, BurstOutputChoice, NeuronIoError, NeuronSignal,
    PeripheralNeuronIo, WatchedArea, BURST_INPUT_CHANNEL_SLOTS,
};
use crate::connectome_burst::burst_basis::visualization::{AllocVisualizationTransmitter, BurstEngineVisualizationFull};
use crate::connectome_burst::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use crate::connectome_burst::npu_workers::std_single_engine::NeuronProcessorSingleEngineWorkerBuilder;
use crate::connectome_burst::worker_commands::{ConnectomeRequester, NeuralProcessingUnitRequest};
use core::time::Duration;
use crate::basis::neurons::CorticalAreaNeuronLocalIndex;
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::base_channels::base_channels::{FeagiChannelReceiver, FeagiChannelTransmitter};
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use crate::basis::parallelism::feagi_worker::feagi_worker::FeagiWorker;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::target_frequency::TargetFrequency;
use std::time::Instant;

type Fiq = FeagiIndexQuantizationStandard;
type Visualization = BurstEngineVisualizationFull<Fiq, AllocVisualizationTransmitter<Fiq>>;
type Real = CPURayonBurstEngine<Fiq, Visualization>;
type Worker = FeagiWorker<FeagiStdThreadSpawner, FeagiRequestResponseChannelsAllocBackend, (), ()>;

/// The neurons that got input, or were forced, fire in the same burst. Everything else is done by a real engine without any
/// area
struct Mirror {
    real: Real,
    input: Vec<(usize, NeuronSignal<Fiq>)>,
    last_burst: Vec<(usize, NeuronSignal<Fiq>)>,
    with_charges: Vec<usize>,
}

impl BurstEngine<Fiq, Visualization> for Mirror {
    type InitParameters = CPURayonBurstEngineInitParameters;
    type InitError = <Real as BurstEngine<Fiq, Visualization>>::InitError;
    type ConnectomeData = <Real as BurstEngine<Fiq, Visualization>>::ConnectomeData;
    type ConnectomeAllocator = <Real as BurstEngine<Fiq, Visualization>>::ConnectomeAllocator;

    async fn init_burst_engine(
        parameters: Self::InitParameters,
        index: BurstEngineIndex,
        transmitter: AllocVisualizationTransmitter<Fiq>,
    ) -> Result<Self, Self::InitError> {
        Ok(Self {
            real: Real::init_burst_engine(parameters, index, transmitter).await?,
            input: Vec::new(),
            last_burst: Vec::new(),
            with_charges: Vec::new(),
        })
    }

    fn get_connectome_allocator_and_connectome_data(&mut self) -> (&mut Self::ConnectomeAllocator, &mut Self::ConnectomeData) {
        self.real.get_connectome_allocator_and_connectome_data()
    }

    async fn run_connectome_edit(&mut self, edit: ConnectomeEditEnum<Fiq>) -> Result<ConnectomeEditResultantEnum<Fiq>, ConnectomeEditError<Fiq>> {
        let result = self.real.run_connectome_edit(edit).await;
        if matches!(&result, Ok(done) if done.is_clear()) {
            self.input.clear();
            self.last_burst.clear();
        }
        result
    }

    async fn run_burst(&mut self, _send_visualization: bool) {
        self.last_burst = core::mem::take(&mut self.input);
    }
}

impl BurstEngineNeuronIo<Fiq> for Mirror {
    fn add_neuron_input(&mut self, area: EngineCorticalIndex<u16>, input: &[NeuronSignal<Fiq>]) -> Result<(), NeuronIoError> {
        self.input.extend(input.iter().map(|signal| (area.quant_to_usize(), *signal)));
        Ok(())
    }

    fn force_neurons_to_fire(&mut self, area: EngineCorticalIndex<u16>, neurons: &[NeuronSignal<Fiq>]) -> Result<(), NeuronIoError> {
        self.add_neuron_input(area, neurons)
    }

    fn for_each_fired_neuron(
        &self,
        area: EngineCorticalIndex<u16>,
        mut read: impl FnMut(CorticalAreaNeuronLocalIndex<u32>),
    ) -> Result<(), NeuronIoError> {
        self.last_burst
            .iter()
            .filter(|(of, _)| *of == area.quant_to_usize())
            .for_each(|(_, signal)| read(signal.neuron));
        Ok(())
    }

    fn keep_charges(&mut self, areas: &[EngineCorticalIndex<u16>]) {
        self.with_charges = areas.iter().map(|area| area.quant_to_usize()).collect();
    }

    fn for_each_fired_neuron_with_charge(
        &self,
        area: EngineCorticalIndex<u16>,
        mut read: impl FnMut(CorticalAreaNeuronLocalIndex<u32>, f32),
    ) -> Result<(), NeuronIoError> {
        if !self.with_charges.contains(&area.quant_to_usize()) {
            return Err(NeuronIoError::ChargesNotKept);
        }
        let fired = self.last_burst.iter().filter(|(of, _)| *of == area.quant_to_usize());
        fired.for_each(|(_, signal)| read(signal.neuron, signal.potential));
        Ok(())
    }
}

struct Rig {
    worker: Worker,
    requester: ConnectomeRequester<Fiq, SingleEngineIndexing>,
    io: PeripheralNeuronIo<Fiq>,
    number: u32,
}

struct Seen {
    state: BurstLoopState,
    burst: u32,
    newest_input: u32,
    time_between_bursts: Duration,
    /// Neurons per watched area
    fired: Vec<Vec<usize>>,
    /// Of all areas with charges, one after the other
    charges: Vec<f32>,
}

impl Rig {
    fn start(bursts_per_second: f64) -> Self {
        let frequency = TargetFrequency::new_from_frequency(bursts_per_second).unwrap();
        let (io, burst_loop_io) = create_neuron_io_channels();
        let builder = NeuronProcessorSingleEngineWorkerBuilder::<Fiq, Visualization, Mirror> {
            initial_target_frequency: frequency,
            initial_visualization_frequency: frequency,
            engine_init_parameters: CPURayonBurstEngineInitParameters::default(),
            neuron_io: Some(burst_loop_io),
        };
        let ((transmitter, _receiver), (requester, responder)) = builder.spawn_related_channel_pairs();
        let (worker, ()) = builder.build_worker(&FeagiStdThreadSpawner, (transmitter, responder)).unwrap();
        Self {
            worker,
            requester,
            io,
            number: 0,
        }
    }

    fn watch(&mut self, areas: &[usize]) {
        self.choose(BurstOutputChoice::Watched, areas);
    }

    fn choose(&mut self, choice: BurstOutputChoice, areas: &[usize]) {
        self.number += 1;
        let mut input = self.io.input.try_send_ref().unwrap();
        input.number = self.number;
        input.output = choice;
        input.watched = areas.iter().map(|area| watched(*area, false)).collect();
    }

    /// Input for the same neuron of all these areas
    fn send(&mut self, areas: &[usize], neuron: usize, is_held_for_a_burst: bool) -> bool {
        self.send_as(areas, neuron, is_held_for_a_burst, false)
    }

    fn force(&mut self, area: usize, neuron: usize) {
        assert!(self.send_as(&[area], neuron, false, true));
    }

    fn send_as(&mut self, areas: &[usize], neuron: usize, is_held_for_a_burst: bool, is_forced: bool) -> bool {
        let Ok(mut input) = self.io.input.try_send_ref() else { return false };
        self.number += 1;
        input.number = self.number;
        for area in areas {
            input.areas.push(BurstInputArea {
                area: index(*area),
                number_signals: 1,
                is_held_for_a_burst,
                is_forced,
            });
            input.signals.push(NeuronSignal {
                neuron: CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron),
                potential: 1.0,
            });
        }
        true
    }

    fn next(&self) -> Seen {
        self.next_within(Duration::from_secs(5)).expect("the burst loop says something")
    }

    fn next_within(&self, limit: Duration) -> Option<Seen> {
        let start = Instant::now();
        while start.elapsed() < limit {
            if let Ok(output) = self.io.output.try_recv_ref() {
                let mut neurons = output.fired.as_slice();
                let fired = output.areas.iter().map(|area| {
                    let (of_area, rest) = neurons.split_at(area.number_fired.quant_to_usize());
                    neurons = rest;
                    of_area.iter().map(|neuron| neuron.quant_to_usize()).collect()
                });
                return Some(Seen {
                    state: output.state,
                    burst: output.burst,
                    newest_input: output.newest_input,
                    time_between_bursts: output.time_between_bursts,
                    fired: fired.collect(),
                    charges: output.charges.clone(),
                });
            }
            std::thread::sleep(Duration::from_micros(200));
        }
        None
    }

    fn request(&mut self, request: NeuralProcessingUnitRequest<Fiq, SingleEngineIndexing>) {
        block_on_thread(self.requester.make_request(request)).unwrap();
    }

    fn stop(mut self) {
        block_on_thread(self.worker.stop()).unwrap();
        self.worker.join().unwrap();
    }
}

fn watched(area: usize, with_charges: bool) -> WatchedArea<Fiq> {
    WatchedArea {
        area: index(area),
        with_charges,
    }
}

fn index(area: usize) -> EngineCorticalIndex<u16> {
    EngineCorticalIndex::quant_from_usize_unchecked(area)
}

#[test]
fn nothing_is_said_until_someone_listens_and_after_they_left() {
    let mut rig = Rig::start(100.0);
    assert!(rig.next_within(Duration::from_millis(100)).is_none());
    rig.watch(&[]);
    let (first, second) = (rig.next(), rig.next());
    assert_eq!(second.burst, first.burst + 1);
    assert_eq!(first.time_between_bursts, Duration::from_millis(10));
    rig.choose(BurstOutputChoice::Nothing, &[]);
    while rig.next_within(Duration::from_millis(100)).is_some() {}
    assert!(rig.next_within(Duration::from_millis(200)).is_none());
    rig.stop();
}

#[test]
fn input_is_used_once_or_held_for_exactly_one_more_burst() {
    let mut rig = Rig::start(50.0);
    rig.watch(&[0, 1]);
    rig.next();
    for (is_held, expected) in [(false, vec![1]), (true, vec![2])] {
        rig.send(&[0], 1, is_held);
        let number = rig.number;
        let seen: Vec<Seen> = (0..6).map(|_| rig.next()).collect();
        let bursts_with_input = seen.iter().filter(|seen| seen.fired[0] == [1]).count();
        assert_eq!(vec![bursts_with_input], expected, "held: {is_held}");
        let first = seen.iter().position(|seen| seen.newest_input == number).expect("it was used");
        assert_eq!(seen[first].fired[0], [1], "the burst that names it is the one that used it");
        assert!(seen.iter().all(|seen| seen.fired[1].is_empty()));
    }
    rig.stop();
}

/// Of several for the same area in one burst, the newest counts. Areas don't disturb each other
#[test]
fn the_newest_input_of_every_area_counts() {
    let mut rig = Rig::start(10.0);
    rig.watch(&[0, 1]);
    rig.next();
    // Right after a burst, so all of it is there before the next one
    rig.send(&[0, 1], 1, false);
    rig.send(&[0], 2, false);
    rig.send(&[0], 3, false);
    let seen = rig.next();
    assert_eq!(seen.newest_input, rig.number);
    assert_eq!(seen.fired, [vec![3], vec![1]]);
    assert_eq!(rig.next().fired, [Vec::<usize>::new(), vec![]]);
    rig.stop();
}

#[test]
fn a_full_channel_holds_up_nobody() {
    let mut rig = Rig::start(10.0);
    rig.watch(&[0]);
    rig.next();
    let sent = (0..BURST_INPUT_CHANNEL_SLOTS + 10)
        .filter(|neuron| rig.send(&[0], *neuron, false))
        .count();
    assert_eq!(sent, BURST_INPUT_CHANNEL_SLOTS);
    let seen = rig.next();
    assert_eq!((seen.newest_input, seen.fired), (rig.number, vec![vec![BURST_INPUT_CHANNEL_SLOTS - 1]]));

    // Nobody reads the output for a while. Bursts go on, and the number shows what is missing
    let mut rig_fast = Rig::start(500.0);
    rig_fast.watch(&[0]);
    rig_fast.next();
    std::thread::sleep(Duration::from_millis(300));
    let bursts: Vec<u32> = (0..60).map(|_| rig_fast.next().burst).collect();
    assert!(bursts.is_sorted());
    assert!(
        bursts[59] - bursts[0] > 100,
        "the bursts in between ran, but were not waited for: {bursts:?}"
    );
    rig.stop();
    rig_fast.stop();
}

#[test]
fn a_pause_is_reported_and_input_from_it_is_never_used() {
    let mut rig = Rig::start(100.0);
    rig.watch(&[0]);
    rig.next();
    rig.request(NeuralProcessingUnitRequest::Pause);
    let start = Instant::now();
    let mut reports = 0;
    while start.elapsed() < Duration::from_millis(550) {
        rig.send(&[0], 9, true);
        std::thread::sleep(Duration::from_millis(5));
        while let Some(seen) = rig.next_within(Duration::from_millis(1)) {
            reports += u32::from(seen.state == BurstLoopState::Paused);
            assert!(seen.state == BurstLoopState::Paused || reports == 0, "a burst ran");
        }
    }
    assert!((3..=5).contains(&reports), "one per 100 ms, after the first 100 ms: {reports}");
    // Taken out within a millisecond
    std::thread::sleep(Duration::from_millis(50));

    rig.request(NeuralProcessingUnitRequest::Resume);
    rig.request(NeuralProcessingUnitRequest::BurstRate(TargetFrequency::new_from_frequency(50.0).unwrap()));
    let seen: Vec<Seen> = (0..8).map(|_| rig.next()).collect();
    assert!(seen.iter().all(|seen| seen.fired.iter().all(Vec::is_empty)), "old input was used");
    assert_eq!(seen[7].state, BurstLoopState::Running);
    assert_eq!(seen[7].time_between_bursts, Duration::from_millis(20), "the new burst rate");
    rig.send(&[0], 1, false);
    assert!((0..5).any(|_| rig.next().fired[0] == [1]), "new input is used");
    rig.stop();
}

/// The areas of input and of what is watched are named by their place in the engine, which belongs to another area afterwards
#[cfg(feature = "allow-reshape-edits")]
#[test]
fn a_clear_forgets_the_input_that_waits_and_the_watched_areas() {
    let mut rig = Rig::start(50.0);
    rig.watch(&[0]);
    rig.next();
    // Some of it not taken yet when the request comes
    for _ in 0..2 {
        rig.send(&[0], 5, true);
        rig.force(0, 4);
    }
    rig.request(NeuralProcessingUnitRequest::ConnectomeEdit(SingleEngineIndexing, ConnectomeReshapeStepClear.into()));
    while rig.next_within(Duration::from_millis(50)).is_some() {}
    rig.request(NeuralProcessingUnitRequest::Resume);
    assert!(rig.next_within(Duration::from_millis(200)).is_none(), "an area is still watched");
    rig.watch(&[0]);
    for _ in 0..5 {
        assert_eq!(rig.next().fired, [Vec::<usize>::new()], "old input was used");
    }
    rig.send(&[0], 1, false);
    assert!((0..5).any(|_| rig.next().fired[0] == [1]), "new input is used");
    rig.stop();
}

/// As adding an area does. Agents must not hear about it
#[test]
fn a_short_pause_is_not_reported() {
    let mut rig = Rig::start(100.0);
    rig.watch(&[]);
    rig.next();
    for _ in 0..5 {
        rig.request(NeuralProcessingUnitRequest::Pause);
        std::thread::sleep(Duration::from_millis(30));
        rig.request(NeuralProcessingUnitRequest::Resume);
        for _ in 0..5 {
            assert_eq!(rig.next().state, BurstLoopState::Running);
        }
    }
    rig.stop();
}

/// It is neither replaced by input for the same area, nor replaces it
#[test]
fn forced_neurons_fire_once_beside_other_input() {
    let mut rig = Rig::start(10.0);
    rig.watch(&[0]);
    rig.next();
    rig.force(0, 1);
    rig.send(&[0], 2, false);
    rig.force(0, 3);
    let mut fired = rig.next().fired.remove(0);
    fired.sort_unstable();
    assert_eq!(fired, [1, 2, 3]);
    assert_eq!(rig.next().fired, [Vec::<usize>::new()]);
    rig.stop();
}

#[test]
fn neurons_forced_during_a_pause_fire_in_the_first_burst_after_it() {
    let mut rig = Rig::start(50.0);
    rig.watch(&[0]);
    rig.next();
    rig.request(NeuralProcessingUnitRequest::Pause);
    while rig.next_within(Duration::from_millis(50)).is_some() {}
    rig.force(0, 4);
    rig.send(&[0], 5, false);
    std::thread::sleep(Duration::from_millis(50));
    rig.request(NeuralProcessingUnitRequest::Resume);
    let after: Vec<Seen> = (0..8).map(|_| rig.next()).filter(|seen| seen.state == BurstLoopState::Running).collect();
    assert_eq!(after[0].fired, [vec![4]], "not the other input, which is only for its moment");
    assert!(after[1..].iter().all(|seen| seen.fired[0].is_empty()));
    rig.stop();
}

/// Charges come for the areas that ask for them, in the order of the neurons, and stop when nobody asks any more
#[test]
fn charges_come_only_for_the_areas_that_want_them() {
    let mut rig = Rig::start(20.0);
    let choose = |rig: &mut Rig, areas: Vec<WatchedArea<Fiq>>| {
        let mut input = rig.io.input.try_send_ref().unwrap();
        input.output = BurstOutputChoice::Watched;
        input.watched = areas;
    };
    choose(&mut rig, vec![watched(0, false), watched(1, true), watched(2, true)]);
    rig.next();
    rig.send(&[0, 1, 2], 4, false);
    let seen = rig.next();
    assert_eq!(seen.fired, [[4], [4], [4]]);
    assert_eq!(seen.charges, [1.0, 1.0], "none for the first area");
    assert!(rig.next().charges.is_empty());

    rig.watch(&[0, 1]);
    rig.next();
    rig.send(&[0, 1], 4, false);
    let seen = rig.next();
    assert_eq!(seen.fired, [[4], [4]]);
    assert!(seen.charges.is_empty());
    rig.stop();
}
