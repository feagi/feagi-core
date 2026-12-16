// Copyright 2026 Neuraville Inc.
// All Rights Reserved - Proprietary

//! Generic recovery of an agent session that FEAGI ended (a genome load, a restart) or that lost
//! its link. An app keeps one [`Supervised`] session and ticks a `SessionSupervisor` on it; when the
//! session is not registered the supervisor calls [`SupervisedSession::rebuild_session`], which here
//! asks the app's [`Replanner`] for a fresh config (the app re-runs its own start path: plan, save,
//! relocate) and registers again with it. Policy: a few fast attempts, then one every 30 s, forever.
//!
//! Nothing here names an app: Body Capture uses it now, Brain Jam can reuse it. The rebuild blocks
//! the calling thread, so run it on a thread that may block (the app's own runner thread).

use feagi_agent::clients::async_helpers::tokio_generic_implementations::TokioEmbodimentAgent;
use feagi_agent::clients::recovery::{
    ReconnectPolicyConfig, SessionRecoveryState, SessionSupervisor, SupervisedSession,
    SupervisorConfig,
};
use feagi_agent::FeagiAgentError;

/// A registered session the supervisor can poll.
pub trait Link {
    fn is_registered(&self) -> bool;
    /// Session upkeep (heartbeats). Fails with the typed `NotRegistered` when FEAGI ended the session.
    fn tick(&mut self) -> Result<(), FeagiAgentError>;
}

impl Link for TokioEmbodimentAgent {
    fn is_registered(&self) -> bool {
        TokioEmbodimentAgent::is_registered(self)
    }
    fn tick(&mut self) -> Result<(), FeagiAgentError> {
        TokioEmbodimentAgent::tick(self)
    }
}

/// The app's start path, run again for every rebuild.
pub trait Replanner: Send {
    type Config: Send;
    /// Plan again (claims, saved settings, moves) and return the config to register with. Fails
    /// with a plain sentence (logged by the caller).
    fn replan(&mut self) -> Result<Self::Config, String>;
    /// Called after a rebuild registered with `config`.
    fn registered(&mut self, _config: &Self::Config) {}
    /// Notices the last replan produced, handed out once.
    fn take_notices(&mut self) -> Vec<String> {
        Vec::new()
    }
}

impl<C: Send> Replanner for Box<dyn Replanner<Config = C>> {
    type Config = C;
    fn replan(&mut self) -> Result<C, String> {
        (**self).replan()
    }
    fn registered(&mut self, config: &C) {
        (**self).registered(config)
    }
    fn take_notices(&mut self) -> Vec<String> {
        (**self).take_notices()
    }
}

/// Opens a new session for a config (blocking).
pub type Connect<L, C> = Box<dyn FnMut(&C) -> Result<L, String> + Send>;

/// A session plus what it needs to register again.
pub struct Supervised<L: Link, R: Replanner> {
    pub link: L,
    pub config: R::Config,
    replanner: R,
    connect: Connect<L, R::Config>,
    /// Rebuilds that registered, for tests and logs.
    pub rebuilds: u32,
}

impl<L: Link, R: Replanner> Supervised<L, R> {
    pub fn new(link: L, config: R::Config, replanner: R, connect: Connect<L, R::Config>) -> Self {
        Self {
            link,
            config,
            replanner,
            connect,
            rebuilds: 0,
        }
    }
    pub fn take_notices(&mut self) -> Vec<String> {
        self.replanner.take_notices()
    }
}

impl<L: Link, R: Replanner> SupervisedSession for Supervised<L, R> {
    fn is_registered(&self) -> bool {
        self.link.is_registered()
    }
    fn poll_session(&mut self) -> Result<(), FeagiAgentError> {
        self.link.tick()
    }
    fn rebuild_session(&mut self, reason: &str, _timeout_ms: u64) -> Result<(), FeagiAgentError> {
        tracing::info!("[SESSION-RECOVERY] re-registering: {reason}");
        let config = self
            .replanner
            .replan()
            .map_err(FeagiAgentError::ConnectionFailed)?;
        let link = (self.connect)(&config).map_err(FeagiAgentError::ConnectionFailed)?;
        self.link = link;
        self.replanner.registered(&config);
        self.config = config;
        self.rebuilds += 1;
        Ok(())
    }
}

/// Replans through a closure: the app's start path as a function. The config is `()` because the
/// app's connect closure already holds what it needs.
pub struct FnReplanner<F>(pub F);

impl<F: FnMut() -> Result<(), String> + Send> Replanner for FnReplanner<F> {
    type Config = ();
    fn replan(&mut self) -> Result<(), String> {
        (self.0)()
    }
}

/// Run a future to completion from any thread, including one that belongs to an async executor
/// (where `block_on` would panic): the future runs on its own short-lived thread and runtime.
pub fn block_on_thread<T: Send>(future: impl std::future::Future<Output = T> + Send) -> T {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("a runtime for the recovery step")
                    .block_on(future)
            })
            .join()
            .expect("the recovery step panicked")
    })
}

/// Recovery states of every running agent, by app, for the webview (see [`feagi_recovery_states`]).
static PUBLISHED: std::sync::Mutex<Vec<Entry>> = std::sync::Mutex::new(Vec::new());

struct Entry {
    id: u64,
    app: &'static str,
    state: SessionRecoveryState,
    /// Set by [`cancel_app`]: the agent's recovery gives up at once (an in-flight rebuild finishes its current step).
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
}
static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn publish(
    id: u64,
    app: &'static str,
    state: SessionRecoveryState,
    cancel: &std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    let mut all = PUBLISHED.lock().unwrap_or_else(|p| p.into_inner());
    match all.iter_mut().find(|e| e.id == id) {
        Some(slot) => slot.state = state,
        None => all.push(Entry {
            id,
            app,
            state,
            cancel: cancel.clone(),
        }),
    }
}

fn unpublish(id: u64) {
    PUBLISHED
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .retain(|e| e.id != id);
}

/// An app's experiment stop begins: every agent of `app` stops recovering at once, before the stop
/// handler waits for the agent's own lock. A stop cancels recovery and never triggers it.
pub fn cancel_app(app: &str) {
    for entry in PUBLISHED
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .filter(|e| e.app == app)
    {
        entry
            .cancel
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

fn severity(state: SessionRecoveryState) -> u8 {
    match state {
        SessionRecoveryState::Registered => 0,
        SessionRecoveryState::Reconnecting => 1,
        SessionRecoveryState::CannotReach => 2,
    }
}

/// The worst state per app over its running agents; an app with no running agent is absent.
pub fn app_states() -> std::collections::HashMap<String, &'static str> {
    let mut worst: std::collections::HashMap<&'static str, SessionRecoveryState> =
        std::collections::HashMap::new();
    for e in PUBLISHED.lock().unwrap_or_else(|p| p.into_inner()).iter() {
        let entry = worst.entry(e.app).or_insert(e.state);
        if severity(e.state) > severity(*entry) {
            *entry = e.state;
        }
    }
    worst
        .into_iter()
        .map(|(app, state)| (app.to_string(), state_name(state)))
        .collect()
}

/// `registered`, `reconnecting` or `cannot_reach` for each app that runs an agent.
#[tauri::command]
pub fn feagi_recovery_states() -> std::collections::HashMap<String, &'static str> {
    app_states()
}

struct Borrowed<'a, L: Link, R: Replanner> {
    link: &'a mut L,
    replanner: &'a mut R,
    connect: &'a mut Connect<L, R::Config>,
    rebuilds: &'a mut u32,
    cancel: &'a std::sync::atomic::AtomicBool,
}

impl<L: Link, R: Replanner> SupervisedSession for Borrowed<'_, L, R> {
    fn is_registered(&self) -> bool {
        self.link.is_registered()
    }
    fn poll_session(&mut self) -> Result<(), FeagiAgentError> {
        self.link.tick()
    }
    fn rebuild_session(&mut self, reason: &str, _timeout_ms: u64) -> Result<(), FeagiAgentError> {
        if self.cancel.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(FeagiAgentError::ConnectionFailed(
                "the app is stopping".to_string(),
            ));
        }
        tracing::info!("[SESSION-RECOVERY] re-registering: {reason}");
        let config = self
            .replanner
            .replan()
            .map_err(FeagiAgentError::ConnectionFailed)?;
        if self.cancel.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(FeagiAgentError::ConnectionFailed(
                "the app is stopping".to_string(),
            ));
        }
        let link = (self.connect)(&config).map_err(FeagiAgentError::ConnectionFailed)?;
        *self.link = link;
        self.replanner.registered(&config);
        *self.rebuilds += 1;
        Ok(())
    }
}

/// Recovery for an agent its owner keeps and drives itself (a controller that sends on demand), as
/// [`Supervised`] is for an agent a runner thread owns. The owner calls [`Self::tick`] when it
/// sends, and sends only while the state is `Registered`. The policy is the supervisor's: fast
/// attempts, then one every 30 s; the owner keeps no retry timer. [`Self::stop`] ends recovery for
/// good: a stop never triggers a rebuild. The state is published for the webview under `app`.
pub struct AgentRecovery<L: Link, R: Replanner> {
    id: u64,
    app: &'static str,
    supervisor: SessionSupervisor,
    started: std::time::Instant,
    replanner: R,
    connect: Connect<L, R::Config>,
    state: SessionRecoveryState,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Rebuilds that registered, for tests and logs.
    pub rebuilds: u32,
}

impl<L: Link, R: Replanner> AgentRecovery<L, R> {
    pub fn new(
        app: &'static str,
        rebuild_timeout_ms: u64,
        replanner: R,
        connect: Connect<L, R::Config>,
    ) -> Self {
        let id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        publish(id, app, SessionRecoveryState::Registered, &cancel);
        Self {
            id,
            app,
            supervisor: SessionSupervisor::new(supervisor_config(rebuild_timeout_ms)),
            started: std::time::Instant::now(),
            replanner,
            connect,
            state: SessionRecoveryState::Registered,
            cancel,
            rebuilds: 0,
        }
    }

    /// True while the owner may send.
    pub fn is_registered(&self) -> bool {
        self.state == SessionRecoveryState::Registered
    }

    /// One supervised tick on `link`: upkeep while registered, a rebuild when FEAGI ended the
    /// session and the policy allows one. Blocks for the length of a rebuild. After [`Self::stop`]
    /// it does nothing.
    pub fn tick(&mut self, link: &mut L) -> SessionRecoveryState {
        if self.cancel.load(std::sync::atomic::Ordering::SeqCst) {
            return self.state;
        }
        let now_ms = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let report = {
            let mut session = Borrowed {
                link,
                replanner: &mut self.replanner,
                connect: &mut self.connect,
                rebuilds: &mut self.rebuilds,
                cancel: &self.cancel,
            };
            self.supervisor.tick(&mut session, now_ms)
        };
        if let Some(error) = &report.rebuild_error {
            tracing::warn!(
                "[SESSION-RECOVERY] {} could not register again: {error}",
                self.app
            );
        }
        self.state = if report.registered || report.rebuild_succeeded {
            SessionRecoveryState::Registered
        } else {
            report.state
        };
        publish(self.id, self.app, self.state, &self.cancel);
        self.state
    }

    /// End recovery: later ticks do nothing and the state is no longer published.
    pub fn stop(&mut self) {
        self.cancel.store(true, std::sync::atomic::Ordering::SeqCst);
        unpublish(self.id);
    }
}

impl<L: Link, R: Replanner> Drop for AgentRecovery<L, R> {
    fn drop(&mut self) {
        unpublish(self.id);
    }
}

/// The recovery an owner-driven [`TokioEmbodimentAgent`] keeps: `replan` is the app's start path
/// before registering (re-ensure its input areas), `connect` builds and registers a new agent.
pub type AgentRecoveryBoxed =
    AgentRecovery<TokioEmbodimentAgent, FnReplanner<Box<dyn FnMut() -> Result<(), String> + Send>>>;

/// Build the [`AgentRecoveryBoxed`] of one app. `rebuild_timeout_ms` bounds a rebuild.
pub fn recovery_for(
    app: &'static str,
    rebuild_timeout_ms: u64,
    replan: impl FnMut() -> Result<(), String> + Send + 'static,
    mut connect: impl FnMut() -> Result<TokioEmbodimentAgent, String> + Send + 'static,
) -> AgentRecoveryBoxed {
    AgentRecovery::new(
        app,
        rebuild_timeout_ms,
        FnReplanner(Box::new(replan) as Box<dyn FnMut() -> Result<(), String> + Send>),
        Box::new(move |_: &()| connect()),
    )
}

/// Gap between the fast re-registration attempts, in milliseconds.
pub const FAST_ATTEMPT_COOLDOWN_MS: u64 = 1_000;
/// Number of fast attempts before the supervisor falls back to its slow retry.
pub const FAST_ATTEMPTS: u64 = 3;
/// How long the fast attempts take: after this a session that is still not registered is in its slow retry.
pub const FAST_ATTEMPT_WINDOW_MS: u64 = FAST_ATTEMPT_COOLDOWN_MS * FAST_ATTEMPTS;

/// Fast attempts one second apart, then one every 30 s (the library's slow retry), forever.
pub fn supervisor_config(rebuild_timeout_ms: u64) -> SupervisorConfig {
    SupervisorConfig::new(
        ReconnectPolicyConfig {
            cooldown_ms: FAST_ATTEMPT_COOLDOWN_MS,
            max_consecutive_failures: FAST_ATTEMPTS as u32,
            trigger_on_session_changed: false,
            trigger_on_genome_changed: false,
            trigger_on_genome_load_completed: false,
            trigger_on_back_online: false,
            trigger_on_brain_ready: false,
            trigger_on_transport_send_failed: true,
        },
        rebuild_timeout_ms,
    )
}

/// The state as the webview reads it.
pub fn state_name(state: SessionRecoveryState) -> &'static str {
    match state {
        SessionRecoveryState::Registered => "registered",
        SessionRecoveryState::Reconnecting => "reconnecting",
        SessionRecoveryState::CannotReach => "cannot_reach",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use feagi_agent::clients::recovery::SessionSupervisor;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};

    struct FakeLink {
        registered: Arc<AtomicBool>,
    }
    impl Link for FakeLink {
        fn is_registered(&self) -> bool {
            self.registered.load(Ordering::SeqCst)
        }
        fn tick(&mut self) -> Result<(), FeagiAgentError> {
            if self.is_registered() {
                Ok(())
            } else {
                Err(FeagiAgentError::NotRegistered("test".into()))
            }
        }
    }

    /// Replans to the same groups every time, as the start path does while nothing changed.
    struct SameGroups {
        replans: Arc<Mutex<u32>>,
        notices: Vec<String>,
    }
    impl Replanner for SameGroups {
        type Config = Vec<u16>;
        fn replan(&mut self) -> Result<Vec<u16>, String> {
            *self.replans.lock().unwrap() += 1;
            Ok(vec![3, 4, 5])
        }
        fn take_notices(&mut self) -> Vec<String> {
            std::mem::take(&mut self.notices)
        }
    }

    struct Rig {
        session: Supervised<FakeLink, SameGroups>,
        supervisor: SessionSupervisor,
        registered: Arc<AtomicBool>,
        server_up: Arc<AtomicBool>,
        now: Arc<AtomicU64>,
        attempts: Arc<Mutex<Vec<u64>>>,
        replans: Arc<Mutex<u32>>,
    }

    fn rig() -> Rig {
        let registered = Arc::new(AtomicBool::new(true));
        let server_up = Arc::new(AtomicBool::new(true));
        let now = Arc::new(AtomicU64::new(0));
        let attempts = Arc::new(Mutex::new(Vec::new()));
        let replans = Arc::new(Mutex::new(0));
        let connect: Connect<FakeLink, Vec<u16>> = {
            let (registered, server_up, now, attempts) = (
                registered.clone(),
                server_up.clone(),
                now.clone(),
                attempts.clone(),
            );
            Box::new(move |_config| {
                attempts.lock().unwrap().push(now.load(Ordering::SeqCst));
                if server_up.load(Ordering::SeqCst) {
                    registered.store(true, Ordering::SeqCst);
                    Ok(FakeLink {
                        registered: registered.clone(),
                    })
                } else {
                    Err("FEAGI is down".to_string())
                }
            })
        };
        let session = Supervised::new(
            FakeLink {
                registered: registered.clone(),
            },
            vec![3, 4, 5],
            SameGroups {
                replans: replans.clone(),
                notices: Vec::new(),
            },
            connect,
        );
        Rig {
            session,
            supervisor: SessionSupervisor::new(supervisor_config(5_000)),
            registered,
            server_up,
            now,
            attempts,
            replans,
        }
    }

    fn tick(rig: &mut Rig, now: u64) -> feagi_agent::clients::recovery::SupervisedTickReport {
        rig.now.store(now, Ordering::SeqCst);
        rig.supervisor.tick(&mut rig.session, now)
    }

    #[test]
    fn a_forced_deregistration_is_rebuilt_exactly_once_with_the_same_groups_and_no_notice() {
        let mut rig = rig();
        for t in 0..5 {
            assert!(!tick(&mut rig, t * 100).rebuild_attempted);
        }
        rig.registered.store(false, Ordering::SeqCst); // a genome load ends the session
        let report = tick(&mut rig, 600);
        assert!(report.rebuild_attempted && report.rebuild_succeeded);
        assert_eq!(report.state, SessionRecoveryState::Registered);
        for t in 1..50 {
            assert!(!tick(&mut rig, 600 + t * 20).rebuild_attempted);
        }
        assert_eq!(rig.attempts.lock().unwrap().len(), 1);
        assert_eq!(*rig.replans.lock().unwrap(), 1);
        assert_eq!(rig.session.config, vec![3, 4, 5]);
        assert_eq!(rig.session.rebuilds, 1);
        assert!(rig.session.take_notices().is_empty());
    }

    #[test]
    fn feagi_down_gives_three_fast_attempts_then_one_every_thirty_seconds_then_recovers() {
        let mut rig = rig();
        rig.registered.store(false, Ordering::SeqCst);
        rig.server_up.store(false, Ordering::SeqCst);
        let mut states = Vec::new();
        let mut t = 0u64;
        while t <= 100_000 {
            let r = tick(&mut rig, t);
            if states.last() != Some(&r.state) {
                states.push(r.state);
            }
            t += 100;
        }
        assert_eq!(
            states,
            vec![
                SessionRecoveryState::Reconnecting,
                SessionRecoveryState::CannotReach
            ]
        );
        let times = rig.attempts.lock().unwrap().clone();
        assert_eq!(&times[..3], &[0, 1_000, 2_000], "three fast attempts");
        let slow = &times[3..];
        assert!(slow.len() >= 3, "{times:?}");
        for pair in slow.windows(2) {
            let gap = pair[1] - pair[0];
            assert!((29_000..=31_000).contains(&gap), "{times:?}");
        }
        assert_eq!(times.len(), 6, "{times:?}");
        // FEAGI returns: the next slow attempt registers and the state is Registered again.
        rig.server_up.store(true, Ordering::SeqCst);
        let mut recovered = None;
        while recovered.is_none() {
            let r = tick(&mut rig, t);
            if r.registered {
                recovered = Some(r.state);
            }
            t += 100;
        }
        assert_eq!(recovered, Some(SessionRecoveryState::Registered));
        assert_eq!(
            state_name(SessionRecoveryState::CannotReach),
            "cannot_reach"
        );
    }

    /// An app's replan that makes sure its input areas exist (the generic helper) before the
    /// session registers again: every rebuild creates what a genome load removed first.
    #[test]
    fn a_rebuild_ensures_its_areas_before_it_registers() {
        use crate::commands::ipu_areas::{ensure_ipu_areas_via_api, IpuApi, IpuAreaSpec};
        use feagi_structures::genomic::cortical_area::io_cortical_area_configuration_flag::{
            FrameChangeHandling, IOCorticalAreaConfigurationFlag, PercentageNeuronPositioning,
        };
        use feagi_structures::genomic::SensoryCorticalUnit;
        use httpmock::prelude::*;

        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(GET)
                .path("/v1/cortical_area/cortical_area_id_list");
            then.status(200)
                .json_body(serde_json::json!({ "cortical_ids": [] }));
        });
        let post = server.mock(|when, then| {
            when.method(POST).path("/v1/cortical_area/cortical_area");
            then.status(200).json_body(serde_json::json!({}));
        });
        struct Ensuring {
            api: IpuApi,
            area: IpuAreaSpec,
            ensured: Arc<AtomicBool>,
        }
        impl Replanner for Ensuring {
            type Config = ();
            fn replan(&mut self) -> Result<(), String> {
                let runtime = tokio::runtime::Runtime::new().unwrap();
                runtime
                    .block_on(ensure_ipu_areas_via_api(
                        &self.api,
                        std::slice::from_ref(&self.area),
                    ))
                    .map_err(|e| e.to_string())?;
                self.ensured.store(true, Ordering::SeqCst);
                Ok(())
            }
        }
        let area = IpuAreaSpec {
            unit: SensoryCorticalUnit::Servo,
            group: 2,
            flag: IOCorticalAreaConfigurationFlag::Percentage(
                FrameChangeHandling::Absolute,
                PercentageNeuronPositioning::Linear,
            ),
            device_count: 4,
            per_device_dims: [1, 1, 20],
            name: None,
            position: None,
        };
        let ensured = Arc::new(AtomicBool::new(false));
        let ensured_at_connect = Arc::new(AtomicBool::new(false));
        let registered = Arc::new(AtomicBool::new(false));
        let connect: Connect<FakeLink, ()> = {
            let (ensured, seen, reg) = (
                ensured.clone(),
                ensured_at_connect.clone(),
                registered.clone(),
            );
            Box::new(move |_| {
                seen.store(ensured.load(Ordering::SeqCst), Ordering::SeqCst);
                reg.store(true, Ordering::SeqCst);
                Ok(FakeLink {
                    registered: reg.clone(),
                })
            })
        };
        let api = IpuApi {
            host: server.host(),
            port: server.port(),
            timeout_ms: 2_000,
            bearer: None,
        };
        let mut session = Supervised::new(
            FakeLink {
                registered: registered.clone(),
            },
            (),
            Ensuring { api, area, ensured },
            connect,
        );
        let mut supervisor = SessionSupervisor::new(supervisor_config(5_000));
        let report = supervisor.tick(&mut session, 0);
        assert!(report.rebuild_succeeded);
        assert_eq!(post.hits(), 1, "the rebuild created the missing area");
        assert!(
            ensured_at_connect.load(Ordering::SeqCst),
            "areas were ensured before registering"
        );
        assert_eq!(session.rebuilds, 1);
    }

    /// An owner-driven agent: one ended session leads to exactly one rebuild with the same
    /// registrations, a stop ends recovery, and the state is published per app.
    #[test]
    fn an_owner_driven_agent_rebuilds_once_and_a_stop_never_rebuilds() {
        let registered = Arc::new(AtomicBool::new(true));
        let connects = Arc::new(Mutex::new(Vec::<Vec<u16>>::new()));
        let replans = Arc::new(Mutex::new(0u32));
        let registrations = vec![7u16, 8];
        let connect: Connect<FakeLink, ()> = {
            let (registered, connects, registrations) =
                (registered.clone(), connects.clone(), registrations.clone());
            Box::new(move |_| {
                connects.lock().unwrap().push(registrations.clone());
                registered.store(true, Ordering::SeqCst);
                Ok(FakeLink {
                    registered: registered.clone(),
                })
            })
        };
        let replanner = {
            let replans = replans.clone();
            FnReplanner(move || {
                *replans.lock().unwrap() += 1;
                Ok(())
            })
        };
        let mut link = FakeLink {
            registered: registered.clone(),
        };
        let mut recovery = AgentRecovery::new("test-app-recovery", 5_000, replanner, connect);
        for _ in 0..20 {
            assert_eq!(recovery.tick(&mut link), SessionRecoveryState::Registered);
        }
        assert_eq!(app_states().get("test-app-recovery"), Some(&"registered"));
        registered.store(false, Ordering::SeqCst); // a genome load ends the session
        assert_eq!(recovery.tick(&mut link), SessionRecoveryState::Registered);
        for _ in 0..20 {
            recovery.tick(&mut link);
        }
        assert_eq!(recovery.rebuilds, 1);
        assert_eq!(*replans.lock().unwrap(), 1);
        assert_eq!(
            *connects.lock().unwrap(),
            vec![registrations.clone()],
            "the same registrations"
        );
        // A stop cancels recovery: the session ends and nothing rebuilds it.
        recovery.stop();
        registered.store(false, Ordering::SeqCst);
        for _ in 0..20 {
            recovery.tick(&mut link);
        }
        assert_eq!(recovery.rebuilds, 1);
        assert!(
            app_states().get("test-app-recovery").is_none(),
            "a stopped agent is no longer published"
        );
    }

    /// The app's experiment stop cancels recovery before the agent's own stop runs.
    #[test]
    fn cancelling_the_app_stops_a_pending_rebuild() {
        let registered = Arc::new(AtomicBool::new(false));
        let connects = Arc::new(Mutex::new(0u32));
        let connect: Connect<FakeLink, ()> = {
            let (registered, connects) = (registered.clone(), connects.clone());
            Box::new(move |_| {
                *connects.lock().unwrap() += 1;
                registered.store(true, Ordering::SeqCst);
                Ok(FakeLink {
                    registered: registered.clone(),
                })
            })
        };
        let mut link = FakeLink {
            registered: registered.clone(),
        };
        let mut recovery =
            AgentRecovery::new("test-cancel-app", 5_000, FnReplanner(|| Ok(())), connect);
        cancel_app("test-cancel-app");
        for _ in 0..10 {
            recovery.tick(&mut link);
        }
        assert_eq!(
            *connects.lock().unwrap(),
            0,
            "a cancelled app never rebuilds"
        );
        assert_eq!(recovery.rebuilds, 0);
    }

    #[test]
    fn the_worst_state_of_an_apps_agents_is_published() {
        let a = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let b = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let flag = Arc::new(AtomicBool::new(false));
        publish(a, "test-worst-app", SessionRecoveryState::Registered, &flag);
        publish(
            b,
            "test-worst-app",
            SessionRecoveryState::CannotReach,
            &flag,
        );
        assert_eq!(app_states().get("test-worst-app"), Some(&"cannot_reach"));
        unpublish(b);
        assert_eq!(app_states().get("test-worst-app"), Some(&"registered"));
        unpublish(a);
    }

    #[test]
    fn block_on_thread_runs_inside_an_async_context() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let value = rt.block_on(async { block_on_thread(async { 41 + 1 }) });
        assert_eq!(value, 42);
    }

    #[test]
    fn a_failed_replan_counts_as_a_failed_attempt() {
        struct Failing;
        impl Replanner for Failing {
            type Config = ();
            fn replan(&mut self) -> Result<(), String> {
                Err("The experiment stopped.".into())
            }
        }
        let registered = Arc::new(AtomicBool::new(false));
        let mut session = Supervised::new(
            FakeLink {
                registered: registered.clone(),
            },
            (),
            Failing,
            Box::new(|_| Err("never reached".to_string())),
        );
        let mut supervisor = SessionSupervisor::new(supervisor_config(5_000));
        let report = supervisor.tick(&mut session, 0);
        assert!(report.rebuild_attempted && !report.rebuild_succeeded);
        assert!(report.rebuild_error.unwrap().contains("experiment stopped"));
        assert_eq!(session.rebuilds, 0);
    }
}
