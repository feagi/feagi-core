//! The burst engine measures its own bursts, and answers for them with a command: counts, the time budget, and
//! skipped visualizations, on the real CPU engine
#![cfg(all(feature = "burst-cpu", feature = "allow-reshape-edits"))]

use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::{
    NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance, NMExclusivePowerDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
use crate::connectome_burst::burst_basis::burst_engine::BurstEngine;
use crate::connectome_burst::burst_basis::connectome_editing::{
    ConnectomeEditQueryMetrics, ConnectomeEditResultantEnum, ConnectomeEditTimeBudget,
};
use crate::connectome_burst::burst_basis::connectome_reshaping::{ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepResultantEnum};
use crate::connectome_burst::burst_basis::metrics::{BurstEngineMetrics, BurstWindow};
use crate::connectome_burst::burst_basis::multi_engine::BurstEngineIndex;
use crate::connectome_burst::burst_basis::visualization::{AllocVisualizationReceiver, AllocVisualizationTransmitter, BurstEngineVisualizationFull};
use crate::connectome_burst::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use std::time::{Duration, Instant};

type FIQ = FeagiIndexQuantizationStandard;
type Visualization = BurstEngineVisualizationFull<FIQ, AllocVisualizationTransmitter<FIQ>>;
type Engine = CPURayonBurstEngine<FIQ, Visualization>;

const CHANNEL_SLOTS: usize = 2;
/// Enough neurons that a burst takes longer than the clock can tell apart from none
const NEURONS: usize = 200_000;
/// Longest any wait on a loaded machine is given
const TIME_LIMIT: Duration = Duration::from_secs(60);

fn engine() -> (Engine, AllocVisualizationReceiver<FIQ>) {
    let (transmitter, receiver) = FeagiChannelAllocBuilder::create_channels(CHANNEL_SLOTS);
    let engine = block_on_thread(<Engine as BurstEngine<FIQ, Visualization>>::init_burst_engine(
        CPURayonBurstEngineInitParameters::default(),
        BurstEngineIndex(0),
        transmitter,
    ))
    .unwrap();
    (engine, receiver)
}

fn layout(x: usize) -> NeuronLayoutVoxel<FIQ> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([x, 1, 1, 1]))
}

/// Adds an area, giving its index and the byte its visualization starts at. Checks that the change counter
/// it gives goes up with every area, where areas have indexes in order
fn add_area(engine: &mut Engine, neurogenesis: NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>) -> (EngineCorticalIndex<u16>, usize) {
    let add = ConnectomeReshapeStepCorticalAreaAdd { cortical_area_neurogenesis: neurogenesis };
    match block_on_thread(engine.run_connectome_edit(add.into())).unwrap() {
        ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaAdd(added)) => {
            assert_eq!(added.visualization_change_counter.0 as usize, added.new_cortical_index.quant_to_usize() + 1);
            (added.new_cortical_index, added.visualization_start_index.quant_to_usize())
        }
        _ => panic!("wrong resultant"),
    }
}

/// An area of `neurons` in a row, which all fire every burst
fn add_power(engine: &mut Engine, neurons: usize) -> (EngineCorticalIndex<u16>, usize) {
    let generator = NeurogenesisGeneratorUniformDefault {
        universal_properties: NeuronModelUniversalCorticalProperties {
            cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
            is_psp_uniform: true,
            is_psp_using_neuron_potential: false,
        },
        neuron_layout: layout(neurons),
        cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
        cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
        cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
        neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
    };
    add_area(
        engine,
        NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(NeurogenesisStorageOrGenerator::Generator(generator))),
    )
}

fn metrics(engine: &mut Engine) -> BurstEngineMetrics {
    match block_on_thread(engine.run_connectome_edit(ConnectomeEditQueryMetrics.into())).unwrap() {
        ConnectomeEditResultantEnum::QueryMetrics(metrics) => metrics.0,
        _ => panic!("wrong resultant"),
    }
}

fn set_time_budget(engine: &mut Engine, time_budget: Duration) {
    let edit = ConnectomeEditTimeBudget(time_budget);
    assert!(matches!(block_on_thread(engine.run_connectome_edit(edit.into())).unwrap(), ConnectomeEditResultantEnum::TimeBudget(_)));
}

fn run_bursts(engine: &mut Engine, bursts: usize, send_visualization: bool) {
    for _ in 0..bursts {
        block_on_thread(engine.run_burst(send_visualization));
    }
}

#[test]
fn metrics_count_the_bursts_run() {
    let (mut engine, _receiver) = engine();
    assert_eq!(metrics(&mut engine), BurstEngineMetrics::default());
    add_power(&mut engine, NEURONS);

    // Looks after every burst, as a slow machine can take more than a second for all of them, and a full second starts a new window
    let mut before = BurstWindow::default();
    for burst in 1..=25 {
        run_bursts(&mut engine, 1, false);
        let measured = metrics(&mut engine);
        assert_eq!(measured.bursts, burst);
        let is_full = measured.current_second == BurstWindow::default();
        let window = if is_full { measured.last_second.unwrap() } else { measured.current_second };
        assert_eq!(window.bursts, before.bursts + 1);
        assert!(window.burst_time > before.burst_time && window.burst_time - before.burst_time <= measured.burst_time_longest);
        assert_eq!(is_full, window.running_time >= Duration::from_secs(1));
        before = measured.current_second;
    }
    let measured = metrics(&mut engine);
    assert_eq!((measured.late_bursts, measured.visualizations_skipped), (0, 0));

    // Asking changes nothing
    assert_eq!(metrics(&mut engine), measured);
}

/// The count goes on past what two bytes hold
#[test]
fn the_count_goes_on_past_65_535_bursts() {
    const BURSTS: u32 = 70_000;
    let (mut engine, _receiver) = engine();
    let start = Instant::now();
    for _ in 0..BURSTS {
        block_on_thread(engine.run_burst(false));
        assert!(start.elapsed() < TIME_LIMIT, "{BURSTS} bursts did not finish in {TIME_LIMIT:?}");
    }
    let measured = metrics(&mut engine);
    assert_eq!(measured.bursts, BURSTS);
}

#[test]
fn a_new_genome_starts_the_metrics_over_and_keeps_the_time_budget() {
    let (mut engine, _receiver) = engine();
    // No areas yet. A budget of nothing makes every burst that takes any time late
    set_time_budget(&mut engine, Duration::ZERO);
    run_bursts(&mut engine, 5, false);
    assert_eq!(metrics(&mut engine).bursts, 5);

    // The first area of a genome
    add_power(&mut engine, NEURONS);
    assert_eq!(metrics(&mut engine), BurstEngineMetrics::default());

    run_bursts(&mut engine, 3, false);
    let measured = metrics(&mut engine);
    assert_eq!((measured.bursts, measured.late_bursts), (3, 3));
    assert!(measured.late_by_longest > Duration::ZERO && measured.late_by_total >= measured.late_by_longest);
}

#[test]
fn without_a_time_budget_no_burst_is_late() {
    let (mut engine, _receiver) = engine();
    add_power(&mut engine, NEURONS);
    run_bursts(&mut engine, 3, false);
    let measured = metrics(&mut engine);
    assert_eq!((measured.bursts, measured.late_bursts, measured.late_by_total), (3, 0, Duration::ZERO));
    assert!(measured.burst_time_longest > Duration::ZERO);
}

#[test]
fn a_time_budget_starts_the_schedule_over() {
    const PAUSE: Duration = Duration::from_millis(300);
    let running_time_after_a_pause = |tell_budget: bool| {
        let (mut engine, _receiver) = engine();
        run_bursts(&mut engine, 1, false);
        std::thread::sleep(PAUSE);
        if tell_budget {
            set_time_budget(&mut engine, Duration::from_secs(1));
        }
        run_bursts(&mut engine, 1, false);
        metrics(&mut engine).current_second.running_time
    };
    assert!(running_time_after_a_pause(false) >= PAUSE, "the time since the previous burst is running time");
    assert!(running_time_after_a_pause(true) < PAUSE, "the pause was counted as running time");
}

/// Two slots, and nothing taking from them
#[test]
fn skipped_visualizations_are_counted_when_the_channel_is_full() {
    let (mut engine, receiver) = engine();
    run_bursts(&mut engine, 6, true);
    let mut received = 0;
    while receiver.try_recv().is_ok() {
        received += 1;
    }
    assert_eq!(received, CHANNEL_SLOTS);
    assert_eq!(metrics(&mut engine).visualizations_skipped, (6 - received) as u32);

    // Not asked for, so not skipped
    run_bursts(&mut engine, 3, false);
    assert_eq!(metrics(&mut engine).visualizations_skipped, (6 - received) as u32);
}

#[test]
fn visualizations_are_not_counted_as_skipped_when_nobody_is_watching() {
    let (mut engine, receiver) = engine();
    drop(receiver);
    run_bursts(&mut engine, 6, true);
    let measured = metrics(&mut engine);
    assert_eq!((measured.bursts, measured.visualizations_skipped), (6, 0));
}
