//! Encoder axis: selects and configures a FEAGI coder to turn an [`IRSample`] into a sensory frame; no coding math of its own.

use crate::binding::environment::Observation;
use crate::binding::profile::EncoderBindingProfile;
use crate::contracts::common::PluginRef;
use crate::contracts::ir_sample::IRSample;
use crate::error::TrainerError;

/// Encodes samples into the runtime's sensory `Frame` with a FEAGI coder.
pub trait EncoderPlugin {
    /// The runtime sensory-frame type this encoder produces.
    type Frame;

    /// Versioned identity of this encoder selector (recorded in provenance).
    fn plugin_ref(&self) -> PluginRef;

    /// Encodes one sample into a runtime sensory frame according to `profile`.
    fn encode(&mut self, sample: &IRSample, profile: &EncoderBindingProfile) -> Result<Self::Frame, TrainerError>;
}

/// Encodes one streamed tick (parallel amplitudes + optional class teacher) into a frame.
pub trait TickEncoder {
    /// The runtime sensory-frame type this encoder produces.
    type Frame;

    /// Versioned identity of this encoder selector (recorded in provenance).
    fn plugin_ref(&self) -> PluginRef;

    /// Encodes one burst; `amplitudes` and `class_ids` align on X, `None` leaves a teacher column silent.
    fn encode_tick(
        &mut self,
        amplitudes: &[f64],
        class_ids: &[Option<u32>],
        profile: &EncoderBindingProfile,
        class_count: u32,
    ) -> Result<Self::Frame, TrainerError>;
}

/// Encodes a closed-loop [`Observation`], which the environment MUST normalize to `[0, 1]` per dimension, into a sensory frame.
pub trait ObservationEncoder {
    /// The runtime sensory-frame type this encoder produces.
    type Frame;

    /// Versioned identity of this encoder selector (recorded in provenance).
    fn plugin_ref(&self) -> PluginRef;

    /// Encodes one normalized observation into a runtime sensory frame according to `profile`.
    fn encode_observation(&mut self, observation: &Observation, profile: &EncoderBindingProfile) -> Result<Self::Frame, TrainerError>;
}
