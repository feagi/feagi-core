use crate::genome_worker::genome_server::requests::categories::evolution::EvolutionRequestCategory;
use crate::genome_worker::genome_server::requests::categories::genome::FeagiGenomeRequestCategory;
use crate::genome_worker::genome_server::requests::categories::neuroplasticity::NeuroplasticityRequestCategory;
use crate::genome_worker::genome_server::requests::categories::training::TrainingRequestCategory;
use crate::genome_worker::genome_server::brain_summary::BrainSummaryResponder;
use crate::genome_worker::genome_load::LoadStepResponder;
use crate::genome_worker::genome_server::brain_access::BrainAccess;
use crate::genome_worker::genome_server::genome_copy::GenomeCopyResponder;
use crate::genome_worker::genome_server::requests::categories::prelude::*;
use crate::genome_worker::genome_server::requests::category_structs::{GenomeManagerRequesters, GenomeManagerResponders};
use crate::genome_worker::genome_server::unit_areas::UnitAreasResponder;
use crate::genome_worker::genome_server::worker_loop::{run_genome_manager, GenomeManagerCommandHandler, GenomeManagerStart};
use feagi_basis::feagi_message::request::feagi_request_message_category::FeagiRequestCategory;
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::FeagiRequestResponseChannelsAllocBackend;
use feagi_basis::parallelism::feagi_worker::feagi_worker::FeagiWorker;
use feagi_basis::parallelism::feagi_worker::feagi_worker_builder::{FeagiWorkerBuilder, WorkerStartError};
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_basis::parallelism::feagi_signal::implementations::std_signal::{FeagiSignalListenerStd, FeagiSignalNotifierStd};
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_burst::burst_basis::multi_engine::SingleEngineIndexing;
use feagi_connectome::connectome_burst::worker_commands::ConnectomeRequester;
use crate::data::genomes::genome_builder::GenomeBuilder;
use crate::data::genomes::storage::GenomeStorageLiteOrFull;

/// How many commands can be in queue on this worker at one time
const COMMAND_QUEUE_LENGTH: usize = 2;


/// Responsible for spawning the genome manager, which handles high level genome processing
/// and is the proxy through which connectomes are loaded and modified. Starts with an initial
/// genome
pub struct GenomeManagerWorkerBuilder<FIQ: FeagiIndexQuantization> {
    queue_lengths: WorkerChannelLengths,
    initial_genome: GenomeStorageLiteOrFull<FIQ>,
    unit_areas: Option<UnitAreasResponder<FIQ>>,
    brain_summary: Option<BrainSummaryResponder>,
    genome_copies: Option<GenomeCopyResponder<FIQ>>,
    state_signal: Option<FeagiSignalNotifierStd<BrainAccess>>,
    file_state_signal: Option<FeagiSignalNotifierStd<BrainAccess>>,
    saving_signal: Option<FeagiSignalListenerStd<bool>>,
    load_steps: Option<(LoadStepResponder<FIQ>, FeagiSignalNotifierStd<()>)>,
}

impl<FIQ: FeagiIndexQuantization> GenomeManagerWorkerBuilder<FIQ> {
    
    pub fn with_genome(initial_genome: GenomeStorageLiteOrFull<FIQ>) -> Self {
        Self {
            queue_lengths: Default::default(),
            initial_genome,
            unit_areas: None,
            brain_summary: None,
            genome_copies: None,
            state_signal: None,
            file_state_signal: None,
            saving_signal: None,
            load_steps: None,
        }
    }

    /// Also answers which areas sensor and motor units have, and passes on what is stimulated by hand
    pub fn with_unit_areas(mut self, unit_areas: UnitAreasResponder<FIQ>) -> Self {
        self.unit_areas = Some(unit_areas);
        self
    }

    
    /// Also answers how large the brain is and whether it runs
    pub fn with_brain_summary(mut self, brain_summary: BrainSummaryResponder) -> Self {
        self.brain_summary = Some(brain_summary);
        self
    }

    /// Also gives copies of the genome, to make files of
    pub fn with_genome_copies(mut self, genome_copies: GenomeCopyResponder<FIQ>) -> Self {
        self.genome_copies = Some(genome_copies);
        self
    }



    /// Also tells whenever the brain can or can't be read and edited
    pub fn with_state_signal(mut self, state_signal: FeagiSignalNotifierStd<BrainAccess>) -> Self {
        self.state_signal = Some(state_signal);
        self
    }

    /// The same, for the genome file worker. A signal has one listener, so it takes one of its own
    pub fn with_file_state_signal(mut self, file_state_signal: FeagiSignalNotifierStd<BrainAccess>) -> Self {
        self.file_state_signal = Some(file_state_signal);
        self
    }

    /// Also reports the genome as being saved while the signal says so
    pub fn with_saving_signal(mut self, saving_signal: FeagiSignalListenerStd<bool>) -> Self {
        self.saving_signal = Some(saving_signal);
        self
    }

    /// Also swaps brains for whoever loads a genome, and signals when the old one is gone
    pub fn with_load_steps(mut self, steps: LoadStepResponder<FIQ>, old_brain_gone: FeagiSignalNotifierStd<()>) -> Self {
        self.load_steps = Some((steps, old_brain_gone));
        self
    }

    // TODO verify
    
    pub fn update_queue_lengths(&mut self, channel_lengths: WorkerChannelLengths) {
        self.queue_lengths = channel_lengths
    }
}

/// Starts with the essentials genome
impl<FIQ: FeagiIndexQuantization> Default for GenomeManagerWorkerBuilder<FIQ> {
    fn default() -> Self {
        Self::with_genome(GenomeStorageLiteOrFull::Lite(
            GenomeBuilder::init_essentials_genome(TargetFrequency::new_from_frequency(30.0).unwrap())
                .export_as_storage_genome_lite()
        ))
    }
}



// This is STD thread only for the time being
impl<FIQ: FeagiIndexQuantization> FeagiWorkerBuilder<FeagiStdThreadSpawner> for GenomeManagerWorkerBuilder<FIQ> {
    type ChannelBackend = FeagiRequestResponseChannelsAllocBackend;
    /// The responders from `spawn_related_channel_pairs`, and the requester of the connectome
    /// channel, which the NPU worker's builder spawns
    type BuildInputs = (GenomeManagerResponders<FeagiRequestResponseChannelsAllocBackend>, ConnectomeRequester<FIQ, SingleEngineIndexing>);
    type BuildOutputs = ();
    /// This defines the channels of the various categories of request this worker goes through
    type RequiredChannelPairs = (
        GenomeManagerRequesters<FeagiRequestResponseChannelsAllocBackend>,
        GenomeManagerResponders<FeagiRequestResponseChannelsAllocBackend>,
    );
    type WorkerCommandHandler = GenomeManagerCommandHandler;
    type WorkerStartError = GenomeManagerWorkerBuilderError;

    /// Refuses a genome without cortical areas
    fn build_worker(self, spawner: &FeagiStdThreadSpawner, inputs: Self::BuildInputs) -> Result<(FeagiWorker<FeagiStdThreadSpawner, Self::ChannelBackend, (), ()>, Self::BuildOutputs), WorkerStartError<Self::WorkerStartError>> {
        
        let (responders, connectome) = inputs;
        let initial_genome = self.initial_genome;
        if !initial_genome.has_cortical_areas() {
            return Err(WorkerStartError::WorkerError(GenomeManagerWorkerBuilderError::GenomeWithoutCorticalAreas));
        }
        let unit_areas = self.unit_areas;
        let brain_summary = self.brain_summary;
        let genome_copies = self.genome_copies;
        let state_signal = self.state_signal;
        let file_state_signal = self.file_state_signal;
        let saving_signal = self.saving_signal;
        let load_steps = self.load_steps;
        let (cmd_requester, cmd_responder) = FeagiRequestResponseChannelsAllocBackend::create_channels(COMMAND_QUEUE_LENGTH);
        let handle = spawner.spawn_worker(move || {
            let start = GenomeManagerStart { initial_genome, connectome, unit_areas, brain_summary, genome_copies, state_signal, file_state_signal, saving_signal, load_steps };
            run_genome_manager::<FIQ>(cmd_responder, responders, start)
        }).unwrap(); // TODO actual error handling
        Ok((FeagiWorker::new(cmd_requester, handle), ()))
    }

    fn spawn_related_channel_pairs(&self) -> Self::RequiredChannelPairs {
        let (agent_req, agent_res) = AgentRequestCategory::spawn_alloc_requester_responser_pair(self.queue_lengths.agent_request_queue_length);
        let (burst_engine_req, burst_engine_res) = BurstEngineRequestCategory::spawn_alloc_requester_responser_pair(self.queue_lengths.burst_engine_request_queue_length);
        let (connectome_req, connectome_res) = ConnectomeRequestCategory::spawn_alloc_requester_responser_pair(self.queue_lengths.connectome_request_queue_length);
        let (cortical_area_req, cortical_area_res) = CorticalAreaRequestCategory::spawn_alloc_requester_responser_pair(self.queue_lengths.cortical_area_request_queue_length);
        let (cortical_mapping_req, cortical_mapping_res) = CorticalMappingRequestCategory::spawn_alloc_requester_responser_pair(self.queue_lengths.cortical_mapping_request_queue_length);
        let (genome_req, genome_res) = GenomeRequestCategory::spawn_alloc_requester_responser_pair(self.queue_lengths.genome_queue_length);
        let (modulator_req, modulator_res) = ModulatorRequestCategory::spawn_alloc_requester_responser_pair(self.queue_lengths.modulator_queue_length);
        let (morphology_req, morphology_res) = MorphologyRequestCategory::spawn_alloc_requester_responser_pair(self.queue_lengths.morphology_queue_length);
        let (region_req, region_res) = RegionRequestCategory::spawn_alloc_requester_responser_pair(self.queue_lengths.region_queue_length);

        let (evolution_req, evolution_res) = EvolutionRequestCategory::spawn_alloc_requester_responser_pair(self.queue_lengths.evolution_queue_length);
        let (feagi_genome_req, feagi_genome_res) = FeagiGenomeRequestCategory::spawn_alloc_requester_responser_pair(self.queue_lengths.feagi_genome_queue_length);
        let (neuroplasticity_req, neuroplasticity_res) = NeuroplasticityRequestCategory::spawn_alloc_requester_responser_pair(self.queue_lengths.neuroplasticity_queue_length);
        let (training_req, training_res) = TrainingRequestCategory::spawn_alloc_requester_responser_pair(self.queue_lengths.training_queue_length);
        let requesters = GenomeManagerRequesters {
            agent: agent_req,
            burst_engine: burst_engine_req,
            connectome: connectome_req,
            cortical_area: cortical_area_req,
            cortical_mapping: cortical_mapping_req,
            genome: genome_req,
            modulator: modulator_req,
            morphology: morphology_req,
            region: region_req,
            training: training_req,
            neuroplasticity: neuroplasticity_req,
            feagi_genome: feagi_genome_req,
            evolution: evolution_req,
        };
        let responders = GenomeManagerResponders {
            agent: agent_res,
            burst_engine: burst_engine_res,
            connectome: connectome_res,
            cortical_area: cortical_area_res,
            cortical_mapping: cortical_mapping_res,
            genome: genome_res,
            modulator: modulator_res,
            morphology: morphology_res,
            region: region_res,
            training: training_res,
            neuroplasticity: neuroplasticity_res,
            feagi_genome: feagi_genome_res,
            evolution: evolution_res,
        };
        (requesters, responders)
    }
}


#[derive(Debug, thiserror::Error)]
pub enum GenomeManagerWorkerBuilderError {
    #[error(transparent)]
    ThreadError(std::io::Error),
    #[error("The genome has no cortical areas, only brain regions. A brain needs at least one area")]
    GenomeWithoutCorticalAreas,
    #[error("Unknown Start Error")]
    UnknownError
}

impl From<std::io::Error> for GenomeManagerWorkerBuilderError {
    fn from(v: std::io::Error) -> Self {GenomeManagerWorkerBuilderError::ThreadError(v)}
}

/// How long the queue for each channel should be. Default values are probably fine at this time
pub struct WorkerChannelLengths {
    pub agent_request_queue_length: usize,
    pub burst_engine_request_queue_length: usize,
    pub connectome_request_queue_length: usize,
    pub cortical_area_request_queue_length: usize,
    pub cortical_mapping_request_queue_length: usize,
    pub genome_queue_length: usize,
    pub modulator_queue_length: usize,
    pub morphology_queue_length: usize,
    pub region_queue_length: usize,
    pub training_queue_length: usize,
    pub neuroplasticity_queue_length: usize,
    pub feagi_genome_queue_length: usize,
    pub evolution_queue_length: usize,
}

impl Default for WorkerChannelLengths {
    fn default() -> Self {
        Self {
            agent_request_queue_length: 8,
            burst_engine_request_queue_length: 8,
            connectome_request_queue_length: 8,
            cortical_area_request_queue_length: 8,
            cortical_mapping_request_queue_length: 8,
            genome_queue_length: 8,
            modulator_queue_length: 8,
            morphology_queue_length: 8,
            region_queue_length: 8,
            training_queue_length: 8,
            neuroplasticity_queue_length: 8,
            feagi_genome_queue_length: 8,
            evolution_queue_length: 8,
        }
    }
}
