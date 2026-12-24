//! Trainer-to-FEAGI seam: [`runtime::FeagiRuntime`], encoder and decoder selectors over FEAGI coders, and the reward axis.
//! `environment`, env rewards and observation encoding are PARKED (ADR-014/015).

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
pub mod motor_decoder;
#[cfg(feature = "remote-runtime")]
mod motor_watch;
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
pub use profile::{ClassTeacherBinding, DecoderBindingProfile, EncoderBindingProfile, SegmentationTeacherBinding, StreamBinding, StreamMode};
#[cfg(feature = "remote-runtime")]
pub use remote_runtime::{RemoteFeagiRuntime, RemoteRuntimeConfig};
pub use reward::{
    AffectChannel, EnvironmentRewardPolicy, NoAffectReward, PainPleasureReward, RewardPolicy, RewardSignal, SegmentationOverlapReward, SurvivalReward,
};
pub use reward_targets::{RewardModulatorTarget, RewardTargets, REWARD_MODULATOR_TYPE};
pub use runtime::FeagiRuntime;
pub use segmentation_mask_decoder::SegmentationMaskDecoder;
pub use stub_runtime::StubFeagiRuntime;
pub use voxel_frame::{AreaPlace, VoxelFrame};
