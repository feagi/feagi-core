//! Answers the health check. Programs also use it to see whether FEAGI is alive, so it never waits long for the brain

use crate::runtimes::brain_server::agent_numbers::{AgentNumbers, AgentNumbersQuestion, AgentNumbersRequester};
use crate::runtimes::brain_server::circuit_size::circuit_size;
use crate::runtimes::brain_server::request_system::{AmalgamationPending, ReadHealthCheckFeagiRequestMessageResponse};
use core::future::poll_fn;
use core::task::Poll;
use core::time::Duration;
use crate::basis::parallelism::feagi_channel::request_response_channel::feagi_request_response_error::FeagiRequestResponseError;
use crate::feagi_genome::genome_worker::genome_server::brain_access::BrainAccess;
use crate::feagi_genome::genome_worker::genome_server::brain_summary::{
    BrainSummary, BrainSummaryQuestion, BrainSummaryRequester, DesignerGenomeState,
};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// How long a health check waits for the genome manager, which may be busy with an edit, and the worker that has the agents.
/// After that it answers with the last numbers it got
const MAX_WAIT_FOR_SUMMARY: Duration = Duration::from_millis(100);

/// The word of the old interface for where the genome is
#[derive(Clone, Copy, PartialEq, Eq)]
enum GenomeState {
    Loading,
    Loaded,
    /// A file is being written from a copy
    Saving,
    /// A load failed after the old brain was stopped, and there is no brain
    Error,
    /// The brain was reset, and there is none until one is loaded
    Missing,
}

fn genome_state(summary: &BrainSummary) -> GenomeState {
    match summary.access {
        BrainAccess::Checking | BrainAccess::Replacing => GenomeState::Loading,
        BrainAccess::NoBrain if summary.was_reset => GenomeState::Missing,
        BrainAccess::NoBrain => GenomeState::Error,
        BrainAccess::Running if summary.is_saving => GenomeState::Saving,
        BrainAccess::Running => GenomeState::Loaded,
    }
}

fn state_name(state: GenomeState) -> &'static str {
    match state {
        GenomeState::Loading => "loading",
        GenomeState::Loaded => "loaded",
        GenomeState::Saving => "saving",
        GenomeState::Error => "error",
        GenomeState::Missing => "missing",
    }
}

fn engine_state_name(summary: &BrainSummary) -> &'static str {
    match summary.engine {
        Some(DesignerGenomeState::Running) => "running",
        Some(DesignerGenomeState::Paused) => "paused",
        Some(DesignerGenomeState::WaitingOnNPU) => "waiting",
        // Before the first brain there is nothing to pause
        None if summary.brains_run == 0 && summary.access == BrainAccess::Replacing => "waiting",
        None => "paused",
    }
}

/// How many brains have run, not told while one replaces another, nor before the first
fn genome_num(summary: &BrainSummary) -> Option<i32> {
    let told = summary.access != BrainAccess::Replacing && (summary.brains_run > 0 || summary.access == BrainAccess::NoBrain);
    // The old reply has it as i32
    told.then_some(i32::try_from(summary.brains_run).unwrap_or(i32::MAX))
}

/// Asks the genome manager for the numbers of the health check, and keeps the last ones
pub(crate) struct HealthReporter {
    requester: BrainSummaryRequester,
    newest: Option<BrainSummary>,
    genome_manager_is_gone: bool,
    agents: AgentNumbersRequester,
    newest_agent_numbers: Option<AgentNumbers>,
    /// Tells programs that FEAGI was started again, and since when it runs
    started_at: SystemTime,
}

impl HealthReporter {
    pub(crate) fn new(requester: BrainSummaryRequester, agents: AgentNumbersRequester, started_at: SystemTime) -> Self {
        Self {
            requester,
            newest: None,
            genome_manager_is_gone: false,
            agents,
            newest_agent_numbers: None,
            started_at,
        }
    }

    pub(crate) async fn report(&mut self) -> ReadHealthCheckFeagiRequestMessageResponse {
        self.refresh().await;
        // A genome manager that is gone, or one that never answered
        let summary = self.newest.as_ref().filter(|_| !self.genome_manager_is_gone);
        let state = match summary {
            _ if self.genome_manager_is_gone => GenomeState::Error,
            None => GenomeState::Loading,
            Some(summary) => genome_state(&summary),
        };
        let brain = summary.and_then(|summary| summary.brain);
        let is_loaded = brain.is_some();
        let agents = self.newest_agent_numbers.filter(|_| is_loaded);
        ReadHealthCheckFeagiRequestMessageResponse {
            protocol: "zenoh".to_string(),
            burst_engine: brain.is_some_and(|brain| brain.burst_engine_answers),
            connected_agents: agents.map(|agents| i32::try_from(agents.connected).unwrap_or(i32::MAX)),
            influxdb_availability: false,
            neuron_count_max: 0,
            synapse_count_max: 0,
            latest_changes_saved_externally: false,
            genome_availability: is_loaded,
            genome_validity: is_loaded.then_some(true),
            brain_readiness: is_loaded,
            genome_loading: state == GenomeState::Loading,
            genome_state: state_name(state).to_string(),
            engine_state: summary.map(|summary| engine_state_name(&summary).to_string()),
            feagi_session: Some(since_epoch(self.started_at).as_millis() as i64),
            fitness: None,
            cortical_area_count: brain.map(|brain| i32::try_from(brain.cortical_areas).unwrap_or(i32::MAX)),
            neuron_count: brain.map(|brain| to_i64(brain.neurons)),
            memory_neuron_count: None,
            regular_neuron_count: None,
            synapse_count: brain.and_then(|brain| brain.synapses).map(to_i64),
            estimated_brain_size_in_MB: None,
            genome_num: summary.and_then(|summary| genome_num(&summary)),
            genome_timestamp: brain.map(|brain| to_i64(since_epoch(brain.genome_loaded_at).as_secs())),
            simulation_timestep: brain.map(|brain| brain.simulation_timestep.as_secs_f64()),
            memory_area_stats: None,
            amalgamation_pending: summary.and_then(|summary| summary.amalgamation_pending.as_ref()).map(|waiting| AmalgamationPending {
                amalgamation_id: waiting.amalgamation_id.clone(),
                genome_title: waiting.genome_title.clone(),
                circuit_size: circuit_size(&waiting.port_sizes).map(|size| u32::try_from(size).unwrap_or(0)),
            }),
            brain_regions_hash: brain.map(|brain| brain.change_hashes.brain_regions),
            cortical_areas_hash: brain.map(|brain| brain.change_hashes.cortical_areas),
            brain_geometry_hash: brain.map(|brain| brain.change_hashes.brain_geometry),
            morphologies_hash: brain.map(|brain| brain.change_hashes.morphologies),
            cortical_mappings_hash: brain.map(|brain| brain.change_hashes.cortical_mappings),
            agent_data_hash: agents.map(|agents| agents.hash),
            brain_regions_root: brain.map(|brain| brain.root_region.to_uuid_string()),
            fatigue: None,
        }
    }

    /// Gets new numbers, unless they take too long
    async fn refresh(&mut self) {
        // An answer to an earlier check that gave up is as old as that check
        self.take_answer();
        self.take_agent_numbers();
        match self.requester.try_start_request(BrainSummaryQuestion) {
            // Still open from an earlier check. Its answer is made now, once the genome manager gets to it
            Ok(()) | Err(FeagiRequestResponseError::RequestAlreadyOpen) => {}
            Err(_) => {
                self.genome_manager_is_gone = true;
                return;
            }
        }
        // The same for the agents. Once nobody can be asked, there is no number
        let asked = self.agents.try_start_request(AgentNumbersQuestion);
        if !matches!(asked, Ok(()) | Err(FeagiRequestResponseError::RequestAlreadyOpen)) {
            self.newest_agent_numbers = None;
        }
        let mut waits_for_agents = matches!(asked, Ok(()) | Err(FeagiRequestResponseError::RequestAlreadyOpen));
        let mut waits_for_genome = true;
        let start = Instant::now();
        poll_fn(|context| {
            waits_for_genome = waits_for_genome && !self.take_answer() && !self.genome_manager_is_gone;
            waits_for_agents = waits_for_agents && !self.take_agent_numbers();
            if !(waits_for_genome || waits_for_agents) || start.elapsed() >= MAX_WAIT_FOR_SUMMARY {
                return Poll::Ready(());
            }
            // Looking for a reply wakes nobody, and during a stop this worker sleeps until woken, so ask to be polled again
            context.waker().wake_by_ref();
            Poll::Pending
        })
        .await;
    }

    /// Whether there is nothing more to wait for
    fn take_agent_numbers(&mut self) -> bool {
        match self.agents.try_take_reply() {
            Ok(None) => false,
            Ok(Some(numbers)) => {
                self.newest_agent_numbers = Some(numbers);
                true
            }
            Err(_) => {
                self.newest_agent_numbers = None;
                true
            }
        }
    }

    /// Whether there was an answer
    fn take_answer(&mut self) -> bool {
        match self.requester.try_take_reply() {
            Ok(None) => false,
            Ok(Some(summary)) => {
                self.newest = Some(summary);
                true
            }
            Err(_) => {
                self.genome_manager_is_gone = true;
                false
            }
        }
    }
}

fn since_epoch(time: SystemTime) -> Duration {
    // Only fails for a clock set before 1970
    time.duration_since(UNIX_EPOCH).unwrap_or_default()
}

fn to_i64(number: u64) -> i64 {
    i64::try_from(number).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtimes::brain_server::agent_numbers::create_agent_numbers_channels;
    use crate::basis::parallelism::block_on_thread;
    use crate::feagi_genome::basis::brain_region::BrainRegionID;
    use crate::feagi_genome::genome_worker::genome_server::brain_summary::{create_brain_summary_channels, BrainNumbers};
    use crate::feagi_genome::genome_worker::genome_server::change_hashes::ChangeHashes;

    fn summary_with(cortical_areas: u64) -> BrainSummary {
        let brain = BrainNumbers {
            cortical_areas,
            neurons: 12,
            synapses: Some(34),
            simulation_timestep: Duration::from_millis(20),
            burst_engine_answers: true,
            genome_loaded_at: UNIX_EPOCH + Duration::from_secs(56),
            root_region: BrainRegionID::new_now(),
            change_hashes: ChangeHashes::default(),
        };
        BrainSummary {
            access: BrainAccess::Running,
            is_saving: false,
            engine: Some(DesignerGenomeState::Running),
            brains_run: 1,
            was_reset: false,
            brain: Some(brain),
            amalgamation_pending: None,
        }
    }

    #[test]
    fn says_loading_until_the_genome_manager_answers_then_keeps_the_last_numbers_while_it_is_busy() {
        let (requester, responder) = create_brain_summary_channels();
        let (agents, _) = create_agent_numbers_channels();
        let mut health = HealthReporter::new(requester, agents, SystemTime::now());

        let start = Instant::now();
        let report = block_on_thread(health.report());
        assert!(start.elapsed() < MAX_WAIT_FOR_SUMMARY * 10, "waited {:?}", start.elapsed());
        assert_eq!((report.genome_state.as_str(), report.genome_loading), ("loading", true));
        assert_eq!(
            (report.genome_availability, report.brain_readiness, report.burst_engine),
            (false, false, false)
        );
        assert_eq!(
            (report.cortical_area_count, report.genome_num, report.simulation_timestep),
            (None, None, None)
        );
        let session = report.feagi_session;

        // The answer to the check that gave up counts as none for the next check, which asks again
        block_on_thread(responder.try_process_next(async |_| summary_with(3))).unwrap();
        let report = block_on_thread(health.report());
        assert_eq!((report.genome_state.as_str(), report.genome_loading), ("loaded", false));
        assert_eq!(
            (report.genome_availability, report.brain_readiness, report.burst_engine),
            (true, true, true)
        );
        assert_eq!(
            (report.cortical_area_count, report.neuron_count, report.synapse_count),
            (Some(3), Some(12), Some(34))
        );
        assert_eq!((report.simulation_timestep, report.genome_timestamp), (Some(0.02), Some(56)));
        assert_eq!(report.feagi_session, session);

        block_on_thread(responder.try_process_next(async |_| summary_with(4))).unwrap();
        assert_eq!(block_on_thread(health.report()).cortical_area_count, Some(4));
    }

    #[test]
    fn says_the_words_of_the_old_interface() {
        use BrainAccess::{Checking, NoBrain, Replacing, Running};
        use DesignerGenomeState::{Paused, WaitingOnNPU};
        for (access, is_saving, engine, brains_run, words) in [
            (Replacing, false, None, 0, ("loading", "waiting", None)),
            (Replacing, false, None, 1, ("loading", "paused", None)),
            (Checking, false, Some(Paused), 1, ("loading", "paused", Some(1))),
            (Running, false, Some(WaitingOnNPU), 1, ("loaded", "waiting", Some(1))),
            (Running, true, Some(Paused), 2, ("saving", "paused", Some(2))),
            (NoBrain, false, None, 0, ("error", "paused", Some(0))),
            (NoBrain, false, None, 3, ("error", "paused", Some(3))),
        ] {
            let summary = BrainSummary { access, is_saving, engine, brains_run, was_reset: false, brain: None, amalgamation_pending: None };
            let said = (state_name(genome_state(&summary)), engine_state_name(&summary), genome_num(&summary));
            assert_eq!(said, words, "{access:?} {is_saving} {brains_run}");
        }
    }

    #[test]
    fn gives_no_number_of_agents_once_nobody_can_be_asked() {
        let (requester, responder) = create_brain_summary_channels();
        let (agents, agent_responder) = create_agent_numbers_channels();
        let mut health = HealthReporter::new(requester, agents, SystemTime::now());
        block_on_thread(health.report());
        block_on_thread(responder.try_process_next(async |_| summary_with(1))).unwrap();
        block_on_thread(agent_responder.try_process_next(async |_| AgentNumbers { connected: 2, hash: 7 })).unwrap();
        assert_eq!(block_on_thread(health.report()).connected_agents, Some(2));
        drop(agent_responder);
        let report = block_on_thread(health.report());
        assert_eq!((report.connected_agents, report.agent_data_hash), (None, None));
    }

    #[test]
    fn says_error_once_the_genome_manager_is_gone() {
        let (requester, responder) = create_brain_summary_channels();
        let (agents, _) = create_agent_numbers_channels();
        let mut health = HealthReporter::new(requester, agents, SystemTime::now());
        drop(responder);
        let report = block_on_thread(health.report());
        assert_eq!((report.genome_state.as_str(), report.genome_loading), ("error", false));
        assert_eq!(
            (report.genome_availability, report.brain_readiness, report.burst_engine),
            (false, false, false)
        );
        assert_eq!(report.genome_validity, None);
    }
}
