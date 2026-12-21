//! Single-label class decoder selector over FEAGI's motor coders.
//!
//! Selects FEAGI's percentage coder (`CountOutput` template) with one channel per class,
//! reads each channel's decoded activation, and returns the argmax as the predicted class.
//! Implements no decoding math beyond configuring/driving the native coder and mapping its
//! output into the typed contract.
//!
//! Convention for the IRIS slice: the classes map to one `CountOutput` area at unit index 0
//! with one channel per class. The pinned genome's OPU area must have the size these
//! parameters give.

use feagi_io_units::{MotorUnit, Unit};

use crate::binding::coder_calls::count_output_values;
use crate::binding::decoder::{class_from_scores, DecoderPlugin};
use crate::binding::profile::DecoderBindingProfile;
use crate::binding::voxel_frame::{AreaPlace, VoxelFrame};
use crate::contracts::common::{PluginId, PluginRef};
use crate::contracts::prediction_record::TypedPrediction;
use crate::error::TrainerError;

/// Motor cortical unit index this decoder reads from for the IRIS slice.
const IRIS_MOTOR_UNIT: u16 = 0;

/// Stateless selector that decodes a class index from per-class channel activations.
#[derive(Debug, Clone, Copy, Default)]
pub struct ClassDecoder;

impl ClassDecoder {
    /// Creates a new selector.
    pub fn new() -> Self {
        Self
    }
}

impl DecoderPlugin for ClassDecoder {
    type Frame = VoxelFrame;

    fn plugin_ref(&self) -> PluginRef {
        PluginRef {
            id: PluginId("decoder.class_argmax".to_string()),
            version: "1.0.0".to_string(),
        }
    }

    fn decode(
        &mut self,
        motor: Self::Frame,
        profile: &DecoderBindingProfile,
    ) -> Result<TypedPrediction, TrainerError> {
        if profile.class_count == 0 {
            return Err(TrainerError::Config(
                "class decoder requires class_count > 0".to_string(),
            ));
        }

        let area = AreaPlace::first_of(Unit::Motor(MotorUnit::CountOutput), IRIS_MOTOR_UNIT);
        let scores =
            count_output_values(motor.voxels_of(&area), profile.class_count, profile.bins)?;

        Ok(TypedPrediction::Class {
            readout: class_from_scores(&scores),
            scores,
        })
    }
}
