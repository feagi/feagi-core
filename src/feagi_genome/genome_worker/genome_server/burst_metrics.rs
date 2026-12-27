//! Burst engine metrics asked for ahead of time: one query is always under way, so reads never wait for a burst.

use core::time::Duration;
use crate::basis::parallelism::feagi_channel::base_channels::base_errors::FeagiChannelTransmitError;
use crate::basis::parallelism::feagi_channel::request_response_channel::feagi_request_response_error::FeagiRequestResponseError;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::{ConnectomeEditQueryMetrics, ConnectomeEditResultantEnum};
use crate::feagi_connectome::connectome_burst::burst_basis::metrics::BurstEngineMetrics;
use crate::feagi_connectome::connectome_burst::burst_basis::multi_engine::SingleEngineIndexing;
use crate::feagi_connectome::connectome_burst::worker_commands::{ConnectomeRequester, NeuralProcessingUnitRequest, NeuralProcessingUnitResultant};
use std::time::Instant;

/// A pass of the genome manager that starts more than this after the one before it was busy itself. Longer than
/// the coarsest sleep of a desktop system, so a normal pass never counts as busy
const BUSY_PASS: Duration = Duration::from_millis(20);

/// How long a query may stay open before the engine counts as not answering. The watchdog of the old core waits
/// as long. Two burst periods if those are longer
const SILENCE_LIMIT: Duration = Duration::from_secs(15);

/// The longest burst requests are held back for, whatever the burst period
const LONGEST_HOLD: Duration = Duration::from_secs(1);

/// How many burst periods a hold after a busy stretch lasts at most
const HOLD_PERIODS: u32 = 2;

/// Keeps one `QueryMetrics` open on the connectome channel, and the newest reply to it
pub(in crate::feagi_genome) struct BurstMetricsAsker<FIQ: FeagiIndexQuantization> {
    /// Only asks for metrics. It must never be used for anything else, as `make_request` would wait for a reply
    requester: ConnectomeRequester<FIQ, SingleEngineIndexing>,
    /// The newest reply, or `None` until there was one
    newest: Option<BurstEngineMetrics>,
    /// When the open query was sent, or last counted as sent after a busy stretch. `None` if none is open
    open_since: Option<Instant>,
    previous_call: Option<Instant>,
    /// Burst requests wait until this, or until the next reply
    held_until: Option<Instant>,
    /// The engine did not answer, or its connectome channel is gone. Ends with the next reply
    stopped_answering: bool,
}

impl<FIQ: FeagiIndexQuantization> BurstMetricsAsker<FIQ> {
    /// `requester` is used for nothing else
    pub(in crate::feagi_genome) fn new(requester: ConnectomeRequester<FIQ, SingleEngineIndexing>) -> Self {
        Self { requester, newest: None, open_since: None, previous_call: None, held_until: None, stopped_answering: false }
    }

    /// The newest reply of the engine, or `None` before the first
    pub(in crate::feagi_genome) fn newest(&self) -> Option<&BurstEngineMetrics> {
        self.newest.as_ref()
    }

    /// Whether there was a reply and the engine has not stopped answering
    pub(in crate::feagi_genome) fn engine_answers(&self) -> bool {
        self.newest.is_some() && !self.stopped_answering
    }

    /// Whether burst requests wait for a newer reply
    pub(in crate::feagi_genome) fn holds_burst_requests(&self) -> bool {
        self.held_until.is_some()
    }

    /// Call once at the start of each pass of the genome manager. Never waits. `now` is passed in so tests choose it
    pub(in crate::feagi_genome) fn look(&mut self, now: Instant, burst_period: Duration) {
        let previous_call = self.previous_call.replace(now);
        let first_call = previous_call.is_none();
        let was_busy = previous_call.is_some_and(|previous| now.saturating_duration_since(previous) > BUSY_PASS);

        if first_call {
            self.held_until = Some(now + LONGEST_HOLD);
        }

        // 1. The reply
        match self.requester.try_take_reply() {
            Ok(None) => {}
            Ok(Some(NeuralProcessingUnitResultant::ConnectomeEdit(_, Ok(ConnectomeEditResultantEnum::QueryMetrics(metrics))))) => {
                self.newest = Some(metrics.0);
                self.stopped_answering = false;
                self.open_since = None;
                if self.held_until.take().is_none() && was_busy {
                    // The query is as old as the busy stretch, so the next reply is a fresh one
                    self.held_until = Some(now + (burst_period * HOLD_PERIODS).min(LONGEST_HOLD));
                }
            }
            Ok(Some(_)) | Err(_) => self.stop_answering(),
        }

        // 2. No reply
        if let Some(open_since) = self.open_since {
            if was_busy {
                // The genome manager was not looking, so the silence is not the engine's
                self.open_since = Some(now);
            } else if now.saturating_duration_since(open_since) > SILENCE_LIMIT.max(burst_period * HOLD_PERIODS) {
                self.stop_answering();
            }
        }

        // 3. Keep one query open
        if self.open_since.is_none() {
            let query = NeuralProcessingUnitRequest::ConnectomeEdit(SingleEngineIndexing, ConnectomeEditQueryMetrics.into());
            match self.requester.try_start_request(query) {
                Ok(()) => self.open_since = Some(now),
                // Tries again on the next pass
                Err(FeagiRequestResponseError::RequestNotSent(FeagiChannelTransmitError::ChannelFull)) => {}
                Err(FeagiRequestResponseError::RequestNotSent(_)) => self.stop_answering(),
                Err(_) => {}
            }
        }

        if self.held_until.is_some_and(|held_until| now >= held_until) {
            self.held_until = None;
        }
    }

    /// Nothing is held while the engine does not answer, as nothing would end the hold but the time
    fn stop_answering(&mut self) {
        self.stopped_answering = true;
        self.open_since = None;
        self.held_until = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::basis::parallelism::block_on_thread;
    use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::{FeagiRequestResponseChannelsAllocBackend, FeagiResponderAlloc};
    use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
    use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditResultantQueryMetrics;

    type FIQ = FeagiIndexQuantizationStandard;
    type Request = NeuralProcessingUnitRequest<FIQ, SingleEngineIndexing>;
    type Resultant = NeuralProcessingUnitResultant<FIQ, SingleEngineIndexing>;
    type Responder = FeagiResponderAlloc<Request, Resultant>;

    const PERIOD: Duration = Duration::from_millis(10);
    /// Calls closer together than a busy pass
    const STEP: Duration = Duration::from_millis(10);

    fn setup() -> (BurstMetricsAsker<FIQ>, Responder, Instant) {
        let (requester, responder) = FeagiRequestResponseChannelsAllocBackend::create_channels(1);
        (BurstMetricsAsker::new(requester), responder, Instant::now())
    }

    fn metrics_with(bursts: u32) -> BurstEngineMetrics {
        BurstEngineMetrics { bursts, ..Default::default() }
    }

    /// Answers the open query
    fn answer(responder: &Responder, bursts: u32) {
        let answered = block_on_thread(responder.try_process_next(async |_request| {
            Resultant::ConnectomeEdit(SingleEngineIndexing, Ok(ConnectomeEditResultantQueryMetrics(metrics_with(bursts)).into()))
        }));
        assert!(answered.is_ok(), "no query was open");
    }

    /// Calls `look` every `STEP` from `from` up to and including `to`, with no reply
    fn walk(asker: &mut BurstMetricsAsker<FIQ>, from: Instant, to: Instant, period: Duration) {
        let mut now = from;
        while now <= to {
            asker.look(now, period);
            now += STEP;
        }
    }

    /// A first reply, so the asker has numbers and nothing is held. Returns the time of the last call
    fn after_first_reply(asker: &mut BurstMetricsAsker<FIQ>, responder: &Responder, t0: Instant) -> Instant {
        asker.look(t0, PERIOD);
        answer(responder, 7);
        let now = t0 + STEP;
        asker.look(now, PERIOD);
        assert!(asker.engine_answers() && !asker.holds_burst_requests());
        now
    }

    #[test]
    fn first_reply_ends_the_hold_and_the_numbers_are_the_newest() {
        let (mut asker, responder, t0) = setup();
        asker.look(t0, PERIOD);
        assert!(asker.holds_burst_requests() && !asker.engine_answers() && asker.newest().is_none());
        answer(&responder, 7);
        asker.look(t0 + STEP, PERIOD);
        assert!(!asker.holds_burst_requests() && asker.engine_answers());
        assert_eq!(asker.newest().unwrap().bursts, 7);
        // A new query is open at once, and its reply replaces the numbers
        answer(&responder, 8);
        asker.look(t0 + 2 * STEP, PERIOD);
        assert_eq!(asker.newest().unwrap().bursts, 8);
    }

    #[test]
    fn first_reply_never_comes_so_the_hold_lasts_one_second() {
        let (mut asker, _responder, t0) = setup();
        walk(&mut asker, t0, t0 + Duration::from_millis(990), PERIOD);
        assert!(asker.holds_burst_requests());
        asker.look(t0 + Duration::from_secs(1), PERIOD);
        assert!(!asker.holds_burst_requests());
        // Answered at once from here on, with zeros and not active
        assert!(!asker.engine_answers() && asker.newest().is_none());
    }

    #[test]
    fn a_reply_after_a_busy_stretch_holds_requests_for_two_periods() {
        let (mut asker, responder, t0) = setup();
        let now = after_first_reply(&mut asker, &responder, t0);
        // The genome manager was busy for 100 ms, and the reply is there when it looks again
        answer(&responder, 9);
        let busy_end = now + Duration::from_millis(100);
        asker.look(busy_end, PERIOD);
        assert_eq!(asker.newest().unwrap().bursts, 9);
        assert!(asker.holds_burst_requests());
        asker.look(busy_end + Duration::from_millis(10), PERIOD);
        assert!(asker.holds_burst_requests());
        asker.look(busy_end + Duration::from_millis(20), PERIOD);
        assert!(!asker.holds_burst_requests(), "two periods were over");
    }

    #[test]
    fn a_hold_never_lasts_more_than_one_second() {
        let (mut asker, responder, t0) = setup();
        let now = after_first_reply(&mut asker, &responder, t0);
        answer(&responder, 9);
        let busy_end = now + Duration::from_millis(100);
        let slow_period = Duration::from_secs(2);
        asker.look(busy_end, slow_period);
        walk(&mut asker, busy_end + STEP, busy_end + Duration::from_millis(990), slow_period);
        assert!(asker.holds_burst_requests());
        asker.look(busy_end + Duration::from_secs(1), slow_period);
        assert!(!asker.holds_burst_requests());
    }

    #[test]
    fn a_reply_during_a_hold_ends_it_even_if_it_is_old_itself() {
        let (mut asker, responder, t0) = setup();
        let now = after_first_reply(&mut asker, &responder, t0);
        answer(&responder, 9);
        let busy_end = now + Duration::from_millis(100);
        let period = Duration::from_millis(100);
        asker.look(busy_end, period);
        assert!(asker.holds_burst_requests());
        // Busy again, and the reply arrives after it
        answer(&responder, 10);
        asker.look(busy_end + Duration::from_millis(50), period);
        assert_eq!(asker.newest().unwrap().bursts, 10);
        assert!(!asker.holds_burst_requests(), "a busy genome manager must not starve the requests");
    }

    #[test]
    fn after_a_hold_ran_out_requests_are_answered_at_once_until_a_reply_comes() {
        let (mut asker, responder, t0) = setup();
        let now = after_first_reply(&mut asker, &responder, t0);
        answer(&responder, 9);
        let busy_end = now + Duration::from_millis(100);
        asker.look(busy_end, PERIOD);
        assert!(asker.holds_burst_requests());
        // No reply to the query sent after the busy stretch
        let mut later = busy_end + Duration::from_millis(20);
        while later < busy_end + Duration::from_millis(300) {
            asker.look(later, PERIOD);
            assert!(!asker.holds_burst_requests());
            later += STEP;
        }
    }

    #[test]
    fn a_slow_engine_is_never_held() {
        let (mut asker, responder, t0) = setup();
        let mut now = after_first_reply(&mut asker, &responder, t0);
        // Bursts of 300 ms: the genome manager looks every 10 ms, and a reply comes every 300 ms
        for round in 0..5 {
            let round_end = now + Duration::from_millis(300);
            while now < round_end {
                now += STEP;
                asker.look(now, Duration::from_millis(100));
                assert!(!asker.holds_burst_requests(), "round {round}");
            }
            answer(&responder, 20 + round);
            now += STEP;
            asker.look(now, Duration::from_millis(100));
            assert!(!asker.holds_burst_requests(), "round {round}");
            assert_eq!(asker.newest().unwrap().bursts, 20 + round);
        }
    }

    #[test]
    fn the_engine_stops_answering_after_fifteen_seconds_without_a_reply() {
        let (mut asker, responder, t0) = setup();
        let now = after_first_reply(&mut asker, &responder, t0);
        walk(&mut asker, now + STEP, now + SILENCE_LIMIT, PERIOD);
        assert!(asker.engine_answers(), "15 seconds are not more than 15 seconds");
        asker.look(now + SILENCE_LIMIT + STEP, PERIOD);
        assert!(!asker.engine_answers());
        // The last numbers stay
        assert_eq!(asker.newest().unwrap().bursts, 7);
    }

    #[test]
    fn the_fifteen_seconds_start_again_after_a_busy_stretch() {
        let (mut asker, responder, t0) = setup();
        let now = after_first_reply(&mut asker, &responder, t0);
        let ten_seconds = now + Duration::from_secs(10);
        walk(&mut asker, now + STEP, ten_seconds, PERIOD);
        // The genome manager was busy for a second
        let busy_end = ten_seconds + Duration::from_secs(1);
        asker.look(busy_end, PERIOD);
        // 14.9 seconds after that is within the new 15 seconds, though 25.9 after the query was sent
        walk(&mut asker, busy_end + STEP, busy_end + Duration::from_millis(14_900), PERIOD);
        assert!(asker.engine_answers());
        walk(&mut asker, busy_end + Duration::from_millis(14_910), busy_end + Duration::from_millis(15_100), PERIOD);
        assert!(!asker.engine_answers());
    }

    #[test]
    fn the_silence_limit_is_two_periods_if_those_are_longer() {
        let (mut asker, responder, t0) = setup();
        let period = Duration::from_secs(10);
        asker.look(t0, period);
        answer(&responder, 7);
        let now = t0 + STEP;
        asker.look(now, period);
        // Calls 15 ms apart, so none is busy
        let step = Duration::from_millis(15);
        let mut at = now;
        while at + step <= now + Duration::from_secs(20) {
            at += step;
            asker.look(at, period);
            assert!(asker.engine_answers(), "stopped after {:?}", at - now);
        }
        asker.look(now + Duration::from_secs(20) + step, period);
        assert!(!asker.engine_answers());
    }

    #[test]
    fn a_reply_after_a_stop_makes_the_engine_answer_again() {
        let (mut asker, responder, t0) = setup();
        let now = after_first_reply(&mut asker, &responder, t0);
        walk(&mut asker, now + STEP, now + SILENCE_LIMIT + STEP, PERIOD);
        assert!(!asker.engine_answers());
        assert!(!asker.holds_burst_requests());
        // The engine was only slow, and answers the query that stayed open
        answer(&responder, 99);
        asker.look(now + SILENCE_LIMIT + 2 * STEP, PERIOD);
        assert!(asker.engine_answers());
        assert_eq!(asker.newest().unwrap().bursts, 99);
    }

    #[test]
    fn a_reply_that_is_not_metrics_stops_it_at_once() {
        let (mut asker, responder, t0) = setup();
        let now = after_first_reply(&mut asker, &responder, t0);
        assert!(block_on_thread(responder.try_process_next(async |_request| Resultant::Nothing)).is_ok());
        asker.look(now + STEP, PERIOD);
        assert!(!asker.engine_answers());
        assert!(!asker.holds_burst_requests());
    }

    #[test]
    fn a_closed_channel_stops_it_at_once_and_nothing_is_held() {
        let (mut asker, responder, t0) = setup();
        drop(responder);
        asker.look(t0, PERIOD);
        assert!(asker.stopped_answering);
        assert!(!asker.holds_burst_requests(), "nothing is held when the engine does not answer");
    }

    #[test]
    fn a_full_queue_is_tried_again_on_the_next_pass() {
        let (requester, responder) = FeagiRequestResponseChannelsAllocBackend::create_channels::<Request, Resultant>(1);
        let mut other = requester.clone();
        other.try_start_request(Request::Nothing).unwrap();
        let mut asker = BurstMetricsAsker::new(requester);
        let t0 = Instant::now();
        asker.look(t0, PERIOD);
        assert!(asker.open_since.is_none() && !asker.stopped_answering);
        // The queue is emptied, so the next pass sends the query
        assert!(block_on_thread(responder.try_process_next(async |_request| Resultant::Nothing)).is_ok());
        asker.look(t0 + STEP, PERIOD);
        assert!(asker.open_since.is_some());
    }
}
