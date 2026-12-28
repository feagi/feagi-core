use crate::feagi_genome::data::containers::GenomeObjectMetadata;
use crate::feagi_genome::genome_worker::genome_server::change_log::ChangeLog;
use crate::feagi_genome::data::genomes::designer::GenomeDesigner;
use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::feagi_genome::genome_worker::genome_server::brain_summary::{
    answer_brain_summary, brain_numbers, BrainSummary, BrainSummaryResponder,
};
use crate::feagi_genome::genome_worker::genome_server::learned_synapse_counts::LearnedSynapseCountsAsker;
use crate::feagi_genome::genome_worker::genome_server::burst_metrics::BurstMetricsAsker;
use crate::feagi_genome::genome_worker::genome_server::genome_copy::{answer_genome_copy, GenomeCopyResponder};
use crate::feagi_genome::genome_worker::genome_load::{LoadStep, LoadStepDone, LoadStepResponder};
use crate::feagi_genome::genome_worker::genome_server::brain_access::BrainAccess;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome_file::{GenomeLoadError, GenomePart};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use crate::feagi_genome::genome_worker::genome_server::learned_mapping_log::LearnedMappingLog;
use crate::feagi_genome::genome_worker::genome_server::requests::category_structs::GenomeManagerResponders;
use crate::feagi_genome::genome_worker::genome_server::response_processing::agent::agent_response;
use crate::feagi_genome::genome_worker::genome_server::response_processing::amalgamation::Amalgamations;
use crate::feagi_genome::genome_worker::genome_server::response_processing::burst_engine::burst_engine_response;
use crate::feagi_genome::genome_worker::genome_server::response_processing::fire_history::FireSubscriptions;
use crate::feagi_genome::genome_worker::genome_server::response_processing::connectome::{connectome_response, connectome_without_brain};
use crate::feagi_genome::genome_worker::genome_server::response_processing::cortical_area::cortical_area_response;
use crate::feagi_genome::genome_worker::genome_server::response_processing::cortical_mapping::cortical_mapping_response;
use crate::feagi_genome::genome_worker::genome_server::response_processing::genome::genome_response;
use crate::feagi_genome::genome_worker::genome_server::response_processing::modulator::modulator_response;
use crate::feagi_genome::genome_worker::genome_server::response_processing::morphology::morphology_response;
use crate::feagi_genome::genome_worker::genome_server::response_processing::region::region_response;
use crate::feagi_genome::genome_worker::genome_server::response_processing::stubs::{feagi_genome::feagi_genome_response, neuroplasticity::neuroplasticity_response};
use crate::feagi_genome::genome_worker::genome_server::unit_areas::{LookWithoutBrain, UnitAreasResponder};
use core::ops::ControlFlow;
use crate::basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryResponder, FeagiRequestCategory};
use crate::basis::feagi_error;
use crate::basis::observability::component;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::{FeagiRequestResponseChannelsAllocBackend, FeagiResponderAlloc};
use crate::basis::parallelism::feagi_signal::implementations::std_signal::{FeagiSignalListenerStd, FeagiSignalNotifierStd};
use crate::basis::parallelism::feagi_signal::signal_traits::{FeagiSignalListener, FeagiSignalNotifier};
use crate::basis::parallelism::feagi_worker::worker_commands::{FeagiWorkerRequest, FeagiWorkerResponse};
use crate::basis::parallelism::feagi_worker::worker_internals::feagi_worker_command_processor::FeagiWorkerCommandProcessor;
use crate::basis::parallelism::feagi_worker::worker_internals::feagi_worker_command_router::FeagiWorkerCommandRouter;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_burst::burst_basis::multi_engine::SingleEngineIndexing;
use crate::feagi_connectome::connectome_burst::worker_commands::{ConnectomeRequester, NeuralProcessingUnitRequest, NeuralProcessingUnitResultant};

/// How long the genome manager sleeps when no command or request is waiting. Bounds how late a
/// request is answered while idle
const IDLE_POLL_INTERVAL: core::time::Duration = core::time::Duration::from_millis(1);

pub struct GenomeManagerCommandHandler;

impl FeagiWorkerCommandProcessor for GenomeManagerCommandHandler {
    type CustomRequest = ();
    type CustomResponse = ();

    async fn on_custom(&mut self, _request: Self::CustomRequest) -> Self::CustomResponse {
        // TODO custom command handling (note all commands must be fast, so not genome loading, just simple controls and pings)
    }
}

/// A brain that runs, and what is kept about it
struct Brain<FIQ: FeagiIndexQuantization> {
    designer: GenomeDesigner<FIQ>,
    burst_metrics: BurstMetricsAsker<FIQ>,
    learned_counts: LearnedSynapseCountsAsker<FIQ>,
    learned_mapping_log: LearnedMappingLog,
    loaded_at: std::time::SystemTime,
    fire_subscriptions: FireSubscriptions,
}

/// Owns the running brain, or none
struct GenomeManager<FIQ: FeagiIndexQuantization> {
    brain: Option<Brain<FIQ>>,
    unit_areas: Option<UnitAreasResponder<FIQ>>,
    /// Whether the brain can be read and edited
    state: BrainAccess,
    /// Where that is told to the REST server
    state_signal: Option<FeagiSignalNotifierStd<BrainAccess>>,
    /// Where it is told to the genome file worker
    file_state_signal: Option<FeagiSignalNotifierStd<BrainAccess>>,
    /// Whether a genome file is being written, as last told
    is_saving: bool,
    /// The block that waits to be placed, and the history of those before it
    amalgamations: Amalgamations<FIQ>,
    /// How many brains have run
    genome_num: u32,
    /// The scope that programs told last, with a load or without. Not saved, so a restart forgets it
    told_scope: Option<String>,
    /// That of the load which is under way
    given_scope: Option<String>,
    /// Pauses the engine before a brain is replaced, and is cloned for what looks at a new brain
    connectome: ConnectomeRequester<FIQ, SingleEngineIndexing>,
    /// The old brain waits to be dropped, until whoever connects bodies heard that its areas are gone
    replacing: Option<Replacing>,
    /// There is no brain because it was reset, and not because of a failure
    was_reset: bool,
    /// Kept when another brain is loaded, as its sequence is the cursor of this process
    changes: ChangeLog,
}

/// How far dropping the old brain is
struct Replacing {
    /// Whether whoever connects bodies was told
    told: bool,
}

impl<FIQ: FeagiIndexQuantization> GenomeManager<FIQ> {
    fn set_state(&mut self, state: BrainAccess) {
        self.state = state;
        if let Some(signal) = &self.file_state_signal {
            signal.notify(state);
        }
        if let Some(signal) = &self.state_signal {
            signal.notify(state);
        }
    }

    /// Takes a step of a load for the file worker, which builds the new brain itself
    async fn load_step(&mut self, step: &mut LoadStep<FIQ>) -> Result<u32, GenomeLoadError> {
        let mut agents_forgotten = 0;
        match core::mem::replace(step, LoadStep::Nothing) {
            LoadStep::Nothing => {}
            LoadStep::Queue(..) if self.state == BrainAccess::NoBrain => return Err(GenomeLoadError::NoGenome),
            LoadStep::Queue(..) if self.state != BrainAccess::Running => return Err(GenomeLoadError::GenomeLoading),
            LoadStep::Queue(..) if self.amalgamations.waiting().is_some() => return Err(GenomeLoadError::AmalgamationAlreadyPending),
            LoadStep::Queue(summary, region, block) => self.amalgamations.queue(summary, region, block, false),
            LoadStep::Start => {
                if self.state == BrainAccess::Running {
                    self.set_state(BrainAccess::Checking);
                }
            }
            LoadStep::Scope(given) => self.given_scope = given,
            LoadStep::Refused => self.set_state(if self.brain.is_some() { BrainAccess::Running } else { BrainAccess::NoBrain }),
            LoadStep::Replace => {
                // From here on the old brain can't come back
                self.set_state(BrainAccess::Replacing);
                self.forget_changes();
                if self.brain.is_some()
                    && !matches!(self.connectome.make_request(NeuralProcessingUnitRequest::Pause).await, Ok(NeuralProcessingUnitResultant::Paused))
                {
                    self.no_brain();
                    return Err(GenomeLoadError::EngineGone);
                }
                self.replacing = Some(Replacing { told: false });
            }
            LoadStep::Built(None) => self.no_brain(),
            LoadStep::Reset => {
                self.forget_changes();
                self.amalgamations.drop_waiting();
                self.was_reset = true;
                self.brain = None;
                self.set_state(BrainAccess::NoBrain);
            }
            LoadStep::Built(Some(mut designer)) => {
                // Its own clone, used for nothing else
                let burst_metrics = BurstMetricsAsker::new(self.connectome.clone());
                if let Err(error) = designer.resume_connectome().await {
                    feagi_error!(component::GENOME, "The new brain does not run. {error}");
                    self.no_brain();
                    return Err(GenomeLoadError::BuildFailed { part: GenomePart::Start });
                }
                // The scope of the load, or the one told before it
                if let Some(given) = self.given_scope.take() {
                    self.told_scope = Some(given);
                }
                if let Some(scope) = &self.told_scope {
                    // Far below what u32 holds, as an agent has an area
                    agents_forgotten = u32::try_from(designer.enter_owner_scope(scope).len()).unwrap_or(u32::MAX);
                }
                self.genome_num = self.genome_num.saturating_add(1);
                // A block that waits belongs to the brain before
                self.amalgamations.drop_waiting();
                let learned_counts = LearnedSynapseCountsAsker::new(self.connectome.clone());
                self.brain = Some(Brain { designer, burst_metrics, learned_counts, learned_mapping_log: LearnedMappingLog::default(), loaded_at: std::time::SystemTime::now(), fire_subscriptions: FireSubscriptions::default() });
                self.set_state(BrainAccess::Running);
                // It runs, also if the one before was paused
                if let Some(unit_areas) = &self.unit_areas {
                    unit_areas.tell_held(false);
                }
            }
        }
        Ok(agents_forgotten)
    }

    /// The first brain of a process replaces nothing
    fn forget_changes(&mut self) {
        if self.genome_num > 0 {
            self.changes.forget();
        }
    }

    fn no_brain(&mut self) {
        self.was_reset = false;
        self.amalgamations.drop_waiting();
        self.brain = None;
        self.set_state(BrainAccess::NoBrain);
    }

    /// Drops the old brain once nothing is waited for: whoever connects bodies, if any, has to confirm that its areas are
    /// gone. `look` is what the last look for it found. Returns whether the brain was dropped
    fn drop_old_brain(&mut self, look: Option<LookWithoutBrain>) -> bool {
        let Some(replacing) = &mut self.replacing else { return false };
        if let (Some(_), Some(unit_areas), Some(look)) = (&self.brain, &self.unit_areas, look) {
            replacing.told = replacing.told || unit_areas.tell_areas_changed();
            // Without whoever connects bodies, as when FEAGI stops, nothing is waited for
            let gone = look == LookWithoutBrain::Gone || (replacing.told && look == LookWithoutBrain::AreasChangedSeen);
            if !gone {
                return false;
            }
        }
        self.brain = None;
        self.replacing = None;
        true
    }

    /// Whether the brain that is there can be read. While a genome is checked, the old brain still runs
    fn is_open(&self) -> bool {
        matches!(self.state, BrainAccess::Running | BrainAccess::Checking)
    }

    /// The brain that requests reach. None while it is being replaced
    fn open_brain(&mut self) -> Option<&mut Brain<FIQ>> {
        if self.is_open() {
            self.brain.as_mut()
        } else {
            None
        }
    }

    fn summary(&self) -> BrainSummary {
        let brain = self.brain.as_ref().filter(|_| self.is_open());
        BrainSummary {
            access: self.state,
            is_saving: self.is_saving,
            engine: brain.map(|brain| *brain.designer.get_current_state()),
            brains_run: self.genome_num,
            was_reset: self.was_reset,
            amalgamation_pending: brain.and_then(|_| self.amalgamations.waiting().cloned()),
            brain: brain.map(|brain| brain_numbers(&brain.designer, &brain.burst_metrics, brain.loaded_at)),
        }
    }
}

/// Answers the next request of a category as not implemented, so requesters don't wait forever
async fn without_brain<Category: FeagiRequestCategory>(responder: &FeagiCategoryResponder<Category, FeagiRequestResponseChannelsAllocBackend>) -> bool {
    responder.try_process_next(async |request| Category::not_implemented_response(&request)).await.is_ok()
}

/// What the genome manager is started with, next to its channels
pub(in crate::feagi_genome) struct GenomeManagerStart<FIQ: FeagiIndexQuantization> {
    pub initial_genome: GenomeStorageLiteOrFull<FIQ>,
    pub connectome: ConnectomeRequester<FIQ, SingleEngineIndexing>,
    pub unit_areas: Option<UnitAreasResponder<FIQ>>,
    pub brain_summary: Option<BrainSummaryResponder>,
    pub genome_copies: Option<GenomeCopyResponder<FIQ>>,
    pub state_signal: Option<FeagiSignalNotifierStd<BrainAccess>>,
    pub file_state_signal: Option<FeagiSignalNotifierStd<BrainAccess>>,
    /// True while a genome file is being written from a copy
    pub saving_signal: Option<FeagiSignalListenerStd<bool>>,
    /// The steps of a load, and the signal that the old brain is gone
    pub load_steps: Option<(LoadStepResponder<FIQ>, FeagiSignalNotifierStd<()>)>,
}

/// The actual genome manager loop. Listens for various requests on the state of the genome, or
/// for edits, and then acts upon them. Starts by loading `initial_genome`. If that fails there is no brain
pub(in crate::feagi_genome) async fn run_genome_manager<FIQ: FeagiIndexQuantization>(
    responder: FeagiResponderAlloc<FeagiWorkerRequest<()>, FeagiWorkerResponse<()>>,
    genome_request_responders: GenomeManagerResponders<FeagiRequestResponseChannelsAllocBackend>,
    start: GenomeManagerStart<FIQ>,
)
{
    let GenomeManagerStart { initial_genome, connectome, unit_areas, brain_summary, genome_copies, state_signal, file_state_signal, mut saving_signal, load_steps } = start;
    let mut manager = GenomeManager { brain: None, unit_areas, state: BrainAccess::Replacing, state_signal, file_state_signal, is_saving: false, genome_num: 0, told_scope: None, given_scope: None, connectome: connectome.clone(), replacing: None, was_reset: false, amalgamations: Amalgamations::new(), changes: ChangeLog::default() };
    manager.set_state(BrainAccess::Replacing);
    // Its own clone, used for nothing else. Made before the genome loads, which the first look comes after
    let burst_metrics = BurstMetricsAsker::new(connectome.clone());
    let learned_counts = LearnedSynapseCountsAsker::new(connectome.clone());
    let loaded = match GenomeDesigner::new_from_lite_or_full(initial_genome, connectome).await {
        Ok(mut designer) => designer.resume_connectome().await.map(|()| designer).map_err(|error| error.to_string()),
        Err(error) => Err(error.to_string()),
    };
    match loaded {
        Ok(designer) => {
            manager.brain = Some(Brain { designer, burst_metrics, learned_counts, learned_mapping_log: LearnedMappingLog::default(), loaded_at: std::time::SystemTime::now(), fire_subscriptions: FireSubscriptions::default() });
            manager.genome_num = 1;
            manager.set_state(BrainAccess::Running);
        }
        Err(error) => {
            feagi_error!(component::GENOME, "The genome could not be loaded, so there is no brain. {error}");
            manager.set_state(BrainAccess::NoBrain);
        }
    }

    let mut commands = FeagiWorkerCommandRouter::new(GenomeManagerCommandHandler, responder);
    let GenomeManagerResponders { agent, burst_engine, connectome, cortical_area, cortical_mapping, genome, modulator, morphology, region, feagi_genome, neuroplasticity } = genome_request_responders;

    loop {
        let ControlFlow::Continue(mut busy) = commands.try_handle_next().await else {
            break;
        };

        if let Some(Ok(Some(is_saving))) = saving_signal.as_mut().map(FeagiSignalListener::try_take) {
            manager.is_saving = is_saving;
        }
        if let Some((steps, _)) = &load_steps {
            busy |= steps.try_process_next(async |mut step: LoadStep<FIQ>| LoadStepDone(manager.load_step(&mut step).await)).await.is_ok();
        }
        // After the step of a load, which may have closed the brain
        let is_open = manager.open_brain().is_some();
        if let Some(genome_copies) = &genome_copies {
            let designer = manager.brain.as_mut().filter(|_| is_open).map(|brain| &mut brain.designer).ok_or(manager.state);
            busy |= answer_genome_copy(genome_copies, designer).await;
        }

        if is_open {
            let GenomeManager { brain, unit_areas, amalgamations, changes, told_scope, .. } = &mut manager;
            let Some(Brain { designer, burst_metrics, learned_counts, learned_mapping_log, fire_subscriptions, .. }) = brain else { continue };
            // Looking is not work, or the loop would never sleep
            burst_metrics.look(std::time::Instant::now(), designer.get_target_frequency().duration_between_ticks());
            learned_counts.look(designer);
            // Asks the engine, through the requester of the designer, only when the number of mappings that ran full changed
            learned_mapping_log.look(burst_metrics.newest().map(|metrics| metrics.learned_mappings_filled), designer).await;

            // Requests that aren't handled yet are answered as not implemented, so requesters don't wait forever
            // Only burst requests wait for a fresh reply. The other categories are answered as usual
            if !burst_metrics.holds_burst_requests() {
                busy |= burst_engine_response(&burst_engine, designer, burst_metrics, changes, unit_areas.as_ref(), fire_subscriptions).await;
            }
            busy |= agent_response(&agent, designer, unit_areas.as_ref()).await;
            busy |= connectome_response(&connectome, designer, told_scope).await;
            busy |= cortical_area_response(&cortical_area, designer, changes).await;
            busy |= cortical_mapping_response(&cortical_mapping, designer, changes).await;
            busy |= genome_response(&genome, designer, changes, amalgamations).await;
            busy |= modulator_response(&modulator, designer, changes).await;
            busy |= morphology_response(&morphology, designer, changes).await;
            busy |= region_response(&region, designer, amalgamations, changes).await;
            busy |= feagi_genome_response(&feagi_genome).await;
            busy |= neuroplasticity_response(&neuroplasticity).await;
            if let Some(unit_areas) = unit_areas.as_mut() {
                busy |= unit_areas.answer_next(designer).await;
            }
        } else {
            busy |= without_brain::<BurstEngineRequestCategory>(&burst_engine).await;
            busy |= without_brain::<AgentRequestCategory>(&agent).await;
            busy |= connectome_without_brain(&connectome, &mut manager.told_scope).await;
            busy |= without_brain::<CorticalAreaRequestCategory>(&cortical_area).await;
            busy |= without_brain::<CorticalMappingRequestCategory>(&cortical_mapping).await;
            busy |= without_brain::<GenomeRequestCategory>(&genome).await;
            busy |= without_brain::<ModulatorRequestCategory>(&modulator).await;
            busy |= without_brain::<MorphologyRequestCategory>(&morphology).await;
            busy |= without_brain::<RegionRequestCategory>(&region).await;
            // Answered the same with or without a brain
            busy |= feagi_genome_response(&feagi_genome).await;
            busy |= neuroplasticity_response(&neuroplasticity).await;
            let look = manager.unit_areas.as_ref().map(UnitAreasResponder::answer_next_without_brain);
            busy |= matches!(look, Some(LookWithoutBrain::Answered | LookWithoutBrain::AreasChangedSeen));
            if manager.drop_old_brain(look) {
                busy = true;
                if let Some((_, old_brain_gone)) = &load_steps {
                    old_brain_gone.notify(());
                }
            }
        }
        if let Some(brain_summary) = &brain_summary {
            if answer_brain_summary(brain_summary, || manager.summary()).await {
                busy = true;
                // For the next health check, as this one does not wait
                if let Some(brain) = manager.open_brain() {
                    if !brain.designer.get_learned_mappings().is_empty() {
                        brain.learned_counts.ask();
                    }
                }
            }
        }

        if !busy {
            std::thread::sleep(IDLE_POLL_INTERVAL);
        }
    }

}
