use crate::data::containers::GenomeObjectMetadata;
use crate::data::genomes::designer::{DesignerGenomeState, GenomeDesigner};
use crate::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::genome_worker::genome_server::brain_summary::{
    answer_brain_summary, brain_numbers, BrainSummary, BrainSummaryResponder, EngineState, GenomeState,
};
use crate::genome_worker::genome_server::burst_metrics::BurstMetricsAsker;
use crate::genome_worker::genome_server::genome_file::{GenomeFileAnswer, GenomeFileError, GenomeFileReply, GenomeFileResponder};
use crate::genome_worker::genome_server::genome_file_answers::{Asked, GenomeFiles};
use crate::genome_worker::genome_server::genome_load::{
    start_loader, GateState, GenomeGate, GenomeLoadError, GenomeLoaded, BuiltInGenomes, Loader, LoaderInput, LoaderMessage,
};
use crate::genome_worker::genome_server::requests::categories::prelude::*;
use crate::genome_worker::genome_server::learned_mapping_log::LearnedMappingLog;
use crate::genome_worker::genome_server::requests::category_structs::GenomeManagerResponders;
use crate::genome_worker::genome_server::response_processing::agent::agent_response;
use crate::genome_worker::genome_server::response_processing::burst_engine::burst_engine_response;
use crate::genome_worker::genome_server::response_processing::connectome::connectome_response;
use crate::genome_worker::genome_server::response_processing::cortical_area::cortical_area_response;
use crate::genome_worker::genome_server::response_processing::cortical_mapping::cortical_mapping_response;
use crate::genome_worker::genome_server::response_processing::genome::genome_response;
use crate::genome_worker::genome_server::response_processing::modulator::modulator_response;
use crate::genome_worker::genome_server::response_processing::morphology::morphology_response;
use crate::genome_worker::genome_server::response_processing::region::region_response;
use crate::genome_worker::genome_server::response_processing::stubs::{evolution::evolution_response, feagi_genome::feagi_genome_response, neuroplasticity::neuroplasticity_response, training::training_response};
use crate::genome_worker::genome_server::unit_areas::{LookWithoutBrain, UnitAreasResponder};
use core::ops::ControlFlow;
use feagi_basis::feagi_message::request::feagi_request_message_category::{FeagiCategoryResponder, FeagiRequestCategory};
use feagi_basis::feagi_error;
use feagi_basis::observability::component;
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::{FeagiRequestResponseChannelsAllocBackend, FeagiResponderAlloc};
use feagi_basis::parallelism::feagi_worker::worker_commands::{FeagiWorkerRequest, FeagiWorkerResponse};
use feagi_basis::parallelism::feagi_worker::worker_internals::feagi_worker_command_processor::FeagiWorkerCommandProcessor;
use feagi_basis::parallelism::feagi_worker::worker_internals::feagi_worker_command_router::FeagiWorkerCommandRouter;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_burst::burst_basis::multi_engine::SingleEngineIndexing;
use feagi_connectome::connectome_burst::worker_commands::{ConnectomeRequester, NeuralProcessingUnitRequest, NeuralProcessingUnitResultant};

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
    learned_mapping_log: LearnedMappingLog,
    loaded_at: std::time::SystemTime,
}

/// How far a load is
enum LoadStage {
    /// The loader checks the genome, and the old brain runs
    Checking,
    /// Whoever connects bodies has to hear that the areas are gone, and confirm it
    TellingBodies { told: bool },
    /// The loader builds the new brain
    Building,
}

/// The load that runs. One at a time
struct Load<FIQ: FeagiIndexQuantization> {
    loader: Loader<FIQ>,
    stage: LoadStage,
    /// None for the genome FEAGI starts with
    reply: Option<GenomeFileReply>,
    file_name: Option<String>,
}

/// Owns the running brain, or none
struct GenomeManager<FIQ: FeagiIndexQuantization> {
    brain: Option<Brain<FIQ>>,
    load: Option<Load<FIQ>>,
    /// Its own requester, used to pause the engine, and cloned for each loader and brain
    connectome: ConnectomeRequester<FIQ, SingleEngineIndexing>,
    unit_areas: Option<UnitAreasResponder<FIQ>>,
    built_in_genomes: BuiltInGenomes,
    /// Whether the brain can be read and edited
    state: GateState,
    /// Where that is told to the REST server
    gate: Option<&'static GenomeGate>,
    files: GenomeFiles,
    /// How many brains have run
    genome_num: i32,
    /// Why there is no brain: a load failed, or it was reset
    without_brain: Option<GenomeState>,
}

impl<FIQ: FeagiIndexQuantization> GenomeManager<FIQ> {
    fn set_state(&mut self, state: GateState) {
        self.state = state;
        if let Some(gate) = self.gate {
            gate.set(state);
        }
    }

    /// The brain that requests reach. None while it is being replaced
    fn open_brain(&mut self) -> Option<&mut Brain<FIQ>> {
        if matches!(self.state, GateState::Running | GateState::Checking) {
            self.brain.as_mut()
        } else {
            None
        }
    }

    fn summary(&self) -> BrainSummary {
        let gate = self.state;
        let genome_state = match gate {
            GateState::Checking | GateState::Replacing => GenomeState::Loading,
            GateState::NoBrain => self.without_brain.unwrap_or(GenomeState::Error),
            GateState::Running if self.files.is_saving() => GenomeState::Saving,
            GateState::Running => GenomeState::Loaded,
        };
        let brain = self.brain.as_ref().filter(|_| matches!(gate, GateState::Running | GateState::Checking));
        let engine_state = match brain.map(|brain| brain.designer.get_current_state()) {
            Some(DesignerGenomeState::Running) => EngineState::Running,
            Some(DesignerGenomeState::Paused) => EngineState::Paused,
            Some(DesignerGenomeState::WaitingOnNPU) => EngineState::Waiting,
            None if self.genome_num == 0 && gate == GateState::Replacing => EngineState::Waiting,
            None => EngineState::Paused,
        };
        BrainSummary {
            genome_state,
            engine_state,
            genome_num: (gate != GateState::Replacing && (self.genome_num > 0 || gate == GateState::NoBrain)).then_some(self.genome_num),
            brain: brain.map(|brain| brain_numbers(&brain.designer, &brain.burst_metrics, brain.loaded_at)),
        }
    }

    /// Starts to load, unless a load runs already
    fn start_load(&mut self, input: LoaderInput<FIQ>, reply: Option<GenomeFileReply>, file_name: Option<String>) {
        let refuse = |reply: Option<GenomeFileReply>, error| {
            if let Some(reply) = reply {
                reply.send(GenomeFileAnswer::NotLoaded(error));
            }
        };
        if self.load.is_some() {
            return refuse(reply, GenomeLoadError::TransitionInProgress);
        }
        match start_loader(input, self.built_in_genomes, self.connectome.clone()) {
            Ok(loader) => {
                if self.state == GateState::Running {
                    self.set_state(GateState::Checking);
                }
                self.load = Some(Load { loader, stage: LoadStage::Checking, reply, file_name });
            }
            Err(error) => {
                feagi_error!(component::GENOME, "A thread to load a genome can't be started. {error}");
                refuse(reply, GenomeLoadError::EngineGone);
            }
        }
    }

    /// Takes the load one step further. Returns whether something happened
    async fn step_load(&mut self) -> bool {
        let Some(mut load) = self.load.take() else { return false };
        match load.stage {
            LoadStage::Checking => match load.loader.messages.try_recv() {
                Ok(LoaderMessage::Checked(Ok(()))) => {
                    // From here on the old brain can't come back
                    self.set_state(GateState::Replacing);
                    if self.brain.is_some() && !self.pause_engine().await {
                        return self.fail(load, GenomeLoadError::EngineGone);
                    }
                    load.stage = if self.brain.is_some() && self.unit_areas.is_some() {
                        LoadStage::TellingBodies { told: false }
                    } else {
                        self.drop_brain(&load);
                        LoadStage::Building
                    };
                }
                Ok(LoaderMessage::Checked(Err(error))) => {
                    // Nothing changed
                    self.set_state(if self.brain.is_some() { GateState::Running } else { GateState::NoBrain });
                    if let Some(reply) = load.reply {
                        reply.send(GenomeFileAnswer::NotLoaded(error));
                    }
                    return true;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.load = Some(load);
                    return false;
                }
                Ok(LoaderMessage::Built(_)) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    return self.fail(load, GenomeLoadError::EngineGone);
                }
            },
            LoadStage::TellingBodies { told } => {
                let Some(unit_areas) = &self.unit_areas else { return self.fail(load, GenomeLoadError::EngineGone) };
                let told = told || unit_areas.tell_areas_changed();
                load.stage = LoadStage::TellingBodies { told };
                let look = unit_areas.answer_next_without_brain();
                // Without whoever connects bodies, as when FEAGI stops, nothing is waited for
                if look == LookWithoutBrain::Gone || (told && look == LookWithoutBrain::AreasChangedSeen) {
                    self.drop_brain(&load);
                    load.stage = LoadStage::Building;
                } else {
                    self.load = Some(load);
                    return look != LookWithoutBrain::Nothing;
                }
            }
            LoadStage::Building => match load.loader.messages.try_recv() {
                Ok(LoaderMessage::Built(Ok(Some((designer, loaded))))) => return self.put_in_place(load, designer, loaded).await,
                Ok(LoaderMessage::Built(Ok(None))) => return self.leave_empty(load),
                Ok(LoaderMessage::Built(Err(error))) => return self.fail(load, error),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.load = Some(load);
                    return false;
                }
                Ok(LoaderMessage::Checked(_)) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    return self.fail(load, GenomeLoadError::EngineGone);
                }
            },
        }
        self.load = Some(load);
        true
    }

    /// Lets go of the old brain, and has the loader build the new one
    fn drop_brain(&mut self, load: &Load<FIQ>) {
        self.brain = None;
        // Fails only if the loader is gone, which the next step sees
        let _ = load.loader.go.send(());
    }

    /// Whether the engine is paused
    async fn pause_engine(&mut self) -> bool {
        matches!(self.connectome.make_request(NeuralProcessingUnitRequest::Pause).await, Ok(NeuralProcessingUnitResultant::Paused))
    }

    async fn put_in_place(&mut self, load: Load<FIQ>, mut designer: GenomeDesigner<FIQ>, loaded: GenomeLoaded) -> bool {
        // Its own clone, used for nothing else
        let burst_metrics = BurstMetricsAsker::new(self.connectome.clone());
        if let Err(error) = designer.resume_connectome().await {
            feagi_error!(component::GENOME, "The new brain does not run. {error}");
            return self.fail(load, GenomeLoadError::BuildFailed { part: "start" });
        }
        self.genome_num = self.genome_num.saturating_add(1);
        self.without_brain = None;
        self.brain = Some(Brain { designer, burst_metrics, learned_mapping_log: LearnedMappingLog::default(), loaded_at: std::time::SystemTime::now() });
        self.files.set_file_name(load.file_name.unwrap_or_default());
        self.set_state(GateState::Running);
        if let Some(reply) = load.reply {
            reply.send(GenomeFileAnswer::Loaded(loaded));
        }
        true
    }

    /// The brain was dropped, as asked
    fn leave_empty(&mut self, load: Load<FIQ>) -> bool {
        self.without_brain = Some(GenomeState::Missing);
        self.files.set_file_name(String::new());
        self.set_state(GateState::NoBrain);
        if let Some(reply) = load.reply {
            reply.send(GenomeFileAnswer::Reset);
        }
        true
    }

    /// The load failed after the old brain was stopped, so there is none
    fn fail(&mut self, load: Load<FIQ>, error: GenomeLoadError) -> bool {
        feagi_error!(component::GENOME, "A genome could not be loaded, so there is no brain. {error:?}");
        self.brain = None;
        self.without_brain = Some(GenomeState::Error);
        self.set_state(GateState::NoBrain);
        if let Some(reply) = load.reply {
            reply.send(GenomeFileAnswer::NotLoaded(error));
        }
        true
    }
}

/// Answers the next request of a category as not implemented, so requesters don't wait forever
async fn without_brain<Category: FeagiRequestCategory>(responder: &FeagiCategoryResponder<Category, FeagiRequestResponseChannelsAllocBackend>) -> bool {
    responder.try_process_next(async |request| Category::not_implemented_response(&request)).await.is_ok()
}

/// What the genome manager is started with, next to its channels
pub(crate) struct GenomeManagerStart<FIQ: FeagiIndexQuantization> {
    pub initial_genome: GenomeStorageLiteOrFull<FIQ>,
    pub connectome: ConnectomeRequester<FIQ, SingleEngineIndexing>,
    pub unit_areas: Option<UnitAreasResponder<FIQ>>,
    pub brain_summary: Option<BrainSummaryResponder>,
    pub genome_files: Option<GenomeFileResponder>,
    pub built_in_genomes: BuiltInGenomes,
    pub gate: Option<&'static GenomeGate>,
}

/// The actual genome manager loop. Listens for various requests on the state of the genome, or
/// for edits, and then acts upon them. Starts by loading `initial_genome`. If that fails there is no brain until one is loaded
pub(crate) async fn run_genome_manager<FIQ: FeagiIndexQuantization>(
    responder: FeagiResponderAlloc<FeagiWorkerRequest<()>, FeagiWorkerResponse<()>>,
    genome_request_responders: GenomeManagerResponders<FeagiRequestResponseChannelsAllocBackend>,
    start: GenomeManagerStart<FIQ>,
)
{
    let GenomeManagerStart { initial_genome, connectome, unit_areas, brain_summary, genome_files, built_in_genomes, gate } = start;
    let mut manager = GenomeManager {
        brain: None,
        load: None,
        connectome,
        unit_areas,
        built_in_genomes,
        state: GateState::Replacing,
        gate,
        files: GenomeFiles::new(genome_files),
        genome_num: 0,
        without_brain: None,
    };
    manager.set_state(GateState::Replacing);
    manager.start_load(LoaderInput::Genome(initial_genome), None, None);
    if manager.load.is_none() {
        manager.set_state(GateState::NoBrain);
    }

    let mut commands = FeagiWorkerCommandRouter::new(GenomeManagerCommandHandler, responder);
    let GenomeManagerResponders { agent, burst_engine, connectome, cortical_area, cortical_mapping, genome, modulator, morphology, region, evolution, feagi_genome, neuroplasticity, training } = genome_request_responders;

    loop {
        let ControlFlow::Continue(mut busy) = commands.try_handle_next().await else {
            break;
        };

        busy |= manager.step_load().await;

        let no_brain = if manager.state == GateState::Replacing { GenomeFileError::GenomeLoading } else { GenomeFileError::NoGenome };
        let is_open = manager.open_brain().is_some();
        let designer = manager.brain.as_ref().filter(|_| is_open).map(|brain| &brain.designer).ok_or(no_brain);
        match manager.files.answer_next(designer) {
            Asked::Nothing => {}
            Asked::Answered => busy = true,
            Asked::Reset { reply } => {
                busy = true;
                manager.start_load(LoaderInput::Nothing, Some(reply), None);
            }
            Asked::Load { source, file_name, reply } => {
                busy = true;
                manager.start_load(LoaderInput::Source(source), Some(reply), file_name);
            }
        }

        let is_telling_bodies = matches!(manager.load.as_ref().map(|load| &load.stage), Some(LoadStage::TellingBodies { .. }));
        if is_open {
            let GenomeManager { brain, unit_areas, files, .. } = &mut manager;
            let Some(Brain { designer, burst_metrics, learned_mapping_log, .. }) = brain else { continue };
            // Looking is not work, or the loop would never sleep
            burst_metrics.look(std::time::Instant::now(), designer.get_target_frequency().duration_between_ticks());
            // Asks the engine, through the requester of the designer, only when the number of mappings that ran full changed
            learned_mapping_log.look(burst_metrics.newest().map(|metrics| metrics.learned_mappings_filled), designer).await;

            // Requests that aren't handled yet are answered as not implemented, so requesters don't wait forever
            // Only burst requests wait for a fresh reply. The other categories are answered as usual
            if !burst_metrics.holds_burst_requests() {
                busy |= burst_engine_response(&burst_engine, designer, burst_metrics).await;
            }
            busy |= agent_response(&agent, designer, unit_areas.as_ref()).await;
            busy |= connectome_response(&connectome, designer).await;
            busy |= cortical_area_response(&cortical_area, designer).await;
            busy |= cortical_mapping_response(&cortical_mapping, designer).await;
            busy |= genome_response(&genome, designer, files.file_name()).await;
            busy |= modulator_response(&modulator, designer).await;
            busy |= morphology_response(&morphology, designer).await;
            busy |= region_response(&region, designer).await;
            busy |= evolution_response(&evolution).await;
            busy |= feagi_genome_response(&feagi_genome).await;
            busy |= neuroplasticity_response(&neuroplasticity).await;
            busy |= training_response(&training).await;
            busy |= unit_areas.as_ref().is_some_and(|unit_areas| unit_areas.answer_next(designer));
        } else if manager.genome_num > 0 || manager.state == GateState::NoBrain {
            // While FEAGI starts, requests from inside the program wait for the first brain. The gate refuses those over REST
            busy |= without_brain::<BurstEngineRequestCategory>(&burst_engine).await;
            busy |= without_brain::<AgentRequestCategory>(&agent).await;
            busy |= without_brain::<ConnectomeRequestCategory>(&connectome).await;
            busy |= without_brain::<CorticalAreaRequestCategory>(&cortical_area).await;
            busy |= without_brain::<CorticalMappingRequestCategory>(&cortical_mapping).await;
            busy |= without_brain::<GenomeRequestCategory>(&genome).await;
            busy |= without_brain::<ModulatorRequestCategory>(&modulator).await;
            busy |= without_brain::<MorphologyRequestCategory>(&morphology).await;
            busy |= without_brain::<RegionRequestCategory>(&region).await;
            // Answered as not implemented with or without a brain
            busy |= evolution_response(&evolution).await;
            busy |= feagi_genome_response(&feagi_genome).await;
            busy |= neuroplasticity_response(&neuroplasticity).await;
            busy |= training_response(&training).await;
            // While the bodies are told, their questions are read by the step above
            if !is_telling_bodies {
                let look = manager.unit_areas.as_ref().map(UnitAreasResponder::answer_next_without_brain);
                busy |= matches!(look, Some(LookWithoutBrain::Answered | LookWithoutBrain::AreasChangedSeen));
            }
        }
        if let Some(brain_summary) = &brain_summary {
            busy |= answer_brain_summary(brain_summary, || manager.summary()).await;
        }

        if !busy {
            std::thread::sleep(IDLE_POLL_INTERVAL);
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use feagi_basis::parallelism::block_on_thread;
    use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;

    #[test]
    fn a_refused_genome_leaves_no_brain_when_there_was_none() {
        let (connectome, _engine) = FeagiRequestResponseChannelsAllocBackend::create_channels(1);
        let (tell, messages) = std::sync::mpsc::channel();
        let (go, _wait_for_go) = std::sync::mpsc::sync_channel(1);
        // As after a start whose loader thread could not be started: no brain, and no load has failed
        let mut manager = GenomeManager::<FeagiIndexQuantizationStandard> {
            brain: None,
            load: Some(Load { loader: Loader { messages, go }, stage: LoadStage::Checking, reply: None, file_name: None }),
            connectome,
            unit_areas: None,
            built_in_genomes: BuiltInGenomes::default(),
            state: GateState::NoBrain,
            gate: None,
            files: GenomeFiles::new(None),
            genome_num: 0,
            without_brain: None,
        };
        assert!(tell.send(LoaderMessage::Checked(Err(GenomeLoadError::FileTooLarge))).is_ok());

        assert!(block_on_thread(manager.step_load()));

        assert!(manager.state == GateState::NoBrain);
        assert!(manager.load.is_none());
    }
}
