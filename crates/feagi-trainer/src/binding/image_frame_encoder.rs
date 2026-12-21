//! Image-frame encoder selector over FEAGI's vision coders.
//!
//! Selects FEAGI's picture coder, or its segmentation coder for a sharp center and a coarse
//! surround, and writes an RGB PNG as neuron voxels. When
//! `encoder_profile.segmentation_teacher` is set, also writes the sample mask onto the
//! Object Segmentation Input IPU (`iseg`, W×H×1). Each labeled pixel's potential is
//! `(class_id + 1) / class_count`. Ignore-label pixels are omitted.
//! A class teacher (`encoder_profile.teacher`) is clamped on Train only; val/test write an
//! empty teacher so the class IPU does not receive labels during evaluation.

use feagi_io_units::{
    ColourSpace, Colours, CorticalUnitSpawnRequest, Frames, GazeState, PictureLayout, PictureShape,
    Segmentation, SensorUnit, Unit, UnitCoder, Voxel,
};
use image::{DynamicImage, ImageFormat};

use crate::binding::class_potential::encode_class_potential;
use crate::binding::coder_calls::{config_error, unit_channels};
use crate::binding::encoder::EncoderPlugin;
use crate::binding::population_encoder::PopulationEncoder;
use crate::binding::profile::{EncoderBindingProfile, SegmentedVisionBinding, VisionLayout};
use crate::binding::voxel_frame::{AreaPlace, VoxelFrame};
use crate::contracts::common::{PluginId, PluginRef};
use crate::contracts::ir_sample::{IRSample, Payload, TypedTarget};
use crate::error::TrainerError;

/// Sensory cortical unit index this encoder writes to for the vision slice.
const VISION_SENSORY_UNIT: u16 = 0;
/// Sensory unit index for the iseg mask teacher. Distinct type from vision, same group 0.
const ISEG_SENSORY_UNIT: u16 = 0;
/// Areas of a segmented vision unit: a sharp center and eight areas around it.
const SEGMENTED_VISION_PARTS: u8 = 9;
/// Row of the center area in a segmented vision unit.
const SEGMENTED_VISION_CENTER: u8 = 4;

/// Stateless selector that encodes PNG image bytes via FEAGI vision coding.
#[derive(Debug, Clone, Copy, Default)]
pub struct ImageFrameEncoder;

impl ImageFrameEncoder {
    /// Creates a new selector.
    pub fn new() -> Self {
        Self
    }

    /// The area the mask teacher writes: Object Segmentation Input unit 0.
    pub fn iseg_area() -> AreaPlace {
        AreaPlace::first_of(
            Unit::Sensor(SensorUnit::ObjectSegmentationInput),
            ISEG_SENSORY_UNIT,
        )
    }

    fn vision_area(unit: SensorUnit, area: u8) -> AreaPlace {
        AreaPlace {
            unit: Unit::Sensor(unit),
            group: VISION_SENSORY_UNIT,
            area,
        }
    }

    /// The size and colours every picture of this profile must have.
    fn picture_shape(profile: &EncoderBindingProfile) -> Result<PictureShape, TrainerError> {
        let width = profile.image_width.ok_or_else(|| {
            TrainerError::Config("image encoder requires encoder_profile.image_width".to_string())
        })?;
        let height = profile.image_height.ok_or_else(|| {
            TrainerError::Config("image encoder requires encoder_profile.image_height".to_string())
        })?;
        PictureShape::new(width, height, Colours::Rgb).map_err(config_error)
    }

    /// The vision unit this encoder writes for `profile`.
    pub(crate) fn vision_unit(
        profile: &EncoderBindingProfile,
    ) -> Result<CorticalUnitSpawnRequest, TrainerError> {
        let shape = Self::picture_shape(profile)?;
        let colours = shape.colours().count();
        let channels = unit_channels(profile.channels)?;
        let request = |unit| {
            CorticalUnitSpawnRequest::new(Unit::Sensor(unit))
                .with_group(VISION_SENSORY_UNIT)
                .with_channels(channels)
                .with_frames(Frames::Absolute)
        };
        match profile.vision_layout {
            VisionLayout::Simple => request(SensorUnit::SimpleVision)
                .with_channel_size(0, [shape.width(), shape.height(), colours])
                .map_err(config_error),
            VisionLayout::Segmented => {
                let segmented = segmented_vision(profile)?;
                let center = [segmented.center_width, segmented.center_height, colours];
                let peripheral = [
                    segmented.peripheral_width,
                    segmented.peripheral_height,
                    colours,
                ];
                (0..SEGMENTED_VISION_PARTS).try_fold(
                    request(SensorUnit::SegmentedVision),
                    |request, part| {
                        let size = if part == SEGMENTED_VISION_CENTER {
                            center
                        } else {
                            peripheral
                        };
                        request.with_channel_size(part, size).map_err(config_error)
                    },
                )
            }
        }
    }

    /// One voxel per kept pixel at `(x, y, 0)` whose potential encodes the class.
    /// Ignore pixels are omitted.
    fn write_iseg_mask(
        width: u32,
        height: u32,
        class_count: u32,
        labels: &[u8],
        ignore_label: Option<u8>,
    ) -> Result<Vec<Voxel>, TrainerError> {
        let expected_len = (width as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| TrainerError::Config("iseg mask dimensions overflow".to_string()))?;
        if labels.len() != expected_len {
            return Err(TrainerError::Config(format!(
                "iseg mask length {} does not match {width}x{height}",
                labels.len()
            )));
        }
        let mut voxels = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let label = labels[(y as usize) * (width as usize) + (x as usize)];
                if ignore_label == Some(label) {
                    continue;
                }
                let class_id = u32::from(label);
                if class_id >= class_count {
                    return Err(TrainerError::Config(format!(
                        "iseg class {label} is outside class count {class_count}"
                    )));
                }
                let potential = encode_class_potential(class_id, class_count)?;
                voxels.push(Voxel::new(x, y, 0, potential));
            }
        }
        Ok(voxels)
    }
}

/// The checked segmented-vision settings of a profile.
fn segmented_vision(
    profile: &EncoderBindingProfile,
) -> Result<&SegmentedVisionBinding, TrainerError> {
    let segmented = profile.segmented_vision.as_ref().ok_or_else(|| {
        TrainerError::Config(
            "segmented vision requires encoder_profile.segmented_vision".to_string(),
        )
    })?;
    segmented.validate()?;
    Ok(segmented)
}

/// Reads a PNG as rows of RGB bytes and refuses one that doesn't have the profile's size.
fn read_rgb_png(png_bytes: &[u8], shape: PictureShape) -> Result<Vec<u8>, TrainerError> {
    let picture =
        image::load_from_memory_with_format(png_bytes, ImageFormat::Png).map_err(config_error)?;
    let DynamicImage::ImageRgb8(picture) = picture else {
        return Err(TrainerError::Config(format!(
            "image encoder requires an RGB PNG with 8 bits per color, got {:?}",
            picture.color()
        )));
    };
    if picture.width() != shape.width() || picture.height() != shape.height() {
        return Err(TrainerError::Config(format!(
            "image is {}x{} but encoder_profile expects {}x{}",
            picture.width(),
            picture.height(),
            shape.width(),
            shape.height()
        )));
    }
    Ok(picture.into_raw())
}

/// Writes one picture to the vision areas of `profile`.
fn write_vision(
    frame: &mut VoxelFrame,
    picture: &[u8],
    shape: PictureShape,
    profile: &EncoderBindingProfile,
) -> Result<(), TrainerError> {
    match profile.vision_layout {
        VisionLayout::Simple => {
            let layout = PictureLayout::new(unit_channels(profile.channels)?, shape)
                .map_err(config_error)?;
            let mut voxels = Vec::new();
            layout
                .encode(0, picture, |voxel| {
                    voxels.push(voxel);
                    Ok(())
                })
                .map_err(config_error)?;
            frame.insert(
                ImageFrameEncoder::vision_area(SensorUnit::SimpleVision, 0),
                voxels,
            );
        }
        VisionLayout::Segmented => {
            let segmented = segmented_vision(profile)?;
            if shape.width() < 3 || shape.height() < 3 {
                return Err(TrainerError::Config(
                    "segmented vision source width and height must be at least 3".to_string(),
                ));
            }
            let unit = ImageFrameEncoder::vision_unit(profile)?
                .check()
                .map_err(config_error)?;
            let UnitCoder::Areas(coders) = unit.coder().map_err(config_error)? else {
                return Err(TrainerError::Config(
                    "segmented vision needs one coder for each area".to_string(),
                ));
            };
            let gaze = GazeState::from_numbers(
                segmented.gaze_eccentricity_x as f32,
                segmented.gaze_eccentricity_y as f32,
                segmented.gaze_modulation as f32,
            );
            let segmentation = Segmentation::new(shape, &coders, gaze, ColourSpace::Gamma)
                .map_err(config_error)?;
            for part in 0..SEGMENTED_VISION_PARTS {
                let mut voxels = Vec::new();
                segmentation
                    .encode(0, picture, part, |voxel| {
                        voxels.push(voxel);
                        Ok(())
                    })
                    .map_err(config_error)?;
                frame.insert(
                    ImageFrameEncoder::vision_area(SensorUnit::SegmentedVision, part),
                    voxels,
                );
            }
        }
    }
    Ok(())
}

impl EncoderPlugin for ImageFrameEncoder {
    type Frame = VoxelFrame;

    fn plugin_ref(&self) -> PluginRef {
        PluginRef {
            id: PluginId("encoder.image_frame".to_string()),
            version: "1.0.0".to_string(),
        }
    }

    fn encode(
        &mut self,
        sample: &IRSample,
        profile: &EncoderBindingProfile,
    ) -> Result<Self::Frame, TrainerError> {
        let png_bytes = match &sample.payload {
            Payload::Bytes(bytes) => bytes,
            other => {
                return Err(TrainerError::Config(format!(
                    "image encoder requires a bytes payload, got {other:?}"
                )))
            }
        };

        let shape = Self::picture_shape(profile)?;
        let picture = read_rgb_png(png_bytes, shape)?;
        let mut frame = VoxelFrame::new();
        write_vision(&mut frame, &picture, shape, profile)?;
        if profile.teacher.is_some() && profile.segmentation_teacher.is_some() {
            return Err(TrainerError::Config(
                "image encoder cannot write a class teacher and an iseg mask teacher together"
                    .to_string(),
            ));
        }
        if let Some(teacher) = &profile.teacher {
            let teacher_voxels =
                PopulationEncoder::encode_class_teacher(&sample.split, &sample.target, teacher)?;
            frame.insert(PopulationEncoder::misc_area(teacher.unit), teacher_voxels);
        }
        if let Some(teacher) = &profile.segmentation_teacher {
            teacher.validate()?;
            let Some(TypedTarget::SegmentationMask {
                width,
                height,
                labels,
                ignore_label,
            }) = &sample.target
            else {
                return Err(TrainerError::Config(
                    "image encoder segmentation_teacher requires a SegmentationMask target"
                        .to_string(),
                ));
            };
            if *width != teacher.mask_width || *height != teacher.mask_height {
                return Err(TrainerError::Config(format!(
                    "iseg mask {}x{} does not match teacher {}x{}",
                    width, height, teacher.mask_width, teacher.mask_height
                )));
            }
            let voxels = Self::write_iseg_mask(
                teacher.mask_width,
                teacher.mask_height,
                teacher.class_count,
                labels,
                *ignore_label,
            )?;
            frame.insert(Self::iseg_area(), voxels);
        }
        Ok(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binding::encoding_scheme::EncodingScheme;
    use crate::binding::profile::{ClassTeacherBinding, SegmentationTeacherBinding};
    use crate::contracts::common::{DatasetVersionId, Modality, OutputType, SampleId, Split};
    use crate::contracts::ir_sample::SCHEMA_VERSION;
    use image::{Rgb, RgbImage};
    use std::collections::BTreeMap;
    use std::io::Cursor;

    fn rgb_png(width: u32, height: u32) -> Vec<u8> {
        let img = RgbImage::from_fn(width, height, |x, y| {
            Rgb([(x % 256) as u8, (y % 256) as u8, 80])
        });
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)
            .expect("png");
        bytes
    }

    fn vision_profile(width: u32, height: u32) -> EncoderBindingProfile {
        EncoderBindingProfile {
            cortical_area_id: "simple_vision".to_string(),
            cortical_name: Some("Image Vision IPU".to_string()),
            channels: 1,
            scheme: EncodingScheme::PopulationSingleSpike {
                bins: 1,
                spacing: crate::binding::encoding_scheme::BinSpacing::Linear,
            },
            image_width: Some(width),
            image_height: Some(height),
            vision_layout: crate::binding::profile::VisionLayout::Simple,
            stream: None,
            teacher: None,
            segmentation_teacher: None,
            segmented_vision: None,
        }
    }

    fn sample(png: Vec<u8>, target: Option<TypedTarget>) -> IRSample {
        IRSample {
            schema_version: SCHEMA_VERSION,
            sample_id: SampleId("s".to_string()),
            dataset_version_id: DatasetVersionId("d".to_string()),
            split: Split::Train,
            modality: Modality::Image,
            payload: Payload::Bytes(png),
            target,
            output_type: OutputType::SegmentationMask,
            coordinate_frame: None,
            timestamp: None,
            metadata: BTreeMap::new(),
        }
    }

    #[test]
    fn segmented_vision_encode_writes_the_center_tile() {
        use crate::binding::profile::{SegmentedVisionBinding, VisionLayout};
        let mut profile = vision_profile(8, 8);
        profile.vision_layout = VisionLayout::Segmented;
        profile.segmented_vision = Some(SegmentedVisionBinding {
            center_width: 4,
            center_height: 4,
            peripheral_width: 2,
            peripheral_height: 2,
            gaze_eccentricity_x: 0.5,
            gaze_eccentricity_y: 0.5,
            gaze_modulation: 0.5,
        });
        let mut encoder = ImageFrameEncoder::new();
        let frame = encoder
            .encode(&sample(rgb_png(8, 8), None), &profile)
            .expect("encode");
        let center = ImageFrameEncoder::vision_area(SensorUnit::SegmentedVision, 4);
        assert!(
            frame.voxels_of(&center).is_some(),
            "segmented vision must write the center tile"
        );
    }

    #[test]
    fn vision_only_encode_omits_iseg() {
        let profile = vision_profile(2, 2);
        let mut encoder = ImageFrameEncoder::new();
        let frame = encoder
            .encode(&sample(rgb_png(2, 2), None), &profile)
            .expect("encode");
        assert!(
            frame.voxels_of(&ImageFrameEncoder::iseg_area()).is_none(),
            "vision-only encode must not write iseg"
        );
    }

    #[test]
    fn segmentation_teacher_writes_class_voxels_and_skips_ignore() {
        let mut profile = vision_profile(2, 2);
        profile.segmentation_teacher = Some(SegmentationTeacherBinding {
            cortical_area_id: "object_segmentation_input".to_string(),
            cortical_name: Some("Image Segmentation Input IPU".to_string()),
            mask_width: 2,
            mask_height: 2,
            class_count: 3,
        });
        let target = TypedTarget::SegmentationMask {
            width: 2,
            height: 2,
            // (0,0)=class 0, (1,0)=class 2, (0,1)=ignore, (1,1)=class 1
            labels: vec![0, 2, 255, 1],
            ignore_label: Some(255),
        };
        let mut encoder = ImageFrameEncoder::new();
        let frame = encoder
            .encode(&sample(rgb_png(2, 2), Some(target)), &profile)
            .expect("encode");
        let teacher = frame
            .voxels_of(&ImageFrameEncoder::iseg_area())
            .expect("iseg");
        let mut voxels: Vec<_> = teacher
            .iter()
            .map(|voxel| {
                let [x, y, z] = voxel.xyz();
                (x, y, z, voxel.strength_value())
            })
            .collect();
        voxels.sort_by_key(|v| (v.1, v.0, v.2));
        assert_eq!(
            voxels,
            vec![
                (0, 0, 0, 1.0 / 3.0),
                (1, 0, 0, 3.0 / 3.0),
                (1, 1, 0, 2.0 / 3.0)
            ],
            "one layer; each pixel's potential is (class + 1) / class_count"
        );
    }

    #[test]
    fn segmentation_teacher_rejects_class_outside_count() {
        let mut profile = vision_profile(2, 1);
        profile.segmentation_teacher = Some(SegmentationTeacherBinding {
            cortical_area_id: "object_segmentation_input".to_string(),
            cortical_name: None,
            mask_width: 2,
            mask_height: 1,
            class_count: 2,
        });
        let target = TypedTarget::SegmentationMask {
            width: 2,
            height: 1,
            labels: vec![0, 2],
            ignore_label: None,
        };
        let err = ImageFrameEncoder::new()
            .encode(&sample(rgb_png(2, 1), Some(target)), &profile)
            .expect_err("class 2 of 2");
        assert!(err.to_string().contains("class count"), "{err}");
    }

    fn class_sample(png: Vec<u8>, split: Split) -> IRSample {
        IRSample {
            schema_version: SCHEMA_VERSION,
            sample_id: SampleId("s".to_string()),
            dataset_version_id: DatasetVersionId("d".to_string()),
            split,
            modality: Modality::Image,
            payload: Payload::Bytes(png),
            target: Some(TypedTarget::Class {
                class_id: 3,
                label: None,
            }),
            output_type: OutputType::Class,
            coordinate_frame: None,
            timestamp: None,
            metadata: BTreeMap::new(),
        }
    }

    fn class_teacher_profile(width: u32, height: u32) -> EncoderBindingProfile {
        let mut profile = vision_profile(width, height);
        profile.teacher = Some(ClassTeacherBinding {
            unit: 1,
            cortical_area_id: "image_class_teacher".to_string(),
            cortical_name: Some("Image Class Teacher IPU".to_string()),
            class_count: 10,
        });
        profile
    }

    #[test]
    fn class_teacher_on_train_writes_the_class_voxel() {
        let profile = class_teacher_profile(2, 2);
        let mut encoder = ImageFrameEncoder::new();
        let frame = encoder
            .encode(&class_sample(rgb_png(2, 2), Split::Train), &profile)
            .expect("encode");
        let teacher = frame
            .voxels_of(&PopulationEncoder::misc_area(1))
            .expect("teacher");
        let voxels: Vec<_> = teacher
            .iter()
            .map(|voxel| {
                let [x, y, z] = voxel.xyz();
                (x, y, z, voxel.strength_value())
            })
            .collect();
        assert_eq!(voxels, vec![(0, 0, 3, 1.0)]);
    }

    #[test]
    fn class_teacher_on_test_is_silent() {
        let profile = class_teacher_profile(2, 2);
        let mut encoder = ImageFrameEncoder::new();
        let frame = encoder
            .encode(&class_sample(rgb_png(2, 2), Split::Test), &profile)
            .expect("encode");
        let teacher = frame
            .voxels_of(&PopulationEncoder::misc_area(1))
            .expect("teacher");
        assert_eq!(teacher.len(), 0);
    }

    #[test]
    fn segmentation_teacher_without_mask_is_an_error() {
        let mut profile = vision_profile(2, 2);
        profile.segmentation_teacher = Some(SegmentationTeacherBinding {
            cortical_area_id: "object_segmentation_input".to_string(),
            cortical_name: None,
            mask_width: 2,
            mask_height: 2,
            class_count: 2,
        });
        let mut encoder = ImageFrameEncoder::new();
        let err = encoder
            .encode(&sample(rgb_png(2, 2), None), &profile)
            .expect_err("missing mask");
        assert!(err.to_string().contains("SegmentationMask"));
    }
}
