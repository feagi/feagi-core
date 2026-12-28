//! The size and state of the running brain in one small answer, for whatever reports on the health of FEAGI. Not a request
//! category, as programs outside read it as part of the health check

use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome::AmalgamationPendingSummary;
use crate::feagi_genome::basis::brain_region::BrainRegionID;
use crate::feagi_genome::data::genomes::designer::GenomeDesigner;
use crate::feagi_genome::genome_worker::genome_server::brain_access::BrainAccess;
use crate::feagi_genome::genome_worker::genome_server::burst_metrics::BurstMetricsAsker;
use crate::feagi_genome::genome_worker::genome_server::change_hashes::ChangeHashes;
use crate::feagi_genome::genome_worker::genome_server::response_processing::cortical_area::neuron_count_of;
use core::time::Duration;
// The module of the designer is private, and the summary carries its state
pub use crate::feagi_genome::data::genomes::designer::DesignerGenomeState;
use crate::basis::parallelism::feagi_channel::recycling::Recyclable;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::{
    FeagiRequestResponseChannelsAllocBackend, FeagiRequesterAlloc, FeagiResponderAlloc,
};
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::time::SystemTime;

/// How many questions can wait. Whoever asks has one open at a time
const CHANNEL_SLOTS: usize = 1;

/// Asks for the `BrainSummary`
#[derive(Debug, Clone, Copy, Default)]
pub struct BrainSummaryQuestion;

/// Answered in every state
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrainSummary {
    pub access: BrainAccess,
    /// A genome file is being written from a copy
    pub is_saving: bool,
    /// What the genome manager last told the engine to do, none without a brain
    pub engine: Option<DesignerGenomeState>,
    /// How many brains have run since the start
    pub brains_run: u32,
    /// Without a brain: whether it was reset, and not lost to a load that failed
    pub was_reset: bool,
    /// None without a brain
    pub brain: Option<BrainNumbers>,
    /// The block that waits to be added
    pub amalgamation_pending: Option<AmalgamationPendingSummary>,
}

/// The size and state of a brain. The counts are totals over all areas, so u64 at every index level
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrainNumbers {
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
            access: BrainAccess::Replacing,
            is_saving: false,
            engine: None,
            brains_run: 0,
            was_reset: false,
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
pub(in crate::feagi_genome) async fn answer_brain_summary(responder: &BrainSummaryResponder, summary: impl FnOnce() -> BrainSummary) -> bool {
    responder.try_process_next(async |_question| summary()).await.is_ok()
}

/// The numbers of the brain that runs
pub(in crate::feagi_genome) fn brain_numbers<FIQ: FeagiIndexQuantization>(
    genome: &GenomeDesigner<FIQ>,
    burst_metrics: &BurstMetricsAsker<FIQ>,
    genome_loaded_at: SystemTime,
) -> BrainNumbers {
    BrainNumbers {
        cortical_areas: genome.get_cortical_areas().len() as u64,
        neurons: genome.get_cortical_areas().values().map(|(area, _)| neuron_count_of(area)).sum(),
        synapses: genome.knows_learned_synapse_counts().then(|| genome.total_synapse_count()),
        simulation_timestep: genome.get_target_frequency().duration_between_ticks(),
        burst_engine_answers: burst_metrics.engine_answers(),
        genome_loaded_at,
        root_region: *genome.get_root_brain_region_id(),
        change_hashes: ChangeHashes::of(genome),
    }
}
