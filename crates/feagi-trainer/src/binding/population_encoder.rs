//! Snapshot encoder onto Miscellaneous IPU.
//!
//! Population scheme: each `[0, 1]` feature fires one voxel at
//! `(x = feature, y = 0, z = bin)` with P = 1.0. Value scheme writes each analog
//! feature as graded P at `(x, 0, 0)` without clamping. ECG snapshot also holds
//! the class on Misc B (unit from `encoder_profile.teacher`, `1 × 1 × C`, class on Z)
//! during Train only. Val/test write a silent teacher so the class IPU stays empty.

use feagi_io_units::{SensorUnit, Unit, Voxel};

use crate::binding::coder_calls::grid_voxels;
use crate::binding::encoder::{EncoderPlugin, ObservationEncoder};
use crate::binding::encoding_scheme::{BinSpacing, EncodingScheme};
use crate::binding::profile::{ClassTeacherBinding, EncoderBindingProfile};
use crate::binding::voxel_frame::{AreaPlace, VoxelFrame};
use crate::contracts::common::{PluginId, PluginRef, Split};
use crate::contracts::ir_sample::{IRSample, Payload, TypedTarget};
use crate::error::TrainerError;

/// Sensory cortical unit index this encoder writes (Misc IPU unit 0).
const SNAPSHOT_MISC_UNIT: u16 = 0;

/// Stateless selector that encodes tabular features as population spikes on Misc IPU.
#[derive(Debug, Clone, Copy, Default)]
pub struct PopulationEncoder;

impl PopulationEncoder {
    /// Creates a new selector.
    pub fn new() -> Self {
        Self
    }

    /// The area of a Misc IPU unit. `unit` is the group number the genome's area carries.
    pub fn misc_area(unit: u16) -> AreaPlace {
        AreaPlace::first_of(Unit::Sensor(SensorUnit::MiscInput), unit)
    }

    /// The area the snapshot magnitude encoder writes: Misc unit 0.
    pub fn target_area() -> AreaPlace {
        Self::misc_area(SNAPSHOT_MISC_UNIT)
    }

    fn write_misc_volume(
        size: [u32; 3],
        cells: impl IntoIterator<Item = ([u32; 3], f32)>,
    ) -> Result<Vec<Voxel>, TrainerError> {
        grid_voxels(size, cells, "snapshot voxel")
    }

    /// One class spike at `(0, 0, z = class_id)` on a `1 × 1 × C` volume.
    pub fn class_teacher_voxels(
        class_id: u32,
        class_count: u32,
    ) -> Result<Vec<Voxel>, TrainerError> {
        if class_count == 0 {
            return Err(TrainerError::Config(
                "class teacher requires class_count > 0".to_string(),
            ));
        }
        if class_id >= class_count {
            return Err(TrainerError::Config(format!(
                "class id {class_id} is outside teacher class_count {class_count}"
            )));
        }
        Self::write_misc_volume([1, 1, class_count], [([0, 0, class_id], 1.0)])
    }

    /// Empty `1 × 1 × C` teacher so FEAGI Absolute frame handling clears the last class.
    pub fn silent_class_teacher_voxels(class_count: u32) -> Result<Vec<Voxel>, TrainerError> {
        if class_count == 0 {
            return Err(TrainerError::Config(
                "class teacher requires class_count > 0".to_string(),
            ));
        }
        Self::write_misc_volume([1, 1, class_count], [])
    }

    /// Train clamps the labeled class. Val/test write a silent teacher; labels stay on the sample.
    pub fn encode_class_teacher(
        split: &Split,
        target: &Option<TypedTarget>,
        teacher: &ClassTeacherBinding,
    ) -> Result<Vec<Voxel>, TrainerError> {
        teacher.validate()?;
        if !matches!(split, Split::Train) {
            return Self::silent_class_teacher_voxels(teacher.class_count);
        }
        let class_id = match target {
            Some(TypedTarget::Class { class_id, .. }) => *class_id,
            Some(other) => {
                return Err(TrainerError::Config(format!(
                    "class teacher requires a class target, got {other:?}"
                )))
            }
            None => {
                return Err(TrainerError::Config(
                    "class teacher requires a labeled class target".to_string(),
                ))
            }
        };
        Self::class_teacher_voxels(class_id, teacher.class_count)
    }

    /// Linear inverted Z: value 1.0 → z 0; value 0.0 → z bins-1.
    pub fn linear_z_index(value01: f64, bins: u32) -> Result<u32, TrainerError> {
        if bins == 0 {
            return Err(TrainerError::Config(
                "population encoder requires bins > 0".to_string(),
            ));
        }
        if !(0.0..=1.0).contains(&value01) {
            return Err(TrainerError::Config(format!(
                "feature = {value01} is not a normalized value in [0,1]"
            )));
        }
        let max_idx = bins.saturating_sub(1);
        let raw_idx = ((1.0 - value01) * f64::from(bins)).floor() as u32;
        Ok(raw_idx.min(max_idx))
    }

    /// Writes voxels without the grid coder's [-1, 1] clamp so graded P stays physical-unit.
    fn write_raw_cells(
        cells: impl IntoIterator<Item = ([u32; 3], f32)>,
    ) -> Result<Vec<Voxel>, TrainerError> {
        let mut voxels = Vec::new();
        for ([x, y, z], value) in cells {
            if !value.is_finite() {
                return Err(TrainerError::Config(format!(
                    "snapshot feature at ({x},{y},{z}) is not finite"
                )));
            }
            voxels.push(Voxel::new(x, y, z, value));
        }
        Ok(voxels)
    }

    /// Encodes features onto one Miscellaneous IPU unit.
    ///
    /// Value scheme writes each feature as graded P at `(x, 0, 0)`. Population scheme
    /// maps `[0, 1]` onto Z and writes P = 1.0. Snapshot training uses unit 0.
    /// Balance and pole goals use the unit reserved for that area name.
    pub fn encode_features_on_unit(
        &self,
        features: &[f64],
        profile: &EncoderBindingProfile,
        unit: u16,
    ) -> Result<VoxelFrame, TrainerError> {
        if features.len() != profile.channels as usize {
            return Err(TrainerError::Config(format!(
                "feature count {} does not match profile channels {}",
                features.len(),
                profile.channels
            )));
        }
        if profile.channels == 0 {
            return Err(TrainerError::Config(
                "population encoder requires channels > 0".to_string(),
            ));
        }

        let voxels = match &profile.scheme {
            EncodingScheme::Value => {
                let mut collected = Vec::with_capacity(features.len());
                for (channel, &feature) in features.iter().enumerate() {
                    if !feature.is_finite() {
                        return Err(TrainerError::Config(format!(
                            "feature[{channel}] = {feature} is not finite"
                        )));
                    }
                    collected.push(([channel as u32, 0, 0], feature as f32));
                }
                Self::write_raw_cells(collected)?
            }
            EncodingScheme::PopulationSingleSpike { .. } => {
                let resolved = profile.scheme.resolve()?;
                if resolved.spacing != BinSpacing::Linear {
                    return Err(TrainerError::Config(
                        "population encoder on Miscellaneous IPU supports linear bin spacing only"
                            .to_string(),
                    ));
                }
                let mut collected = Vec::with_capacity(features.len());
                for (channel, &feature) in features.iter().enumerate() {
                    let z = Self::linear_z_index(feature, resolved.bins)?;
                    collected.push(([channel as u32, 0, z], 1.0));
                }
                Self::write_misc_volume([profile.channels, 1, resolved.bins], collected)?
            }
            other => {
                return Err(TrainerError::Config(format!(
                    "snapshot encoder does not support scheme '{}'",
                    other.name()
                )));
            }
        };
        let mut frame = VoxelFrame::new();
        frame.insert(Self::misc_area(unit), voxels);
        Ok(frame)
    }

    /// Snapshot path. Writes Miscellaneous IPU unit 0.
    fn encode_features(
        &self,
        features: &[f64],
        profile: &EncoderBindingProfile,
    ) -> Result<VoxelFrame, TrainerError> {
        self.encode_features_on_unit(features, profile, SNAPSHOT_MISC_UNIT)
    }
}

impl EncoderPlugin for PopulationEncoder {
    type Frame = VoxelFrame;

    fn plugin_ref(&self) -> PluginRef {
        PluginRef {
            id: PluginId("encoder.population_single_spike".to_string()),
            version: "1.0.0".to_string(),
        }
    }

    fn encode(
        &mut self,
        sample: &IRSample,
        profile: &EncoderBindingProfile,
    ) -> Result<Self::Frame, TrainerError> {
        let features = match &sample.payload {
            Payload::Tabular(values) => values.as_slice(),
            Payload::TimeSeries { samples, .. } => samples.as_slice(),
            other => {
                return Err(TrainerError::Config(format!(
                    "population encoder requires a tabular or time-series payload, got {other:?}"
                )))
            }
        };
        let mut frame = self.encode_features(features, profile)?;
        if let Some(teacher) = &profile.teacher {
            let teacher_voxels =
                Self::encode_class_teacher(&sample.split, &sample.target, teacher)?;
            frame.insert(Self::misc_area(teacher.unit), teacher_voxels);
        }
        Ok(frame)
    }
}

impl ObservationEncoder for PopulationEncoder {
    type Frame = VoxelFrame;

    fn plugin_ref(&self) -> PluginRef {
        PluginRef {
            id: PluginId("encoder.population_single_spike".to_string()),
            version: "1.0.0".to_string(),
        }
    }

    fn encode_observation(
        &mut self,
        observation: &crate::binding::environment::Observation,
        profile: &EncoderBindingProfile,
    ) -> Result<Self::Frame, TrainerError> {
        self.encode_features(observation, profile)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binding::encoding_scheme::EncodingScheme;
    use crate::binding::profile::EncoderBindingProfile;

    fn profile(channels: u32, bins: u32) -> EncoderBindingProfile {
        EncoderBindingProfile {
            cortical_area_id: "misc_input".to_string(),
            channels,
            scheme: EncodingScheme::PopulationSingleSpike {
                bins,
                spacing: BinSpacing::Linear,
            },
            image_width: None,
            image_height: None,
            vision_layout: crate::binding::profile::VisionLayout::Simple,
            cortical_name: None,
            stream: None,
            teacher: None,
            segmentation_teacher: None,
            segmented_vision: None,
        }
    }

    #[test]
    fn value_scheme_writes_the_requested_misc_unit() {
        let encoder = PopulationEncoder::new();
        let mut bound = profile(3, 1);
        bound.scheme = EncodingScheme::Value;
        let frame = encoder
            .encode_features_on_unit(&[0.25, 0.0, 0.5], &bound, 2)
            .expect("encode");
        assert!(frame.voxels_of(&PopulationEncoder::misc_area(2)).is_some());
        assert!(frame.voxels_of(&PopulationEncoder::target_area()).is_none());
    }

    #[test]
    fn linear_z_is_inverted() {
        assert_eq!(PopulationEncoder::linear_z_index(1.0, 10).expect("z"), 0);
        assert_eq!(PopulationEncoder::linear_z_index(0.0, 10).expect("z"), 9);
        assert_eq!(PopulationEncoder::linear_z_index(0.5, 10).expect("z"), 5);
        assert_eq!(PopulationEncoder::linear_z_index(0.0, 1).expect("z"), 0);
    }

    #[test]
    fn writes_population_spikes_on_misc_ipu() {
        let encoder = PopulationEncoder::new();
        let frame = encoder
            .encode_features(&[1.0, 0.0], &profile(2, 4))
            .expect("encode");
        let neurons = frame
            .voxels_of(&PopulationEncoder::target_area())
            .expect("misc area");
        let voxels: Vec<_> = neurons
            .iter()
            .map(|voxel| {
                let [x, y, z] = voxel.xyz();
                (x, y, z, voxel.strength_value())
            })
            .collect();
        assert!(voxels.contains(&(0, 0, 0, 1.0)));
        assert!(voxels.contains(&(1, 0, 3, 1.0)));
        assert_eq!(voxels.len(), 2);
    }

    #[test]
    fn rejects_fractional_spacing() {
        let profile = EncoderBindingProfile {
            cortical_area_id: "misc_input".to_string(),
            channels: 1,
            scheme: EncodingScheme::PopulationSingleSpike {
                bins: 4,
                spacing: BinSpacing::Fractional,
            },
            image_width: None,
            image_height: None,
            vision_layout: crate::binding::profile::VisionLayout::Simple,
            cortical_name: None,
            stream: None,
            teacher: None,
            segmentation_teacher: None,
            segmented_vision: None,
        };
        let result = PopulationEncoder::new().encode_features(&[0.5], &profile);
        assert!(result.is_err());
    }

    #[test]
    fn writes_class_teacher_on_misc_b() {
        use crate::binding::profile::ClassTeacherBinding;
        use crate::contracts::common::{DatasetVersionId, Modality, OutputType, SampleId, Split};
        use crate::contracts::ir_sample::SCHEMA_VERSION;
        use std::collections::BTreeMap;

        let mut profile = profile(2, 1);
        profile.teacher = Some(ClassTeacherBinding {
            unit: 1,
            cortical_area_id: "misc_input_teacher".to_string(),
            cortical_name: Some("ECG Class Teacher IPU".to_string()),
            class_count: 5,
        });
        let sample = IRSample {
            schema_version: SCHEMA_VERSION,
            sample_id: SampleId("s".to_string()),
            dataset_version_id: DatasetVersionId("d".to_string()),
            split: Split::Train,
            modality: Modality::TimeSeries,
            payload: Payload::TimeSeries {
                sample_rate_hz: 360.0,
                channel_ids: vec!["lead_0".to_string()],
                samples: vec![1.0, 0.0],
                hold_ends: None,
            },
            target: Some(TypedTarget::Class {
                class_id: 2,
                label: None,
            }),
            output_type: OutputType::Class,
            coordinate_frame: None,
            timestamp: None,
            metadata: BTreeMap::new(),
        };
        let mut encoder = PopulationEncoder::new();
        let frame = encoder.encode(&sample, &profile).expect("encode");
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
        assert_eq!(voxels, vec![(0, 0, 2, 1.0)]);
    }

    #[test]
    fn test_split_writes_silent_class_teacher() {
        use crate::binding::profile::ClassTeacherBinding;
        use crate::contracts::common::{DatasetVersionId, Modality, OutputType, SampleId, Split};
        use crate::contracts::ir_sample::SCHEMA_VERSION;
        use std::collections::BTreeMap;

        let mut profile = profile(2, 1);
        profile.teacher = Some(ClassTeacherBinding {
            unit: 1,
            cortical_area_id: "misc_input_teacher".to_string(),
            cortical_name: Some("ECG Class Teacher IPU".to_string()),
            class_count: 5,
        });
        let sample = IRSample {
            schema_version: SCHEMA_VERSION,
            sample_id: SampleId("s".to_string()),
            dataset_version_id: DatasetVersionId("d".to_string()),
            split: Split::Test,
            modality: Modality::TimeSeries,
            payload: Payload::TimeSeries {
                sample_rate_hz: 360.0,
                channel_ids: vec!["lead_0".to_string()],
                samples: vec![1.0, 0.0],
                hold_ends: None,
            },
            target: Some(TypedTarget::Class {
                class_id: 2,
                label: None,
            }),
            output_type: OutputType::Class,
            coordinate_frame: None,
            timestamp: None,
            metadata: BTreeMap::new(),
        };
        let mut encoder = PopulationEncoder::new();
        let frame = encoder.encode(&sample, &profile).expect("encode");
        let teacher = frame
            .voxels_of(&PopulationEncoder::misc_area(1))
            .expect("teacher");
        assert_eq!(teacher.len(), 0);
    }

    #[test]
    fn value_scheme_writes_physical_p() {
        let profile = EncoderBindingProfile {
            cortical_area_id: "misc_input".to_string(),
            channels: 3,
            scheme: EncodingScheme::Value,
            image_width: None,
            image_height: None,
            vision_layout: crate::binding::profile::VisionLayout::Simple,
            cortical_name: None,
            stream: None,
            teacher: None,
            segmentation_teacher: None,
            segmented_vision: None,
        };
        let encoder = PopulationEncoder::new();
        let frame = encoder
            .encode_features(&[-1.5, 0.0, 2.25], &profile)
            .expect("encode");
        let neurons = frame
            .voxels_of(&PopulationEncoder::target_area())
            .expect("misc area");
        let voxels: Vec<_> = neurons
            .iter()
            .map(|voxel| {
                let [x, y, z] = voxel.xyz();
                (x, y, z, voxel.strength_value())
            })
            .collect();
        assert_eq!(
            voxels,
            vec![(0, 0, 0, -1.5), (1, 0, 0, 0.0), (2, 0, 0, 2.25)]
        );
    }
}
