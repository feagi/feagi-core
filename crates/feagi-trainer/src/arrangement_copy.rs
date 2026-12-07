//! Arrangement-copy turn-taking engine.
//!
//! The engine plays the demonstrator: each turn it adds one object to, or removes one object
//! from, the demonstrator region (a seeded placement through the controller's `set_body_pose`
//! physics action), then waits until the copier region matches or the turn time limit passes,
//! scores the turn and writes pain or pleasure at the turn end. The copier objects are never
//! moved by the engine after the attempt begins. The engine reads simulator poses only to
//! score; it writes only rewards and events. It never feeds a pose to a brain input.
//!
//! Assumptions about the scene, stated in the config rather than guessed: the world up axis is
//! +z, an object lies flat at the identity orientation (plus a yaw about +z), and each object's
//! `forward_axis_local` is horizontal at that orientation.
//!
//! Names are neutral: "object", "region", "cell". All values (regions, objects, tolerances,
//! times) come from the experiment config; defaults are degrees or seconds.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::attempt_loop::{
    run_phase_loop, AttemptData, CoachWrite, HttpControl, PhaseSpec, ATTEMPTS_TABLE,
};
use crate::binding::reward::{AffectChannel, RewardSignal};
use crate::contracts::{
    BackendFingerprint, BackendKind, ConnectomeHash, ContentHash, DatasetAssetId,
    EvaluationProtocolVersion, MetricScope, PluginId, PluginRef, RunEvent, RunEventKind, RunId,
    Scorecard, ScorecardId, ScorecardStatus, ScorecardVisibility, SplitId, Verdict, VerdictBar,
    VerdictBarSource, VerdictRequest,
};
use crate::control::{CancelToken, RunEventSink};
use crate::error::TrainerError;
use crate::metrics::episodic_control::EpisodicControlMetricPack;
use crate::resume::{ResumeExport, ResumeFrom};
use crate::run_data::{name_of, ColumnSpec, EventTime, RunDataSink, RunDataValue, TableSpec};

/// Name of the per-turn table.
pub const TURNS_TABLE: &str = "turns";

/// A square-grid region on the work surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegionSpec {
    /// Region centre (x, y), millimetres.
    pub center_mm: [f64; 2],
    /// Region size (x, y) before the yaw is applied, millimetres.
    pub size_mm: [f64; 2],
    /// Grid rows (along local y).
    pub rows: u32,
    /// Grid columns (along local x).
    pub cols: u32,
    /// Rotation of the region about +z, degrees.
    pub yaw_deg: f64,
    /// Height of the surface the objects rest on, millimetres.
    pub surface_z_mm: f64,
}

impl RegionSpec {
    fn cell_count(&self) -> u32 {
        self.rows * self.cols
    }

    /// Centre (x, y) of a cell index (`row * cols + col`), millimetres.
    pub fn cell_center_mm(&self, cell: u32) -> [f64; 2] {
        let (row, col) = (cell / self.cols, cell % self.cols);
        let lx =
            (f64::from(col) + 0.5) / f64::from(self.cols) * self.size_mm[0] - self.size_mm[0] / 2.0;
        let ly =
            (f64::from(row) + 0.5) / f64::from(self.rows) * self.size_mm[1] - self.size_mm[1] / 2.0;
        let (s, c) = self.yaw_deg.to_radians().sin_cos();
        [
            self.center_mm[0] + lx * c - ly * s,
            self.center_mm[1] + lx * s + ly * c,
        ]
    }

    /// Cell index containing a world point, or `None` outside the region.
    pub fn cell_of(&self, x_mm: f64, y_mm: f64) -> Option<u32> {
        let (s, c) = self.yaw_deg.to_radians().sin_cos();
        let (dx, dy) = (x_mm - self.center_mm[0], y_mm - self.center_mm[1]);
        let lx = dx * c + dy * s + self.size_mm[0] / 2.0;
        let ly = -dx * s + dy * c + self.size_mm[1] / 2.0;
        if lx < 0.0 || ly < 0.0 || lx >= self.size_mm[0] || ly >= self.size_mm[1] {
            return None;
        }
        let col = (lx / self.size_mm[0] * f64::from(self.cols)) as u32;
        let row = (ly / self.size_mm[1] * f64::from(self.rows)) as u32;
        Some(row.min(self.rows - 1) * self.cols + col.min(self.cols - 1))
    }
}

/// One movable object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ObjectSpec {
    /// Scene body name.
    pub body: String,
    /// Long axis in the object's own frame; its heading is the object's angle.
    pub forward_axis_local: [f64; 3],
    /// Angle after which the object looks the same: 90, 180 or 360 degrees.
    pub symmetry_period_deg: f64,
    /// Height of the object's origin above the surface when lying flat, millimetres.
    pub rest_height_mm: f64,
    /// The object's own scene position, millimetres: where it waits when it is not in play. A
    /// demonstrator object parks here when removed; a copier object starts each attempt here.
    pub home_mm: [f64; 3],
}

impl ObjectSpec {
    /// Heading of the forward axis at the identity orientation, degrees.
    fn base_heading_deg(&self) -> f64 {
        self.forward_axis_local[1]
            .atan2(self.forward_axis_local[0])
            .to_degrees()
    }
}

/// What the copier must reproduce.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchLevel {
    /// The number of settled objects in the copier region equals the demonstrator's.
    Count,
    /// Every demonstrator object has a settled copier object in the same cell, within the
    /// angle tolerance (circular, modulo the symmetry period).
    CellAndAngle,
}

fn default_flat_rank() -> String {
    "smallest".to_string()
}
fn default_max_tilt_deg() -> f64 {
    15.0
}
fn default_settle_move_mm() -> f64 {
    2.0
}
fn default_settle_turn_deg() -> f64 {
    2.0
}
fn default_max_penetration_mm() -> f64 {
    0.5
}
fn default_place_retries() -> u32 {
    5
}
fn default_reward() -> f64 {
    1.0
}

/// Experiment configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArrangementConfig {
    /// Region the engine edits.
    pub demonstrator: RegionSpec,
    /// Region the copier fills: the demonstrator region translated, same size, grid and yaw.
    pub copier: RegionSpec,
    /// Objects the engine places and removes.
    pub demonstrator_objects: Vec<ObjectSpec>,
    /// Objects the copier moves. Disjoint from the demonstrator's.
    pub copier_objects: Vec<ObjectSpec>,
    /// Bodies of the robot; an object touching one is held and never counts.
    pub robot_bodies: Vec<String>,
    /// Rank of the object's local axis that points up when it lies flat.
    #[serde(default = "default_flat_rank")]
    pub flat_up_rank: String,
    /// Largest tilt of a flat object, degrees.
    #[serde(default = "default_max_tilt_deg")]
    pub max_tilt_deg: f64,
    /// Largest angle difference that still matches, degrees.
    pub angle_tolerance_deg: f64,
    /// How long an object must stay put to count, seconds.
    pub settle_dwell_s: f64,
    /// Largest position change that still counts as staying put, millimetres.
    #[serde(default = "default_settle_move_mm")]
    pub settle_move_mm: f64,
    /// Largest angle change that still counts as staying put, degrees.
    #[serde(default = "default_settle_turn_deg")]
    pub settle_turn_deg: f64,
    /// Time the copier has for one turn, seconds.
    pub turn_time_limit_s: f64,
    /// Seconds per FEAGI burst, from the live refresh rate.
    pub burst_period_s: f64,
    /// Match level.
    pub level: MatchLevel,
    /// Turns in one attempt.
    pub turns_per_attempt: u32,
    /// The headings the demonstrator may give an object, degrees (an explicit list, not a count).
    pub angle_choices_deg: Vec<f64>,
    /// Fraction of cells, and of angle choices, held out for the test phase.
    pub test_fraction: f64,
    /// Seed of the deterministic train/test partition.
    pub split_seed: u64,
    /// Deepest overlap a placement may report, millimetres.
    #[serde(default = "default_max_penetration_mm")]
    pub max_penetration_mm: f64,
    /// Other cells tried when a placement overlaps something.
    #[serde(default = "default_place_retries")]
    pub place_retries: u32,
    /// Pain or pleasure magnitude at a turn end, in `[0, 1]`.
    #[serde(default = "default_reward")]
    pub reward_magnitude: f64,
    /// Keyframe the body returns to at an attempt start, when the model has one.
    #[serde(default)]
    pub reset_keyframe: Option<String>,
    /// Seeds of the train phase.
    pub train_seeds: Vec<u64>,
    /// Seeds of the test phase.
    pub test_seeds: Vec<u64>,
}

impl ArrangementConfig {
    /// Reject a config that cannot run.
    pub fn validate(&self) -> Result<(), TrainerError> {
        let bad = |m: &str| Err(TrainerError::Config(m.to_string()));
        for (name, r) in [
            ("demonstrator", &self.demonstrator),
            ("copier", &self.copier),
        ] {
            if r.rows == 0 || r.cols == 0 {
                return bad(&format!("{name} grid must have rows and cols > 0"));
            }
            if !(r.size_mm[0] > 0.0 && r.size_mm[1] > 0.0) {
                return bad(&format!("{name} size must be > 0"));
            }
        }
        let (d, c) = (&self.demonstrator, &self.copier);
        if (d.rows, d.cols) != (c.rows, c.cols) || d.size_mm != c.size_mm || d.yaw_deg != c.yaw_deg
        {
            return bad(
                "copier region must be the demonstrator region translated (same size, grid, yaw)",
            );
        }
        if self.demonstrator_objects.is_empty() || self.copier_objects.is_empty() {
            return bad("demonstrator and copier object sets must be non-empty");
        }
        let mut seen = BTreeSet::new();
        for o in self.demonstrator_objects.iter().chain(&self.copier_objects) {
            if !seen.insert(o.body.as_str()) {
                return bad(&format!(
                    "object {} appears twice: demonstrator and copier sets must be disjoint",
                    o.body
                ));
            }
            if !matches!(o.symmetry_period_deg as i64, 90 | 180 | 360)
                || o.symmetry_period_deg.fract() != 0.0
            {
                return bad("symmetry_period_deg must be 90, 180 or 360");
            }
            let f = o.forward_axis_local;
            if f.iter().any(|v| !v.is_finite()) || f[0].hypot(f[1]) < 1e-6 {
                return bad("forward_axis_local must be finite with a horizontal part");
            }
        }
        if self.robot_bodies.is_empty() {
            return bad("robot_bodies must be non-empty");
        }
        if self.copier_objects.len() < self.demonstrator_objects.len() {
            return bad("copier needs at least as many objects as the demonstrator");
        }
        if self.demonstrator_objects.len() as u32 > self.demonstrator.cell_count() {
            return bad("more demonstrator objects than cells");
        }
        for (n, v) in [
            ("angle_tolerance_deg", self.angle_tolerance_deg),
            ("settle_dwell_s", self.settle_dwell_s),
            ("turn_time_limit_s", self.turn_time_limit_s),
            ("burst_period_s", self.burst_period_s),
            ("max_tilt_deg", self.max_tilt_deg),
        ] {
            if !v.is_finite() || v <= 0.0 {
                return bad(&format!("{n} must be a finite value > 0"));
            }
        }
        if self.turn_time_limit_s <= self.settle_dwell_s {
            return bad("turn_time_limit_s must exceed settle_dwell_s");
        }
        if self.turns_per_attempt == 0 {
            return bad("turns_per_attempt must be > 0");
        }
        if self.angle_choices_deg.is_empty()
            || self.angle_choices_deg.iter().any(|a| !a.is_finite())
        {
            return bad("angle_choices_deg must list at least one finite angle");
        }
        for o in self.demonstrator_objects.iter().chain(&self.copier_objects) {
            if o.home_mm.iter().any(|v| !v.is_finite()) {
                return bad(&format!("home_mm of {} must be finite", o.body));
            }
        }
        if !(self.reward_magnitude >= 0.0 && self.reward_magnitude <= 1.0) {
            return bad("reward_magnitude must be in [0, 1]");
        }
        HeldOutSplit::new(self)?;
        if self.train_seeds.is_empty() || self.test_seeds.is_empty() {
            return bad("train and test seeds must be non-empty");
        }
        Ok(())
    }
}

/// splitmix64 step: the engine's only random source (seeded, reproducible).
fn next_u64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn pick(state: &mut u64, n: usize) -> usize {
    (next_u64(state) % n as u64) as usize
}

/// Deterministic train/test partition of cells and angle choices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldOutSplit {
    /// Cells used in the train phase.
    pub train_cells: Vec<u32>,
    /// Cells used only in the test phase.
    pub test_cells: Vec<u32>,
    /// Angle-choice indices used in the train phase.
    pub train_angles: Vec<u32>,
    /// Angle-choice indices used only in the test phase.
    pub test_angles: Vec<u32>,
}

fn partition(
    n: u32,
    fraction: f64,
    seed: u64,
    salt: u64,
) -> Result<(Vec<u32>, Vec<u32>), TrainerError> {
    let mut state = seed ^ salt;
    let mut ranked: Vec<(u64, u32)> = (0..n).map(|i| (next_u64(&mut state), i)).collect();
    ranked.sort();
    let test_n = ((f64::from(n) * fraction).round() as usize).clamp(0, n as usize);
    if test_n == 0 || test_n >= n as usize {
        return Err(TrainerError::Config(format!(
            "test_fraction {fraction} leaves no train or no test among {n} items"
        )));
    }
    let mut test: Vec<u32> = ranked[..test_n].iter().map(|p| p.1).collect();
    let mut train: Vec<u32> = ranked[test_n..].iter().map(|p| p.1).collect();
    test.sort_unstable();
    train.sort_unstable();
    Ok((train, test))
}

impl HeldOutSplit {
    /// Partition from the config; train and test never share a cell or an angle choice.
    pub fn new(config: &ArrangementConfig) -> Result<Self, TrainerError> {
        if !(config.test_fraction > 0.0 && config.test_fraction < 1.0) {
            return Err(TrainerError::Config(
                "test_fraction must be in (0, 1)".to_string(),
            ));
        }
        let (train_cells, test_cells) = partition(
            config.demonstrator.cell_count(),
            config.test_fraction,
            config.split_seed,
            0xC311,
        )?;
        let (train_angles, test_angles) = partition(
            config.angle_choices_deg.len() as u32,
            config.test_fraction,
            config.split_seed,
            0xA461,
        )?;
        Ok(Self {
            train_cells,
            test_cells,
            train_angles,
            test_angles,
        })
    }

    /// True when no cell and no angle choice is in both sets.
    pub fn is_disjoint(&self) -> bool {
        let overlap = |a: &[u32], b: &[u32]| a.iter().any(|x| b.contains(x));
        !overlap(&self.train_cells, &self.test_cells)
            && !overlap(&self.train_angles, &self.test_angles)
    }

    fn for_phase(&self, phase: &str) -> (&[u32], &[u32]) {
        if phase == "test" {
            (&self.test_cells, &self.test_angles)
        } else {
            (&self.train_cells, &self.train_angles)
        }
    }
}

/// Circular difference of two angles modulo `period`, in `[0, period / 2]`.
pub fn circular_diff_deg(a: f64, b: f64, period: f64) -> f64 {
    let d = (a - b).rem_euclid(period);
    d.min(period - d)
}

/// One settled, flat, free copier object, placed in a cell.
#[derive(Debug, Clone, PartialEq)]
pub struct CountedObject {
    /// Cell index in the copier region.
    pub cell: u32,
    /// Measured heading, degrees.
    pub yaw_deg: f64,
    /// Symmetry period of the object, degrees.
    pub period_deg: f64,
}

/// One object the demonstrator has placed.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedObject {
    /// Index into the demonstrator object set.
    pub object: usize,
    /// Cell index.
    pub cell: u32,
    /// Placed heading, degrees.
    pub yaw_deg: f64,
}

/// Do the copier's counted objects match what the demonstrator placed?
pub fn regions_match(
    level: MatchLevel,
    expected: &[PlacedObject],
    counted: &[CountedObject],
    tolerance_deg: f64,
) -> bool {
    if expected.len() != counted.len() {
        return false;
    }
    match level {
        MatchLevel::Count => true,
        MatchLevel::CellAndAngle => {
            let mut free: Vec<&CountedObject> = counted.iter().collect();
            for want in expected {
                let Some(at) = free.iter().position(|got| {
                    got.cell == want.cell
                        && circular_diff_deg(got.yaw_deg, want.yaw_deg, got.period_deg)
                            <= tolerance_deg
                }) else {
                    return false;
                };
                free.swap_remove(at);
            }
            free.is_empty()
        }
    }
}

/// One object's measurement.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectReading {
    /// Body origin, millimetres.
    pub position_mm: [f64; 3],
    /// Heading of the forward axis about +z, degrees; `None` when undefined.
    pub yaw_deg: Option<f64>,
    /// Tilt from the object's rest-up axis, radians.
    pub tilt_rad: f64,
    /// Rank of the local axis pointing up (`smallest`, `middle`, `largest`), when known.
    pub up_extent: Option<String>,
    /// The object touches a robot body.
    pub robot_contact: bool,
}

/// One overlap reported after a placement.
#[derive(Debug, Clone, PartialEq)]
pub struct PoseContact {
    /// Body overlapped.
    pub body: String,
    /// Deepest overlap, millimetres.
    pub penetration_mm: f64,
}

/// The controller's neutral physics actions this engine uses.
pub trait ArrangementControl {
    /// Return the robot to its start pose for a new attempt.
    fn begin(&mut self, seed: u64, keyframe: Option<&str>) -> Result<(), TrainerError>;
    /// Put one body at a pose (`quat` is w, x, y, z); nothing else is reset.
    fn set_pose(
        &mut self,
        body: &str,
        position_mm: [f64; 3],
        quat: [f64; 4],
    ) -> Result<Vec<PoseContact>, TrainerError>;
    /// Measure objects, in the order given, including contact with `robot_bodies`.
    fn measure(
        &mut self,
        objects: &[&ObjectSpec],
        robot_bodies: &[String],
    ) -> Result<Vec<ObjectReading>, TrainerError>;
}

/// What the demonstrator did in a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnAction {
    /// An object was placed.
    Add,
    /// An object was sent to parking.
    Remove,
}

/// One scored turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TurnRecord {
    /// Turn index within the attempt.
    pub turn: u32,
    /// Add or remove.
    pub action: TurnAction,
    /// Cell added to or removed from.
    pub cell: u32,
    /// Heading of the placed or removed object, degrees.
    pub yaw_deg: f64,
    /// The copier matched within the time limit.
    pub matched: bool,
    /// Seconds from the demonstrator's move to the match.
    pub time_to_match_s: Option<f64>,
    /// Level the turn was scored at.
    pub level: MatchLevel,
    /// The turn needed the copier to act (every add, and a remove when the copier area held a
    /// matching object). Turns that did not count neither way.
    pub judged: bool,
    /// Requested and measured pose of the demonstrator's placement (add turns only).
    #[serde(default)]
    pub placement: Option<PlacementPose>,
}

/// Requested and measured pose of one demonstrator placement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlacementPose {
    /// Requested position x, y in millimetres.
    pub requested_mm: [f64; 2],
    /// Requested heading, degrees.
    pub requested_yaw_deg: f64,
    /// Position the controller measured right after placing, when it answered.
    pub measured_mm: Option<[f64; 2]>,
    /// Heading the controller measured right after placing.
    pub measured_yaw_deg: Option<f64>,
    /// Distance between requested and measured position, millimetres.
    pub position_error_mm: Option<f64>,
    /// Circular heading difference (object symmetry period), degrees.
    pub yaw_error_deg: Option<f64>,
}

/// One finished attempt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArrangementAttemptRecord {
    /// Attempt seed.
    pub seed: u64,
    /// The scored turns.
    pub turns: Vec<TurnRecord>,
}

impl ArrangementAttemptRecord {
    /// Turns that matched.
    pub fn matched_turns(&self) -> usize {
        self.turns.iter().filter(|t| t.matched).count()
    }
}

/// Aggregate of one phase.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ArrangementPhaseReport {
    /// Attempts of this segment.
    pub attempts: Vec<ArrangementAttemptRecord>,
    /// A skip ended the segment early.
    pub skipped: bool,
}

impl ArrangementPhaseReport {
    fn rate(&self, action: Option<TurnAction>) -> f64 {
        let turns: Vec<&TurnRecord> = self
            .attempts
            .iter()
            .flat_map(|a| &a.turns)
            .filter(|t| t.judged)
            .filter(|t| action.is_none_or(|a| t.action == a))
            .collect();
        if turns.is_empty() {
            return 0.0;
        }
        turns.iter().filter(|t| t.matched).count() as f64 / turns.len() as f64
    }

    /// Metrics sent after the phase.
    pub fn metrics(&self) -> BTreeMap<String, f64> {
        BTreeMap::from([
            ("turn_match_rate".to_string(), self.rate(None)),
            (
                "add_match_rate".to_string(),
                self.rate(Some(TurnAction::Add)),
            ),
            (
                "remove_match_rate".to_string(),
                self.rate(Some(TurnAction::Remove)),
            ),
        ])
    }
}

/// Turns the pass bar needs from the test phase before it judges.
pub const PASS_BAR_TURNS: u32 = 10;

/// The default pass bar of a match level, over the test phase's turns: every one of
/// [`PASS_BAR_TURNS`] turns at `Count`, 8 of 10 at `CellAndAngle`.
pub fn default_pass_bar(level: MatchLevel) -> VerdictBar {
    VerdictBar {
        source: VerdictBarSource::TrainerSettings,
        rate_min: Some(match level {
            MatchLevel::Count => 1.0,
            MatchLevel::CellAndAngle => 0.8,
        }),
        successes_min: None,
        attempts_required: PASS_BAR_TURNS,
        is_default: true,
    }
}

/// Pass verdict of one arrangement phase, judged over its judged turns only (turns that needed
/// the copier to act; a turn is a success when the copier matched in time). `None` unless
/// `is_test_phase`, a `request` is given and at least one turn was judged. The bar's rate
/// applies to the judged turns whatever their number (see [`Verdict::evaluate_units`]).
pub fn arrangement_phase_verdict(
    phase: &ArrangementPhaseReport,
    is_test_phase: bool,
    request: Option<&VerdictRequest>,
) -> Option<Verdict> {
    let request = request?;
    let turns = phase
        .attempts
        .iter()
        .flat_map(|a| &a.turns)
        .filter(|t| t.judged);
    let total = turns.clone().count() as u32;
    let matched = turns.filter(|t| t.matched).count() as u32;
    let mut judged_request = request.clone();
    judged_request.bar.attempts_required = 1;
    Verdict::evaluate_units(
        &judged_request,
        is_test_phase,
        total,
        matched,
        "judged turns where the copier matched the demonstrator at the chosen level",
        "judged turns",
    )
}

/// Tracks how long each object has stayed put.
struct SettleTracker {
    since: BTreeMap<usize, (f64, [f64; 3], Option<f64>)>,
}

impl SettleTracker {
    fn update(&mut self, cfg: &ArrangementConfig, i: usize, t: f64, r: &ObjectReading) -> bool {
        let entry = self.since.entry(i).or_insert((t, r.position_mm, r.yaw_deg));
        let moved = (0..3)
            .map(|k| (r.position_mm[k] - entry.1[k]).powi(2))
            .sum::<f64>()
            .sqrt()
            > cfg.settle_move_mm;
        let turned = match (r.yaw_deg, entry.2) {
            (Some(a), Some(b)) => circular_diff_deg(a, b, 360.0) > cfg.settle_turn_deg,
            (None, None) => false,
            _ => true,
        };
        if moved || turned {
            *entry = (t, r.position_mm, r.yaw_deg);
        }
        t - entry.0 + 1e-9 >= cfg.settle_dwell_s
    }
}

fn yaw_quat(yaw_deg: f64) -> [f64; 4] {
    let h = yaw_deg.to_radians() / 2.0;
    [h.cos(), 0.0, 0.0, h.sin()]
}

/// Quaternion that gives `object` the heading `heading_deg`, lying flat.
fn heading_quat(object: &ObjectSpec, heading_deg: f64) -> [f64; 4] {
    yaw_quat(heading_deg - object.base_heading_deg())
}

fn on_surface(region: &RegionSpec, object: &ObjectSpec, cell: u32) -> [f64; 3] {
    let c = region.cell_center_mm(cell);
    [c[0], c[1], region.surface_z_mm + object.rest_height_mm]
}

/// Send an object back to its own scene position.
fn park(control: &mut dyn ArrangementControl, object: &ObjectSpec) -> Result<(), TrainerError> {
    control.set_pose(&object.body, object.home_mm, yaw_quat(0.0))?;
    Ok(())
}

/// Where one attempt writes and how it talks to FEAGI.
pub struct AttemptIo<'a, 's, 'd> {
    /// Advance one burst or write an affect signal.
    pub coach: &'a mut dyn FnMut(CoachWrite) -> Result<(), TrainerError>,
    /// Cooperative cancel.
    pub cancel: &'a CancelToken,
    /// Run-data destination.
    pub data: AttemptData<'s, 'd>,
}

/// Run one attempt of `turns_per_attempt` turns.
pub fn run_arrangement_attempt(
    cfg: &ArrangementConfig,
    split: &HeldOutSplit,
    control: &mut dyn ArrangementControl,
    seed: u64,
    train_affect: bool,
    io: AttemptIo<'_, '_, '_>,
) -> Result<ArrangementAttemptRecord, TrainerError> {
    let AttemptIo {
        coach,
        cancel,
        mut data,
    } = io;
    let phase = data.phase.to_string();
    let attempt = data.attempt;
    let at = |step: u64| EventTime {
        sim_time_s: None,
        step: Some(step),
        episode: Some(attempt),
        feagi_burst: None,
    };
    let (cells, angles) = split.for_phase(&phase);
    let (cells, angles) = (cells.to_vec(), angles.to_vec());
    let mut rng = seed ^ 0x5EED_AA77;

    control.begin(seed, cfg.reset_keyframe.as_deref())?;
    for o in cfg.demonstrator_objects.iter().chain(&cfg.copier_objects) {
        park(control, o)?;
    }
    if let Some(sink) = data.sink.as_deref_mut() {
        sink.event(at(0), "attempt_start", &format!("seed {seed}"));
    }

    let mut placed: Vec<PlacedObject> = Vec::new();
    let mut turns = Vec::new();
    for turn in 0..cfg.turns_per_attempt {
        cancel.interrupt("arrangement-copy run cancelled".to_string())?;
        let can_add = placed.len() < cfg.demonstrator_objects.len().min(cells.len());
        let action = if placed.is_empty() {
            TurnAction::Add
        } else if !can_add {
            TurnAction::Remove
        } else if next_u64(&mut rng).is_multiple_of(2) {
            TurnAction::Add
        } else {
            TurnAction::Remove
        };
        let copier_objects: Vec<&ObjectSpec> = cfg.copier_objects.iter().collect();
        let mut placement = None;
        let mut judged = true;
        let (cell, yaw_deg) = match action {
            TurnAction::Add => {
                let (cell, yaw, pose) =
                    add_object(cfg, control, &mut rng, &cells, &angles, &mut placed)?;
                placement = Some(pose);
                (cell, yaw)
            }
            TurnAction::Remove => {
                let victim = placed.remove(pick(&mut rng, placed.len()));
                park(control, &cfg.demonstrator_objects[victim.object])?;
                // The copier's state as the turn starts, before it can act.
                let readings = control.measure(&copier_objects, &cfg.robot_bodies)?;
                let mut fresh = SettleTracker {
                    since: BTreeMap::new(),
                };
                let counted = counted_objects(cfg, &mut fresh, 0.0, &readings, false);
                judged = remove_needs_action(cfg, &victim, &counted);
                (victim.cell, victim.yaw_deg)
            }
        };

        // Wait for the copier to match or the time to run out.
        let mut tracker = SettleTracker {
            since: BTreeMap::new(),
        };
        let mut elapsed = 0.0;
        let mut matched_at = None;
        let objects: Vec<&ObjectSpec> = cfg.copier_objects.iter().collect();
        while elapsed + 1e-9 < cfg.turn_time_limit_s {
            cancel.interrupt("arrangement-copy run cancelled".to_string())?;
            coach(CoachWrite::Step)?;
            elapsed += cfg.burst_period_s;
            let readings = control.measure(&objects, &cfg.robot_bodies)?;
            let counted = counted_objects(cfg, &mut tracker, elapsed, &readings, true);
            if regions_match(cfg.level, &placed, &counted, cfg.angle_tolerance_deg) {
                matched_at = Some(elapsed);
                break;
            }
        }
        let matched = matched_at.is_some();
        let record = TurnRecord {
            turn,
            action,
            cell,
            yaw_deg,
            matched,
            time_to_match_s: matched_at,
            level: cfg.level,
            judged,
            placement,
        };
        let pose = record.placement.as_ref();
        if let Some(sink) = data.sink.as_deref_mut() {
            sink.row(
                TURNS_TABLE,
                &[
                    RunDataValue::text(&phase),
                    RunDataValue::count(attempt),
                    RunDataValue::count(u64::from(turn)),
                    RunDataValue::Text(name_of(&action)),
                    RunDataValue::count(u64::from(cell)),
                    RunDataValue::Float(yaw_deg),
                    RunDataValue::Bool(matched),
                    RunDataValue::opt_float(matched_at),
                    RunDataValue::Text(name_of(&cfg.level)),
                    RunDataValue::Bool(judged),
                    RunDataValue::opt_float(pose.map(|p| p.requested_mm[0])),
                    RunDataValue::opt_float(pose.map(|p| p.requested_mm[1])),
                    RunDataValue::opt_float(pose.map(|p| p.requested_yaw_deg)),
                    RunDataValue::opt_float(pose.and_then(|p| p.measured_mm).map(|m| m[0])),
                    RunDataValue::opt_float(pose.and_then(|p| p.measured_mm).map(|m| m[1])),
                    RunDataValue::opt_float(pose.and_then(|p| p.measured_yaw_deg)),
                    RunDataValue::opt_float(pose.and_then(|p| p.position_error_mm)),
                    RunDataValue::opt_float(pose.and_then(|p| p.yaw_error_deg)),
                ],
            );
        }
        if train_affect {
            let signal = RewardSignal {
                channel: if matched {
                    AffectChannel::Pleasure
                } else {
                    AffectChannel::Pain
                },
                magnitude: cfg.reward_magnitude,
            };
            if let Some(sink) = data.sink.as_deref_mut() {
                sink.event(
                    at(u64::from(turn)),
                    "affect",
                    &format!("{:?} {}", signal.channel, signal.magnitude).to_lowercase(),
                );
            }
            coach(CoachWrite::Affect(signal))?;
        }
        turns.push(record);
    }
    let record = ArrangementAttemptRecord { seed, turns };
    if let Some(sink) = data.sink.as_deref_mut() {
        sink.event(
            at(u64::from(cfg.turns_per_attempt)),
            "attempt_end",
            &format!("{}/{}", record.matched_turns(), record.turns.len()),
        );
    }
    Ok(record)
}

/// Does a remove turn need the copier to act? True when the copier area holds an object that
/// matches the one removed (level count: any object; level cell_and_angle: same cell and angle).
fn remove_needs_action(
    cfg: &ArrangementConfig,
    victim: &PlacedObject,
    counted: &[CountedObject],
) -> bool {
    match cfg.level {
        MatchLevel::Count => !counted.is_empty(),
        MatchLevel::CellAndAngle => counted.iter().any(|c| {
            c.cell == victim.cell
                && circular_diff_deg(c.yaw_deg, victim.yaw_deg, c.period_deg)
                    <= cfg.angle_tolerance_deg
        }),
    }
}

/// Objects that count: settled, flat, free of the robot, inside the copier region.
fn counted_objects(
    cfg: &ArrangementConfig,
    tracker: &mut SettleTracker,
    t: f64,
    readings: &[ObjectReading],
    require_settled: bool,
) -> Vec<CountedObject> {
    let max_tilt = cfg.max_tilt_deg.to_radians();
    let mut out = Vec::new();
    for (i, r) in readings.iter().enumerate() {
        let settled = tracker.update(cfg, i, t, r) || !require_settled;
        let flat =
            r.tilt_rad <= max_tilt && r.up_extent.as_deref().is_none_or(|u| u == cfg.flat_up_rank);
        let Some(cell) = cfg.copier.cell_of(r.position_mm[0], r.position_mm[1]) else {
            continue;
        };
        let Some(yaw_deg) = r.yaw_deg else { continue };
        if settled && flat && !r.robot_contact {
            out.push(CountedObject {
                cell,
                yaw_deg,
                period_deg: cfg.copier_objects[i].symmetry_period_deg,
            });
        }
    }
    out
}

/// Place one free demonstrator object in a free cell; retry other cells on overlap.
fn add_object(
    cfg: &ArrangementConfig,
    control: &mut dyn ArrangementControl,
    rng: &mut u64,
    cells: &[u32],
    angles: &[u32],
    placed: &mut Vec<PlacedObject>,
) -> Result<(u32, f64, PlacementPose), TrainerError> {
    let in_use: BTreeSet<usize> = placed.iter().map(|p| p.object).collect();
    let free_objects: Vec<usize> = (0..cfg.demonstrator_objects.len())
        .filter(|i| !in_use.contains(i))
        .collect();
    let object = free_objects[pick(rng, free_objects.len())];
    let spec = &cfg.demonstrator_objects[object];
    // A cell is free when the engine has nothing there and no placed object measures there.
    let measured: Vec<&ObjectSpec> = placed
        .iter()
        .map(|p| &cfg.demonstrator_objects[p.object])
        .collect();
    let mut taken: BTreeSet<u32> = placed.iter().map(|p| p.cell).collect();
    if !measured.is_empty() {
        for r in control.measure(&measured, &cfg.robot_bodies)? {
            if let Some(c) = cfg.demonstrator.cell_of(r.position_mm[0], r.position_mm[1]) {
                taken.insert(c);
            }
        }
    }
    let mut candidates: Vec<u32> = cells
        .iter()
        .copied()
        .filter(|c| !taken.contains(c))
        .collect();
    for _ in 0..=cfg.place_retries {
        if candidates.is_empty() {
            break;
        }
        let cell = candidates.swap_remove(pick(rng, candidates.len()));
        let k = angles[pick(rng, angles.len())];
        let yaw_deg = cfg.angle_choices_deg[k as usize];
        let target = on_surface(&cfg.demonstrator, spec, cell);
        let contacts = control.set_pose(&spec.body, target, heading_quat(spec, yaw_deg))?;
        if contacts
            .iter()
            .all(|c| c.penetration_mm <= cfg.max_penetration_mm)
        {
            placed.push(PlacedObject {
                object,
                cell,
                yaw_deg,
            });
            // Read the pose back right after placing.
            let reading = control
                .measure(&[spec], &cfg.robot_bodies)?
                .into_iter()
                .next();
            let measured_mm = reading
                .as_ref()
                .map(|r| [r.position_mm[0], r.position_mm[1]]);
            let measured_yaw_deg = reading.as_ref().and_then(|r| r.yaw_deg);
            let pose = PlacementPose {
                requested_mm: [target[0], target[1]],
                requested_yaw_deg: yaw_deg,
                measured_mm,
                measured_yaw_deg,
                position_error_mm: measured_mm.map(|m| (m[0] - target[0]).hypot(m[1] - target[1])),
                yaw_error_deg: measured_yaw_deg
                    .map(|m| circular_diff_deg(m, yaw_deg, spec.symmetry_period_deg)),
            };
            return Ok((cell, yaw_deg, pose));
        }
        park(control, spec)?;
    }
    Err(TrainerError::Runtime(
        "no free cell accepted the placement without overlap".to_string(),
    ))
}

fn turns_spec() -> TableSpec {
    TableSpec {
        name: TURNS_TABLE.to_string(),
        description: "One row per scored turn.".to_string(),
        columns: vec![
            ColumnSpec::unitless("phase", "Phase the turn belongs to."),
            ColumnSpec::unitless("attempt", "Attempt index within the phase."),
            ColumnSpec::unitless("turn", "Turn index within the attempt."),
            ColumnSpec::unitless("action", "add or remove."),
            ColumnSpec::unitless("cell", "Cell index added to or removed from."),
            ColumnSpec::with_unit("yaw", "deg", "Heading of the placed or removed object."),
            ColumnSpec::unitless("matched", "The copier matched within the time limit."),
            ColumnSpec::with_unit("time_to_match_s", "s", "Seconds to the match."),
            ColumnSpec::unitless("level", "Match level."),
            ColumnSpec::unitless(
                "judged",
                "The turn needed the copier to act (every add; a remove when the copier area held a matching object).",
            ),
            ColumnSpec::with_unit("requested_x", "mm", "Requested x of the demonstrator placement."),
            ColumnSpec::with_unit("requested_y", "mm", "Requested y of the demonstrator placement."),
            ColumnSpec::with_unit("requested_yaw", "deg", "Requested heading of the placement."),
            ColumnSpec::with_unit("measured_x", "mm", "Measured x right after placing."),
            ColumnSpec::with_unit("measured_y", "mm", "Measured y right after placing."),
            ColumnSpec::with_unit("measured_yaw", "deg", "Measured heading right after placing."),
            ColumnSpec::with_unit("position_error", "mm", "Distance between requested and measured position."),
            ColumnSpec::with_unit("yaw_error", "deg", "Circular heading error (object symmetry period)."),
        ],
    }
}

fn attempts_spec() -> TableSpec {
    TableSpec {
        name: ATTEMPTS_TABLE.to_string(),
        description: "One row per finished attempt.".to_string(),
        columns: vec![
            ColumnSpec::unitless("phase", "Phase the attempt belongs to."),
            ColumnSpec::unitless("attempt", "Attempt index within the phase."),
            ColumnSpec::unitless("seed", "Attempt seed."),
            ColumnSpec::unitless("turns", "Turns played."),
            ColumnSpec::unitless("matched_turns", "Turns that matched."),
        ],
    }
}

/// Run controls this engine's loop honours (pause, skip and cancel; at the attempt).
pub const CONTROL: crate::control::EngineControl = crate::control::EngineControl {
    pause: true,
    skip: true,
    cancel: true,
    boundary: crate::control::ControlBoundary::Attempt,
};

/// Scorecard for one phase. Train and test share dataset identity so a protocol evaluation can
/// compare them.
pub fn arrangement_phase_scorecard(
    scorecard_id: &str,
    connectome_hash: &str,
    genome_schema_version: u32,
    split_id: &str,
    dataset_asset_id: &str,
    dataset_content_hash: &str,
    phase: &ArrangementPhaseReport,
) -> Scorecard {
    let version = crate::reach_hold::trainer_package_version();
    Scorecard {
        schema_version: crate::contracts::scorecard::SCHEMA_VERSION,
        scorecard_id: ScorecardId(scorecard_id.to_string()),
        connectome_hash: ConnectomeHash(connectome_hash.to_string()),
        genome_version_id: None,
        genome_schema_version: Some(genome_schema_version),
        dataset_asset_id: DatasetAssetId(dataset_asset_id.to_string()),
        dataset_version: "1".to_string(),
        dataset_content_hash: ContentHash(dataset_content_hash.to_string()),
        evaluation_protocol_version: EvaluationProtocolVersion("arrangement-copy-v1".to_string()),
        metric_pack: PluginRef {
            id: PluginId(EpisodicControlMetricPack::PLUGIN_ID.to_string()),
            version: version.to_string(),
        },
        split_id: SplitId(split_id.to_string()),
        backend_fingerprint: BackendFingerprint {
            backend: BackendKind::Cpu,
            descriptor: "desktop-cpu".to_string(),
            quantization: None,
            trainer_version: version.to_string(),
            feagi_core_version: version.to_string(),
        },
        metrics: phase.metrics(),
        class_breakdown: Vec::new(),
        confusion: None,
        metric_stats: None,
        status: ScorecardStatus::SelfReported,
        visibility: ScorecardVisibility::Local,
        skip: None,
        elapsed_ms: None,
        sample_draw_seed: None,
        verdict: None,
        metadata: BTreeMap::new(),
    }
}

/// One phase and the run its progress events belong to.
pub struct ArrangementPhaseRun<'a> {
    /// `train` or `test`.
    pub phase: &'a str,
    /// Run the events are stamped with.
    pub run_id: &'a RunId,
}

/// Run one phase from `resume.first_index`. The test phase writes no reward.
#[allow(clippy::too_many_arguments)]
pub fn run_arrangement_phase(
    cfg: &ArrangementConfig,
    run: &ArrangementPhaseRun<'_>,
    resume: &ResumeFrom,
    control: &mut dyn ArrangementControl,
    coach: &mut dyn FnMut(CoachWrite) -> Result<(), TrainerError>,
    events: &mut dyn RunEventSink,
    cancel: &CancelToken,
    data: Option<&mut (dyn RunDataSink + '_)>,
) -> Result<(ArrangementPhaseReport, ResumeExport), TrainerError> {
    if run.phase != "train" && run.phase != "test" {
        return Err(TrainerError::Config(
            "arrangement phase must be train or test".to_string(),
        ));
    }
    cfg.validate()?;
    let split = HeldOutSplit::new(cfg)?;
    let seeds = if run.phase == "train" {
        &cfg.train_seeds
    } else {
        &cfg.test_seeds
    };
    let train_affect = run.phase == "train";
    let outcome = run_phase_loop(
        &PhaseSpec {
            phase: run.phase,
            seeds,
            run_id: run.run_id,
            label: "arrangement-copy",
            tables: vec![turns_spec(), attempts_spec()],
        },
        resume,
        events,
        cancel,
        data,
        &mut |seed, attempt_data| {
            run_arrangement_attempt(
                cfg,
                &split,
                control,
                seed,
                train_affect,
                AttemptIo {
                    coach,
                    cancel,
                    data: attempt_data,
                },
            )
        },
        &|phase, index, record| {
            vec![
                RunDataValue::text(phase),
                RunDataValue::count(index),
                RunDataValue::count(record.seed),
                RunDataValue::count(record.turns.len() as u64),
                RunDataValue::count(record.matched_turns() as u64),
            ]
        },
    )?;
    let report = ArrangementPhaseReport {
        attempts: outcome.attempts,
        skipped: outcome.skipped,
    };
    events.emit(RunEvent::new(
        run.run_id.clone(),
        RunEventKind::MetricUpdate {
            scope: MetricScope::Aggregate,
            metrics: report.metrics(),
            class_breakdown: Vec::new(),
            confusion: None,
        },
    ));
    Ok((report, outcome.export))
}

/// [`ArrangementControl`] over a controller's HTTP control server.
pub struct HttpArrangementControl {
    http: HttpControl,
}

impl HttpArrangementControl {
    /// `base_url` is `http://host:port` with no path.
    pub fn new(base_url: &str, timeout: Duration) -> Result<Self, TrainerError> {
        Ok(Self {
            http: HttpControl::new(base_url, timeout, "arrangement control")?,
        })
    }
}

impl ArrangementControl for HttpArrangementControl {
    fn begin(&mut self, _seed: u64, keyframe: Option<&str>) -> Result<(), TrainerError> {
        let mut body = serde_json::json!({"action": "reset_episode"});
        if let Some(k) = keyframe {
            body["keyframe"] = serde_json::Value::String(k.to_string());
        }
        self.http.command(&body).map(|_| ())
    }

    fn set_pose(
        &mut self,
        body: &str,
        position_mm: [f64; 3],
        quat: [f64; 4],
    ) -> Result<Vec<PoseContact>, TrainerError> {
        let reply = self.http.command(&serde_json::json!({
            "action": "set_body_pose",
            "body": body,
            "position_mm": position_mm,
            "quat": quat,
        }))?;
        let list = reply
            .get("contacts")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| TrainerError::Runtime("set_body_pose reply has no contacts".into()))?;
        list.iter()
            .map(|c| {
                Ok(PoseContact {
                    body: c
                        .get("body")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    penetration_mm: c
                        .get("penetration_mm")
                        .and_then(serde_json::Value::as_f64)
                        .ok_or_else(|| {
                            TrainerError::Runtime("contact has no penetration_mm".into())
                        })?,
                })
            })
            .collect()
    }

    fn measure(
        &mut self,
        objects: &[&ObjectSpec],
        robot_bodies: &[String],
    ) -> Result<Vec<ObjectReading>, TrainerError> {
        let names: Vec<&str> = objects.iter().map(|o| o.body.as_str()).collect();
        let forward: serde_json::Map<String, serde_json::Value> = objects
            .iter()
            .map(|o| (o.body.clone(), serde_json::json!(o.forward_axis_local)))
            .collect();
        let contacts: Vec<serde_json::Value> = names
            .iter()
            .map(|n| serde_json::json!({"a": [n], "b": robot_bodies}))
            .collect();
        let reply = self.http.command(&serde_json::json!({
            "action": "measure",
            "bodies": names,
            "forward_axis_local": forward,
            "contacts": contacts,
        }))?;
        let sets = reply
            .get("contacts")
            .and_then(serde_json::Value::as_array)
            .filter(|s| s.len() == objects.len())
            .ok_or_else(|| {
                TrainerError::Runtime("measure returned the wrong contact sets".into())
            })?;
        objects
            .iter()
            .zip(sets)
            .map(|(o, set)| {
                let b = reply
                    .get("bodies")
                    .and_then(|b| b.get(&o.body))
                    .ok_or_else(|| {
                        TrainerError::Runtime(format!("measure has no body {}", o.body))
                    })?;
                let pos = b
                    .get("pos")
                    .and_then(serde_json::Value::as_array)
                    .filter(|a| a.len() == 3)
                    .ok_or_else(|| TrainerError::Runtime("measure has no pos".into()))?;
                let m = |i: usize| pos[i].as_f64().unwrap_or(f64::NAN) * 1000.0;
                Ok(ObjectReading {
                    position_mm: [m(0), m(1), m(2)],
                    yaw_deg: b
                        .get("heading")
                        .and_then(|h| h.get("yaw_rad"))
                        .and_then(serde_json::Value::as_f64)
                        .map(f64::to_degrees),
                    tilt_rad: b
                        .get("tilt_rad")
                        .and_then(serde_json::Value::as_f64)
                        .unwrap_or(0.0),
                    up_extent: b
                        .get("up_extent")
                        .and_then(|v| v.as_str())
                        .map(str::to_string),
                    robot_contact: set
                        .get("touching")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control::{CancelToken, NoopEventSink};
    use crate::run_data::RecordingRunDataSink;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn region(cx: f64) -> RegionSpec {
        RegionSpec {
            center_mm: [cx, 0.0],
            size_mm: [90.0, 90.0],
            rows: 3,
            cols: 3,
            yaw_deg: 0.0,
            surface_z_mm: 0.0,
        }
    }

    fn objects(prefix: &str, n: usize, home_x: f64) -> Vec<ObjectSpec> {
        (0..n)
            .map(|i| ObjectSpec {
                body: format!("{prefix}{i}"),
                forward_axis_local: [0.0, 1.0, 0.0],
                symmetry_period_deg: 180.0,
                rest_height_mm: 7.0,
                home_mm: [home_x, 40.0 * i as f64, 0.0],
            })
            .collect()
    }

    fn config(level: MatchLevel) -> ArrangementConfig {
        ArrangementConfig {
            demonstrator: region(0.0),
            copier: region(300.0),
            demonstrator_objects: objects("d", 4, -500.0),
            copier_objects: objects("c", 4, 700.0),
            robot_bodies: vec!["hand".to_string()],
            flat_up_rank: default_flat_rank(),
            max_tilt_deg: 15.0,
            angle_tolerance_deg: 20.0,
            settle_dwell_s: 0.3,
            settle_move_mm: 2.0,
            settle_turn_deg: 2.0,
            turn_time_limit_s: 3.0,
            burst_period_s: 0.1,
            level,
            turns_per_attempt: 10,
            angle_choices_deg: (0..12).map(|k| f64::from(k) * 15.0).collect(),
            test_fraction: 0.34,
            split_seed: 7,
            max_penetration_mm: 0.5,
            place_retries: 5,
            reward_magnitude: 1.0,
            reset_keyframe: None,
            train_seeds: vec![1, 2, 3, 4, 5],
            test_seeds: vec![11, 12],
        }
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Copier {
        NoOp,
        Exact,
        /// Right cell, angle off by 45 degrees (beyond the 20 degree tolerance) on odd turns.
        OddTurnsWrongAngle,
    }

    struct Body {
        pos: [f64; 3],
        heading_deg: f64,
        tilt_rad: f64,
        held: bool,
    }

    struct World {
        cfg: ArrangementConfig,
        bodies: BTreeMap<String, Body>,
        copier: Copier,
        steps: u32,
        turn_changes: u32,
        last_demo: Vec<(u32, i64)>,
        /// Ground truth per turn: did the copier end the turn in the demonstrator's state.
        truth: Vec<bool>,
        tilt_all: bool,
        hold_all: bool,
    }

    type Shared = Rc<RefCell<World>>;

    fn new_world(cfg: &ArrangementConfig, copier: Copier) -> Shared {
        Rc::new(RefCell::new(World {
            cfg: cfg.clone(),
            bodies: BTreeMap::new(),
            copier,
            steps: 0,
            turn_changes: 0,
            last_demo: Vec::new(),
            truth: Vec::new(),
            tilt_all: false,
            hold_all: false,
        }))
    }

    impl World {
        fn demo_state(&self) -> Vec<(u32, f64, usize)> {
            let mut v: Vec<(u32, f64, usize)> = Vec::new();
            for (i, o) in self.cfg.demonstrator_objects.iter().enumerate() {
                if let Some(b) = self.bodies.get(&o.body) {
                    if let Some(c) = self.cfg.demonstrator.cell_of(b.pos[0], b.pos[1]) {
                        v.push((c, b.heading_deg, i));
                    }
                }
            }
            v.sort_by_key(|x| x.0);
            v
        }

        fn copier_act(&mut self) {
            if self.copier == Copier::NoOp {
                return;
            }
            let demo = self.demo_state();
            let key: Vec<(u32, i64)> = demo.iter().map(|d| (d.0, d.1.round() as i64)).collect();
            if key != self.last_demo {
                self.last_demo = key;
                self.turn_changes += 1;
                let wrong = self.copier == Copier::OddTurnsWrongAngle
                    && self.turn_changes.is_multiple_of(2);
                self.truth.push(!wrong || demo.is_empty());
            }
            let wrong =
                self.copier == Copier::OddTurnsWrongAngle && self.turn_changes.is_multiple_of(2);
            let cfg = self.cfg.clone();
            for (k, o) in cfg.copier_objects.iter().enumerate() {
                let b = self.bodies.get_mut(&o.body).unwrap();
                if let Some(d) = demo.get(k) {
                    let c = cfg.copier.cell_center_mm(d.0);
                    b.pos = [c[0], c[1], 7.0];
                    b.heading_deg = d.1 + if wrong { 45.0 } else { 0.0 };
                } else {
                    b.pos = o.home_mm;
                }
            }
        }
    }

    struct FakeControl(Shared);

    impl ArrangementControl for FakeControl {
        fn begin(&mut self, _s: u64, _k: Option<&str>) -> Result<(), TrainerError> {
            Ok(())
        }
        fn set_pose(
            &mut self,
            body: &str,
            p: [f64; 3],
            q: [f64; 4],
        ) -> Result<Vec<PoseContact>, TrainerError> {
            let mut w = self.0.borrow_mut();
            let spec = w
                .cfg
                .demonstrator_objects
                .iter()
                .chain(&w.cfg.copier_objects)
                .find(|o| o.body == body)
                .unwrap()
                .clone();
            let heading = 2.0 * q[3].atan2(q[0]).to_degrees() + spec.base_heading_deg();
            // Overlap with any other body within 10 mm in the plane.
            let crowded = w
                .bodies
                .iter()
                .any(|(n, b)| n != body && (b.pos[0] - p[0]).hypot(b.pos[1] - p[1]) < 10.0);
            w.bodies.insert(
                body.to_string(),
                Body {
                    pos: p,
                    heading_deg: heading,
                    tilt_rad: 0.0,
                    held: false,
                },
            );
            Ok(if crowded {
                vec![PoseContact {
                    body: "other".into(),
                    penetration_mm: 5.0,
                }]
            } else {
                vec![]
            })
        }
        fn measure(
            &mut self,
            objects: &[&ObjectSpec],
            _r: &[String],
        ) -> Result<Vec<ObjectReading>, TrainerError> {
            let w = self.0.borrow();
            Ok(objects
                .iter()
                .map(|o| {
                    let b = &w.bodies[&o.body];
                    ObjectReading {
                        position_mm: b.pos,
                        yaw_deg: Some(b.heading_deg.rem_euclid(360.0)),
                        tilt_rad: if w.tilt_all { 1.0 } else { b.tilt_rad },
                        up_extent: Some("smallest".to_string()),
                        robot_contact: w.hold_all || b.held,
                    }
                })
                .collect())
        }
    }

    struct Run {
        report: ArrangementPhaseReport,
        affects: Vec<AffectChannel>,
        sink: RecordingRunDataSink,
        world: Shared,
    }

    fn run_with(
        cfg: &ArrangementConfig,
        copier: Copier,
        phase: &str,
        tweak: impl Fn(&mut World),
    ) -> Run {
        let world = new_world(cfg, copier);
        tweak(&mut world.borrow_mut());
        let mut control = FakeControl(world.clone());
        let mut affects = Vec::new();
        let mut sink = RecordingRunDataSink::default();
        let w2 = world.clone();
        let mut coach = |w: CoachWrite| {
            match w {
                CoachWrite::Step => {
                    let mut wb = w2.borrow_mut();
                    wb.steps += 1;
                    wb.copier_act();
                }
                CoachWrite::Affect(s) => affects.push(s.channel),
            }
            Ok(())
        };
        let (report, _) = run_arrangement_phase(
            cfg,
            &ArrangementPhaseRun {
                phase,
                run_id: &RunId("t".to_string()),
            },
            &ResumeFrom::default(),
            &mut control,
            &mut coach,
            &mut NoopEventSink,
            &CancelToken::new(),
            Some(&mut sink),
        )
        .unwrap();
        Run {
            report,
            affects,
            sink,
            world,
        }
    }

    fn all_turns(r: &Run) -> Vec<&TurnRecord> {
        r.report.attempts.iter().flat_map(|a| &a.turns).collect()
    }

    #[test]
    fn scripted_copier_scores_every_turn_on_both_levels() {
        for level in [MatchLevel::Count, MatchLevel::CellAndAngle] {
            let r = run_with(&config(level), Copier::Exact, "train", |_| {});
            let t = all_turns(&r);
            let matched = t.iter().filter(|t| t.matched).count();
            println!("{level:?}: matched {matched}/{}", t.len());
            assert_eq!(t.len(), 50);
            assert_eq!(matched, 50);
            // The first 10 turns (attempt 0) are the "10 of 10" bar.
            assert_eq!(r.report.attempts[0].matched_turns(), 10);
        }
    }

    #[test]
    fn noop_copier_matches_no_add_turn() {
        for level in [MatchLevel::Count, MatchLevel::CellAndAngle] {
            let r = run_with(&config(level), Copier::NoOp, "train", |_| {});
            let adds: Vec<_> = all_turns(&r)
                .into_iter()
                .filter(|t| t.action == TurnAction::Add)
                .collect();
            assert!(!adds.is_empty());
            assert_eq!(adds.iter().filter(|t| t.matched).count(), 0);
        }
    }

    #[test]
    fn scorer_agrees_with_ground_truth_on_50_seeded_turns() {
        // Level 2; the copier is right on even turns and 45 degrees off on odd ones. Ground
        // truth comes from how the fake placed the copier, not from the scorer.
        let cfg = config(MatchLevel::CellAndAngle);
        let r = run_with(&cfg, Copier::OddTurnsWrongAngle, "train", |_| {});
        let w = r.world.borrow();
        let turns = all_turns(&r);
        assert_eq!(turns.len(), 50);
        assert_eq!(w.truth.len(), 50);
        let agree = turns
            .iter()
            .zip(&w.truth)
            .filter(|(t, truth)| t.matched == **truth)
            .count();
        println!(
            "scorer agrees with ground truth on {agree}/50 turns (steps {})",
            w.steps
        );
        assert_eq!(agree, 50);
    }

    #[test]
    fn angle_tolerance_and_symmetry() {
        let want = [PlacedObject {
            object: 0,
            cell: 4,
            yaw_deg: 10.0,
        }];
        let got = |yaw: f64| {
            [CountedObject {
                cell: 4,
                yaw_deg: yaw,
                period_deg: 180.0,
            }]
        };
        let m = |yaw: f64| regions_match(MatchLevel::CellAndAngle, &want, &got(yaw), 20.0);
        assert!(m(29.5), "just inside tolerance");
        assert!(!m(30.5), "just outside tolerance");
        let one = [PlacedObject {
            object: 0,
            cell: 4,
            yaw_deg: 1.0,
        }];
        assert!(
            regions_match(MatchLevel::CellAndAngle, &one, &got(179.0), 20.0),
            "179 vs 1 at period 180"
        );
        let quarter = [CountedObject {
            cell: 4,
            yaw_deg: 89.0,
            period_deg: 90.0,
        }];
        assert!(
            regions_match(MatchLevel::CellAndAngle, &one, &quarter, 20.0),
            "89 vs 1 at period 90"
        );
        let wrong_cell = [CountedObject {
            cell: 5,
            yaw_deg: 10.0,
            period_deg: 180.0,
        }];
        assert!(!regions_match(
            MatchLevel::CellAndAngle,
            &want,
            &wrong_cell,
            20.0
        ));
        assert!(regions_match(MatchLevel::Count, &want, &wrong_cell, 20.0));
    }

    #[test]
    fn held_object_does_not_score() {
        for level in [MatchLevel::Count, MatchLevel::CellAndAngle] {
            let r = run_with(&config(level), Copier::Exact, "train", |w| {
                w.hold_all = true
            });
            let adds = all_turns(&r)
                .into_iter()
                .filter(|t| t.action == TurnAction::Add);
            assert_eq!(adds.filter(|t| t.matched).count(), 0);
        }
    }

    #[test]
    fn tilted_object_fails_level_two() {
        let r = run_with(
            &config(MatchLevel::CellAndAngle),
            Copier::Exact,
            "train",
            |w| w.tilt_all = true,
        );
        let adds = all_turns(&r)
            .into_iter()
            .filter(|t| t.action == TurnAction::Add);
        assert_eq!(adds.filter(|t| t.matched).count(), 0);
    }

    #[test]
    fn train_and_test_sets_are_disjoint_and_test_gives_no_reward() {
        let cfg = config(MatchLevel::CellAndAngle);
        let split = HeldOutSplit::new(&cfg).unwrap();
        assert!(split.is_disjoint());
        assert_eq!(split, HeldOutSplit::new(&cfg).unwrap(), "deterministic");
        assert!(!split.test_cells.is_empty() && !split.test_angles.is_empty());
        let test = run_with(&cfg, Copier::Exact, "test", |_| {});
        assert!(
            test.affects.is_empty(),
            "test phase wrote {} signals",
            test.affects.len()
        );
        for t in all_turns(&test) {
            assert!(
                split.test_cells.contains(&t.cell),
                "test turn used a train cell"
            );
        }
        let train = run_with(&cfg, Copier::Exact, "train", |_| {});
        assert_eq!(train.affects.len(), 50);
        assert!(train.affects.iter().all(|a| *a == AffectChannel::Pleasure));
        for t in all_turns(&train) {
            assert!(split.train_cells.contains(&t.cell));
        }
        let noop = run_with(&cfg, Copier::NoOp, "train", |_| {});
        assert!(noop.affects.contains(&AffectChannel::Pain));
        // turns table has one row per turn.
        assert_eq!(train.sink.rows_of(TURNS_TABLE).len(), 50);
    }

    #[test]
    fn overlapping_placement_is_retried_in_another_cell() {
        // A stray body sits in every train cell but one: placements overlap and are retried.
        let mut cfg = config(MatchLevel::Count);
        cfg.demonstrator_objects.truncate(1);
        cfg.copier_objects.truncate(1);
        let split = HeldOutSplit::new(&cfg).unwrap();
        let free = split.train_cells[0];
        let r = run_with(&cfg, Copier::Exact, "train", |w| {
            for (k, c) in split.train_cells.iter().enumerate() {
                if *c != free {
                    let p = cfg.demonstrator.cell_center_mm(*c);
                    w.bodies.insert(
                        format!("stray{k}"),
                        Body {
                            pos: [p[0], p[1], 7.0],
                            heading_deg: 0.0,
                            tilt_rad: 0.0,
                            held: false,
                        },
                    );
                }
            }
        });
        let adds: Vec<_> = all_turns(&r)
            .into_iter()
            .filter(|t| t.action == TurnAction::Add)
            .collect();
        assert!(!adds.is_empty());
        assert!(adds.iter().all(|t| t.cell == free));
    }

    fn phase_of(matched: usize, total: usize, level: MatchLevel) -> ArrangementPhaseReport {
        let turns = (0..total)
            .map(|i| TurnRecord {
                turn: i as u32,
                action: TurnAction::Add,
                cell: 0,
                yaw_deg: 0.0,
                matched: i < matched,
                time_to_match_s: None,
                level,
                judged: true,
                placement: None,
            })
            .collect();
        ArrangementPhaseReport {
            attempts: vec![ArrangementAttemptRecord { seed: 1, turns }],
            skipped: false,
        }
    }

    fn request_for(level: MatchLevel) -> VerdictRequest {
        VerdictRequest {
            behavior_id: Some("copy".to_string()),
            bar: default_pass_bar(level),
        }
    }

    #[test]
    fn count_level_passes_only_when_every_test_turn_matched() {
        let req = request_for(MatchLevel::Count);
        let pass =
            arrangement_phase_verdict(&phase_of(10, 10, MatchLevel::Count), true, Some(&req))
                .unwrap();
        assert!(pass.passed);
        assert_eq!((pass.attempts, pass.successes), (10, 10));
        assert!(pass.rule.contains("judged turns"), "{}", pass.rule);
        let fail = arrangement_phase_verdict(&phase_of(9, 10, MatchLevel::Count), true, Some(&req))
            .unwrap();
        assert!(!fail.passed);
    }

    #[test]
    fn cell_and_angle_level_passes_at_eight_of_ten() {
        let level = MatchLevel::CellAndAngle;
        let req = request_for(level);
        let pass = arrangement_phase_verdict(&phase_of(8, 10, level), true, Some(&req)).unwrap();
        assert!(pass.passed);
        let fail = arrangement_phase_verdict(&phase_of(7, 10, level), true, Some(&req)).unwrap();
        assert!(!fail.passed);
    }

    #[test]
    fn only_a_test_phase_with_enough_turns_gets_a_verdict() {
        let level = MatchLevel::Count;
        let req = request_for(level);
        assert!(arrangement_phase_verdict(&phase_of(10, 10, level), false, Some(&req)).is_none());
        assert!(arrangement_phase_verdict(&phase_of(0, 0, level), true, Some(&req)).is_none());
        let nine = arrangement_phase_verdict(&phase_of(9, 9, level), true, Some(&req)).unwrap();
        assert!(nine.passed, "every judged turn matched, however few");
        assert!(arrangement_phase_verdict(&phase_of(10, 10, level), true, None).is_none());
    }

    #[test]
    fn idle_copier_scores_no_judged_match_and_empty_area_removes_are_not_judged() {
        for level in [MatchLevel::Count, MatchLevel::CellAndAngle] {
            let r = run_with(&config(level), Copier::NoOp, "test", |_| {});
            let turns = all_turns(&r);
            let removes: Vec<_> = turns
                .iter()
                .filter(|t| t.action == TurnAction::Remove)
                .collect();
            assert!(!removes.is_empty());
            assert!(
                removes.iter().all(|t| !t.judged),
                "a remove on an empty copier area is not judged"
            );
            assert!(turns
                .iter()
                .filter(|t| t.action == TurnAction::Add)
                .all(|t| t.judged));
            assert_eq!(turns.iter().filter(|t| t.judged && t.matched).count(), 0);
            let m = r.report.metrics();
            assert_eq!(m["turn_match_rate"], 0.0, "{level:?}");
            assert_eq!(m["remove_match_rate"], 0.0);
            let req = request_for(level);
            let v = arrangement_phase_verdict(&r.report, true, Some(&req)).unwrap();
            assert!(!v.passed);
            assert_eq!(v.successes, 0);
        }
    }

    #[test]
    fn a_remove_with_a_matching_copier_object_is_judged() {
        for level in [MatchLevel::Count, MatchLevel::CellAndAngle] {
            let r = run_with(&config(level), Copier::Exact, "test", |_| {});
            let removes: Vec<_> = all_turns(&r)
                .into_iter()
                .filter(|t| t.action == TurnAction::Remove)
                .collect();
            assert!(!removes.is_empty());
            assert!(removes.iter().all(|t| t.judged && t.matched), "{level:?}");
        }
    }

    #[test]
    fn unjudged_turns_count_neither_way() {
        let level = MatchLevel::CellAndAngle;
        let mut phase = phase_of(8, 10, level);
        for i in 0..5 {
            phase.attempts[0].turns.push(TurnRecord {
                turn: 20 + i,
                action: TurnAction::Remove,
                cell: 0,
                yaw_deg: 0.0,
                matched: false,
                time_to_match_s: None,
                level,
                judged: false,
                placement: None,
            });
        }
        let v = arrangement_phase_verdict(&phase, true, Some(&request_for(level))).unwrap();
        assert!(v.passed);
        assert_eq!((v.attempts, v.successes), (10, 8));
        let mut only_unjudged = phase_of(0, 3, level);
        only_unjudged.attempts[0]
            .turns
            .iter_mut()
            .for_each(|t| t.judged = false);
        assert!(
            arrangement_phase_verdict(&only_unjudged, true, Some(&request_for(level))).is_none()
        );
        assert_eq!(only_unjudged.metrics()["turn_match_rate"], 0.0);
    }

    #[test]
    fn placement_pose_columns_hold_requested_measured_and_errors() {
        let r = run_with(
            &config(MatchLevel::CellAndAngle),
            Copier::Exact,
            "train",
            |_| {},
        );
        let adds: Vec<_> = all_turns(&r)
            .into_iter()
            .filter(|t| t.action == TurnAction::Add)
            .collect();
        for t in &adds {
            let p = t.placement.as_ref().expect("add turns carry a pose");
            assert!(p.position_error_mm.unwrap() < 1e-6);
            assert!(p.yaw_error_deg.unwrap() < 1e-6);
            assert!((p.requested_yaw_deg - t.yaw_deg).abs() < 1e-9);
        }
        assert!(all_turns(&r)
            .iter()
            .filter(|t| t.action == TurnAction::Remove)
            .all(|t| t.placement.is_none()));
        let rows = r.sink.rows_of(TURNS_TABLE);
        assert_eq!(rows[0].len(), turns_spec().columns.len());
    }

    #[test]
    fn the_demonstrator_uses_exactly_the_listed_angles_and_objects_park_at_their_own_spot() {
        let mut cfg = config(MatchLevel::CellAndAngle);
        cfg.angle_choices_deg = vec![0.0, 30.0, 100.0, 170.0];
        let r = run_with(&cfg, Copier::Exact, "train", |_| {});
        let listed: Vec<f64> = cfg.angle_choices_deg.clone();
        for t in all_turns(&r) {
            assert!(
                listed.iter().any(|a| (a - t.yaw_deg).abs() < 1e-6),
                "yaw {} is not a listed angle",
                t.yaw_deg
            );
        }
        let split = HeldOutSplit::new(&cfg).unwrap();
        assert_eq!(split.train_angles.len() + split.test_angles.len(), 4);
        cfg.angle_choices_deg.clear();
        assert!(cfg.validate().is_err());
        let mut cfg = config(MatchLevel::Count);
        cfg.copier_objects[0].home_mm = [f64::NAN, 0.0, 0.0];
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn config_rejects_shared_objects_and_mismatched_regions() {
        let mut cfg = config(MatchLevel::Count);
        cfg.copier_objects[0].body = cfg.demonstrator_objects[0].body.clone();
        assert!(cfg.validate().is_err());
        let mut cfg = config(MatchLevel::Count);
        cfg.copier.yaw_deg = 10.0;
        assert!(cfg.validate().is_err());
        assert!(config(MatchLevel::Count).validate().is_ok());
    }
}
