//! Episodic metric axis: scores closed-loop control runs from [`EpisodeTrajectory`]s with an [`EpisodicMetricPack`].

use crate::contracts::common::PluginRef;
use crate::error::TrainerError;
use crate::plugins::MetricResult;

/// How an episode ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EpisodeOutcome {
    /// The episode failed (e.g. the pole fell past the angle threshold).
    Terminated,
    /// The episode reached the max-steps cap without failing.
    Truncated,
}

/// One completed episode: per-step rewards in order, terminal step included, and how it ended.
#[derive(Debug, Clone, PartialEq)]
pub struct EpisodeTrajectory {
    /// Per-step scalar rewards, in visit order.
    pub step_rewards: Vec<f64>,
    /// How the episode terminated.
    pub outcome: EpisodeOutcome,
}

impl EpisodeTrajectory {
    /// Number of control steps the agent survived (the balance duration).
    pub fn duration(&self) -> usize {
        self.step_rewards.len()
    }

    /// Cumulative (summed) reward over the episode.
    pub fn cumulative_reward(&self) -> f64 {
        self.step_rewards.iter().sum()
    }
}

/// Scores episode trajectories of a control task; pure and deterministic.
pub trait EpisodicMetricPack {
    /// Identifies this metric pack (axis provenance).
    fn plugin_ref(&self) -> PluginRef;

    /// Aggregate metrics from completed episodes; empty input is an error.
    fn evaluate(&self, episodes: &[EpisodeTrajectory]) -> Result<MetricResult, TrainerError>;
}
