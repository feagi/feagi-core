use crate::genome_worker::genome_server::genome_copy::{answer_genome_copy, GenomeCopyResponder};
use crate::data::containers::GenomeObjectMetadata;
use crate::data::genomes::designer::GenomeDesigner;
use crate::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::genome_worker::genome_server::brain_summary::{answer_brain_summary, BrainSummaryResponder};
use crate::genome_worker::genome_server::learned_synapse_counts::LearnedSynapseCountsAsker;
use crate::genome_worker::genome_server::burst_metrics::BurstMetricsAsker;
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
use crate::genome_worker::genome_server::unit_areas::UnitAreasResponder;
use core::ops::ControlFlow;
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

/// The actual genome manager loop. Listens for various requests on the state of the genome, or
/// for edits, and then acts upon them. Starts from `initial_genome`, and
/// gives it `connectome` to make requests of the connectome with. Ends at once if the genome can't be loaded
pub(crate) async fn run_genome_manager<FIQ: FeagiIndexQuantization>(
    responder: FeagiResponderAlloc<FeagiWorkerRequest<()>, FeagiWorkerResponse<()>>,
    genome_request_responders: GenomeManagerResponders<FeagiRequestResponseChannelsAllocBackend>,
    initial_genome: GenomeStorageLiteOrFull<FIQ>,
    connectome: ConnectomeRequester<FIQ, SingleEngineIndexing>,
    unit_areas: Option<UnitAreasResponder<FIQ>>,
    brain_summary: Option<BrainSummaryResponder>,
    genome_copies: Option<GenomeCopyResponder<FIQ>>,
)
{
    // Its own clone, used for nothing else. Made before the genome loads, which the first look comes after
    let mut burst_metrics = BurstMetricsAsker::new(connectome.clone());
    let mut learned_counts = LearnedSynapseCountsAsker::new(connectome.clone());
    let mut designer_genome = match GenomeDesigner::new_from_lite_or_full(initial_genome, connectome).await {
        Ok(designer_genome) => designer_genome,
        Err(error) => {
            // Ends as if it was stopped, which closes its channels, so every request to it gets an error. A panic would leave them
            // open, and requesters waiting forever
            feagi_error!(component::GENOME, "The genome could not be loaded, so there is no brain. {error}");
            return;
        }
    };
    let genome_loaded_at = std::time::SystemTime::now();
    let mut learned_mapping_log = LearnedMappingLog::default();

    let mut commands = FeagiWorkerCommandRouter::new(GenomeManagerCommandHandler, responder);
    let GenomeManagerResponders { agent, burst_engine, connectome, cortical_area, cortical_mapping, genome, modulator, morphology, region, evolution, feagi_genome, neuroplasticity, training } = genome_request_responders;

    loop {
        let ControlFlow::Continue(mut busy) = commands.try_handle_next().await else {
            break;
        };

        // Looking is not work, or the loop would never sleep
        burst_metrics.look(std::time::Instant::now(), designer_genome.get_target_frequency().duration_between_ticks());
        learned_counts.look(&mut designer_genome);
        // Asks the engine, through the requester of the designer, only when the number of mappings that ran full changed
        learned_mapping_log.look(burst_metrics.newest().map(|metrics| metrics.learned_mappings_filled), &mut designer_genome).await;

        // Requests that aren't handled yet are answered as not implemented, so requesters don't wait forever
        // Only burst requests wait for a fresh reply. The other categories are answered as usual
        if !burst_metrics.holds_burst_requests() {
            busy |= burst_engine_response(&burst_engine, &mut designer_genome, &burst_metrics).await;
        }
        busy |= agent_response(&agent, &designer_genome, unit_areas.as_ref()).await;
        busy |= connectome_response(&connectome, &mut designer_genome).await;
        busy |= cortical_area_response(&cortical_area, &mut designer_genome).await;
        busy |= cortical_mapping_response(&cortical_mapping, &mut designer_genome).await;
        busy |= genome_response(&genome, &designer_genome).await;
        busy |= modulator_response(&modulator, &mut designer_genome).await;
        busy |= morphology_response(&morphology, &mut designer_genome).await;
        busy |= region_response(&region, &mut designer_genome).await;
        busy |= evolution_response(&evolution).await;
        busy |= feagi_genome_response(&feagi_genome).await;
        busy |= neuroplasticity_response(&neuroplasticity).await;
        busy |= training_response(&training).await;
        busy |= unit_areas.as_ref().is_some_and(|unit_areas| unit_areas.answer_next(&mut designer_genome));
        if let Some(genome_copies) = &genome_copies {
            busy |= answer_genome_copy(genome_copies, &designer_genome).await;
        }
        if let Some(brain_summary) = &brain_summary {
            if answer_brain_summary(brain_summary, &designer_genome, &burst_metrics, genome_loaded_at).await {
                busy = true;
                // For the next health check, as this one does not wait
                if !designer_genome.get_learned_mappings().is_empty() {
                    learned_counts.ask();
                }
            }
        }

        if !busy {
            std::thread::sleep(IDLE_POLL_INTERVAL);
        }
    }

}
