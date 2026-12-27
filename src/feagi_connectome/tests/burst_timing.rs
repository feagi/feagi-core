//! Which commands pause bursting, and the burst loop telling its engine the time budget of every burst it
//! schedules

use std::time::Duration;

const BUDGET: Duration = Duration::from_millis(10);

fn millis(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

#[cfg(all(feature = "burst-cpu", feature = "allow-reshape-edits"))]
mod commands {
    use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
    use crate::connectome_basis::neuron_models::model_basis::model_data::{NeuronModelEditableCorticalProperties, NeuronModelUniversalCorticalProperties};
    use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
    use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
    use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::{
        NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance, NMExclusivePowerDataNeuronInternal,
    };
    use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
    use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
    use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
    use crate::connectome_burst::burst_basis::connectome_editing::{
        ConnectomeEditCorticalAreaProperties, ConnectomeEditEnum, ConnectomeEditNothing, ConnectomeEditQueryMetrics, ConnectomeEditTimeBudget,
    };
    use crate::connectome_burst::burst_basis::connectome_reshaping::{ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepEnum};
    use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
    use crate::basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
    use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
    use super::*;

    type FIQ = FeagiIndexQuantizationStandard;

    /// Every command is made here, so that a new one has to be added to this test too
    #[test]
    fn only_the_query_does_not_pause_bursting() {
        let layout = NeuronLayoutVoxel::<FIQ>::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([1, 1, 1, 1]));
        let generator = NeurogenesisGeneratorUniformDefault {
            universal_properties: NeuronModelUniversalCorticalProperties {
                cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                is_psp_uniform: true,
                is_psp_using_neuron_potential: false,
            },
            neuron_layout: layout,
            cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
            cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
            cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
            neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
        };
        let add = ConnectomeReshapeStepCorticalAreaAdd {
            cortical_area_neurogenesis: NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(NeurogenesisStorageOrGenerator::Generator(generator))),
        };
        let properties = ConnectomeEditCorticalAreaProperties::<FIQ> {
            engine_cortical_index: EngineCorticalIndex::quant_from_usize_unchecked(0),
            new_properties: NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(NeuronModelEditableCorticalProperties {
                universal_properties: NeuronModelUniversalCorticalProperties {
                    cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                    is_psp_uniform: true,
                    is_psp_using_neuron_potential: false,
                },
                cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
                cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
            })),
        };

        let commands: [(&str, ConnectomeEditEnum<FIQ>, bool); 5] = [
            ("Nothing", ConnectomeEditNothing.into(), true),
            ("CorticalAreaProperties", properties.into(), true),
            ("QueryMetrics", ConnectomeEditQueryMetrics.into(), false),
            ("TimeBudget", ConnectomeEditTimeBudget(BUDGET).into(), true),
            ("EditConnectomeStep", ConnectomeReshapeStepEnum::CorticalAreaAdd(add).into(), true),
        ];
        for (name, command, pauses) in commands {
            assert_eq!(command.pauses_bursting(), pauses, "{name}");
        }
    }
}

/// The burst loop, around an engine that logs what it is told and when it runs
#[cfg(feature = "burst-cpu")]
mod loop_tests {
    use super::*;
    use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
    use crate::connectome_burst::burst_basis::burst_engine::BurstEngine;
    use crate::connectome_burst::burst_basis::neuron_io::BurstEngineNeuronIo;
    use crate::connectome_burst::burst_basis::connectome_editing::{
        ConnectomeEditEnum, ConnectomeEditError, ConnectomeEditNothing, ConnectomeEditQueryMetrics, ConnectomeEditResultantEnum,
    };
    use crate::connectome_burst::burst_basis::multi_engine::{BurstEngineIndex, SingleEngineIndexing};
    use crate::connectome_burst::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitError, CPURayonBurstEngineInitParameters};
    use crate::connectome_burst::npu_workers::std_single_engine::NeuronProcessorSingleEngineWorkerBuilder;
    use crate::connectome_burst::worker_commands::{ConnectomeRequester, NeuralProcessingUnitRequest, NeuralProcessingUnitResultant};
    use crate::basis::parallelism::block_on_thread;
    use crate::basis::parallelism::feagi_worker::feagi_worker::FeagiWorker;
    use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
    use crate::basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
    use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
    use crate::basis::target_frequency::TargetFrequency;
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::time::Instant;

    type FIQ = FeagiIndexQuantizationStandard;
    type InnerEngine = CPURayonBurstEngine<FIQ, ()>;
    type Worker = FeagiWorker<FeagiStdThreadSpawner, FeagiRequestResponseChannelsAllocBackend, (), ()>;
    type Request = NeuralProcessingUnitRequest<FIQ, SingleEngineIndexing>;
    type Resultant = NeuralProcessingUnitResultant<FIQ, SingleEngineIndexing>;

    /// Longest any wait on a loaded machine is given
    const TIME_LIMIT: Duration = Duration::from_secs(20);

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Event {
        /// The engine was told its time budget
        Budget(Duration),
        /// The engine ran a burst
        Burst,
        /// Left by the test, to tell where in the order it was
        Marker(&'static str),
    }

    struct LoggedEngineInitParameters {
        log: Sender<Event>,
        /// How many time budgets the engine refuses before taking one
        refused_budgets: u32,
    }

    /// Passes everything to the engine it wraps, and logs the order of time budgets and bursts
    struct LoggedEngine {
        inner: InnerEngine,
        log: Sender<Event>,
        refused_budgets: u32,
    }

    impl BurstEngineNeuronIo<FIQ> for LoggedEngine {}

    impl BurstEngine<FIQ, ()> for LoggedEngine {
        type InitParameters = LoggedEngineInitParameters;
        type InitError = CPURayonBurstEngineInitError;
        type ConnectomeData = <InnerEngine as BurstEngine<FIQ, ()>>::ConnectomeData;
        type ConnectomeAllocator = <InnerEngine as BurstEngine<FIQ, ()>>::ConnectomeAllocator;

        async fn init_burst_engine(parameters: Self::InitParameters, engine_index: BurstEngineIndex, visualization_transmitter: ()) -> Result<Self, Self::InitError> {
            let inner = <InnerEngine as BurstEngine<FIQ, ()>>::init_burst_engine(CPURayonBurstEngineInitParameters::default(), engine_index, visualization_transmitter).await?;
            Ok(Self { inner, log: parameters.log, refused_budgets: parameters.refused_budgets })
        }

        fn get_connectome_allocator_and_connectome_data(&mut self) -> (&mut Self::ConnectomeAllocator, &mut Self::ConnectomeData) {
            self.inner.get_connectome_allocator_and_connectome_data()
        }

        async fn run_connectome_edit(&mut self, edit: ConnectomeEditEnum<FIQ>) -> Result<ConnectomeEditResultantEnum<FIQ>, ConnectomeEditError<FIQ>> {
            if let ConnectomeEditEnum::TimeBudget(time_budget) = &edit {
                let _ = self.log.send(Event::Budget(time_budget.0));
                if self.refused_budgets > 0 {
                    self.refused_budgets -= 1;
                    return Err(ConnectomeEditError::GeneralEngineFailure("refused by the test", false));
                }
            }
            self.inner.run_connectome_edit(edit).await
        }

        async fn run_burst(&mut self, send_visualization: bool) {
            let _ = self.log.send(Event::Burst);
            self.inner.run_burst(send_visualization).await;
        }
    }

    struct Harness {
        worker: Worker,
        requester: ConnectomeRequester<FIQ, SingleEngineIndexing>,
        log: Sender<Event>,
        events: Receiver<Event>,
        /// Everything logged so far, in order
        seen: Vec<Event>,
    }

    impl Harness {
        fn start(hertz: f64, refused_budgets: u32) -> Self {
            let (log, events) = channel();
            let frequency = TargetFrequency::new_from_frequency(hertz).unwrap();
            let builder = NeuronProcessorSingleEngineWorkerBuilder::<FIQ, (), LoggedEngine> {
                initial_target_frequency: frequency,
                initial_visualization_frequency: frequency,
                engine_init_parameters: LoggedEngineInitParameters { log: log.clone(), refused_budgets },
                neuron_io: None,
            };
            let (_visualization, (requester, responder)) = builder.spawn_related_channel_pairs();
            let (worker, ()) = builder.build_worker(&FeagiStdThreadSpawner, ((), responder)).unwrap();
            Self { worker, requester, log, events, seen: Vec::new() }
        }

        fn request(&mut self, request: Request) -> Resultant {
            block_on_thread(self.requester.make_request(request)).unwrap()
        }

        /// Leaves a marker in the log, then makes the request
        fn request_after_marker(&mut self, name: &'static str, request: Request) -> Resultant {
            self.log.send(Event::Marker(name)).unwrap();
            self.request(request)
        }

        fn take_events(&mut self) {
            while let Ok(event) = self.events.try_recv() {
                self.seen.push(event);
            }
        }

        /// Waits until `done` holds for everything logged, and fails after `TIME_LIMIT`
        fn wait_until(&mut self, what: &str, done: impl Fn(&[Event]) -> bool) {
            let start = Instant::now();
            loop {
                self.take_events();
                if done(&self.seen) {
                    return;
                }
                assert!(start.elapsed() < TIME_LIMIT, "{what} did not happen within {TIME_LIMIT:?}: {:?}", self.seen);
                std::thread::sleep(Duration::from_millis(1));
            }
        }

        fn bursts(&mut self) -> usize {
            self.take_events();
            self.seen.iter().filter(|event| **event == Event::Burst).count()
        }

        /// Waits for `more` bursts after the ones so far
        fn wait_for_bursts(&mut self, more: usize) {
            let target = self.bursts() + more;
            self.wait_until("more bursts", |seen| seen.iter().filter(|event| **event == Event::Burst).count() >= target);
        }

        fn stop(mut self) {
            block_on_thread(self.worker.stop()).unwrap();
            self.worker.join().unwrap();
        }
    }

    fn position(seen: &[Event], event: Event) -> usize {
        seen.iter().position(|seen| *seen == event).unwrap_or_else(|| panic!("{event:?} is not in {seen:?}"))
    }

    #[test]
    fn a_hundred_queries_leave_the_loop_running() {
        let mut harness = Harness::start(200.0, 0);
        harness.wait_for_bursts(3);
        for _ in 0..5 {
            // The loop answers everything that is waiting before its next burst, so 20 in a row can all come between two bursts
            for _ in 0..20 {
                let answer = harness.request(Request::ConnectomeEdit(SingleEngineIndexing, ConnectomeEditQueryMetrics.into()));
                assert!(matches!(answer, Resultant::ConnectomeEdit(_, Ok(ConnectomeEditResultantEnum::QueryMetrics(_)))));
            }
            // Bursts go on after them, with nothing resumed
            harness.wait_for_bursts(2);
        }
        harness.stop();
    }

    #[test]
    fn a_query_reports_the_bursts_the_loop_ran() {
        let mut harness = Harness::start(200.0, 0);
        harness.wait_for_bursts(5);
        let answer = harness.request(Request::ConnectomeEdit(SingleEngineIndexing, ConnectomeEditQueryMetrics.into()));
        let Resultant::ConnectomeEdit(_, Ok(ConnectomeEditResultantEnum::QueryMetrics(metrics))) = answer else { panic!("wrong answer") };
        let ran = harness.bursts() as u32;
        // Without any area, so any burst before the answer was counted, and none after it were
        assert!((5..=ran).contains(&metrics.0.bursts), "{} bursts counted, {ran} ran", metrics.0.bursts);
        harness.stop();
    }

    #[test]
    fn an_edit_that_changes_something_still_pauses() {
        let mut harness = Harness::start(200.0, 0);
        harness.wait_for_bursts(3);
        assert!(matches!(
            harness.request(Request::ConnectomeEdit(SingleEngineIndexing, ConnectomeEditNothing.into())),
            Resultant::ConnectomeEdit(_, Ok(ConnectomeEditResultantEnum::Nothing(_)))
        ));
        // The answer comes after it paused. At 200 Hz, 100 ms would have been about 20 bursts
        let paused_at = harness.bursts();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(harness.bursts(), paused_at, "bursts went on after an edit");

        assert!(matches!(harness.request(Request::Resume), Resultant::Resumed));
        harness.wait_for_bursts(3);
        harness.stop();
    }

    #[test]
    fn every_burst_is_judged_by_the_budget_it_was_scheduled_with() {
        let mut harness = Harness::start(100.0, 0);
        harness.wait_for_bursts(5);

        // A rate change. The burst scheduled with the old rate is judged by it, then the new budget is told
        let rate = TargetFrequency::new_from_frequency(50.0).unwrap();
        assert!(matches!(harness.request_after_marker("rate asked", Request::BurstRate(rate)), Resultant::BurstRate));
        harness.wait_until("the new budget", |seen| seen.contains(&Event::Budget(millis(20))));
        harness.wait_for_bursts(3);
        harness.take_events();
        let asked = position(&harness.seen, Event::Marker("rate asked"));
        let told = position(&harness.seen, Event::Budget(millis(20)));
        let bursts_between = harness.seen[asked..told].iter().filter(|event| **event == Event::Burst).count();
        assert!(bursts_between <= 2, "{bursts_between} bursts between asking and telling: {:?}", harness.seen);

        // A pause. Nothing runs, and the budget is told again before the first burst after it
        assert!(matches!(harness.request(Request::Pause), Resultant::Paused));
        harness.log.send(Event::Marker("paused")).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert!(matches!(harness.request_after_marker("resume asked", Request::Resume), Resultant::Resumed));
        harness.wait_for_bursts(3);
        harness.take_events();

        let paused = position(&harness.seen, Event::Marker("paused"));
        let resume_asked = position(&harness.seen, Event::Marker("resume asked"));
        assert!(harness.seen[paused..resume_asked].iter().all(|event| !matches!(event, Event::Burst)), "a burst ran while paused");
        let after_resume: Vec<Event> = harness.seen[resume_asked + 1..].iter().copied().take(2).collect();
        assert_eq!(after_resume, [Event::Budget(millis(20)), Event::Burst]);

        // Told once at the start, once for the new rate, and once after the pause. Not for any burst between
        let budgets: Vec<Event> = harness.seen.iter().copied().filter(|event| matches!(event, Event::Budget(_))).collect();
        assert_eq!(budgets, [Event::Budget(millis(10)), Event::Budget(millis(20)), Event::Budget(millis(20))]);
        // And the first burst is not before the first budget
        assert!(position(&harness.seen, Event::Budget(millis(10))) < position(&harness.seen, Event::Burst));
        harness.stop();
    }

    #[test]
    fn a_rate_is_only_remembered_once_the_engine_took_it() {
        let mut harness = Harness::start(100.0, 2);
        harness.wait_for_bursts(8);
        harness.take_events();
        // Refused twice, so told three times, then not again
        let budgets: Vec<Event> = harness.seen.iter().copied().filter(|event| matches!(event, Event::Budget(_))).collect();
        assert_eq!(budgets, [Event::Budget(millis(10)); 3]);
        harness.stop();
    }
}
