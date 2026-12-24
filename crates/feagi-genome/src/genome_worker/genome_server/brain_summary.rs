//! The size and state of the running brain in one small answer, for whatever reports on the health of FEAGI. Not a request
//! category, as programs outside read it as part of the health check

use crate::basis::brain_region::BrainRegionID;
use crate::data::genomes::designer::GenomeDesigner;
use crate::genome_worker::genome_server::burst_metrics::BurstMetricsAsker;
use crate::genome_worker::genome_server::change_hashes::ChangeHashes;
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

/// Only answered once the genome is loaded
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrainSummary {
    pub cortical_areas: u64,
    /// Counted as `connectome/stats` does
    pub neurons: u64,
    /// Counted as `connectome/synapse_count` does, with the learned ones as the engine last gave them. None until it first has
    pub synapses: Option<u64>,
    /// Between two bursts, as asked for and not as measured
    pub simulation_timestep: Duration,
    /// Also true while the bursts are paused
    pub burst_engine_answers: bool,
    pub genome_loaded_at: SystemTime,
    /// Only `None` in a slot that was never written
    pub root_region: Option<BrainRegionID>,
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
            cortical_areas: 0,
            neurons: 0,
            synapses: None,
            simulation_timestep: Duration::ZERO,
            burst_engine_answers: false,
            genome_loaded_at: SystemTime::UNIX_EPOCH,
            root_region: None,
            change_hashes: ChangeHashes::default(),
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
pub(crate) async fn answer_brain_summary<FIQ: FeagiIndexQuantization>(
    responder: &BrainSummaryResponder,
    genome: &GenomeDesigner<FIQ>,
    burst_metrics: &BurstMetricsAsker<FIQ>,
    genome_loaded_at: SystemTime,
) -> bool {
    responder
        .try_process_next(async |_question| BrainSummary {
            cortical_areas: genome.get_cortical_areas().len() as u64,
            neurons: genome.get_cortical_areas().values().map(|(area, _)| neuron_count_of(area)).sum(),
            synapses: genome.knows_learned_synapse_counts().then(|| genome.total_synapse_count()),
            simulation_timestep: genome.get_target_frequency().duration_between_ticks(),
            burst_engine_answers: burst_metrics.engine_answers(),
            genome_loaded_at,
            root_region: Some(*genome.get_root_brain_region_id()),
            change_hashes: ChangeHashes::of(genome),
        })
        .await
        .is_ok()
}
