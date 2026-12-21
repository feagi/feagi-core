//! Segmentation-mask decoder selector over FEAGI's grid coder.
//!
//! Selects FEAGI's object-segmentation motor area (`W×H×1`) and decodes each pixel's class from its potential,
//! `(class_id + 1) / class_count`. Pixels the brain left silent are reported as
//! [`UNPREDICTED_PIXEL`] and declared as the prediction's `unpredicted_label`.

use std::num::NonZeroU16;

use feagi_io_units::{GridLayout, MotorUnit, Unit};

use crate::binding::class_potential::decode_class_potential;
use crate::binding::coder_calls::config_error;
use crate::binding::decoder::DecoderPlugin;
use crate::binding::profile::{validate_segmentation_class_count, DecoderBindingProfile};
use crate::binding::voxel_frame::{AreaPlace, VoxelFrame};
use crate::contracts::common::{PluginId, PluginRef};
use crate::contracts::prediction_record::{TypedPrediction, UNPREDICTED_PIXEL};
use crate::error::TrainerError;

/// Motor cortical unit index this decoder reads from for the segmentation slice.
const SEGMENTATION_MOTOR_UNIT: u16 = 0;

/// Stateless selector that decodes a dense class-id mask from misc-data motor output.
#[derive(Debug, Clone, Copy, Default)]
pub struct SegmentationMaskDecoder;

impl SegmentationMaskDecoder {
    /// Creates a new selector.
    pub fn new() -> Self {
        Self
    }

    /// The area the mask is read from.
    fn mask_area() -> AreaPlace {
        AreaPlace::first_of(
            Unit::Motor(MotorUnit::ObjectSegmentationOutput),
            SEGMENTATION_MOTOR_UNIT,
        )
    }

    fn mask_layout(profile: &DecoderBindingProfile) -> Result<GridLayout, TrainerError> {
        let width = profile.mask_width.ok_or_else(|| {
            TrainerError::Config(
                "segmentation decoder requires decoder_profile.mask_width".to_string(),
            )
        })?;
        let height = profile.mask_height.ok_or_else(|| {
            TrainerError::Config(
                "segmentation decoder requires decoder_profile.mask_height".to_string(),
            )
        })?;
        GridLayout::new(NonZeroU16::MIN, width, height, 1).map_err(config_error)
    }
}

impl DecoderPlugin for SegmentationMaskDecoder {
    type Frame = VoxelFrame;

    fn plugin_ref(&self) -> PluginRef {
        PluginRef {
            id: PluginId("decoder.segmentation_mask".to_string()),
            version: "2.0.0".to_string(),
        }
    }

    fn decode(
        &mut self,
        motor: Self::Frame,
        profile: &DecoderBindingProfile,
    ) -> Result<TypedPrediction, TrainerError> {
        validate_segmentation_class_count(profile.class_count)?;
        let layout = Self::mask_layout(profile)?;
        let (width, height) = (layout.width() as usize, layout.height() as usize);

        let mut potentials = vec![0.0_f32; layout.values_total()];
        layout
            .decode(
                motor
                    .voxels_of(&Self::mask_area())
                    .unwrap_or_default()
                    .iter(),
                &mut potentials,
                &mut [false],
            )
            .map_err(config_error)?;

        let mut labels = vec![UNPREDICTED_PIXEL; width * height];
        for xi in 0..width {
            for yi in 0..height {
                if let Some(class_id) =
                    decode_class_potential(potentials[xi * height + yi], profile.class_count)
                {
                    labels[yi * width + xi] = class_id as u8;
                }
            }
        }

        Ok(TypedPrediction::SegmentationMask {
            width: layout.width(),
            height: layout.height(),
            labels,
            unpredicted_label: Some(UNPREDICTED_PIXEL),
        })
    }
}

#[cfg(test)]
mod tests {
    use feagi_io_units::Voxel;

    use super::*;
    use crate::binding::class_potential::encode_class_potential;

    fn profile(class_count: u32) -> DecoderBindingProfile {
        DecoderBindingProfile {
            cortical_area_id: "object_segmentation".to_string(),
            cortical_name: None,
            class_count,
            bins: 1,
            mask_width: Some(3),
            mask_height: Some(1),
        }
    }

    fn motor_frame(pixels: &[(u32, f32)]) -> VoxelFrame {
        let voxels = pixels
            .iter()
            .map(|(x, potential)| Voxel::new(*x, 0, 0, *potential))
            .collect();
        let mut frame = VoxelFrame::new();
        frame.insert(SegmentationMaskDecoder::mask_area(), voxels);
        frame
    }

    #[test]
    fn decodes_class_from_potential_and_marks_silent_pixels() {
        let class_count = 19;
        let frame = motor_frame(&[
            (0, encode_class_potential(13, class_count).unwrap()),
            (2, encode_class_potential(0, class_count).unwrap()),
        ]);
        let prediction = SegmentationMaskDecoder::new()
            .decode(frame, &profile(class_count))
            .expect("decode");
        assert_eq!(
            prediction,
            TypedPrediction::SegmentationMask {
                width: 3,
                height: 1,
                labels: vec![13, UNPREDICTED_PIXEL, 0],
                unpredicted_label: Some(UNPREDICTED_PIXEL),
            }
        );
    }

    #[test]
    fn rejects_class_counts_that_collide_with_the_silent_label() {
        let frame = motor_frame(&[]);
        assert!(SegmentationMaskDecoder::new()
            .decode(frame, &profile(256))
            .is_err());
    }
}
