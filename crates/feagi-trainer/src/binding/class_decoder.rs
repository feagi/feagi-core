//! Class decoder over the percentage coder (`CountOutput`), argmax of one channel per class at unit 0; the OPU area must match that size.

use feagi_core::io_units::{MotorUnit, Unit};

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

    fn decode(&mut self, motor: Self::Frame, profile: &DecoderBindingProfile) -> Result<TypedPrediction, TrainerError> {
        if profile.class_count == 0 {
            return Err(TrainerError::Config("class decoder requires class_count > 0".to_string()));
        }

        let area = AreaPlace::first_of(Unit::Motor(MotorUnit::CountOutput), IRIS_MOTOR_UNIT);
        let scores = count_output_values(motor.voxels_of(&area), profile.class_count, profile.bins)?;

        Ok(TypedPrediction::Class {
            readout: class_from_scores(&scores),
            scores,
        })
    }
}
