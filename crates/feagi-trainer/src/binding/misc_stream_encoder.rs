//! Graded-P Misc encoder for streamed amplitude (A) and class teacher (B).
//!
//! Uses FEAGI's grid coder for the teacher: each non-zero cell is a voxel at (x, y, z) with P = value.
//! Amplitude area is `N×1×bins`. Teacher area is `1×N×C`: slot on Y, class on Z, P = 1.0.

use feagi_io_units::Voxel;

use crate::binding::coder_calls::grid_voxels;
use crate::binding::encoder::TickEncoder;
use crate::binding::encoding_scheme::EncodingScheme;
use crate::binding::population_encoder::PopulationEncoder;
use crate::binding::profile::EncoderBindingProfile;
use crate::binding::voxel_frame::VoxelFrame;
use crate::contracts::common::{PluginId, PluginRef};
use crate::error::TrainerError;

/// Unit index 0 is amplitude; unit 1 is the class teacher (profile may override).
#[derive(Debug, Clone, Copy, Default)]
pub struct MiscStreamEncoder;

impl MiscStreamEncoder {
    /// Creates a new selector.
    pub fn new() -> Self {
        Self
    }

    fn write_area(
        height: u32,
        depth: u32,
        cells: impl IntoIterator<Item = (u32, u32, f32)>,
    ) -> Result<Vec<Voxel>, TrainerError> {
        let cells = cells
            .into_iter()
            .map(|(slot, class, value)| ([0, slot, class], value));
        grid_voxels([1, height, depth], cells, "misc stream voxel")
    }
}

impl TickEncoder for MiscStreamEncoder {
    type Frame = VoxelFrame;

    fn plugin_ref(&self) -> PluginRef {
        PluginRef {
            id: PluginId("encoder.misc_data_stream".to_string()),
            version: "1.0.0".to_string(),
        }
    }

    fn encode_tick(
        &mut self,
        amplitudes: &[f64],
        class_ids: &[Option<u32>],
        profile: &EncoderBindingProfile,
        class_count: u32,
    ) -> Result<Self::Frame, TrainerError> {
        if !profile.scheme.is_available() {
            return Err(TrainerError::Config(format!(
                "misc stream encoder does not support scheme '{}'",
                profile.scheme.name()
            )));
        }
        let stream = profile.stream.as_ref().ok_or_else(|| {
            TrainerError::Config("misc stream encoder requires encoder_profile.stream".to_string())
        })?;
        stream.validate()?;
        if class_count == 0 {
            return Err(TrainerError::Config(
                "misc stream encoder requires class_count > 0".to_string(),
            ));
        }
        if amplitudes.len() != class_ids.len() {
            return Err(TrainerError::Config(format!(
                "amplitude count {} does not match class_id count {}",
                amplitudes.len(),
                class_ids.len()
            )));
        }
        if amplitudes.is_empty() {
            return Err(TrainerError::Config(
                "misc stream encoder requires at least one parallel slot".to_string(),
            ));
        }
        if amplitudes.len() as u32 > stream.parallel_width {
            return Err(TrainerError::Config(format!(
                "active slots {} exceed parallel_width {}",
                amplitudes.len(),
                stream.parallel_width
            )));
        }
        for (index, value) in amplitudes.iter().enumerate() {
            if !value.is_finite() {
                return Err(TrainerError::Config(format!(
                    "amplitude slot {index} = {value} is not finite"
                )));
            }
        }

        let width = stream.parallel_width;
        let mut amplitude_voxels = Vec::new();
        match &profile.scheme {
            EncodingScheme::Value => {
                for (x, value) in amplitudes.iter().enumerate() {
                    amplitude_voxels.push(Voxel::new(x as u32, 0, 0, *value as f32));
                }
            }
            EncodingScheme::PopulationSingleSpike { .. } => {
                let resolved = profile.scheme.resolve()?;
                for (x, value) in amplitudes.iter().enumerate() {
                    let z = PopulationEncoder::linear_z_index(*value, resolved.bins)?;
                    amplitude_voxels.push(Voxel::new(x as u32, 0, z, 1.0));
                }
            }
            other => {
                return Err(TrainerError::Config(format!(
                    "misc stream encoder does not support scheme '{}'",
                    other.name()
                )));
            }
        }

        let teacher_cells = class_ids
            .iter()
            .enumerate()
            .filter_map(|(slot, class)| class.map(|class_id| (slot as u32, class_id, 1.0_f32)));
        for class in class_ids.iter().flatten() {
            if *class >= class_count {
                return Err(TrainerError::Config(format!(
                    "class id {class} is outside class_count {class_count}"
                )));
            }
        }
        let teacher_voxels = Self::write_area(width, class_count, teacher_cells)?;

        let mut frame = VoxelFrame::new();
        frame.insert(
            PopulationEncoder::misc_area(stream.amplitude_unit),
            amplitude_voxels,
        );
        frame.insert(
            PopulationEncoder::misc_area(stream.teacher_unit),
            teacher_voxels,
        );
        Ok(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binding::profile::{StreamBinding, StreamMode};

    fn profile(width: u32) -> EncoderBindingProfile {
        EncoderBindingProfile {
            cortical_area_id: "misc_amp".to_string(),
            channels: width,
            scheme: EncodingScheme::Value,
            image_width: None,
            image_height: None,
            vision_layout: crate::binding::profile::VisionLayout::Simple,
            cortical_name: None,
            stream: Some(StreamBinding {
                parallel_width: width,
                amplitude_unit: 0,
                teacher_unit: 1,
                teacher_cortical_area_id: "misc_class".to_string(),
                teacher_cortical_name: None,
                mode: StreamMode::Train,
            }),
            teacher: None,
            segmentation_teacher: None,
            segmented_vision: None,
        }
    }

    #[test]
    fn tick_writes_amplitude_on_x_and_class_on_z() {
        let mut encoder = MiscStreamEncoder::new();
        let frame = encoder
            .encode_tick(&[0.25, 0.75], &[Some(2), Some(0)], &profile(2), 5)
            .expect("tick");
        let amp = frame
            .voxels_of(&PopulationEncoder::misc_area(0))
            .expect("amp");
        let teacher = frame
            .voxels_of(&PopulationEncoder::misc_area(1))
            .expect("teacher");
        let amp_voxels: Vec<_> = amp
            .iter()
            .map(|voxel| {
                let [x, y, _] = voxel.xyz();
                (x, y, voxel.strength_value())
            })
            .collect();
        assert!(amp_voxels.contains(&(0, 0, 0.25)));
        assert!(amp_voxels.contains(&(1, 0, 0.75)));
        let teacher_voxels: Vec<_> = teacher.iter().map(Voxel::xyz).collect();
        assert!(teacher_voxels.contains(&[0, 0, 2]));
        assert!(teacher_voxels.contains(&[0, 1, 0]));
    }

    #[test]
    fn population_tick_places_one_spike_on_z() {
        let mut encoder = MiscStreamEncoder::new();
        let mut binding = profile(2);
        binding.scheme = EncodingScheme::PopulationSingleSpike {
            bins: 8,
            spacing: crate::binding::encoding_scheme::BinSpacing::Linear,
        };
        let frame = encoder
            .encode_tick(&[1.0, 0.0], &[Some(0), Some(1)], &binding, 5)
            .expect("tick");
        let amp = frame
            .voxels_of(&PopulationEncoder::misc_area(0))
            .expect("amp");
        let voxels: Vec<_> = amp
            .iter()
            .map(|voxel| {
                let [x, _, z] = voxel.xyz();
                (x, z, voxel.strength_value())
            })
            .collect();
        assert!(voxels.contains(&(0, 0, 1.0)));
        assert!(voxels.contains(&(1, 7, 1.0)));
    }

    #[test]
    fn silent_teacher_writes_no_class_voxels() {
        let mut encoder = MiscStreamEncoder::new();
        let frame = encoder
            .encode_tick(&[0.5], &[None], &profile(1), 5)
            .expect("tick");
        let teacher = frame
            .voxels_of(&PopulationEncoder::misc_area(1))
            .expect("teacher");
        assert_eq!(teacher.len(), 0);
    }

    #[test]
    fn tick_writes_physical_amplitude() {
        let mut encoder = MiscStreamEncoder::new();
        let frame = encoder
            .encode_tick(&[-1.5, 2.25], &[Some(1), None], &profile(2), 5)
            .expect("tick");
        let amp = frame
            .voxels_of(&PopulationEncoder::misc_area(0))
            .expect("amp");
        let amp_voxels: Vec<_> = amp
            .iter()
            .map(|voxel| {
                let [x, y, _] = voxel.xyz();
                (x, y, voxel.strength_value())
            })
            .collect();
        assert!(amp_voxels.contains(&(0, 0, -1.5)));
        assert!(amp_voxels.contains(&(1, 0, 2.25)));
    }
}
