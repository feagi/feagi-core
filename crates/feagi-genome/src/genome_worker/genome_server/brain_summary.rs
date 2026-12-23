//! The size and state of the running brain in one small answer, for whatever reports on the health of FEAGI. Not a request
//! category, as programs outside read it as part of the health check

use crate::basis::brain_region::BrainRegionID;
use crate::data::genomes::designer::GenomeDesigner;
use crate::genome_worker::genome_server::burst_metrics::BurstMetricsAsker;
use crate::genome_worker::genome_server::change_hashes::ChangeHashes;
use crate::genome_worker::genome_server::requests::categories::genome::AmalgamationPendingSummary;
use crate::genome_worker::genome_server::response_processing::cortical_area::neuron_count_of;
use core::time::Duration;
use feagi_basis::parallelism::feagi_channel::recycling::Recyclable;
use feagi_basis::parallelism::feagi_channel::request_response_channel::dynamic::{
    FeagiRequestResponseChannelsAllocBackend, FeagiRequesterAlloc, FeagiResponderAlloc,
};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::time::SystemTime;

/// How many questions can wait. Whoever asks has one open at a time
const CHANNEL_SLOTS: usize = 1;

/// Asks for the `BrainSummary`
#[derive(Debug, Clone, Copy, Default)]
pub struct BrainSummaryQuestion;

/// Where the genome is, by the names of the old interface
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GenomeState {
    Loading,
    Loaded,
    /// A file is being written from a copy
    Saving,
    /// A load failed after the old brain was stopped, and there is no brain
    Error,
}

/// What the engine does, as far as the genome manager was told
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineState {
    Waiting,
    Running,
    Paused,
}

/// Answered in every state
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrainSummary {
    pub genome_state: GenomeState,
    pub engine_state: EngineState,
    /// How many brains have run since the start. None while the first one is built, and while one is replaced
    pub genome_num: Option<i32>,
    /// None without a brain
    pub brain: Option<BrainNumbers>,
    /// The block that waits to be placed
    pub amalgamation_pending: Option<AmalgamationPendingSummary>,
}

/// The size and state of a brain. The counts are totals over all areas, so u64 at every index level
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrainNumbers {
    pub cortical_areas: u64,
    /// Counted as `connectome/stats` does
    pub neurons: u64,
    /// Counted as `connectome/synapse_count` does
    pub synapses: u64,
    /// Between two bursts, as asked for and not as measured
    pub simulation_timestep: Duration,
    /// Also true while the bursts are paused
    pub burst_engine_answers: bool,
    pub genome_loaded_at: SystemTime,
    pub root_region: BrainRegionID,
    pub change_hashes: ChangeHashes,
}

impl Recyclable for BrainSummaryQuestion {
    fn new_for_recycler() -> Self {
        Self
    }
}

impl Recyclable for BrainSummary {
    fn new_for_recycler() -> Self {
        Self {
            genome_state: GenomeState::Loading,
            engine_state: EngineState::Waiting,
            genome_num: None,
            brain: None,
            amalgamation_pending: None,
        }
    }
}

pub type BrainSummaryRequester = FeagiRequesterAlloc<BrainSummaryQuestion, BrainSummary>;

/// Held by the genome manager
pub type BrainSummaryResponder = FeagiResponderAlloc<BrainSummaryQuestion, BrainSummary>;

pub fn create_brain_summary_channels() -> (BrainSummaryRequester, BrainSummaryResponder) {
    FeagiRequestResponseChannelsAllocBackend::create_channels(CHANNEL_SLOTS)
}

/// Answers the next question, if there is one. Returns whether one was answered
pub(crate) async fn answer_brain_summary(responder: &BrainSummaryResponder, summary: impl FnOnce() -> BrainSummary) -> bool {
    responder.try_process_next(async |_question| summary()).await.is_ok()
}

/// The numbers of the brain that runs
pub(crate) fn brain_numbers<FIQ: FeagiIndexQuantization>(
    genome: &GenomeDesigner<FIQ>,
    burst_metrics: &BurstMetricsAsker<FIQ>,
    genome_loaded_at: SystemTime,
) -> BrainNumbers {
    BrainNumbers {
        cortical_areas: genome.get_cortical_areas().len() as u64,
        neurons: genome.get_cortical_areas().values().map(|(area, _)| neuron_count_of(area)).sum(),
        synapses: genome.total_synapse_count(),
        simulation_timestep: genome.get_target_frequency().duration_between_ticks(),
        burst_engine_answers: burst_metrics.engine_answers(),
        genome_loaded_at,
        root_region: *genome.get_root_brain_region_id(),
        change_hashes: ChangeHashes::of(genome),
    }
}
