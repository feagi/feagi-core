use crate::data::containers::GenomeObjectMetadata;
use crate::data::genomes::designer::{DesignerGenomeState, GenomeDesigner};
use crate::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::genome_worker::genome_server::brain_summary::{
    answer_brain_summary, brain_numbers, BrainSummary, BrainSummaryResponder, EngineState, GenomeState,
};
use crate::genome_worker::genome_server::burst_metrics::BurstMetricsAsker;
use crate::genome_worker::genome_server::genome_file::{GenomeFileError, GenomeFileResponder};
use crate::genome_worker::genome_server::genome_file_answers::GenomeFiles;
use crate::genome_worker::genome_server::genome_load::{GateState, GenomeGate};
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
use feagi_connectome::connectome_burst::worker_commands::ConnectomeRequester;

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

/// Owns the running brain, or none
struct GenomeManager<FIQ: FeagiIndexQuantization> {
    brain: Option<Brain<FIQ>>,
    unit_areas: Option<UnitAreasResponder<FIQ>>,
    /// Whether the brain can be read and edited
    state: GateState,
    /// Where that is told to the REST server
    gate: Option<&'static GenomeGate>,
    files: GenomeFiles,
    /// How many brains have run
    genome_num: i32,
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
        if self.state == GateState::Running {
            self.brain.as_mut()
        } else {
            None
        }
    }

    fn summary(&self) -> BrainSummary {
        let gate = self.state;
        let genome_state = match gate {
            GateState::Checking | GateState::Replacing => GenomeState::Loading,
            GateState::NoBrain => GenomeState::Error,
            GateState::Running if self.files.is_saving() => GenomeState::Saving,
            GateState::Running => GenomeState::Loaded,
        };
        let brain = self.brain.as_ref().filter(|_| gate == GateState::Running);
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
    pub gate: Option<&'static GenomeGate>,
}

/// The actual genome manager loop. Listens for various requests on the state of the genome, or
/// for edits, and then acts upon them. Starts by loading `initial_genome`. If that fails there is no brain
pub(crate) async fn run_genome_manager<FIQ: FeagiIndexQuantization>(
    responder: FeagiResponderAlloc<FeagiWorkerRequest<()>, FeagiWorkerResponse<()>>,
    genome_request_responders: GenomeManagerResponders<FeagiRequestResponseChannelsAllocBackend>,
    start: GenomeManagerStart<FIQ>,
)
{
    let GenomeManagerStart { initial_genome, connectome, unit_areas, brain_summary, genome_files, gate } = start;
    let mut manager = GenomeManager { brain: None, unit_areas, state: GateState::Replacing, gate, files: GenomeFiles::new(genome_files), genome_num: 0 };
    manager.set_state(GateState::Replacing);
    // Its own clone, used for nothing else. Made before the genome loads, which the first look comes after
    let burst_metrics = BurstMetricsAsker::new(connectome.clone());
    let loaded = match GenomeDesigner::new_from_lite_or_full(initial_genome, connectome).await {
        Ok(mut designer) => designer.resume_connectome().await.map(|()| designer).map_err(|error| error.to_string()),
        Err(error) => Err(error.to_string()),
    };
    match loaded {
        Ok(designer) => {
            manager.brain = Some(Brain { designer, burst_metrics, learned_mapping_log: LearnedMappingLog::default(), loaded_at: std::time::SystemTime::now() });
            manager.genome_num = 1;
            manager.set_state(GateState::Running);
        }
        Err(error) => {
            feagi_error!(component::GENOME, "The genome could not be loaded, so there is no brain. {error}");
            manager.set_state(GateState::NoBrain);
        }
    }

    let mut commands = FeagiWorkerCommandRouter::new(GenomeManagerCommandHandler, responder);
    let GenomeManagerResponders { agent, burst_engine, connectome, cortical_area, cortical_mapping, genome, modulator, morphology, region, evolution, feagi_genome, neuroplasticity, training } = genome_request_responders;

    loop {
        let ControlFlow::Continue(mut busy) = commands.try_handle_next().await else {
            break;
        };

        let no_brain = if manager.state == GateState::Replacing { GenomeFileError::GenomeLoading } else { GenomeFileError::NoGenome };
        let is_open = manager.open_brain().is_some();
        let designer = manager.brain.as_ref().filter(|_| is_open).map(|brain| &brain.designer).ok_or(no_brain);
        busy |= manager.files.answer_next(designer);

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
        } else {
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
            let look = manager.unit_areas.as_ref().map(UnitAreasResponder::answer_next_without_brain);
            busy |= matches!(look, Some(LookWithoutBrain::Answered | LookWithoutBrain::AreasChangedSeen));
        }
        if let Some(brain_summary) = &brain_summary {
            busy |= answer_brain_summary(brain_summary, || manager.summary()).await;
        }

        if !busy {
            std::thread::sleep(IDLE_POLL_INTERVAL);
        }
    }

}
