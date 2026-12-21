//! FEAGI binding layer — the runtime abstraction and the encoder/decoder/reward axes.
//!
//! This module is the seam between the Trainer and a live FEAGI runtime. It is deliberately
//! decoupled from any concrete neuron-data representation: [`runtime::FeagiRuntime`] exchanges
//! associated `SensoryFrame`/`MotorFrame` types, and the encoder/decoder plugins are generic
//! over those frames. That insulation lets the binding survive the in-flight NPU/quantization
//! refactor (which changes the concrete neuron-voxel types) without touching this contract.
//!
//! The encoder/decoder plugins are **selectors** over FEAGI's native coders (ADR-002,
//! Appendix B.1) — they configure and record a coder choice; they implement no spike-coding
//! math. The reward axis maps correctness/outcome onto FEAGI's native affect channels
//! (Pain/Pleasure/Fear/Hope) and is a first-class versioned axis (Appendix D.2).
//!
//! This slice (3b-1) provides the abstraction, the encoding-scheme registry (Appendix E),
//! and a concrete `RewardPolicy`. The concrete coder-backed selectors and the
//! `FeagiRuntime` implementations (remote/embedded) land alongside the pinned connectome.
//!
//! PARKED submodules (ADR-014/ADR-015): `environment` (the `Environment`/`StepOutcome` seam),
//! the env-sourced `reward::{EnvironmentRewardPolicy, SurvivalReward}`, and the env-driving use
//! of `motor_decoder`/`encoder::ObservationEncoder` belonged to the superseded "Topology C —
//! Trainer drives the sim" model. The live embodied path is the parallel co-agent model
//! (controller owns physics; Trainer injects training signals on disjoint cortical I/O). These
//! items are retained for a possible trainer-owned, no-controller sim path only.

pub mod class_decoder;
pub mod class_potential;
pub(crate) mod coder_calls;
pub mod decoder;
pub mod encoder;
pub mod encoding_scheme;
pub mod environment;
pub mod image_frame_encoder;
pub mod misc_class_decoder;
pub mod misc_stream_encoder;
#[cfg(feature = "remote-runtime")]
mod motor_watch;
pub mod motor_decoder;
pub mod population_encoder;
pub mod profile;
#[cfg(feature = "remote-runtime")]
pub mod remote_runtime;
pub mod reward;
pub mod reward_targets;
pub mod run_units;
pub mod runtime;
pub mod segmentation_mask_decoder;
pub mod stub_runtime;
pub mod voxel_frame;

pub use class_decoder::ClassDecoder;
pub use decoder::{class_from_scores, DecoderPlugin, SlotDecoder};
pub use encoder::{EncoderPlugin, ObservationEncoder, TickEncoder};
pub use encoding_scheme::{BinSpacing, EncodingScheme, ResolvedEncodingScheme};
pub use environment::{Action, Environment, Observation, StepOutcome, StubEnvironment};
pub use image_frame_encoder::ImageFrameEncoder;
pub use misc_class_decoder::MiscClassDecoder;
pub use misc_stream_encoder::MiscStreamEncoder;
pub use motor_decoder::{ContinuousDecodeScheme, ContinuousMotorDecoder};
pub use population_encoder::PopulationEncoder;
pub use profile::{
    ClassTeacherBinding, DecoderBindingProfile, EncoderBindingProfile, SegmentationTeacherBinding,
    StreamBinding, StreamMode,
};
#[cfg(feature = "remote-runtime")]
pub use remote_runtime::{RemoteFeagiRuntime, RemoteRuntimeConfig};
pub use reward::{
    AffectChannel, EnvironmentRewardPolicy, NoAffectReward, PainPleasureReward, RewardPolicy,
    RewardSignal, SegmentationOverlapReward, SurvivalReward,
};
pub use reward_targets::{RewardModulatorTarget, RewardTargets, REWARD_MODULATOR_TYPE};
pub use runtime::FeagiRuntime;
pub use segmentation_mask_decoder::SegmentationMaskDecoder;
pub use stub_runtime::StubFeagiRuntime;
pub use voxel_frame::{AreaPlace, VoxelFrame};
