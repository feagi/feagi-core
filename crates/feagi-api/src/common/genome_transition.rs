// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

//! Exclusive genome transitions that outlive the request that started them.
//!
//! Every writer of the brain (genome load/upload, reset, connectome import, amalgamation
//! confirm, block wiring) runs its whole body through [`run_genome_transition`]. The helper
//! takes the transition lock as an owned write guard, marks the transition in progress,
//! records who holds it, and runs the body in a detached task that owns all three. A client
//! that disconnects only drops the wait for the result; the work, its state bookkeeping and
//! the lock stay together until the body ends.

use crate::common::{ApiError, ApiResult};
use crate::transports::http::server::ApiState;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// How long a writer waits for the transition lock before answering 409.
#[cfg(feature = "http")]
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// What kind of brain transition holds the lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GenomeTransitionKind {
    Upload,
    Load,
    Reset,
    ConnectomeImport,
    Amalgamation,
    BlockWiring,
}

impl GenomeTransitionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Upload => "upload",
            Self::Load => "load",
            Self::Reset => "reset",
            Self::ConnectomeImport => "connectome_import",
            Self::Amalgamation => "amalgamation",
            Self::BlockWiring => "block_wiring",
        }
    }
}

/// The transition currently holding the lock, as reported by health_check.
#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct GenomeTransitionHolder {
    /// One of `upload`, `load`, `reset`, `connectome_import`, `amalgamation`, `block_wiring`.
    pub kind: String,
    /// The entry point that started it.
    pub source: String,
    /// UTC start time, RFC 3339.
    pub started_at: String,
}

/// Shared record of the current holder.
pub type GenomeTransitionHolderSlot = Arc<Mutex<Option<GenomeTransitionHolder>>>;

impl ApiState {
    /// Empty holder slot for a new `ApiState`.
    pub fn init_genome_transition_holder() -> GenomeTransitionHolderSlot {
        Arc::new(Mutex::new(None))
    }

    /// The transition holding the lock now, if any.
    pub fn current_genome_transition(&self) -> Option<GenomeTransitionHolder> {
        self.genome_transition_holder
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
    }
}

/// Owns everything a transition holds. Dropping it clears the holder and the in-progress flag
/// and then (field order) releases the lock.
struct TransitionGuard {
    in_progress: Arc<AtomicBool>,
    holder: GenomeTransitionHolderSlot,
    #[cfg(feature = "http")]
    _lock: tokio::sync::OwnedRwLockWriteGuard<()>,
}

impl Drop for TransitionGuard {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.holder.lock() {
            *slot = None;
        }
        self.in_progress.store(false, Ordering::SeqCst);
    }
}

/// The 409 for a writer that could not take the lock in time.
fn busy_error(state: &ApiState) -> ApiError {
    match state.current_genome_transition() {
        Some(h) => ApiError::conflict(format!(
            "A genome {} from {} started at {} is still in progress; wait for it to finish.",
            h.kind, h.source, h.started_at
        )),
        None => ApiError::conflict(
            "Requests reading the brain are still finishing; try again in a moment.",
        ),
    }
}

/// Run `body` as an exclusive brain transition.
///
/// With `http` the body runs in a spawned task that owns the lock; the caller awaits its result
/// and may be dropped without affecting it. Without `http` there is no runtime to spawn on, so
/// the body runs inline.
pub(crate) async fn run_genome_transition<T, F, Fut>(
    state: &ApiState,
    kind: GenomeTransitionKind,
    source: &str,
    body: F,
) -> ApiResult<T>
where
    T: Send + 'static,
    F: FnOnce(ApiState) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ApiResult<T>> + Send + 'static,
{
    #[cfg(feature = "http")]
    let lock = match tokio::time::timeout(
        LOCK_WAIT,
        Arc::clone(&state.genome_transition_lock).write_owned(),
    )
    .await
    {
        Ok(lock) => lock,
        Err(_) => return Err(busy_error(state)),
    };

    let holder = GenomeTransitionHolder {
        kind: kind.as_str().to_string(),
        source: source.to_string(),
        started_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
    };
    if let Ok(mut slot) = state.genome_transition_holder.lock() {
        *slot = Some(holder);
    }
    state
        .genome_transition_in_progress
        .store(true, Ordering::SeqCst);
    let guard = TransitionGuard {
        in_progress: Arc::clone(&state.genome_transition_in_progress),
        holder: Arc::clone(&state.genome_transition_holder),
        #[cfg(feature = "http")]
        _lock: lock,
    };

    let task_state = state.clone();
    let task = async move {
        let _guard = guard;
        body(task_state).await
    };

    #[cfg(feature = "http")]
    {
        match tokio::spawn(task).await {
            Ok(result) => result,
            Err(e) => Err(ApiError::internal(format!(
                "The genome transition task ended abnormally: {e}"
            ))),
        }
    }
    #[cfg(not(feature = "http"))]
    {
        task.await
    }
}
