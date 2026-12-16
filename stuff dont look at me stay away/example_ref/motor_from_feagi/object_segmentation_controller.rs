// Copyright 2025 Neuraville Inc.
// All Rights Reserved - Proprietary

//! Vision Lab semantic segmentation mode.

use crate::plugins::vision_lab::shared::{now_ms, VisionLabBaseConfig, VisionLabMode};
use anyhow::{Context, Result};
use feagi_agent::clients::async_helpers::tokio_generic_implementations::TokioEmbodimentAgent;
use feagi_structures::genomic::cortical_area::descriptors::{
    CorticalChannelCount, CorticalChannelIndex, CorticalUnitIndex,
};
use feagi_structures::genomic::cortical_area::io_cortical_area_configuration_flag::FrameChangeHandling;
use feagi_structures::genomic::cortical_area::CorticalID;
use feagi_structures::genomic::MotorCorticalUnit;
use feagi_structures::neuron_voxels::class_potential::{
    decode_class_potential, validate_class_count,
};
use serde::Serialize;
use tauri::AppHandle;

const OSEG_CORTICAL_ID_BASE64: &str = "b3NlZwoAAAA=";

#[derive(Debug, Clone)]
pub struct VisionLabSegmentationConfig {
    pub base: VisionLabBaseConfig,
    pub oseg_width: u32,
    pub oseg_height: u32,
    /// Decodes each oseg pixel's potential `(class_id + 1) / class_count`.
    pub class_count: u32,
}

/// Sparse class map for the renderer. `z` is the decoded class id; `depth` is the class count.
#[derive(Debug, Clone, Serialize)]
pub struct VisionLabSegmentationFrame {
    pub timestamp_ms: u64,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub x: Vec<u32>,
    pub y: Vec<u32>,
    pub z: Vec<u32>,
    pub p: Vec<f32>,
}

#[derive(Debug, Clone)]
pub struct SegmentationMode {
    pub oseg_width: u32,
    pub oseg_height: u32,
    pub class_count: u32,
}

/// oseg is one layer; the class rides on potential.
pub const OSEG_LAYERS: u32 = 1;

impl VisionLabMode for SegmentationMode {
    type Frame = VisionLabSegmentationFrame;

    fn register_decoders(
        mode: &Self,
        embodiment: &mut TokioEmbodimentAgent,
        cortical_unit: CorticalUnitIndex,
    ) -> Result<()> {
        let channel_count =
            CorticalChannelCount::new(1).context("Failed to create Vision Lab channel count")?;
        let oseg_misc_dims = feagi_sensorimotor::data_types::descriptors::MiscDataDimensions::new(
            mode.oseg_width,
            mode.oseg_height,
            OSEG_LAYERS,
        )
        .context("Failed to create Vision Lab oseg dimensions")?;

        {
            let mut motor_cache = embodiment.get_embodiment_mut().get_motor_cache();
            motor_cache
                .object_segmentation_register(
                    cortical_unit,
                    channel_count,
                    FrameChangeHandling::Absolute,
                    oseg_misc_dims,
                )
                .map_err(|e| anyhow::anyhow!("{e}"))
                .context("Failed to register Vision Lab object segmentation decoder")?;
        }
        Ok(())
    }

    fn build_frame(
        &self,
        embodiment: &TokioEmbodimentAgent,
        cortical_unit: CorticalUnitIndex,
    ) -> Result<Option<Self::Frame>> {
        let motor_cache = embodiment.get_embodiment().get_motor_cache();
        let segmentation = match motor_cache.object_segmentation_read_postprocessed_cache_value(
            cortical_unit,
            CorticalChannelIndex::from(0u32),
        ) {
            Ok(seg) => seg,
            Err(_) => return Ok(None),
        };

        let (x, y, z, p) = decode_class_plane(&segmentation, self.class_count);
        let dims = segmentation.get_dimensions();
        Ok(Some(Self::Frame {
            timestamp_ms: now_ms()?,
            width: dims.width,
            height: dims.height,
            depth: self.class_count,
            x,
            y,
            z,
            p,
        }))
    }

    fn empty_clear_frame(&self, width: u32, height: u32) -> Result<Self::Frame> {
        Ok(Self::Frame {
            timestamp_ms: now_ms()?,
            width,
            height,
            depth: self.class_count,
            x: Vec::new(),
            y: Vec::new(),
            z: Vec::new(),
            p: Vec::new(),
        })
    }

    fn frame_dimensions(frame: &Self::Frame) -> (u32, u32) {
        (frame.width, frame.height)
    }

    fn sparse_point_count(frame: &Self::Frame) -> usize {
        frame.x.len()
    }

    fn tauri_event_name() -> &'static str {
        "vision-lab-segmentation-frame"
    }

    fn mode_label() -> &'static str {
        "SEGMENTATION"
    }
}

/// Sparse `(x, y, class_id, 1.0)` for every oseg pixel whose potential names a class.
fn decode_class_plane(
    segmentation: &feagi_sensorimotor::data_types::MiscData,
    class_count: u32,
) -> (Vec<u32>, Vec<u32>, Vec<u32>, Vec<f32>) {
    let dims = segmentation.get_dimensions();
    let data = segmentation.get_internal_data();
    let mut x = Vec::new();
    let mut y = Vec::new();
    let mut z = Vec::new();
    let mut p = Vec::new();
    for xi in 0..dims.width as usize {
        for yi in 0..dims.height as usize {
            let Some(class_id) = decode_class_potential(data[(xi, yi, 0)], class_count) else {
                continue;
            };
            x.push(xi as u32);
            y.push(yi as u32);
            z.push(class_id);
            p.push(1.0);
        }
    }
    (x, y, z, p)
}

pub fn build_vision_lab_config(
    _agent_id: String,
    net_cfg: &crate::feagi_network_config::FeagiNetworkConfig,
    oseg_width: Option<u32>,
    oseg_height: Option<u32>,
    class_count: u32,
) -> Result<VisionLabSegmentationConfig> {
    validate_class_count(class_count).map_err(|e| anyhow::anyhow!("{e}"))?;
    let default_dims = get_default_dimensions(MotorCorticalUnit::ObjectSegmentation)?;
    Ok(VisionLabSegmentationConfig {
        base: VisionLabBaseConfig {
            agent_descriptor_manufacturer: net_cfg.agent_descriptor_manufacturer.clone(),
            agent_descriptor_name: "vision_lab_controller".to_string(),
            agent_descriptor_version: net_cfg.agent_descriptor_version,
            cortical_unit_id: resolve_oseg_cortical_unit_id()?,
            feagi_host: net_cfg.feagi_api_host.clone(),
            feagi_zmq_registration_port: net_cfg.feagi_zmq_registration_port,
            feagi_heartbeat_interval_s: net_cfg.feagi_heartbeat_interval_s,
            feagi_connection_timeout_ms: net_cfg.feagi_connection_timeout_ms,
        },
        oseg_width: oseg_width.unwrap_or(default_dims[0]).max(1),
        oseg_height: oseg_height.unwrap_or(default_dims[1]).max(1),
        class_count,
    })
}

fn resolve_oseg_cortical_unit_id() -> Result<u8> {
    let cortical_id = CorticalID::try_from_base_64(OSEG_CORTICAL_ID_BASE64)
        .map_err(|e| anyhow::anyhow!("{e}"))
        .context("Failed to parse Vision Lab oseg cortical ID")?;
    let unit = cortical_id.io_cortical_unit_index().get();
    u8::try_from(unit).context("Vision Lab oseg unit index does not fit a device group id")
}

fn get_default_dimensions(motor_unit: MotorCorticalUnit) -> Result<[u32; 3]> {
    let topology = motor_unit.get_unit_default_topology();
    let defaults = topology
        .get(
            &feagi_structures::genomic::cortical_area::descriptors::CorticalSubUnitIndex::from(0u8),
        )
        .with_context(|| format!("Missing default topology for {motor_unit:?}"))?;
    Ok(defaults.channel_dimensions_default)
}

pub type VisionLabController =
    crate::plugins::vision_lab::shared::VisionLabController<SegmentationMode>;

pub fn build_segmentation_controller(
    config: VisionLabSegmentationConfig,
    app_handle: AppHandle,
) -> Result<VisionLabController> {
    let mode = SegmentationMode {
        oseg_width: config.oseg_width,
        oseg_height: config.oseg_height,
        class_count: config.class_count,
    };
    VisionLabController::new(config.base, mode, app_handle)
}

#[cfg(test)]
mod tests {
    use super::decode_class_plane;
    use feagi_sensorimotor::data_types::descriptors::MiscDataDimensions;
    use feagi_sensorimotor::data_types::MiscData;
    use feagi_structures::neuron_voxels::class_potential::encode_class_potential;

    #[test]
    fn oseg_potentials_decode_to_class_ids_and_silence_is_skipped() {
        let mut plane = MiscData::new(&MiscDataDimensions::new(3, 1, 1).unwrap()).unwrap();
        plane.get_internal_data_mut()[(0, 0, 0)] = encode_class_potential(4, 6).unwrap();
        plane.get_internal_data_mut()[(2, 0, 0)] = encode_class_potential(0, 6).unwrap();
        let (x, y, z, p) = decode_class_plane(&plane, 6);
        assert_eq!(x, vec![0, 2]);
        assert_eq!(y, vec![0, 0]);
        assert_eq!(z, vec![4, 0]);
        assert_eq!(p, vec![1.0, 1.0]);
    }
}
