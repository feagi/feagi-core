//! The FEAGI units a run needs, read from its encoder and decoder profiles.
//!
//! FEAGI wants every unit named when an agent registers, with the size of its areas. Each function
//! here answers for one encoder or decoder. [`join_units`] puts the answers of a run together.
//!
//! A misc unit has one channel that spans its whole area.

use std::num::NonZeroU16;

use feagi_io_units::{CorticalUnitSpawnRequest, Frames, MotorUnit, SensorUnit, Unit};

use crate::binding::coder_calls::{config_error, unit_channels};
use crate::binding::encoding_scheme::EncodingScheme;
use crate::binding::image_frame_encoder::ImageFrameEncoder;
use crate::binding::profile::{ClassTeacherBinding, DecoderBindingProfile, EncoderBindingProfile};
use crate::error::TrainerError;

/// Joins the units of a run's encoders and decoders. An error when two of them are the same unit
/// in the same group, because their frames could not be told apart.
pub fn join_units(parts: impl IntoIterator<Item = Vec<CorticalUnitSpawnRequest>>) -> Result<Vec<CorticalUnitSpawnRequest>, TrainerError> {
    let mut joined: Vec<CorticalUnitSpawnRequest> = Vec::new();
    for unit in parts.into_iter().flatten() {
        let is_taken = joined.iter().any(|other| other.unit() == unit.unit() && other.group() == unit.group());
        if is_taken {
            return Err(TrainerError::Config(format!(
                "the run uses {} group {} twice",
                unit_name(unit.unit()),
                unit.group()
            )));
        }
        joined.push(unit);
    }
    Ok(joined)
}

/// The name of a unit for messages.
pub(crate) fn unit_name(unit: Unit) -> String {
    match unit {
        Unit::Sensor(unit) => format!("{unit:?}"),
        Unit::Motor(unit) => format!("{unit:?}"),
    }
}

/// One unit whose only channel has this size.
fn single_channel(unit: Unit, group: u16, size: [u32; 3]) -> Result<CorticalUnitSpawnRequest, TrainerError> {
    CorticalUnitSpawnRequest::new(unit)
        .with_group(group)
        .with_channels(NonZeroU16::MIN)
        .with_frames(Frames::Absolute)
        .with_channel_size(0, size)
        .map_err(config_error)
}

fn misc_input(group: u16, size: [u32; 3]) -> Result<CorticalUnitSpawnRequest, TrainerError> {
    single_channel(Unit::Sensor(SensorUnit::MiscInput), group, size)
}

/// Voxels along z that one value takes on a misc unit.
fn depth_of(scheme: &EncodingScheme) -> Result<u32, TrainerError> {
    match scheme {
        EncodingScheme::Value => Ok(1),
        EncodingScheme::PopulationSingleSpike { .. } => Ok(scheme.resolve()?.bins),
        other => Err(TrainerError::Config(format!("a misc unit does not support scheme '{}'", other.name()))),
    }
}

fn class_teacher(teacher: &ClassTeacherBinding) -> Result<CorticalUnitSpawnRequest, TrainerError> {
    teacher.validate()?;
    misc_input(teacher.unit, [1, 1, teacher.class_count])
}

/// The misc unit that
/// [`encode_features_on_unit`](crate::binding::PopulationEncoder::encode_features_on_unit) writes.
pub fn feature_unit(profile: &EncoderBindingProfile, group: u16) -> Result<CorticalUnitSpawnRequest, TrainerError> {
    misc_input(group, [profile.channels, 1, depth_of(&profile.scheme)?])
}

/// The units of a [`PopulationEncoder`](crate::binding::PopulationEncoder): the features on the
/// input unit of the profile, and the class teacher if the profile has one.
pub fn population_encoder_units(profile: &EncoderBindingProfile) -> Result<Vec<CorticalUnitSpawnRequest>, TrainerError> {
    let mut units = vec![feature_unit(profile, profile.input_unit)?];
    if let Some(teacher) = &profile.teacher {
        units.push(class_teacher(teacher)?);
    }
    Ok(units)
}

/// The units of a [`MiscStreamEncoder`](crate::binding::MiscStreamEncoder): the amplitudes and the
/// class teacher.
pub fn stream_encoder_units(profile: &EncoderBindingProfile, class_count: u32) -> Result<Vec<CorticalUnitSpawnRequest>, TrainerError> {
    let stream = profile
        .stream
        .as_ref()
        .ok_or_else(|| TrainerError::Config("misc stream encoder requires encoder_profile.stream".to_string()))?;
    stream.validate()?;
    let width = stream.parallel_width;
    Ok(vec![
        misc_input(stream.amplitude_unit, [width, 1, depth_of(&profile.scheme)?])?,
        misc_input(stream.teacher_unit, [1, width, class_count])?,
    ])
}

/// The units of an [`ImageFrameEncoder`]: the picture, and the class or mask teacher if the
/// profile has one.
pub fn image_encoder_units(profile: &EncoderBindingProfile) -> Result<Vec<CorticalUnitSpawnRequest>, TrainerError> {
    let mut units = vec![ImageFrameEncoder::vision_unit(profile)?];
    if let Some(teacher) = &profile.teacher {
        units.push(class_teacher(teacher)?);
    }
    if let Some(teacher) = &profile.segmentation_teacher {
        teacher.validate()?;
        units.push(single_channel(
            Unit::Sensor(SensorUnit::ObjectSegmentationInput),
            0,
            [teacher.mask_width, teacher.mask_height, 1],
        )?);
    }
    Ok(units)
}

/// The units of a decoder that reads `channels` channels of Count Output with `bins` voxels of
/// depth: a [`ClassDecoder`](crate::binding::ClassDecoder) with a channel per class, or a
/// [`ContinuousMotorDecoder`](crate::binding::ContinuousMotorDecoder) with its
/// [`channel_count`](crate::binding::ContinuousMotorDecoder::channel_count).
pub fn count_output_units(channels: u32, bins: u32) -> Result<Vec<CorticalUnitSpawnRequest>, TrainerError> {
    let unit = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::CountOutput))
        .with_channels(unit_channels(channels)?)
        .with_channel_size(0, [1, 1, bins])
        .map_err(config_error)?;
    Ok(vec![unit])
}

/// The units of a [`MiscClassDecoder`](crate::binding::MiscClassDecoder) with `slots` parallel
/// slots.
pub fn misc_class_decoder_units(profile: &DecoderBindingProfile, slots: u32) -> Result<Vec<CorticalUnitSpawnRequest>, TrainerError> {
    let size = [1, slots, profile.class_count];
    Ok(vec![single_channel(Unit::Motor(MotorUnit::MiscOutput), 0, size)?])
}

/// The units of a [`SegmentationMaskDecoder`](crate::binding::SegmentationMaskDecoder).
pub fn segmentation_decoder_units(profile: &DecoderBindingProfile) -> Result<Vec<CorticalUnitSpawnRequest>, TrainerError> {
    let (Some(width), Some(height)) = (profile.mask_width, profile.mask_height) else {
        return Err(TrainerError::Config(
            "segmentation decoder requires decoder_profile.mask_width and mask_height".to_string(),
        ));
    };
    Ok(vec![single_channel(
        Unit::Motor(MotorUnit::ObjectSegmentationOutput),
        0,
        [width, height, 1],
    )?])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binding::encoding_scheme::BinSpacing;

    fn encoder(channels: u32, scheme: EncodingScheme) -> EncoderBindingProfile {
        EncoderBindingProfile {
            input_unit: 0,
            cortical_area_id: "misc_input".to_string(),
            cortical_name: None,
            channels,
            scheme,
            image_width: None,
            image_height: None,
            vision_layout: Default::default(),
            segmented_vision: None,
            stream: None,
            teacher: None,
            segmentation_teacher: None,
        }
    }

    fn sizes(units: &[CorticalUnitSpawnRequest]) -> Vec<[u32; 3]> {
        units
            .iter()
            .flat_map(|unit| unit.check().unwrap().areas(0).collect::<Vec<_>>())
            .map(|area| area.size())
            .collect()
    }

    #[test]
    fn features_take_one_column_each_and_the_teacher_one_voxel_per_class() {
        let mut profile = encoder(
            4,
            EncodingScheme::PopulationSingleSpike {
                bins: 10,
                spacing: BinSpacing::Linear,
            },
        );
        profile.teacher = Some(ClassTeacherBinding {
            unit: 1,
            cortical_area_id: "teacher".to_string(),
            cortical_name: None,
            class_count: 3,
        });
        let units = population_encoder_units(&profile).unwrap();
        assert_eq!(sizes(&units), vec![[4, 1, 10], [1, 1, 3]]);
    }

    #[test]
    fn a_class_decoder_has_a_channel_per_class() {
        assert_eq!(sizes(&count_output_units(3, 10).unwrap()), vec![[3, 1, 10]]);
    }

    #[test]
    fn the_same_unit_in_the_same_group_twice_is_an_error() {
        let units = || count_output_units(3, 10).unwrap();
        let error = join_units([units(), units()]).unwrap_err().to_string();
        assert!(error.contains("CountOutput group 0 twice"), "{error}");
        assert_eq!(join_units([units()]).unwrap().len(), 1);
    }

    #[test]
    fn an_input_unit_of_its_own_moves_the_features_and_is_not_saved() {
        let mut profile: EncoderBindingProfile = serde_json::from_value(serde_json::json!({
            "cortical_area_id": "misc", "channels": 2, "scheme": {"scheme": "value"}, "input_unit": 9
        }))
        .unwrap();
        assert_eq!(profile.input_unit, 0, "the unit isn't read from a saved profile");
        profile.input_unit = 4;
        assert_eq!(population_encoder_units(&profile).unwrap()[0].group(), 4);
        assert!(!serde_json::to_string(&profile).unwrap().contains("input_unit"));
    }
}
