//! Misc OPU class decoder: argmax over Z. Parallel slots sit on Y.
//!
//! Reads the voxels of a Misc OPU. P at (0, y = slot, z = class) is that class activation.
//! One image is slot 0, so the class column is `1 × 1 × C`, the same axis as the class teacher.

use feagi_io_units::{MotorUnit, Unit};

use crate::binding::decoder::{class_from_scores, DecoderPlugin, SlotDecoder};
use crate::binding::profile::DecoderBindingProfile;
use crate::binding::voxel_frame::{AreaPlace, VoxelFrame};
use crate::contracts::common::{PluginId, PluginRef};
use crate::contracts::prediction_record::TypedPrediction;
use crate::error::TrainerError;

/// Motor unit 0 is the Misc OPU the operator wires from the detection circuit.
#[derive(Debug, Clone, Copy, Default)]
pub struct MiscClassDecoder;

impl MiscClassDecoder {
    /// Creates a new selector.
    pub fn new() -> Self {
        Self
    }

    fn opu_area() -> AreaPlace {
        AreaPlace::first_of(Unit::Motor(MotorUnit::MiscOutput), 0)
    }

    fn scores_by_slot(
        motor: &VoxelFrame,
        class_count: u32,
        slot_count: u32,
    ) -> Result<Vec<Vec<f64>>, TrainerError> {
        if class_count == 0 || slot_count == 0 {
            return Err(TrainerError::Config(
                "misc class decoder requires class_count > 0 and slot_count > 0".to_string(),
            ));
        }
        let mut scores = vec![vec![0.0_f64; class_count as usize]; slot_count as usize];
        for voxel in motor.voxels_of(&Self::opu_area()).unwrap_or_default() {
            let [_, slot, class] = voxel.xyz();
            if class >= class_count || slot >= slot_count {
                continue;
            }
            scores[slot as usize][class as usize] += f64::from(voxel.strength_value());
        }
        Ok(scores)
    }

    fn prediction(scores: Vec<f64>) -> Result<TypedPrediction, TrainerError> {
        if scores.is_empty() {
            return Err(TrainerError::Evaluation(
                "misc class decoder received an empty score vector".to_string(),
            ));
        }
        Ok(TypedPrediction::Class {
            readout: class_from_scores(&scores),
            scores,
        })
    }
}

impl DecoderPlugin for MiscClassDecoder {
    type Frame = VoxelFrame;

    fn plugin_ref(&self) -> PluginRef {
        PluginRef {
            id: PluginId("decoder.misc_data_class".to_string()),
            version: "1.0.0".to_string(),
        }
    }

    fn decode(
        &mut self,
        motor: Self::Frame,
        profile: &DecoderBindingProfile,
    ) -> Result<TypedPrediction, TrainerError> {
        let mut slots = self.decode_slots(motor, profile, 1)?;
        slots.pop().ok_or_else(|| {
            TrainerError::Evaluation("misc class decoder produced no slot".to_string())
        })
    }
}

impl SlotDecoder for MiscClassDecoder {
    type Frame = VoxelFrame;

    fn plugin_ref(&self) -> PluginRef {
        DecoderPlugin::plugin_ref(self)
    }

    fn decode_slots(
        &mut self,
        motor: Self::Frame,
        profile: &DecoderBindingProfile,
        slot_count: u32,
    ) -> Result<Vec<TypedPrediction>, TrainerError> {
        let rows = Self::scores_by_slot(&motor, profile.class_count, slot_count)?;
        rows.into_iter().map(Self::prediction).collect()
    }
}

#[cfg(test)]
mod tests {
    use feagi_io_units::Voxel;

    use super::*;
    use crate::contracts::prediction_record::ClassReadout;

    fn profile(classes: u32) -> DecoderBindingProfile {
        DecoderBindingProfile {
            cortical_area_id: "misc_opu".to_string(),
            class_count: classes,
            bins: 1,
            mask_width: None,
            mask_height: None,
            cortical_name: None,
        }
    }

    #[test]
    fn argmax_is_z_with_highest_p() {
        let voxels = vec![Voxel::new(0, 0, 1, 0.2), Voxel::new(0, 0, 3, 0.9)];
        let mut motor = VoxelFrame::new();
        motor.insert(MiscClassDecoder::opu_area(), voxels);
        let mut decoder = MiscClassDecoder::new();
        let pred = decoder.decode(motor, &profile(5)).expect("decode");
        match pred {
            TypedPrediction::Class { readout, scores } => {
                assert_eq!(readout, ClassReadout::Class(3));
                assert!((scores[3] - 0.9).abs() < 1e-6);
            }
            other => panic!("{other:?}"),
        }
    }
}
