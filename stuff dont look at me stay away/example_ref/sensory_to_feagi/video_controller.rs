// Copyright 2025 Neuraville Inc.
// All Rights Reserved - Proprietary

//! Video controller for feagi-desktop using EmbodimentAgent
//!
//! Simplified implementation for compilation compatibility.
//! Full video encoding features to be implemented.

use crate::controllers::log_manager;
use crate::plugins::session_recovery::{block_on_thread, recovery_for, AgentRecoveryBoxed};
use anyhow::{Context, Result};
use feagi_agent::clients::async_helpers::tokio_generic_implementations::{
    SensoryRateNegotiationConfig, SensoryRateNegotiationPolicy, TokioDriverConfig,
    TokioEmbodimentAgent,
};
use feagi_agent::clients::SessionTimingConfig;
use feagi_agent::{AgentDescriptor, AuthToken};
use feagi_io::protocol_implementations::zmq::FeagiZmqClientRequesterProperties;
use feagi_sensorimotor::data_pipeline::PipelineStageProperties;
use feagi_sensorimotor::data_types::descriptors::{
    ColorChannelLayout, ColorSpace, ImageFrameProperties, ImageXYResolution, MiscDataDimensions,
    SegmentedImageFrameProperties, SegmentedXYImageResolutions,
};
use feagi_sensorimotor::data_types::processing::ImageFrameProcessor;
use feagi_sensorimotor::data_types::{GazeProperties, MiscData, Percentage, Percentage2D};
use feagi_sensorimotor::wrapped_io_data::WrappedIOData;
use feagi_structures::genomic::cortical_area::descriptors::{
    CorticalChannelCount, CorticalChannelDimensions, CorticalChannelIndex, CorticalSubUnitIndex,
    CorticalUnitIndex, NeuronDepth,
};
use feagi_structures::genomic::cortical_area::io_cortical_area_configuration_flag::{
    FrameChangeHandling, IOCorticalAreaConfigurationFlag, PercentageNeuronPositioning,
};
use feagi_structures::genomic::cortical_area::CorticalID;
use feagi_structures::genomic::{MotorCorticalUnit, SensoryCorticalUnit};
use feagi_structures::neuron_voxels::xyzp::CorticalMappedXYZPNeuronVoxels;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const AUTH_TOKEN_LENGTH: usize = 32;

/// Video encoding strategy
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoEncodingStrategy {
    SimpleVision,
    SegmentedVision,
    DepthMap,
}

/// Video encoder configuration
#[derive(Debug, Clone)]
pub struct VideoEncoderConfig {
    pub agent_id: String,
    pub agent_descriptor_manufacturer: String,
    pub agent_descriptor_name: String,
    pub agent_descriptor_version: u32,
    pub cortical_unit_id: u8,
    pub encoding_strategy: VideoEncodingStrategy,
    pub source_width: u32,
    pub source_height: u32,
    pub feagi_host: String,
    pub feagi_api_port: u16,
    pub feagi_zmq_registration_port: u16,
    pub feagi_zmq_sensory_port: u16,
    pub feagi_zmq_motor_port: u16,
    pub feagi_tick_hz: u32,
    pub feagi_heartbeat_interval_s: f64,
    pub feagi_connection_timeout_ms: u64,
    pub feagi_registration_retries: u32,
    pub sensory_send_hwm: i32,
    pub sensory_linger_ms: i32,
    pub sensory_immediate: bool,
    pub requested_sensory_rate_hz: Option<f64>,
    pub sensory_rate_strict: bool,
    pub registration_bundle_id: String,
    pub registration_bundle_type: String,
    pub registration_sensor_role: String,
    pub diff_threshold: u8,
    /// Number of quantized depth levels written as potential on the single-layer DepthMap area.
    /// Levels cost no neurons; they set how finely distance is resolved.
    pub depth_levels: u32,
    /// Grayscale intensity range (0-255) that the depth camera's actual output spans. `to_depth_map`
    /// scales this range to the full level range instead of assuming a fixed 0-255 input, since many
    /// depth cameras only exercise part of the byte range for typical scene distances (e.g. a
    /// RealSense depth stream rendered near-field may only ever emit values in 0-127). Defaults to
    /// the full range (0, 255) when the user has not calibrated it.
    pub depth_intensity_min: u8,
    pub depth_intensity_max: u8,
    pub brightness: f32,
    pub contrast: f32,
    pub static_image_mode: bool,
    /// Output XY for the nine segmented tiles, in contractual order
    /// (LL, LM, LR, ML, C, MR, TL, TM, TR). `None` unless the strategy is segmented vision.
    /// Resolved from each destination cortical area before registration so the encoder
    /// does not emit coordinates those areas cannot store.
    pub segmented_resolutions: Option<SegmentedXYImageResolutions>,
    /// When true, the agent registers the motors FEAGI uses to tune this stream.
    /// Segmented vision registers gaze and image enhancements. Simple vision registers
    /// image enhancements only. Off leaves those OPU areas unsubscribed.
    pub vision_control_enabled: bool,
    /// Z depths of the eccentricity and modulation areas. Set when vision control is on
    /// for segmented vision.
    pub gaze_motor_depths: Option<GazeMotorDepths>,
    /// Width and Z depth of the one Image Enhancements area. Required when vision control is on.
    pub image_enhancement_geometry: Option<ImageEnhancementMotorGeometry>,
}

/// Geometry of the two gaze-control areas.
///
/// Eccentricity is a spatial plane when its depth is 1 and its width or height is greater
/// than 1: the firing neuron's XY is the gaze center. A 2-wide, 1-tall area stores the two
/// percentages along Z instead. Modulation is a percentage along Z.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GazeMotorDepths {
    pub eccentricity_width: u32,
    pub eccentricity_height: u32,
    pub eccentricity_z: u32,
    pub modulation_width: u32,
    pub modulation_height: u32,
    pub modulation_z: u32,
}

/// Gaze values after one motor packet. Missing axes keep the values already on the segmentator.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotorGazeSample {
    pub eccentricity_x: f32,
    pub eccentricity_y: f32,
    pub modulation: f32,
}

impl VideoEncoderConfig {
    pub fn registration_endpoint(&self) -> String {
        format!(
            "tcp://{}:{}",
            self.feagi_host, self.feagi_zmq_registration_port
        )
    }

    /// Expected `CorticalID` for the IPU this controller streams into, using `Absolute` frame
    /// change handling (the only mode video controllers currently register with).
    ///
    /// Returns `None` for `SegmentedVision`, which spans 9 cortical areas and is not covered by
    /// `ensure_video_cortical_area_via_api` (see that function's doc comment).
    pub fn cortical_id(&self) -> Option<CorticalID> {
        let unit_index = CorticalUnitIndex::from(u16::from(self.cortical_unit_id));
        match self.encoding_strategy {
            VideoEncodingStrategy::SimpleVision => Some(
                SensoryCorticalUnit::get_cortical_ids_array_for_vision_with_parameters(
                    FrameChangeHandling::Absolute,
                    unit_index,
                )[0],
            ),
            VideoEncodingStrategy::DepthMap => Some(
                SensoryCorticalUnit::get_cortical_ids_array_for_depth_map_with_parameters(
                    FrameChangeHandling::Absolute,
                    unit_index,
                )[0],
            ),
            VideoEncodingStrategy::SegmentedVision => None,
        }
    }
}

/// FEAGI only replays `auto_create_cortical_areas_from_device_registrations` after genome load;
/// registering a ZMQ agent mid-session does not create missing vision/depth IPUs. Ensure the
/// area exists via HTTP before the embodiment agent connects, so sensory injection resolves the
/// same `CorticalID` the encoder writes into (mirrors `text_controller`/`count_controller`).
///
/// Only `SimpleVision` ("img") and `DepthMap` ("dpt") are handled here: both are single cortical
/// areas. `SegmentedVision` ("svi") is aligned by `ensure_segmented_vision_group`, which
/// resizes existing tiles of the targeted group and creates the missing ones.
///
/// Returns `true` when the area was **newly created** or its geometry was updated during this
/// call, `false` when it already matched (or when the encoding strategy is not covered).
///
/// A `true` result means the NPU substrate just changed and the controller should warm up
/// before treating a send failure as fatal.
async fn ensure_video_cortical_area_via_api(
    config: &VideoEncoderConfig,
    log_file: &PathBuf,
) -> Result<bool> {
    let Some(expected_id) = config.cortical_id() else {
        return Ok(false);
    };
    let expected_b64 = expected_id.as_base_64();

    let already_present = match video_cortical_area_present_on_connectome(config, &expected_b64)
        .await
    {
        Ok(p) => p,
        Err(e) => {
            let _ = log_manager::append_plugin_log(
                log_file,
                Some("VIDEO"),
                &format!(
                    "Vision/depth IPU connectome probe failed; not creating IPU (expected_id={expected_b64}): {e}"
                ),
            );
            return Err(super::map_connectome_probe_failure(
                "vision/depth",
                &expected_b64,
                e,
            ));
        }
    };

    let expected_volume = expected_video_volume(config);
    let structural_timeout = video_structural_http_timeout(config.feagi_connection_timeout_ms);
    let client = reqwest::Client::builder()
        .timeout(structural_timeout)
        .build()
        .context("Failed to build video controller HTTP client")?;

    if already_present {
        return align_existing_video_cortical_area(
            config,
            log_file,
            &client,
            &expected_b64,
            expected_volume,
        )
        .await;
    }

    let unit = match config.encoding_strategy {
        VideoEncodingStrategy::SimpleVision => SensoryCorticalUnit::Vision,
        VideoEncodingStrategy::DepthMap => SensoryCorticalUnit::DepthMap,
        VideoEncodingStrategy::SegmentedVision => {
            unreachable!("SegmentedVision is filtered out by config.cortical_id() above")
        }
    };
    let id_ref = unit.get_cortical_id_unit_reference();
    let unit_key = format!("i{}", std::str::from_utf8(&id_ref).unwrap_or(""));

    let data_type_config = match config.encoding_strategy {
        VideoEncodingStrategy::SimpleVision => {
            IOCorticalAreaConfigurationFlag::CartesianPlane(FrameChangeHandling::Absolute)
        }
        VideoEncodingStrategy::DepthMap => {
            IOCorticalAreaConfigurationFlag::Misc(FrameChangeHandling::Absolute)
        }
        VideoEncodingStrategy::SegmentedVision => {
            unreachable!("SegmentedVision is filtered out by config.cortical_id() above")
        }
    }
    .to_data_type_configuration_flag();

    // Pass the actual configured dimensions instead of relying on the template default
    // (64x64x1 for DepthMap, 128x128x3 for SimpleVision).
    let url = format!(
        "http://{}:{}/v1/cortical_area/cortical_area",
        config.feagi_host, config.feagi_api_port
    );

    let payload = serde_json::json!({
        "cortical_id": unit_key,
        "cortical_type": "IPU",
        "group_id": config.cortical_unit_id,
        "device_count": 1,
        "coordinates_3d": [0, 0, 0],
        "per_device_dimensions": [expected_volume.0, expected_volume.1, expected_volume.2],
        "data_type_configs_by_subunit": {
            "0": data_type_config
        }
    });

    let resp = client.post(url).json(&payload).send().await.map_err(|e| {
        anyhow::anyhow!(
            "Failed to request vision/depth IPU cortical area creation: {}",
            reqwest_error_detail(&e)
        )
    })?;

    let status = resp.status();

    // HTTP 409 means the area already exists on FEAGI (e.g. created by a concurrent request or
    // a previous run that did not cleanly unregister). Treat this as "already present".
    if status == reqwest::StatusCode::CONFLICT {
        let _ = log_manager::append_plugin_log(
            log_file,
            Some("VIDEO"),
            &format!(
                "Vision/depth IPU already exists on FEAGI (HTTP 409, checking geometry, cortical_id={expected_b64})"
            ),
        );
        return align_existing_video_cortical_area(
            config,
            log_file,
            &client,
            &expected_b64,
            expected_volume,
        )
        .await;
    }

    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        let _ = log_manager::append_plugin_log(
            log_file,
            Some("VIDEO"),
            &format!(
                "FEAGI vision/depth IPU create failed: http {status}: {body} (expected_id={expected_b64})"
            ),
        );

        // Re-probe the connectome: FEAGI may have accepted the creation despite returning a
        // non-2xx status (e.g. a transient gateway error that still enqueued the operation).
        return match video_cortical_area_present_on_connectome(config, &expected_b64).await {
            Ok(true) => {
                let _ = log_manager::append_plugin_log(
                    log_file,
                    Some("VIDEO"),
                    &format!(
                        "Vision/depth IPU found on re-probe after failed create (cortical_id={expected_b64})"
                    ),
                );
                align_existing_video_cortical_area(
                    config,
                    log_file,
                    &client,
                    &expected_b64,
                    expected_volume,
                )
                .await?;
                Ok(true)
            }
            _ => Err(anyhow::anyhow!(
                "FEAGI cortical area create failed: http {status}: {body}"
            )),
        };
    }

    let _ = log_manager::append_plugin_log(
        log_file,
        Some("VIDEO"),
        &format!(
            "Ensured vision/depth IPU via API (cortical_type_key={unit_key}, group_id={}, data_type_u16={}, expected_id={expected_b64})",
            config.cortical_unit_id, data_type_config
        ),
    );

    Ok(true)
}

/// The DepthMap area is one layer; depth rides on potential.
const DEPTH_MAP_LAYERS: u32 = 1;

/// Potential for a normalized depth in `[0, 1]`: `level / depth_levels` with `level` in
/// `1..=depth_levels`, so every written voxel is in (0, 1] and never collides with "no voxel".
fn depth_level_potential(normalized_depth: f32, depth_levels: u32) -> f32 {
    let depth_levels = depth_levels.max(1);
    let max_index = (depth_levels - 1) as f32;
    let level = (normalized_depth.clamp(0.0, 1.0) * max_index).round() + 1.0;
    level / depth_levels as f32
}

/// Structural-update budget shared with vision-lab cortical resizes.
/// A neuron rebuild can outlast `feagi_connection_timeout_ms`.
fn video_structural_http_timeout(connection_timeout_ms: u64) -> Duration {
    Duration::from_millis(connection_timeout_ms.saturating_mul(20).max(1000))
}

fn expected_video_volume(config: &VideoEncoderConfig) -> (usize, usize, usize) {
    match config.encoding_strategy {
        VideoEncodingStrategy::SimpleVision => (
            config.source_width as usize,
            config.source_height as usize,
            3,
        ),
        VideoEncodingStrategy::DepthMap => (
            config.source_width as usize,
            config.source_height as usize,
            DEPTH_MAP_LAYERS as usize,
        ),
        VideoEncodingStrategy::SegmentedVision => {
            unreachable!("SegmentedVision has no single cortical volume")
        }
    }
}

/// Tile order is contractual with `GazeProperties` and `SegmentedXYImageResolutions`:
/// 0 LL, 1 LM, 2 LR, 3 ML, 4 C, 5 MR, 6 TL, 7 TM, 8 TR.
pub fn segmented_vision_cortical_ids(cortical_unit_id: u8) -> [CorticalID; 9] {
    SensoryCorticalUnit::get_cortical_ids_array_for_segmented_vision_with_parameters(
        FrameChangeHandling::Absolute,
        CorticalUnitIndex::from(u16::from(cortical_unit_id)),
    )
}

/// Geometry of one segmented-vision tile on the connectome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegmentedTileGeometry {
    Absent,
    Present(u32, u32),
}

/// Channel counts written by `segmented_image_properties`.
/// Center is RGB. Peripheral tiles are grayscale.
const SEGMENTED_CENTER_CHANNELS: usize = 3;
const SEGMENTED_PERIPHERAL_CHANNELS: usize = 1;

/// Choose encoder XY from the nine destination areas.
///
/// All nine absent, or a partial set with a registration size: size every tile from the
/// requested central and peripheral resolutions. FEAGI then resizes tiles that already
/// exist for this group and creates the missing ones at that size. All nine present:
/// each tile uses that area's width and height. A partial set without a registration
/// size is an error.
pub fn segmented_resolutions_from_tile_geometry(
    tiles: [SegmentedTileGeometry; 9],
    creation_size: Option<(u32, u32, u32, u32)>,
) -> Result<SegmentedXYImageResolutions> {
    let absent_indexes: Vec<usize> = tiles
        .iter()
        .enumerate()
        .filter_map(|(index, tile)| match tile {
            SegmentedTileGeometry::Absent => Some(index),
            SegmentedTileGeometry::Present(_, _) => None,
        })
        .collect();
    if !absent_indexes.is_empty() {
        if absent_indexes.len() != 9 && creation_size.is_none() {
            let listed = absent_indexes
                .iter()
                .map(|index| index.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(anyhow::anyhow!(
                "Segmented vision tiles are incomplete (missing indexes {listed}). A central and peripheral size is required so existing tiles of this group can be resized to the registration."
            ));
        }
        let (center_width, center_height, peripheral_width, peripheral_height) =
            creation_size.context(
                "Segmented vision tiles are not on the connectome. Central and peripheral width and height are required to size the areas that will be created.",
            )?;
        return resolutions_from_creation_size((
            center_width,
            center_height,
            peripheral_width,
            peripheral_height,
        ));
    }
    let resolution_at = |index: usize| -> Result<ImageXYResolution> {
        let SegmentedTileGeometry::Present(width, height) = tiles[index] else {
            return Err(anyhow::anyhow!(
                "Segmented vision tile {index} is missing after the completeness check"
            ));
        };
        ImageXYResolution::new(width, height)
            .with_context(|| format!("Invalid resolution for segmented tile {index}"))
    };
    Ok(SegmentedXYImageResolutions::new(
        resolution_at(0)?,
        resolution_at(1)?,
        resolution_at(2)?,
        resolution_at(3)?,
        resolution_at(4)?,
        resolution_at(5)?,
        resolution_at(6)?,
        resolution_at(7)?,
        resolution_at(8)?,
    ))
}

fn resolutions_from_creation_size(
    creation_size: (u32, u32, u32, u32),
) -> Result<SegmentedXYImageResolutions> {
    let (center_width, center_height, peripheral_width, peripheral_height) = creation_size;
    let center = ImageXYResolution::new(center_width, center_height)
        .context("Invalid central resolution")?;
    let peripheral = ImageXYResolution::new(peripheral_width, peripheral_height)
        .context("Invalid peripheral resolution")?;
    Ok(SegmentedXYImageResolutions::create_with_same_sized_peripheral(center, peripheral))
}

/// Volume of one segmented tile. Index 4 is the RGB center. The other indexes are grayscale.
fn segmented_tile_volume(
    index: usize,
    resolutions: SegmentedXYImageResolutions,
) -> Result<(usize, usize, usize)> {
    let resolution = match index {
        0 => resolutions.lower_left,
        1 => resolutions.lower_middle,
        2 => resolutions.lower_right,
        3 => resolutions.middle_left,
        4 => resolutions.center,
        5 => resolutions.middle_right,
        6 => resolutions.upper_left,
        7 => resolutions.upper_middle,
        8 => resolutions.upper_right,
        _ => {
            return Err(anyhow::anyhow!(
                "Segmented vision tile index {index} is outside 0..9"
            ))
        }
    };
    let channels = if index == 4 {
        SEGMENTED_CENTER_CHANNELS
    } else {
        SEGMENTED_PERIPHERAL_CHANNELS
    };
    Ok((
        resolution.width as usize,
        resolution.height as usize,
        channels,
    ))
}

fn segmented_image_properties(
    resolutions: SegmentedXYImageResolutions,
) -> SegmentedImageFrameProperties {
    SegmentedImageFrameProperties::new(
        resolutions,
        ColorChannelLayout::RGB,
        ColorChannelLayout::GrayScale,
        ColorSpace::Gamma,
    )
}

fn require_segmented_resolutions(
    config: &VideoEncoderConfig,
) -> Result<SegmentedXYImageResolutions> {
    config.segmented_resolutions.context(
        "Segmented vision output resolution was not resolved from the destination cortical areas",
    )
}

/// Gaze motor cortical IDs for one device group. Index 0 is eccentricity, index 1 is modulation.
pub fn gaze_cortical_ids(cortical_unit_id: u8) -> [CorticalID; 2] {
    MotorCorticalUnit::get_cortical_ids_array_for_gaze_with_parameters(
        FrameChangeHandling::Absolute,
        PercentageNeuronPositioning::Linear,
        CorticalUnitIndex::from(u16::from(cortical_unit_id)),
    )
}

/// Z depths from the Gaze motor template. Used only when that subunit is not on the connectome yet.
pub fn gaze_template_depths() -> Result<GazeMotorDepths> {
    let topology = MotorCorticalUnit::Gaze.get_unit_default_topology();
    let eccentricity = topology
        .get(&CorticalSubUnitIndex::from(0u8))
        .context("Gaze template is missing the eccentricity area")?;
    let modulation = topology
        .get(&CorticalSubUnitIndex::from(1u8))
        .context("Gaze template is missing the modulation area")?;
    Ok(GazeMotorDepths {
        eccentricity_width: eccentricity.channel_dimensions_default[0],
        eccentricity_height: eccentricity.channel_dimensions_default[1],
        eccentricity_z: eccentricity.channel_dimensions_default[2],
        modulation_width: modulation.channel_dimensions_default[0],
        modulation_height: modulation.channel_dimensions_default[1],
        modulation_z: modulation.channel_dimensions_default[2],
    })
}

/// Map firing gaze neurons onto eccentricity and modulation.
///
/// A depth-1 plane uses the neuron's XY, with 0 at the minimum corner. A deeper
/// single-column area uses the Z index, where Z 0 is 1.0 and the last index is 0.0.
/// Returns `None` when the packet does not fire either gaze area.
pub fn gaze_sample_from_motor_neurons(
    eccentricity_neurons: &[(u32, u32, u32)],
    modulation_neurons: &[(u32, u32, u32)],
    geometry: GazeMotorDepths,
    current: MotorGazeSample,
) -> Option<MotorGazeSample> {
    let mut sample = current;
    let mut changed = false;
    if let Some((x, y)) = eccentricity_from_neurons(eccentricity_neurons, geometry) {
        if let Some(x) = x {
            sample.eccentricity_x = x;
        }
        if let Some(y) = y {
            sample.eccentricity_y = y;
        }
        changed = true;
    }
    if let Some(modulation) = modulation_from_neurons(modulation_neurons, geometry) {
        sample.modulation = modulation;
        changed = true;
    }
    changed.then_some(sample)
}

fn eccentricity_from_neurons(
    neurons: &[(u32, u32, u32)],
    geometry: GazeMotorDepths,
) -> Option<(Option<f32>, Option<f32>)> {
    if neurons.is_empty() {
        return None;
    }
    let spatial = geometry.eccentricity_z <= 1
        && (geometry.eccentricity_width > 1 || geometry.eccentricity_height > 1);
    if spatial {
        let mut x_sum = 0.0_f32;
        let mut y_sum = 0.0_f32;
        let mut count = 0.0_f32;
        for (x, y, _z) in neurons {
            let Some(x_pos) = plane_axis(*x, geometry.eccentricity_width) else {
                continue;
            };
            let Some(y_pos) = plane_axis(*y, geometry.eccentricity_height) else {
                continue;
            };
            x_sum += x_pos;
            y_sum += y_pos;
            count += 1.0;
        }
        if count == 0.0 {
            return None;
        }
        return Some((Some(x_sum / count), Some(y_sum / count)));
    }
    if geometry.eccentricity_z <= 1 {
        return None;
    }
    let x_bins: Vec<u32> = neurons
        .iter()
        .filter(|(x, y, _)| *x == 0 && *y == 0)
        .map(|(_, _, z)| *z)
        .collect();
    let y_bins: Vec<u32> = neurons
        .iter()
        .filter(|(x, y, _)| *x == 1 && *y == 0)
        .map(|(_, _, z)| *z)
        .collect();
    let x = z_percentage(&x_bins, geometry.eccentricity_z);
    let y = z_percentage(&y_bins, geometry.eccentricity_z);
    if x.is_none() && y.is_none() {
        return None;
    }
    Some((x, y))
}

fn modulation_from_neurons(neurons: &[(u32, u32, u32)], geometry: GazeMotorDepths) -> Option<f32> {
    if geometry.modulation_z <= 1 {
        return None;
    }
    let bins: Vec<u32> = neurons
        .iter()
        .filter(|(x, y, _)| *x < geometry.modulation_width && *y < geometry.modulation_height)
        .map(|(_, _, z)| *z)
        .collect();
    z_percentage(&bins, geometry.modulation_z)
}

fn gaze_samples_match(left: MotorGazeSample, right: MotorGazeSample) -> bool {
    const TOLERANCE: f32 = 0.000_1;
    (left.eccentricity_x - right.eccentricity_x).abs() < TOLERANCE
        && (left.eccentricity_y - right.eccentricity_y).abs() < TOLERANCE
        && (left.modulation - right.modulation).abs() < TOLERANCE
}

fn plane_axis(index: u32, span: u32) -> Option<f32> {
    if span <= 1 {
        return Some(0.0);
    }
    if index >= span {
        return None;
    }
    Some(index as f32 / (span - 1) as f32)
}

fn firing_xyz(
    neurons: &CorticalMappedXYZPNeuronVoxels,
    cortical_id: CorticalID,
) -> Vec<(u32, u32, u32)> {
    let Some(area) = neurons.get_neurons_of(&cortical_id) else {
        return Vec::new();
    };
    area.iter()
        .filter(|neuron| neuron.potential > 0.0)
        .map(|neuron| {
            let coordinate = neuron.neuron_voxel_coordinate;
            (coordinate.x, coordinate.y, coordinate.z)
        })
        .collect()
}

fn z_percentage(indexes: &[u32], depth: u32) -> Option<f32> {
    if depth <= 1 || indexes.is_empty() {
        return None;
    }
    let max_index = depth - 1;
    let mut sum = 0.0_f32;
    let mut count = 0.0_f32;
    for index in indexes {
        if *index > max_index {
            continue;
        }
        sum += *index as f32;
        count += 1.0;
    }
    if count == 0.0 {
        return None;
    }
    Some((1.0 - (sum / count) / max_index as f32).clamp(0.0, 1.0))
}

/// Z depth of each gaze area. An area that is absent keeps the template depth so registration
/// can create it. An HTTP or JSON failure is returned and does not substitute a depth.
pub async fn resolve_gaze_motor_depths(
    host: &str,
    api_port: u16,
    timeout_ms: u64,
    cortical_unit_id: u8,
) -> Result<GazeMotorDepths> {
    let mut depths = gaze_template_depths()?;
    let ids = gaze_cortical_ids(cortical_unit_id);
    let list_url = format!("http://{host}:{api_port}/v1/cortical_area/cortical_area_id_list");
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(timeout_ms))
        .build()
        .context("Failed to build gaze-control geometry HTTP client")?;
    let list_response = client.get(&list_url).send().await.map_err(|e| {
        anyhow::anyhow!(
            "Failed to list cortical areas for gaze control: {}",
            reqwest_error_detail(&e)
        )
    })?;
    if !list_response.status().is_success() {
        let status = list_response.status();
        let body = list_response.text().await.unwrap_or_default();
        return Err(anyhow::anyhow!(
            "Gaze control cortical ID list failed: http {status}: {body}"
        ));
    }
    let list_payload = list_response
        .json::<serde_json::Value>()
        .await
        .context("Gaze control cortical ID list JSON parse failed")?;

    for (index, cortical_id) in ids.iter().enumerate() {
        let cortical_id_b64 = cortical_id.as_base_64();
        let present = super::cortical_ids_payload_contains(&list_payload, &cortical_id_b64)?;
        if !present {
            continue;
        }
        let (width, height, depth) =
            read_cortical_dimensions(&client, host, api_port, &cortical_id_b64).await?;
        if width == 0 || height == 0 || depth == 0 {
            return Err(anyhow::anyhow!(
                "Gaze area {cortical_id_b64} has a zero dimension"
            ));
        }
        if index == 0 {
            depths.eccentricity_width = width;
            depths.eccentricity_height = height;
            depths.eccentricity_z = depth;
        } else {
            depths.modulation_width = width;
            depths.modulation_height = height;
            depths.modulation_z = depth;
        }
    }
    Ok(depths)
}

async fn read_cortical_dimensions(
    client: &reqwest::Client,
    host: &str,
    api_port: u16,
    cortical_id_b64: &str,
) -> Result<(u32, u32, u32)> {
    let url = format!("http://{host}:{api_port}/v1/cortical_area/cortical_area_properties");
    let response = client
        .post(url)
        .json(&serde_json::json!({ "cortical_id": cortical_id_b64 }))
        .send()
        .await
        .map_err(|e| {
            anyhow::anyhow!(
                "Failed to read cortical area {cortical_id_b64}: {}",
                reqwest_error_detail(&e)
            )
        })?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(anyhow::anyhow!(
            "Cortical area geometry read failed for {cortical_id_b64}: http {status}: {body}"
        ));
    }
    let payload = response
        .json::<serde_json::Value>()
        .await
        .with_context(|| format!("Cortical area {cortical_id_b64} geometry JSON parse failed"))?;
    let (width, height, depth) = payload
        .get("cortical_dimensions")
        .and_then(parse_usize_triplet)
        .with_context(|| {
            format!("Cortical area {cortical_id_b64} is missing cortical_dimensions")
        })?;
    Ok((width as u32, height as u32, depth as u32))
}

/// Write a decoded gaze onto every segmentator stage. Quick-diff and other stages are left as they are.
pub fn apply_decoded_gaze_to_segmented_stages(
    stages: &mut [PipelineStageProperties],
    gaze: GazeProperties,
) -> bool {
    let mut updated = false;
    for stage in stages.iter_mut() {
        if let PipelineStageProperties::ImageFrameSegmentator {
            segmentation_gaze, ..
        } = stage
        {
            *segmentation_gaze = gaze;
            updated = true;
        }
    }
    updated
}

/// X columns of the one Image Enhancements area, in slider order.
pub const IMAGE_ENHANCEMENT_DIFF_COLUMN: u32 = 0;
pub const IMAGE_ENHANCEMENT_BRIGHTNESS_COLUMN: u32 = 1;
pub const IMAGE_ENHANCEMENT_CONTRAST_COLUMN: u32 = 2;
const IMAGE_ENHANCEMENT_ABSOLUTE_WIDTH: u32 = 3;
const IMAGE_ENHANCEMENT_INCREMENTAL_WIDTH: u32 = 6;

/// Width, Z depth, and frame mode of the single Image Enhancements area.
///
/// Absolute is 3 columns (diff, brightness, contrast). Incremental is 6 columns,
/// increase then decrease for each slider. The frame flag on the cortical id selects
/// which layout is live. Width is recorded from the area, including an older 1-wide
/// area that registration then resizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageEnhancementMotorGeometry {
    pub width: u32,
    pub depth: u32,
    pub frame: FrameChangeHandling,
}

/// One decoded Image Enhancements packet. `None` means that axis did not fire, so the
/// pipeline keeps the value it already has.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ImageEnhancementMotorSample {
    pub brightness: Option<f32>,
    pub contrast: Option<f32>,
    pub per_pixel_diff_low: Option<f32>,
    pub per_pixel_diff_high: Option<f32>,
    pub image_diff_low: Option<f32>,
    pub image_diff_high: Option<f32>,
}

/// Knob values after one image-enhancement motor packet. Missing fields did not fire.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MotorImageTuningUi {
    /// Brightness offset in -255..=255.
    pub brightness: Option<f32>,
    /// Contrast multiplier in 0..=2.
    pub contrast: Option<f32>,
    /// Diff-threshold knob, the lower per-pixel bound in 0..=255.
    pub diff_threshold: Option<u8>,
}

impl ImageEnhancementMotorSample {
    pub fn is_empty(self) -> bool {
        self.brightness.is_none()
            && self.contrast.is_none()
            && self.per_pixel_diff_low.is_none()
            && self.per_pixel_diff_high.is_none()
            && self.image_diff_low.is_none()
            && self.image_diff_high.is_none()
    }
}

/// Cortical ID of the single Image Enhancements area for one device group and frame mode.
pub fn image_enhancement_cortical_id(
    cortical_unit_id: u8,
    frame: FrameChangeHandling,
) -> CorticalID {
    MotorCorticalUnit::get_cortical_ids_array_for_dynamic_image_processing_with_parameters(
        frame,
        PercentageNeuronPositioning::Linear,
        CorticalUnitIndex::from(u16::from(cortical_unit_id)),
    )[0]
}

/// Width and Z depth from the Image Enhancements template.
pub fn image_enhancement_template_geometry() -> Result<ImageEnhancementMotorGeometry> {
    let topology = MotorCorticalUnit::DynamicImageProcessing.get_unit_default_topology();
    let area = topology
        .get(&CorticalSubUnitIndex::from(0u8))
        .context("Image enhancement template is missing its area")?;
    let width = area.channel_dimensions_default[0];
    let depth = area.channel_dimensions_default[2];
    if width == 0 || depth == 0 {
        return Err(anyhow::anyhow!(
            "Image enhancement template area has a zero dimension"
        ));
    }
    Ok(ImageEnhancementMotorGeometry {
        width,
        depth,
        frame: FrameChangeHandling::Absolute,
    })
}

/// Width and Z depth of the one Image Enhancements area.
///
/// An absent area keeps the template size so registration can create it.
pub async fn resolve_image_enhancement_motor_geometry(
    host: &str,
    api_port: u16,
    timeout_ms: u64,
    cortical_unit_id: u8,
) -> Result<ImageEnhancementMotorGeometry> {
    let mut geometry = image_enhancement_template_geometry()?;
    let absolute_id =
        image_enhancement_cortical_id(cortical_unit_id, FrameChangeHandling::Absolute);
    let incremental_id =
        image_enhancement_cortical_id(cortical_unit_id, FrameChangeHandling::Incremental);
    let list_url = format!("http://{host}:{api_port}/v1/cortical_area/cortical_area_id_list");
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(timeout_ms))
        .build()
        .context("Failed to build image-enhancement geometry HTTP client")?;
    let list_response = client.get(&list_url).send().await.map_err(|e| {
        anyhow::anyhow!(
            "Failed to list cortical areas for image enhancements: {}",
            reqwest_error_detail(&e)
        )
    })?;
    if !list_response.status().is_success() {
        let status = list_response.status();
        let body = list_response.text().await.unwrap_or_default();
        return Err(anyhow::anyhow!(
            "Image enhancement cortical ID list failed: http {status}: {body}"
        ));
    }
    let list_payload = list_response
        .json::<serde_json::Value>()
        .await
        .context("Image enhancement cortical ID list JSON parse failed")?;
    let absolute_b64 = absolute_id.as_base_64();
    let incremental_b64 = incremental_id.as_base_64();
    let absolute_present = super::cortical_ids_payload_contains(&list_payload, &absolute_b64)?;
    let incremental_present =
        super::cortical_ids_payload_contains(&list_payload, &incremental_b64)?;
    if absolute_present && incremental_present {
        return Err(anyhow::anyhow!(
            "Image enhancements has both an absolute area ({absolute_b64}) and an incremental area ({incremental_b64}). One frame mode is allowed."
        ));
    }
    let (cortical_id_b64, frame) = if incremental_present {
        (incremental_b64, FrameChangeHandling::Incremental)
    } else if absolute_present {
        (absolute_b64, FrameChangeHandling::Absolute)
    } else {
        return Ok(geometry);
    };
    let (width, height, depth) =
        read_cortical_dimensions(&client, host, api_port, &cortical_id_b64).await?;
    if width == 0 || height == 0 || depth == 0 {
        return Err(anyhow::anyhow!(
            "Image enhancement area {cortical_id_b64} has a zero dimension"
        ));
    }
    if height != 1 {
        return Err(anyhow::anyhow!(
            "Image enhancement area {cortical_id_b64} is {width}x{height}; expected height 1"
        ));
    }
    geometry.width = width;
    geometry.depth = depth;
    geometry.frame = frame;
    Ok(geometry)
}

/// Map one Image Enhancements packet onto the three sliders.
///
/// Absolute: X 0 is diff, X 1 is brightness, X 2 is contrast. Z 0 is the top of
/// that slider and the last Z index is the bottom.
/// Incremental: each slider has an increase column then a decrease column.
/// The Z value is the size of the nudge, added to the slider's current position.
/// Returns `None` when no slider column fires.
pub fn image_enhancement_sample_from_motor_neurons(
    neurons: &[(u32, u32, u32)],
    geometry: ImageEnhancementMotorGeometry,
    current: ImageEnhancementMotorSample,
) -> Option<ImageEnhancementMotorSample> {
    let mut sample = ImageEnhancementMotorSample::default();
    if geometry.frame == FrameChangeHandling::Incremental {
        sample.per_pixel_diff_low = incremental_slider(
            neurons,
            IMAGE_ENHANCEMENT_DIFF_COLUMN,
            geometry.depth,
            current.per_pixel_diff_low.unwrap_or(0.0),
        );
        sample.brightness = incremental_slider(
            neurons,
            IMAGE_ENHANCEMENT_BRIGHTNESS_COLUMN,
            geometry.depth,
            current.brightness.unwrap_or(0.5),
        );
        sample.contrast = incremental_slider(
            neurons,
            IMAGE_ENHANCEMENT_CONTRAST_COLUMN,
            geometry.depth,
            current.contrast.unwrap_or(0.5),
        );
    } else {
        sample.per_pixel_diff_low =
            column_percentage(neurons, IMAGE_ENHANCEMENT_DIFF_COLUMN, geometry.depth);
        sample.brightness =
            column_percentage(neurons, IMAGE_ENHANCEMENT_BRIGHTNESS_COLUMN, geometry.depth);
        sample.contrast =
            column_percentage(neurons, IMAGE_ENHANCEMENT_CONTRAST_COLUMN, geometry.depth);
    }
    if sample.per_pixel_diff_low.is_some() {
        sample.per_pixel_diff_high = Some(1.0);
    }
    (!sample.is_empty()).then_some(sample)
}

fn incremental_slider(
    neurons: &[(u32, u32, u32)],
    slider: u32,
    depth: u32,
    current: f32,
) -> Option<f32> {
    let increase = column_percentage(neurons, slider * 2, depth);
    let decrease = column_percentage(neurons, slider * 2 + 1, depth);
    if increase.is_none() && decrease.is_none() {
        return None;
    }
    let delta = increase.unwrap_or(0.0) - decrease.unwrap_or(0.0);
    Some((current + delta).clamp(0.0, 1.0))
}

fn column_percentage(neurons: &[(u32, u32, u32)], x: u32, depth: u32) -> Option<f32> {
    let bins: Vec<u32> = neurons
        .iter()
        .filter(|(neuron_x, neuron_y, _)| *neuron_x == x && *neuron_y == 0)
        .map(|(_, _, z)| *z)
        .collect();
    z_percentage(&bins, depth)
}

fn image_enhancement_update_is_redundant(
    update: ImageEnhancementMotorSample,
    previous: ImageEnhancementMotorSample,
) -> bool {
    axis_unchanged(update.brightness, previous.brightness)
        && axis_unchanged(update.contrast, previous.contrast)
        && axis_unchanged(update.per_pixel_diff_low, previous.per_pixel_diff_low)
        && axis_unchanged(update.per_pixel_diff_high, previous.per_pixel_diff_high)
        && axis_unchanged(update.image_diff_low, previous.image_diff_low)
        && axis_unchanged(update.image_diff_high, previous.image_diff_high)
}

fn axis_unchanged(update: Option<f32>, previous: Option<f32>) -> bool {
    const TOLERANCE: f32 = 0.000_1;
    match update {
        None => true,
        Some(value) => previous.is_some_and(|prior| (prior - value).abs() < TOLERANCE),
    }
}

fn merge_image_enhancement_sample(
    previous: ImageEnhancementMotorSample,
    update: ImageEnhancementMotorSample,
) -> ImageEnhancementMotorSample {
    ImageEnhancementMotorSample {
        brightness: update.brightness.or(previous.brightness),
        contrast: update.contrast.or(previous.contrast),
        per_pixel_diff_low: update.per_pixel_diff_low.or(previous.per_pixel_diff_low),
        per_pixel_diff_high: update.per_pixel_diff_high.or(previous.per_pixel_diff_high),
        image_diff_low: update.image_diff_low.or(previous.image_diff_low),
        image_diff_high: update.image_diff_high.or(previous.image_diff_high),
    }
}

fn format_image_enhancement_log(sample: ImageEnhancementMotorSample) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(value) = sample.brightness {
        parts.push(format!("brightness={value:.3}"));
    }
    if let Some(value) = sample.contrast {
        parts.push(format!("contrast={value:.3}"));
    }
    if let Some(value) = sample.per_pixel_diff_low {
        parts.push(format!("per_pixel_low={value:.3}"));
    }
    if let Some(value) = sample.per_pixel_diff_high {
        parts.push(format!("per_pixel_high={value:.3}"));
    }
    if let Some(value) = sample.image_diff_low {
        parts.push(format!("image_diff_low={value:.3}"));
    }
    if let Some(value) = sample.image_diff_high {
        parts.push(format!("image_diff_high={value:.3}"));
    }
    format!("Image enhancement from motor ({})", parts.join(", "))
}

/// Map a decoded image-enhancement sample onto the sensory-generator knobs.
pub fn image_tuning_ui_from_motor_sample(
    sample: ImageEnhancementMotorSample,
) -> Result<MotorImageTuningUi> {
    let brightness = match sample.brightness {
        Some(value) => Some(brightness_offset_from_percentage(value)? as f32),
        None => None,
    };
    let contrast = match sample.contrast {
        Some(value) => Some(contrast_factor_from_percentage(value)?),
        None => None,
    };
    let diff_threshold = match sample.per_pixel_diff_low {
        Some(value) => Some(u8_from_unit_percentage(value)?),
        None => None,
    };
    Ok(MotorImageTuningUi {
        brightness,
        contrast,
        diff_threshold,
    })
}

/// Brightness percentage 0.5 is no change. 0.0 is -255 and 1.0 is +255.
pub fn brightness_offset_from_percentage(value: f32) -> Result<i32> {
    if !(0.0..=1.0).contains(&value) {
        return Err(anyhow::anyhow!(
            "Brightness percentage {value} is outside 0.0..=1.0"
        ));
    }
    Ok(((value - 0.5) * (u8::MAX as f32) * 2.0).round() as i32)
}

/// Contrast percentage 0.5 is a multiplier of 1.0. 0.0 is 0.0 and 1.0 is 2.0.
pub fn contrast_factor_from_percentage(value: f32) -> Result<f32> {
    if !(0.0..=1.0).contains(&value) {
        return Err(anyhow::anyhow!(
            "Contrast percentage {value} is outside 0.0..=1.0"
        ));
    }
    Ok(value * 2.0)
}

fn per_pixel_diff_lower_bound(stages: &[PipelineStageProperties]) -> Option<u8> {
    stages.iter().find_map(|stage| match stage {
        PipelineStageProperties::ImageQuickDiff {
            per_pixel_allowed_range,
            ..
        } => Some(*per_pixel_allowed_range.start()),
        _ => None,
    })
}

fn u8_from_unit_percentage(value: f32) -> Result<u8> {
    if !(0.0..=1.0).contains(&value) {
        return Err(anyhow::anyhow!(
            "Diff percentage {value} is outside 0.0..=1.0"
        ));
    }
    Ok((value * u8::MAX as f32) as u8)
}

/// Write decoded image-enhancement axes onto the processor and quick-diff stages.
///
/// Axes that did not fire are left as they are. `require_quick_diff` is false for a static
/// image, which has no quick-diff stage.
pub fn apply_image_enhancement_sample_to_stages(
    stages: &mut [PipelineStageProperties],
    sample: ImageEnhancementMotorSample,
    require_quick_diff: bool,
) -> Result<bool> {
    if sample.is_empty() {
        return Ok(false);
    }
    let needs_processor = sample.brightness.is_some() || sample.contrast.is_some();
    let needs_quick_diff = sample.per_pixel_diff_low.is_some()
        || sample.per_pixel_diff_high.is_some()
        || sample.image_diff_low.is_some()
        || sample.image_diff_high.is_some();
    let mut processor_updated = false;
    let mut quick_diff_updated = false;

    for stage in stages.iter_mut() {
        match stage {
            PipelineStageProperties::ImageFrameProcessor {
                transformer_definition,
            } => {
                if let Some(brightness) = sample.brightness {
                    let offset = brightness_offset_from_percentage(brightness)?;
                    transformer_definition
                        .set_brightness_offset(offset)
                        .map_err(|err| anyhow::anyhow!("{err}"))?;
                    processor_updated = true;
                }
                if let Some(contrast) = sample.contrast {
                    let factor = contrast_factor_from_percentage(contrast)?;
                    transformer_definition
                        .set_contrast_change(factor)
                        .map_err(|err| anyhow::anyhow!("{err}"))?;
                    processor_updated = true;
                }
            }
            PipelineStageProperties::ImageQuickDiff {
                per_pixel_allowed_range,
                acceptable_amount_of_activity_in_image,
                ..
            } => {
                if sample.per_pixel_diff_low.is_some() || sample.per_pixel_diff_high.is_some() {
                    let mut low = *per_pixel_allowed_range.start();
                    let mut high = *per_pixel_allowed_range.end();
                    if let Some(value) = sample.per_pixel_diff_low {
                        low = u8_from_unit_percentage(value)?;
                    }
                    if let Some(value) = sample.per_pixel_diff_high {
                        high = u8_from_unit_percentage(value)?;
                    }
                    // The two columns are the ends of one range. A firing pattern can
                    // report them out of order; the range itself is the span between them.
                    if low > high {
                        std::mem::swap(&mut low, &mut high);
                    }
                    *per_pixel_allowed_range = low..=high;
                    quick_diff_updated = true;
                }
                if sample.image_diff_low.is_some() || sample.image_diff_high.is_some() {
                    let mut low = *acceptable_amount_of_activity_in_image.start();
                    let mut high = *acceptable_amount_of_activity_in_image.end();
                    if let Some(value) = sample.image_diff_low {
                        low = Percentage::new_from_0_1(value)
                            .map_err(|err| anyhow::anyhow!("{err}"))?;
                    }
                    if let Some(value) = sample.image_diff_high {
                        high = Percentage::new_from_0_1(value)
                            .map_err(|err| anyhow::anyhow!("{err}"))?;
                    }
                    if low.get_as_0_1() > high.get_as_0_1() {
                        std::mem::swap(&mut low, &mut high);
                    }
                    *acceptable_amount_of_activity_in_image = low..=high;
                    quick_diff_updated = true;
                }
            }
            _ => {}
        }
    }

    if needs_processor && !processor_updated {
        return Err(anyhow::anyhow!(
            "Vision pipeline has no image processor stage for brightness or contrast"
        ));
    }
    if require_quick_diff && needs_quick_diff && !quick_diff_updated {
        return Err(anyhow::anyhow!(
            "Vision pipeline has no quick-diff stage for image enhancement diff"
        ));
    }
    Ok(processor_updated || quick_diff_updated)
}

/// Put an identity image processor ahead of the other stages so brightness and contrast
/// have a stage to update. A pipeline that already has a processor is left as it is.
fn prepend_identity_image_processor(
    mut stages: Vec<PipelineStageProperties>,
    image_props: ImageFrameProperties,
    vision_control_enabled: bool,
) -> Vec<PipelineStageProperties> {
    if !vision_control_enabled {
        return stages;
    }
    let already_present = stages
        .iter()
        .any(|stage| matches!(stage, PipelineStageProperties::ImageFrameProcessor { .. }));
    if already_present {
        return stages;
    }
    stages.insert(
        0,
        PipelineStageProperties::new_image_frame_processor(ImageFrameProcessor::new(image_props)),
    );
    stages
}

/// Brightness knob value is an offset in -255..=255. Zero leaves the image unchanged.
pub fn brightness_offset_from_slider(value: f32) -> Result<i32> {
    if !value.is_finite() || !(-255.0..=255.0).contains(&value) {
        return Err(anyhow::anyhow!("Brightness {value} is outside -255..=255"));
    }
    Ok(value.round() as i32)
}

/// Contrast knob value is a multiplier in 0..=2. 1.0 leaves the image unchanged.
pub fn contrast_factor_from_slider(value: f32) -> Result<f32> {
    if !value.is_finite() || !(0.0..=2.0).contains(&value) {
        return Err(anyhow::anyhow!("Contrast {value} is outside 0..=2"));
    }
    Ok(value)
}

/// Write a manual brightness offset and/or contrast multiplier onto the image processor.
///
/// Inserts an identity processor ahead of the other stages when the pipeline does not
/// have one yet, so the knobs work before vision control has registered a motor.
pub fn apply_manual_image_tuning_to_stages(
    stages: &mut Vec<PipelineStageProperties>,
    image_props: ImageFrameProperties,
    brightness_offset: Option<i32>,
    contrast_factor: Option<f32>,
) -> Result<()> {
    if brightness_offset.is_none() && contrast_factor.is_none() {
        return Ok(());
    }
    if !stages
        .iter()
        .any(|stage| matches!(stage, PipelineStageProperties::ImageFrameProcessor { .. }))
    {
        stages.insert(
            0,
            PipelineStageProperties::new_image_frame_processor(ImageFrameProcessor::new(
                image_props,
            )),
        );
    }
    let mut updated = false;
    for stage in stages.iter_mut() {
        if let PipelineStageProperties::ImageFrameProcessor {
            transformer_definition,
        } = stage
        {
            if let Some(offset) = brightness_offset {
                transformer_definition
                    .set_brightness_offset(offset)
                    .map_err(|err| anyhow::anyhow!("{err}"))?;
            }
            if let Some(factor) = contrast_factor {
                transformer_definition
                    .set_contrast_change(factor)
                    .map_err(|err| anyhow::anyhow!("{err}"))?;
            }
            updated = true;
        }
    }
    if !updated {
        return Err(anyhow::anyhow!(
            "Vision pipeline has no image processor stage for brightness or contrast"
        ));
    }
    Ok(())
}

fn replace_quick_diff_stage(
    stages: &mut [PipelineStageProperties],
    quick_diff_stage: PipelineStageProperties,
) -> bool {
    let Some(index) = stages
        .iter()
        .position(|stage| matches!(stage, PipelineStageProperties::ImageQuickDiff { .. }))
    else {
        return false;
    };
    stages[index] = quick_diff_stage;
    true
}

/// Read each segmented-vision destination area and return the XY the encoder must emit.
///
/// A complete set uses each area's width and height. When the group is missing or only
/// partly present and `creation_size` is set, the encoder uses that registration size.
/// FEAGI resizes the tiles that already belong to this group and creates the rest.
pub async fn resolve_segmented_output_resolutions(
    host: &str,
    api_port: u16,
    timeout_ms: u64,
    cortical_unit_id: u8,
    creation_size: Option<(u32, u32, u32, u32)>,
) -> Result<SegmentedXYImageResolutions> {
    let ids = segmented_vision_cortical_ids(cortical_unit_id);
    let list_url = format!("http://{host}:{api_port}/v1/cortical_area/cortical_area_id_list");
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(timeout_ms))
        .build()
        .context("Failed to build segmented-vision geometry HTTP client")?;
    let list_response = client.get(&list_url).send().await.map_err(|e| {
        anyhow::anyhow!(
            "Failed to list cortical areas for segmented vision: {}",
            reqwest_error_detail(&e)
        )
    })?;
    if !list_response.status().is_success() {
        let status = list_response.status();
        let body = list_response.text().await.unwrap_or_default();
        return Err(anyhow::anyhow!(
            "Segmented vision cortical ID list failed: http {status}: {body}"
        ));
    }
    let list_payload = list_response
        .json::<serde_json::Value>()
        .await
        .context("Segmented vision cortical ID list JSON parse failed")?;

    let mut tiles = [SegmentedTileGeometry::Absent; 9];
    let mut missing_ids: Vec<String> = Vec::new();
    for (index, cortical_id) in ids.iter().enumerate() {
        let cortical_id_b64 = cortical_id.as_base_64();
        let present = super::cortical_ids_payload_contains(&list_payload, &cortical_id_b64)?;
        if !present {
            missing_ids.push(cortical_id_b64);
            continue;
        }
        if !missing_ids.is_empty() && creation_size.is_some() {
            // The group is already incomplete and the agent supplied a size.
            // Remaining tiles are not read; FEAGI will resize this group to that size.
            continue;
        }
        let (width, height) =
            read_segmented_tile_xy(&client, host, api_port, &cortical_id_b64).await?;
        tiles[index] = SegmentedTileGeometry::Present(width, height);
    }
    if !missing_ids.is_empty() && missing_ids.len() != 9 && creation_size.is_some() {
        tracing::info!(
            "Segmented vision group {cortical_unit_id} has {}/9 tiles. Using the registered size so FEAGI can resize the existing tiles and create the missing ones.",
            9 - missing_ids.len()
        );
    }
    if !missing_ids.is_empty() && missing_ids.len() != 9 && creation_size.is_none() {
        return Err(anyhow::anyhow!(
            "Segmented vision tiles are incomplete ({}/9 present). Missing cortical IDs: {}. A central and peripheral size is required so existing tiles of this group can be resized to the registration.",
            9 - missing_ids.len(),
            missing_ids.join(", ")
        ));
    }
    segmented_resolutions_from_tile_geometry(tiles, creation_size)
}

async fn read_segmented_tile_xy(
    client: &reqwest::Client,
    host: &str,
    api_port: u16,
    cortical_id_b64: &str,
) -> Result<(u32, u32)> {
    let url = format!("http://{host}:{api_port}/v1/cortical_area/cortical_area_properties");
    let response = client
        .post(url)
        .json(&serde_json::json!({ "cortical_id": cortical_id_b64 }))
        .send()
        .await
        .map_err(|e| {
            anyhow::anyhow!(
                "Failed to read segmented vision tile {cortical_id_b64}: {}",
                reqwest_error_detail(&e)
            )
        })?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(anyhow::anyhow!(
            "Segmented vision tile geometry read failed for {cortical_id_b64}: http {status}: {body}"
        ));
    }
    let payload = response
        .json::<serde_json::Value>()
        .await
        .with_context(|| {
            format!("Segmented vision tile {cortical_id_b64} geometry JSON parse failed")
        })?;
    let (width, height, _depth) = payload
        .get("cortical_dimensions")
        .and_then(parse_usize_triplet)
        .with_context(|| {
            format!("Segmented vision tile {cortical_id_b64} is missing cortical_dimensions")
        })?;
    ImageXYResolution::new(width as u32, height as u32).map_err(|err| {
        anyhow::anyhow!(
            "Segmented vision tile {cortical_id_b64} has invalid dimensions {width}x{height}: {err}"
        )
    })?;
    Ok((width as u32, height as u32))
}

fn parse_usize_triplet(value: &serde_json::Value) -> Option<(usize, usize, usize)> {
    let arr = value.as_array()?;
    if arr.len() != 3 {
        return None;
    }
    Some((
        arr[0].as_u64()? as usize,
        arr[1].as_u64()? as usize,
        arr[2].as_u64()? as usize,
    ))
}

/// True when the stored area is exactly the volume this controller will encode.
fn video_area_geometry_matches(
    payload: &serde_json::Value,
    expected: (usize, usize, usize),
) -> Result<bool> {
    let dimensions = payload
        .get("cortical_dimensions")
        .and_then(parse_usize_triplet)
        .context("cortical area properties missing cortical_dimensions")?;
    let per_device = payload
        .get("cortical_dimensions_per_device")
        .and_then(parse_usize_triplet);
    let dev_count = payload
        .get("dev_count")
        .and_then(|value| value.as_u64())
        .map(|value| value as usize);
    Ok(dimensions == expected && per_device == Some(expected) && dev_count == Some(1))
}

fn reqwest_error_detail(err: &reqwest::Error) -> String {
    let mut detail = err.to_string();
    let mut source = std::error::Error::source(err);
    while let Some(inner) = source {
        detail.push_str(": ");
        detail.push_str(&inner.to_string());
        source = std::error::Error::source(inner);
    }
    detail
}

async fn align_existing_video_cortical_area(
    config: &VideoEncoderConfig,
    log_file: &PathBuf,
    client: &reqwest::Client,
    expected_b64: &str,
    expected_volume: (usize, usize, usize),
) -> Result<bool> {
    let matches =
        video_cortical_area_geometry_matches(config, client, expected_b64, expected_volume).await?;
    if matches {
        let _ = log_manager::append_plugin_log(
            log_file,
            Some("VIDEO"),
            &format!("Vision/depth IPU already present (cortical_id={expected_b64})"),
        );
        return Ok(false);
    }
    resize_video_cortical_area(client, config, expected_b64, expected_volume)
        .await
        .context("Failed to align vision/depth IPU geometry before registration")?;
    let _ = log_manager::append_plugin_log(
        log_file,
        Some("VIDEO"),
        &format!(
            "Aligned vision/depth IPU geometry to {}x{}x{} (cortical_id={expected_b64})",
            expected_volume.0, expected_volume.1, expected_volume.2
        ),
    );
    Ok(true)
}

async fn video_cortical_area_geometry_matches(
    config: &VideoEncoderConfig,
    client: &reqwest::Client,
    expected_b64: &str,
    expected_volume: (usize, usize, usize),
) -> Result<bool> {
    let url = format!(
        "http://{}:{}/v1/cortical_area/cortical_area_properties",
        config.feagi_host, config.feagi_api_port
    );
    let response = client
        .post(url)
        .json(&serde_json::json!({ "cortical_id": expected_b64 }))
        .send()
        .await
        .map_err(|e| {
            anyhow::anyhow!(
                "Failed to read vision/depth IPU geometry: {}",
                reqwest_error_detail(&e)
            )
        })?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(anyhow::anyhow!(
            "Vision/depth IPU geometry read failed: http {status}: {body}"
        ));
    }
    let payload = response
        .json::<serde_json::Value>()
        .await
        .context("Vision/depth IPU geometry JSON parse failed")?;
    video_area_geometry_matches(&payload, expected_volume)
}

async fn resize_video_cortical_area(
    client: &reqwest::Client,
    config: &VideoEncoderConfig,
    expected_b64: &str,
    expected_volume: (usize, usize, usize),
) -> Result<()> {
    let url = format!(
        "http://{}:{}/v1/cortical_area/cortical_area",
        config.feagi_host, config.feagi_api_port
    );
    let response = client
        .put(url)
        .json(&serde_json::json!({
            "cortical_id": expected_b64,
            "dimensions": [expected_volume.0, expected_volume.1, expected_volume.2],
            "cortical_dimensions_per_device": [expected_volume.0, expected_volume.1, expected_volume.2],
            "dev_count": 1
        }))
        .send()
        .await
        .map_err(|e| {
            anyhow::anyhow!(
                "Failed to resize vision/depth IPU: {}",
                reqwest_error_detail(&e)
            )
        })?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(anyhow::anyhow!(
            "FEAGI vision/depth IPU resize failed: http {status}: {body}"
        ));
    }
    Ok(())
}

/// Create missing segmented-vision tiles for this group and resize tiles that already exist.
///
/// The cortical IDs are determined by `config.cortical_unit_id`. A subunit that is already
/// on the connectome is updated to the encoder volume. Subunits that are absent are created
/// at that same volume.
async fn ensure_segmented_vision_group(
    config: &VideoEncoderConfig,
    log_file: &PathBuf,
) -> Result<bool> {
    if config.encoding_strategy != VideoEncodingStrategy::SegmentedVision {
        return Ok(false);
    }
    let resolutions = require_segmented_resolutions(config)?;
    let ids = segmented_vision_cortical_ids(config.cortical_unit_id);
    let structural_timeout = video_structural_http_timeout(config.feagi_connection_timeout_ms);
    let client = reqwest::Client::builder()
        .timeout(structural_timeout)
        .build()
        .context("Failed to build segmented-vision align HTTP client")?;
    let list_url = format!(
        "http://{}:{}/v1/cortical_area/cortical_area_id_list",
        config.feagi_host, config.feagi_api_port
    );
    let list_response = client.get(&list_url).send().await.map_err(|e| {
        anyhow::anyhow!(
            "Failed to list cortical areas before segmented vision align: {}",
            reqwest_error_detail(&e)
        )
    })?;
    if !list_response.status().is_success() {
        let status = list_response.status();
        let body = list_response.text().await.unwrap_or_default();
        return Err(anyhow::anyhow!(
            "Segmented vision cortical ID list failed: http {status}: {body}"
        ));
    }
    let list_payload = list_response
        .json::<serde_json::Value>()
        .await
        .context("Segmented vision cortical ID list JSON parse failed")?;

    let mut needs_align = false;
    for (index, cortical_id) in ids.iter().enumerate() {
        let cortical_id_b64 = cortical_id.as_base_64();
        let present = super::cortical_ids_payload_contains(&list_payload, &cortical_id_b64)?;
        if !present {
            needs_align = true;
            break;
        }
        let (width, height, depth) = read_cortical_dimensions(
            &client,
            &config.feagi_host,
            config.feagi_api_port,
            &cortical_id_b64,
        )
        .await?;
        let expected = segmented_tile_volume(index, resolutions)?;
        if (width as usize, height as usize, depth as usize) != expected {
            needs_align = true;
            break;
        }
    }
    if !needs_align {
        let _ = log_manager::append_plugin_log(
            log_file,
            Some("VIDEO"),
            &format!(
                "Segmented vision group {} already matches the registered tile size",
                config.cortical_unit_id
            ),
        );
        return Ok(false);
    }

    let data_type_config =
        IOCorticalAreaConfigurationFlag::CartesianPlane(FrameChangeHandling::Absolute)
            .to_data_type_configuration_flag();
    let mut dimensions_by_subunit = serde_json::Map::new();
    let mut data_type_configs_by_subunit = serde_json::Map::new();
    for index in 0..ids.len() {
        let (width, height, depth) = segmented_tile_volume(index, resolutions)?;
        dimensions_by_subunit.insert(index.to_string(), serde_json::json!([width, height, depth]));
        data_type_configs_by_subunit.insert(index.to_string(), serde_json::json!(data_type_config));
    }
    let url = format!(
        "http://{}:{}/v1/cortical_area/cortical_area",
        config.feagi_host, config.feagi_api_port
    );
    let response = client
        .post(url)
        .json(&serde_json::json!({
            "cortical_id": "isvi",
            "cortical_type": "IPU",
            "group_id": config.cortical_unit_id,
            "device_count": 1,
            "coordinates_3d": [0, 0, 0],
            "per_device_dimensions_by_subunit": dimensions_by_subunit,
            "data_type_configs_by_subunit": data_type_configs_by_subunit
        }))
        .send()
        .await
        .map_err(|e| {
            anyhow::anyhow!(
                "Failed to align segmented vision group {}: {}",
                config.cortical_unit_id,
                reqwest_error_detail(&e)
            )
        })?;
    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(anyhow::anyhow!(
            "FEAGI segmented vision align failed for group {}: http {status}: {body}",
            config.cortical_unit_id
        ));
    }
    let _ = log_manager::append_plugin_log(
        log_file,
        Some("VIDEO"),
        &format!(
            "Aligned segmented vision group {} to the registered tile size",
            config.cortical_unit_id
        ),
    );
    Ok(true)
}

async fn video_cortical_area_present_on_connectome(
    config: &VideoEncoderConfig,
    expected_b64: &str,
) -> Result<bool> {
    super::cortical_area_id_present(
        &config.feagi_host,
        config.feagi_api_port,
        config.feagi_connection_timeout_ms,
        expected_b64,
    )
    .await
}

/// Video controller using EmbodimentAgent
pub struct VideoController {
    embodiment: TokioEmbodimentAgent,
    config: VideoEncoderConfig,
    agent_id: String,
    registration_endpoint: String,
    cortical_unit_id: u8,
    source_width: u32,
    source_height: u32,
    encoding_strategy: VideoEncodingStrategy,
    diff_threshold: u8,
    /// Previous frame's per-pixel normalized depth values (row-major, `target_width x
    /// target_height`), used by `to_depth_map` to suppress voxels whose depth hasn't changed by
    /// more than `diff_threshold` since the last frame. `None` until the first depth frame is
    /// written (so the first frame always passes through in full).
    previous_depth_frame: Option<Vec<f32>>,
    static_image_mode: bool,
    running: Arc<AtomicBool>,
    log_file: Arc<Mutex<std::fs::File>>,
    frames_sent: Arc<AtomicU64>,
    frames_failed: Arc<AtomicU64>,
    /// FEAGI ended the session or restarted: the shared supervisor registers again (see `session_recovery`).
    recovery: AgentRecoveryBoxed,
    /// The config the recovery registers with: a copy of `config`, refreshed before each recovery tick.
    recovery_config: Arc<Mutex<VideoEncoderConfig>>,
    stream_active: bool,
    last_frame_at: Option<Instant>,
    /// Ticks remaining in the post-area-creation warm-up window (see `ensure_video_cortical_area_via_api`).
    warm_up_ticks_remaining: u32,
    vision_poll_failures: u64,
    /// Latest motor gaze that the UI has not been told about yet.
    pending_motor_gaze_ui: Option<MotorGazeSample>,
    /// Latest image-enhancement knobs that the UI has not been told about yet.
    pending_motor_image_tuning_ui: Option<MotorImageTuningUi>,
    /// Gaze last written onto the segmentator, including knob updates.
    last_applied_gaze: MotorGazeSample,
    /// Image-enhancement axes last written onto the pipeline.
    last_applied_image_enhancement: ImageEnhancementMotorSample,
    /// Brightness offset last set by the knob. Zero leaves the image unchanged.
    manual_brightness_offset: i32,
    /// Contrast multiplier last set by the knob. 1.0 leaves the image unchanged.
    manual_contrast_factor: f32,
}

impl VideoController {
    fn registration_unit_friendly_name(unit_key: &str, sensor_role: &str) -> String {
        match unit_key {
            "DepthMap" => "Depth Map".to_string(),
            "SegmentedVision" => "Segmented Vision".to_string(),
            "Vision" => "Vision".to_string(),
            _ => {
                let normalized_role = sensor_role.trim().to_ascii_lowercase();
                match normalized_role.as_str() {
                    "depth" => "Depth Map".to_string(),
                    "segmented_rgb" => "Segmented Vision".to_string(),
                    "rgb" => "Vision".to_string(),
                    _ => "Vision Stream".to_string(),
                }
            }
        }
    }

    fn registration_channel_friendly_name(base_name: &str, channel_index: usize) -> String {
        format!("{base_name} Channel {channel_index}")
    }

    fn registration_unit_key(encoding: VideoEncodingStrategy) -> &'static str {
        match encoding {
            VideoEncodingStrategy::SimpleVision => "Vision",
            VideoEncodingStrategy::SegmentedVision => "SegmentedVision",
            VideoEncodingStrategy::DepthMap => "DepthMap",
        }
    }

    fn apply_registration_bundle_metadata(
        connector_cache: &mut feagi_sensorimotor::ConnectorCache,
        unit_key: &str,
        unit_index: u8,
        bundle_id: &str,
        bundle_type: &str,
        sensor_role: &str,
    ) -> Result<()> {
        let mut registrations = connector_cache
            .export_device_registrations_as_config_json()
            .map_err(|e| anyhow::anyhow!("{e}"))
            .context("Failed to export device registrations for metadata annotation")?;

        let target_entry = registrations
            .get_mut("input_units_and_encoder_properties")
            .and_then(serde_json::Value::as_object_mut)
            .and_then(|input_map| input_map.get_mut(unit_key))
            .and_then(serde_json::Value::as_array_mut)
            .and_then(|entries| {
                entries.iter_mut().find(|entry| {
                    entry
                        .as_array()
                        .and_then(|pair| pair.first())
                        .and_then(serde_json::Value::as_object)
                        .and_then(|unit_def| unit_def.get("cortical_unit_index"))
                        .and_then(serde_json::Value::as_u64)
                        == Some(unit_index as u64)
                })
            })
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "Failed to locate {} registration entry for cortical_unit_index={}",
                    unit_key,
                    unit_index
                )
            })?;

        let unit_definition = target_entry
            .as_array_mut()
            .and_then(|pair| pair.first_mut())
            .and_then(serde_json::Value::as_object_mut)
            .ok_or_else(|| anyhow::anyhow!("Invalid registration entry shape"))?;

        let unit_friendly_name = Self::registration_unit_friendly_name(unit_key, sensor_role);

        unit_definition.insert(
            "friendly_name".to_string(),
            serde_json::Value::String(unit_friendly_name.clone()),
        );

        let channel_groupings = unit_definition
            .get_mut("device_grouping")
            .and_then(serde_json::Value::as_array_mut)
            .ok_or_else(|| anyhow::anyhow!("Missing device_grouping in registration entry"))?;

        for (channel_index, channel_grouping) in channel_groupings.iter_mut().enumerate() {
            let grouping_object = channel_grouping
                .as_object_mut()
                .ok_or_else(|| anyhow::anyhow!("Invalid channel grouping object"))?;
            grouping_object.insert(
                "friendly_name".to_string(),
                serde_json::Value::String(Self::registration_channel_friendly_name(
                    &unit_friendly_name,
                    channel_index,
                )),
            );

            let device_properties = grouping_object
                .entry("device_properties")
                .or_insert_with(|| serde_json::json!({}));
            let device_properties_object = device_properties
                .as_object_mut()
                .ok_or_else(|| anyhow::anyhow!("device_properties must be an object"))?;
            device_properties_object.insert(
                "bundle_id".to_string(),
                serde_json::json!({ "type": "String", "value": bundle_id }),
            );
            device_properties_object.insert(
                "bundle_type".to_string(),
                serde_json::json!({ "type": "String", "value": bundle_type }),
            );
            device_properties_object.insert(
                "sensor_role".to_string(),
                serde_json::json!({ "type": "String", "value": sensor_role }),
            );
        }

        connector_cache
            .import_device_registrations_as_config_json(registrations)
            .map_err(|e| anyhow::anyhow!("{e}"))
            .context("Failed to import annotated device registrations")
    }

    pub fn registration_summary(&self) -> String {
        let requested_rate = self
            .config
            .requested_sensory_rate_hz
            .map(|v| format!("{v:.2}"))
            .unwrap_or_else(|| "none".to_string());
        format!(
            "cortical_unit_id={} encoding={:?} resolution={}x{} depth_levels={} depth_intensity_range={}-{} diff_threshold={} requested_rate_hz={}",
            self.cortical_unit_id,
            self.encoding_strategy,
            self.source_width,
            self.source_height,
            self.config.depth_levels,
            self.config.depth_intensity_min,
            self.config.depth_intensity_max,
            self.diff_threshold,
            requested_rate
        )
    }

    /// Returns true when a start request can reuse the current FEAGI registration
    /// without rebuilding the embodiment agent.
    pub fn matches_registration_request(
        &self,
        cortical_unit_id: u8,
        encoding_strategy: VideoEncodingStrategy,
        source_width: u32,
        source_height: u32,
        depth_levels: u32,
        depth_intensity_min: u8,
        depth_intensity_max: u8,
        diff_threshold: u8,
        requested_sensory_rate_hz: Option<f64>,
        segmented_resolutions: Option<SegmentedXYImageResolutions>,
        vision_control_enabled: bool,
        gaze_motor_depths: Option<GazeMotorDepths>,
        image_enhancement_geometry: Option<ImageEnhancementMotorGeometry>,
    ) -> bool {
        let requested_rate_matches = match (
            self.config.requested_sensory_rate_hz,
            requested_sensory_rate_hz,
        ) {
            (Some(current), Some(requested)) => (current - requested).abs() < 0.000_001,
            (None, None) => true,
            _ => false,
        };

        self.cortical_unit_id == cortical_unit_id
            && self.encoding_strategy == encoding_strategy
            && self.source_width == source_width
            && self.source_height == source_height
            && self.config.depth_levels == depth_levels
            && self.config.depth_intensity_min == depth_intensity_min
            && self.config.depth_intensity_max == depth_intensity_max
            && self.diff_threshold == diff_threshold
            && requested_rate_matches
            && self.config.segmented_resolutions == segmented_resolutions
            && self.config.vision_control_enabled == vision_control_enabled
            && self.config.gaze_motor_depths == gaze_motor_depths
            && self.config.image_enhancement_geometry == image_enhancement_geometry
    }

    fn segmented_modulation_scale_factors(center_width: u32, center_height: u32) -> (f32, f32) {
        if center_width > center_height {
            let width = center_width as f32;
            let height = center_height as f32;
            (height / width, 1.0)
        } else {
            let width = center_width as f32;
            let height = center_height as f32;
            (1.0, width / height)
        }
    }

    fn append_log_line(&self, tag: Option<&str>, message: &str) {
        if let Ok(mut file) = self.log_file.lock() {
            let _ = log_manager::write_plugin_log_line(&mut *file, tag, message);
        }
    }

    pub fn log_control_event(&self, message: &str) {
        self.append_log_line(Some("VIDEO"), message);
    }

    /// Subscribe this agent to the gaze motor and apply each decoded sample to the segmentator.
    ///
    /// The published `SegmentedVisionWithGaze` feedback writes stage 0, which is the quick-diff
    /// stage on a live camera. This callback updates the segmentator stage instead.
    fn register_gaze_motor(
        embodiment: &mut TokioEmbodimentAgent,
        config: &VideoEncoderConfig,
    ) -> Result<()> {
        if config.encoding_strategy != VideoEncodingStrategy::SegmentedVision {
            return Err(anyhow::anyhow!(
                "Gaze control registration requires segmented vision"
            ));
        }
        let depths = config
            .gaze_motor_depths
            .context("Gaze control is enabled but the gaze motor depths were not resolved")?;
        let unit_index = CorticalUnitIndex::from(u16::from(config.cortical_unit_id));
        let channel_index = CorticalChannelIndex::from(0u32);
        let channel_count =
            CorticalChannelCount::new(1).context("Failed to create gaze channel count")?;
        let eccentricity_dimensions = CorticalChannelDimensions::new(
            depths.eccentricity_width,
            depths.eccentricity_height,
            depths.eccentricity_z,
        )
        .map_err(|err| anyhow::anyhow!("Invalid gaze eccentricity dimensions: {err}"))?;
        let modulation_dimensions = CorticalChannelDimensions::new(
            depths.modulation_width,
            depths.modulation_height,
            depths.modulation_z,
        )
        .map_err(|err| anyhow::anyhow!("Invalid gaze modulation dimensions: {err}"))?;
        let sensor_cache = embodiment.get_embodiment_mut().get_sensor_cache_ref();
        let gaze_ids = gaze_cortical_ids(config.cortical_unit_id);
        {
            let mut motor_cache = embodiment.get_embodiment_mut().get_motor_cache();
            motor_cache
                .gaze_register(
                    unit_index,
                    channel_count,
                    FrameChangeHandling::Absolute,
                    eccentricity_dimensions,
                    modulation_dimensions,
                    PercentageNeuronPositioning::Linear,
                )
                .map_err(|err| anyhow::anyhow!("{err}"))
                .context("Failed to register gaze motor")?;
            motor_cache
                .gaze_try_register_motor_callback(unit_index, channel_index, move |wrapped| {
                    let Ok(gaze) = GazeProperties::try_from(wrapped) else {
                        tracing::warn!("Gaze motor packet was not GazeProperties");
                        return;
                    };
                    let Ok(mut sensors) = sensor_cache.lock() else {
                        tracing::warn!("Gaze motor callback could not lock the sensor cache");
                        return;
                    };
                    let Ok(mut stages) = sensors
                        .segmented_vision_get_all_stage_properties(unit_index, channel_index)
                    else {
                        tracing::warn!(
                            "Gaze motor callback could not read segmented vision stages"
                        );
                        return;
                    };
                    if !apply_decoded_gaze_to_segmented_stages(&mut stages, gaze) {
                        tracing::warn!("Gaze motor callback found no segmentator stage to update");
                        return;
                    }
                    if let Err(err) = sensors.segmented_vision_update_all_stage_properties(
                        unit_index,
                        channel_index,
                        stages,
                    ) {
                        tracing::warn!("Gaze motor callback failed to apply gaze: {err}");
                    }
                })
                .map_err(|err| anyhow::anyhow!("{err}"))
                .context("Failed to attach gaze motor callback")?;
        }
        tracing::info!(
            "Registered gaze motor (eccentricity={}, modulation={}, eccentricity_z={}, modulation_z={})",
            gaze_ids[0].as_base_64(),
            gaze_ids[1].as_base_64(),
            depths.eccentricity_z,
            depths.modulation_z
        );
        Ok(())
    }

    /// Subscribe this agent to the Image Enhancements motor (brightness, contrast, per-pixel
    /// diff, and image diff). Decoded samples are applied when the motor socket is polled.
    fn register_image_enhancement_motor(
        embodiment: &mut TokioEmbodimentAgent,
        config: &VideoEncoderConfig,
    ) -> Result<()> {
        if !matches!(
            config.encoding_strategy,
            VideoEncodingStrategy::SimpleVision | VideoEncodingStrategy::SegmentedVision
        ) {
            return Err(anyhow::anyhow!(
                "Image enhancement registration requires simple or segmented vision"
            ));
        }
        let geometry = config.image_enhancement_geometry.context(
            "Vision control is enabled but the image enhancement geometry was not resolved",
        )?;
        let neuron_depth = NeuronDepth::new(geometry.depth)
            .map_err(|err| anyhow::anyhow!("Invalid image enhancement depth: {err}"))?;
        let unit_index = CorticalUnitIndex::from(u16::from(config.cortical_unit_id));
        let channel_count = CorticalChannelCount::new(1)
            .context("Failed to create image enhancement channel count")?;
        let enhancement_id = image_enhancement_cortical_id(config.cortical_unit_id, geometry.frame);
        {
            let mut motor_cache = embodiment.get_embodiment_mut().get_motor_cache();
            motor_cache
                .dynamic_image_processing_register(
                    unit_index,
                    channel_count,
                    geometry.frame,
                    neuron_depth,
                    PercentageNeuronPositioning::Linear,
                )
                .map_err(|err| anyhow::anyhow!("{err}"))
                .context("Failed to register image enhancement motor")?;
        }
        tracing::info!(
            "Registered image enhancement motor (area={}, width={}, z={})",
            enhancement_id.as_base_64(),
            geometry.width,
            geometry.depth
        );
        Ok(())
    }

    fn create_connected_embodiment(config: &VideoEncoderConfig) -> Result<TokioEmbodimentAgent> {
        let agent_descriptor = AgentDescriptor::new(
            &config.agent_descriptor_manufacturer,
            &config.agent_descriptor_name,
            config.agent_descriptor_version,
        )
        .map_err(|e| anyhow::anyhow!("{e}"))
        .context("Invalid AgentDescriptor configuration")?;

        let registration_endpoint = config.registration_endpoint();
        let registration_properties = Box::new(
            FeagiZmqClientRequesterProperties::new(&registration_endpoint)
                .map_err(|e| anyhow::anyhow!("{e}"))
                .context("Failed to create ZMQ registration endpoint")?,
        );
        let auth_token = AuthToken::new([0u8; AUTH_TOKEN_LENGTH]);

        let heartbeat_interval_ms =
            u64::try_from(Duration::from_secs_f64(config.feagi_heartbeat_interval_s).as_millis())
                .map_err(|e| anyhow::anyhow!("{e}"))
                .context("Heartbeat interval out of range")?;

        let tick_period = Duration::from_secs_f64(1.0 / config.feagi_tick_hz as f64);
        let sensory_rate_negotiation =
            config
                .requested_sensory_rate_hz
                .map(|requested_sensory_rate_hz| SensoryRateNegotiationConfig {
                    requested_sensory_rate_hz,
                    feagi_api_host: config.feagi_host.clone(),
                    feagi_api_port: config.feagi_api_port,
                    api_timeout: Duration::from_millis(config.feagi_connection_timeout_ms),
                    policy: if config.sensory_rate_strict {
                        SensoryRateNegotiationPolicy::Strict
                    } else {
                        SensoryRateNegotiationPolicy::CapAndWarn
                    },
                });

        let driver = TokioDriverConfig {
            poll_interval: tick_period,
            timing: SessionTimingConfig {
                heartbeat_interval_ms,
                registration_deadline_ms: Some(config.feagi_connection_timeout_ms),
            },
            sensory_rate_negotiation,
        };

        let mut embodiment = TokioEmbodimentAgent::new_unconnected(
            registration_properties,
            agent_descriptor,
            auth_token,
            vec![
                feagi_agent::AgentCapabilities::SendSensorData,
                feagi_agent::AgentCapabilities::ReceiveMotorData,
            ],
            driver,
        );

        {
            let mut sensor_cache = embodiment.get_embodiment_mut().get_sensor_cache();
            let unit_index = CorticalUnitIndex::from(u16::from(config.cortical_unit_id));
            let channel_count =
                CorticalChannelCount::new(1).context("Failed to create channel count")?;
            let frame_change_handling = FrameChangeHandling::Absolute;

            match config.encoding_strategy {
                VideoEncodingStrategy::SimpleVision => {
                    let input_res =
                        ImageXYResolution::new(config.source_width, config.source_height)
                            .context("Invalid source dimensions")?;
                    let image_props = ImageFrameProperties::new(
                        input_res,
                        ColorSpace::Gamma,
                        ColorChannelLayout::RGB,
                    )
                    .context("Failed to create image properties")?;

                    sensor_cache
                        .vision_register(
                            unit_index,
                            channel_count,
                            frame_change_handling,
                            image_props,
                        )
                        .map_err(|e| anyhow::anyhow!("{e}"))
                        .context("Failed to register simple vision")?;

                    let stages = if config.static_image_mode {
                        let processor = ImageFrameProcessor::new(image_props);
                        vec![PipelineStageProperties::new_image_frame_processor(
                            processor,
                        )]
                    } else {
                        let activity_low = Percentage::new_from_0_1(0.0)
                            .context("Invalid activity lower bound")?;
                        let activity_high = Percentage::new_from_0_1(1.0)
                            .context("Invalid activity upper bound")?;
                        let quick_diff_stage = PipelineStageProperties::new_image_quick_diff(
                            config.diff_threshold..=u8::MAX,
                            activity_low..=activity_high,
                            image_props,
                        );
                        vec![quick_diff_stage]
                    };
                    let stages = prepend_identity_image_processor(
                        stages,
                        image_props,
                        config.vision_control_enabled,
                    );
                    sensor_cache
                        .vision_replace_all_stages(
                            unit_index,
                            CorticalChannelIndex::from(0u32),
                            stages,
                        )
                        .map_err(|e| anyhow::anyhow!("{e}"))
                        .context("Failed to install vision pipeline")?;
                }
                VideoEncodingStrategy::SegmentedVision => {
                    let input_res =
                        ImageXYResolution::new(config.source_width, config.source_height)
                            .context("Invalid source dimensions")?;
                    let input_props = ImageFrameProperties::new(
                        input_res,
                        ColorSpace::Gamma,
                        ColorChannelLayout::RGB,
                    )
                    .context("Failed to create input image properties")?;

                    let segmented_resolutions = require_segmented_resolutions(config)?;
                    let segmented_props = segmented_image_properties(segmented_resolutions);

                    let initial_gaze = GazeProperties::create_default_centered();

                    sensor_cache
                        .segmented_vision_register(
                            unit_index,
                            channel_count,
                            frame_change_handling,
                            input_props,
                            segmented_props,
                            initial_gaze,
                        )
                        .map_err(|e| anyhow::anyhow!("{e}"))
                        .context("Failed to register segmented vision")?;

                    let segmentator_stage = PipelineStageProperties::new_image_frame_segmentator(
                        input_props,
                        segmented_props,
                        initial_gaze,
                    );
                    let stages = if config.static_image_mode {
                        vec![segmentator_stage]
                    } else {
                        let activity_low = Percentage::new_from_0_1(0.0)
                            .context("Invalid activity lower bound")?;
                        let activity_high = Percentage::new_from_0_1(1.0)
                            .context("Invalid activity upper bound")?;
                        let quick_diff_stage = PipelineStageProperties::new_image_quick_diff(
                            config.diff_threshold..=u8::MAX,
                            activity_low..=activity_high,
                            input_props,
                        );
                        vec![quick_diff_stage, segmentator_stage]
                    };
                    let stages = prepend_identity_image_processor(
                        stages,
                        input_props,
                        config.vision_control_enabled,
                    );
                    sensor_cache
                        .segmented_vision_replace_all_stages(
                            unit_index,
                            CorticalChannelIndex::from(0u32),
                            stages,
                        )
                        .map_err(|e| anyhow::anyhow!("{e}"))
                        .context("Failed to install segmented vision pipeline")?;
                }
                VideoEncodingStrategy::DepthMap => {
                    let dimensions = MiscDataDimensions::new(
                        config.source_width,
                        config.source_height,
                        DEPTH_MAP_LAYERS,
                    )
                    .context("Invalid depth-map dimensions")?;
                    sensor_cache
                        .depth_map_register(
                            unit_index,
                            channel_count,
                            frame_change_handling,
                            dimensions,
                        )
                        .map_err(|e| anyhow::anyhow!("{e}"))
                        .context("Failed to register depth map")?;
                }
            }
        }

        if config.vision_control_enabled
            && config.encoding_strategy == VideoEncodingStrategy::SegmentedVision
        {
            Self::register_gaze_motor(&mut embodiment, config)?;
        }
        if config.vision_control_enabled
            && matches!(
                config.encoding_strategy,
                VideoEncodingStrategy::SimpleVision | VideoEncodingStrategy::SegmentedVision
            )
        {
            Self::register_image_enhancement_motor(&mut embodiment, config)?;
        }

        let unit_key = Self::registration_unit_key(config.encoding_strategy);
        Self::apply_registration_bundle_metadata(
            embodiment.get_embodiment_mut(),
            unit_key,
            config.cortical_unit_id,
            &config.registration_bundle_id,
            &config.registration_bundle_type,
            &config.registration_sensor_role,
        )?;

        embodiment
            .connect_and_register_spin()
            .map_err(|e| anyhow::anyhow!("{e}"))
            .context("Failed to connect to FEAGI")?;
        Ok(embodiment)
    }

    fn reconnect_to_feagi(&mut self) -> Result<()> {
        let reconnect_deregister_deadline_ms = self.config.feagi_connection_timeout_ms.max(1) / 2;
        let mut reconnect_config = self.config.clone();
        reconnect_config.static_image_mode = self.static_image_mode;
        self.embodiment.reconnect_with_replacement_session(
            Some("video controller reconnect requested".to_string()),
            Some(reconnect_deregister_deadline_ms),
            || {
                Self::create_connected_embodiment(&reconnect_config)
                    .context("Reconnect failed while recreating embodiment client")
            },
        )?;
        if let Ok(mut file) = self.log_file.lock() {
            writeln!(
                file,
                "[OK] Reconnected to FEAGI (agent_id={}, endpoint={})",
                self.agent_id, self.registration_endpoint
            )
            .ok();
            file.flush().ok();
        }
        self.log_control_event("Registration with FEAGI acknowledged");
        tracing::info!(
            "[VideoController] Reconnected to FEAGI (agent_id={}, endpoint={})",
            self.agent_id,
            self.registration_endpoint
        );
        Ok(())
    }

    /// One supervised tick: re-registers (after the same start path) when FEAGI ended the session,
    /// as the shared policy allows.
    fn recover(&mut self, reason: &str) {
        *self
            .recovery_config
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = self.config.clone();
        let before = self.recovery.rebuilds;
        self.recovery.tick(&mut self.embodiment);
        if self.recovery.rebuilds != before {
            self.append_log_line(
                Some("RECONNECT"),
                &format!(
                    "Registered again with FEAGI (reason={reason}, agent_id={}, endpoint={})",
                    self.agent_id, self.registration_endpoint
                ),
            );
            self.log_control_event("Registration with FEAGI acknowledged");
        }
    }

    fn write_frame_to_sensor_cache(
        &mut self,
        frame: &feagi_sensorimotor::data_types::ImageFrame,
    ) -> Result<()> {
        let unit_index = CorticalUnitIndex::from(u16::from(self.cortical_unit_id));
        let channel_index = CorticalChannelIndex::from(0u32);
        let wrapped = WrappedIOData::ImageFrame(frame.clone());

        let mut sensor_cache = self.embodiment.get_embodiment_mut().get_sensor_cache();
        match self.encoding_strategy {
            VideoEncodingStrategy::SimpleVision => {
                sensor_cache
                    .vision_write(unit_index, channel_index, wrapped)
                    .map_err(|e| anyhow::anyhow!("{:?}", e))
                    .with_context(|| {
                        format!(
                            "Failed to write vision frame to sensor cache (unit_index={}, channel_index={})",
                            self.cortical_unit_id, 0u32
                        )
                    })?;
            }
            VideoEncodingStrategy::SegmentedVision => {
                sensor_cache
                    .segmented_vision_write(unit_index, channel_index, wrapped)
                    .map_err(|e| anyhow::anyhow!("{:?}", e))
                    .with_context(|| {
                        format!(
                            "Failed to write segmented vision frame to sensor cache (unit_index={}, channel_index={})",
                            self.cortical_unit_id, 0u32
                        )
                    })?;
            }
            VideoEncodingStrategy::DepthMap => {
                let previous_frame = self.previous_depth_frame.take();
                let (depth_map, current_frame) = Self::to_depth_map(
                    frame,
                    self.config.depth_levels,
                    self.source_width,
                    self.source_height,
                    self.config.depth_intensity_min,
                    self.config.depth_intensity_max,
                    self.diff_threshold,
                    previous_frame.as_deref(),
                )
                .context("Failed to convert image frame to depth map")?;
                self.previous_depth_frame = Some(current_frame);
                let wrapped = WrappedIOData::MiscData(depth_map);
                sensor_cache
                    .depth_map_write(unit_index, channel_index, wrapped)
                    .map_err(|e| anyhow::anyhow!("{:?}", e))
                    .with_context(|| {
                        format!(
                            "Failed to write depth-map frame to sensor cache (unit_index={}, channel_index={})",
                            self.cortical_unit_id, 0u32
                        )
                    })?;
            }
        }
        Ok(())
    }

    fn to_depth_map(
        frame: &feagi_sensorimotor::data_types::ImageFrame,
        depth_levels: u32,
        target_width: u32,
        target_height: u32,
        intensity_min: u8,
        intensity_max: u8,
        diff_threshold: u8,
        previous_frame: Option<&[f32]>,
    ) -> Result<(MiscData, Vec<f32>)> {
        // NOTE: This path does not estimate geometric depth from RGB.
        // It maps source frame intensity to a quantized depth level, so controllers that provide
        // true depth imagery (grayscale or encoded channels) can be streamed into
        // FEAGI DepthMap deterministically without implicit fallback heuristics.
        //
        // The incoming `frame` may be captured at a different resolution than this DepthMap
        // area's own configured target size: the frontend shares a single capture canvas across
        // the paired RGB/segmented-vision and depth streams (see `sendFrameToFeagi` in
        // SensoryGenerator.tsx), so the depth stream's raw frame arrives at whatever resolution
        // the color stream uses. Nearest-neighbor sample down/up to `target_width`/`target_height`
        // (the DepthMap area's actual registered dimensions) so the produced MiscData always
        // matches what FEAGI expects, independent of the incoming frame's own size.
        //
        // `intensity_min`/`intensity_max` scale the source grayscale byte range to the full level
        // range instead of assuming a fixed 0-255 input. Depth cameras often only exercise part of
        // the 0-255 range for typical scene distances (e.g. a RealSense depth stream rendered
        // near-field may only ever emit values in 0-127); without this scaling, half the levels
        // would never be used regardless of `depth_levels`.
        //
        // Output is one layer: each written pixel's potential is `level / depth_levels` with
        // `level` in `1..=depth_levels`, so it stays in (0, 1] and zero keeps meaning "no voxel".
        //
        // `diff_threshold`/`previous_frame` mirror the RGB quick-diff behavior (see
        // `image_quick_diff.rs`): a pixel's voxel is only written if its normalized depth changed
        // by at least `diff_threshold` (0-255, scaled to the normalized [0,1] depth range) since
        // the previous frame. Unchanged pixels are left at 0 (no activation), so static scene
        // content stops firing once the depth camera settles. `previous_frame` is `None` on the
        // first frame, in which case every pixel passes through unconditionally.
        let depth_levels = depth_levels.max(1);
        let target_width = target_width.max(1);
        let target_height = target_height.max(1);
        anyhow::ensure!(
            intensity_max > intensity_min,
            "Invalid depth intensity range: max ({}) must be greater than min ({})",
            intensity_max,
            intensity_min
        );
        let intensity_min_f32 = intensity_min as f32;
        let intensity_range = (intensity_max as f32) - intensity_min_f32;
        let diff_threshold_normalized = diff_threshold as f32 / u8::MAX as f32;
        let dimensions = MiscDataDimensions::new(target_width, target_height, DEPTH_MAP_LAYERS)
            .context("Invalid depth-map dimensions derived from configured target size")?;
        let mut depth_map = MiscData::new(&dimensions)
            .map_err(|e| anyhow::anyhow!("{e}"))
            .context("Failed to allocate depth-map buffer")?;
        let source = frame.get_internal_data();
        let source_resolution = frame.get_xy_resolution();
        let channels = frame.get_color_channel_count();
        let target = depth_map.get_internal_data_mut();
        let grid_len = (target_width as usize) * (target_height as usize);
        let mut current_frame = vec![0.0f32; grid_len];
        // Guard against a stale previous-frame buffer from a differently-sized depth map (e.g.
        // target dimensions changed mid-stream): treat every pixel as changed rather than
        // indexing out of bounds.
        let previous_frame = previous_frame.filter(|previous| previous.len() == grid_len);

        for y in 0..(target_height as usize) {
            let source_y = (y * source_resolution.height as usize) / (target_height as usize);
            let source_y = source_y.min(source_resolution.height as usize - 1);
            for x in 0..(target_width as usize) {
                let source_x = (x * source_resolution.width as usize) / (target_width as usize);
                let source_x = source_x.min(source_resolution.width as usize - 1);
                let depth_u8 = match channels {
                    1 => source[(source_y, source_x, 0)],
                    2 => {
                        let first = source[(source_y, source_x, 0)] as u16;
                        let second = source[(source_y, source_x, 1)] as u16;
                        ((first + second) / 2) as u8
                    }
                    _ => {
                        let r = source[(source_y, source_x, 0)] as u16;
                        let g = source[(source_y, source_x, 1)] as u16;
                        let b = source[(source_y, source_x, 2)] as u16;
                        ((r + g + b) / 3) as u8
                    }
                };
                let clamped_depth =
                    (depth_u8 as f32).clamp(intensity_min_f32, intensity_min_f32 + intensity_range);
                let normalized_depth =
                    ((clamped_depth - intensity_min_f32) / intensity_range).clamp(0.0, 1.0);

                let grid_index = y * (target_width as usize) + x;
                current_frame[grid_index] = normalized_depth;

                let changed = match previous_frame {
                    Some(previous) => {
                        (normalized_depth - previous[grid_index]).abs() >= diff_threshold_normalized
                    }
                    None => true,
                };
                if !changed {
                    continue;
                }

                // Align depth-map orientation with FEAGI Cartesian coordinates:
                // image rows are top-down, cortical Y is bottom-up.
                let flipped_y = (target_height as usize) - 1 - y;
                target[(x, flipped_y, 0)] = depth_level_potential(normalized_depth, depth_levels);
            }
        }
        Ok((depth_map, current_frame))
    }

    /// Create a new video controller
    pub async fn new(config: VideoEncoderConfig, log_file_path: PathBuf) -> Result<Self> {
        // Open log file in append mode so lifecycle across restarts remains visible.
        let log_file_handle = log_manager::open_plugin_log(&log_file_path, false)
            .context("Failed to open log file")?;
        let log_file = Arc::new(Mutex::new(log_file_handle));

        // Log startup
        {
            let mut file = log_file.lock().unwrap();
            log_manager::write_plugin_log_line(
                &mut *file,
                Some("VIDEO"),
                "------------------------------------------------------------",
            )
            .ok();
            log_manager::write_plugin_log_line(
                &mut *file,
                Some("VIDEO"),
                "=== Video Controller Starting ===",
            )
            .ok();
            log_manager::write_plugin_log_line(
                &mut *file,
                Some("VIDEO"),
                &format!("Agent ID: {}", config.agent_id),
            )
            .ok();
            log_manager::write_plugin_log_line(
                &mut *file,
                Some("VIDEO"),
                &format!("Registration endpoint: {}", config.registration_endpoint()),
            )
            .ok();
            log_manager::write_plugin_log_line(
                &mut *file,
                Some("VIDEO"),
                &format!(
                    "Heartbeat interval: {:.2}s",
                    config.feagi_heartbeat_interval_s
                ),
            )
            .ok();
            log_manager::write_plugin_log_line(
                &mut *file,
                Some("VIDEO"),
                &format!(
                    "Resolution: {}x{}",
                    config.source_width, config.source_height
                ),
            )
            .ok();
            log_manager::write_plugin_log_line(
                &mut *file,
                Some("VIDEO"),
                &format!("Encoding: {:?}", config.encoding_strategy),
            )
            .ok();
            if let Some(resolutions) = config.segmented_resolutions {
                log_manager::write_plugin_log_line(
                    &mut *file,
                    Some("VIDEO"),
                    &format!("Segmented output: {resolutions}"),
                )
                .ok();
            }
        }

        let segmented_geometry_changed = ensure_segmented_vision_group(&config, &log_file_path)
            .await
            .context("Failed to align segmented vision tiles to the registered size")?;
        let area_was_created = ensure_video_cortical_area_via_api(&config, &log_file_path)
            .await
            .context("Failed to ensure vision/depth IPU exists on FEAGI connectome")?
            || segmented_geometry_changed;

        let registration_endpoint = config.registration_endpoint();
        let embodiment = Self::create_connected_embodiment(&config)?;

        {
            let mut file = log_file.lock().unwrap();
            log_manager::write_plugin_log_line(
                &mut *file,
                Some("VIDEO"),
                &format!("Connected to FEAGI (endpoint={})", registration_endpoint),
            )
            .ok();
            if config.vision_control_enabled {
                let enhancement_id = config.image_enhancement_geometry.map(|geometry| {
                    image_enhancement_cortical_id(config.cortical_unit_id, geometry.frame)
                });
                log_manager::write_plugin_log_line(
                    &mut *file,
                    Some("VIDEO"),
                    &format!(
                        "Vision control registered (image_enhancements={} geometry={})",
                        enhancement_id
                            .map(|id| id.as_base_64())
                            .unwrap_or_else(|| "unresolved".to_string()),
                        config
                            .image_enhancement_geometry
                            .map(|geometry| format!("{}x{}", geometry.width, geometry.depth))
                            .unwrap_or_else(|| "none".to_string())
                    ),
                )
                .ok();
                if config.encoding_strategy == VideoEncodingStrategy::SegmentedVision {
                    let gaze_ids = gaze_cortical_ids(config.cortical_unit_id);
                    log_manager::write_plugin_log_line(
                        &mut *file,
                        Some("VIDEO"),
                        &format!(
                            "Gaze motor registered (eccentricity={}, modulation={})",
                            gaze_ids[0].as_base_64(),
                            gaze_ids[1].as_base_64()
                        ),
                    )
                    .ok();
                }
            } else {
                log_manager::write_plugin_log_line(
                    &mut *file,
                    Some("VIDEO"),
                    "Vision control motors not registered",
                )
                .ok();
            }
        }
        let recovery_config = Arc::new(Mutex::new(config.clone()));
        let recovery = {
            let (replan_config, replan_log) = (recovery_config.clone(), log_file_path.clone());
            let connect_config = recovery_config.clone();
            recovery_for(
                "sensory-generator",
                config.feagi_connection_timeout_ms,
                // The start path again: the areas a genome load removed are created before registering.
                move || {
                    let cfg = replan_config
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .clone();
                    block_on_thread(async {
                        ensure_segmented_vision_group(&cfg, &replan_log)
                            .await
                            .context(
                                "Failed to align segmented vision tiles to the registered size",
                            )?;
                        ensure_video_cortical_area_via_api(&cfg, &replan_log)
                            .await
                            .context(
                                "Failed to ensure vision/depth IPU exists on FEAGI connectome",
                            )?;
                        Ok::<(), anyhow::Error>(())
                    })
                    .map_err(|e| format!("{e:#}"))
                },
                move || {
                    let cfg = connect_config
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .clone();
                    Self::create_connected_embodiment(&cfg)
                        .context("Reconnect failed while recreating embodiment client")
                        .map_err(|e| format!("{e:#}"))
                },
            )
        };
        let agent_id = config.agent_id.clone();
        let cortical_unit_id = config.cortical_unit_id;
        let source_width = config.source_width;
        let source_height = config.source_height;
        let encoding_strategy = config.encoding_strategy;
        let diff_threshold = config.diff_threshold;
        let static_image_mode = config.static_image_mode;

        // When the cortical area was just created, FEAGI needs some ticks to propagate it to its
        // ZMQ processing layer. Express the warm-up window in ticks derived from existing config
        // so no additional hardcoded values are introduced (mirrors `count_controller`):
        //   warm_up_ticks = connection_timeout_seconds x tick_hz
        let warm_up_ticks_remaining = if area_was_created {
            let timeout_s = config.feagi_connection_timeout_ms as f64 / 1000.0;
            (timeout_s * config.feagi_tick_hz as f64).ceil() as u32
        } else {
            0
        };

        Ok(Self {
            embodiment,
            config,
            agent_id,
            registration_endpoint,
            cortical_unit_id,
            source_width,
            source_height,
            encoding_strategy,
            diff_threshold,
            previous_depth_frame: None,
            static_image_mode,
            running: Arc::new(AtomicBool::new(true)),
            log_file,
            frames_sent: Arc::new(AtomicU64::new(0)),
            frames_failed: Arc::new(AtomicU64::new(0)),
            recovery,
            recovery_config,
            stream_active: false,
            last_frame_at: None,
            warm_up_ticks_remaining,
            vision_poll_failures: 0,
            pending_motor_gaze_ui: None,
            pending_motor_image_tuning_ui: None,
            last_applied_gaze: MotorGazeSample {
                eccentricity_x: 0.5,
                eccentricity_y: 0.5,
                modulation: 0.5,
            },
            last_applied_image_enhancement: ImageEnhancementMotorSample::default(),
            manual_brightness_offset: 0,
            manual_contrast_factor: 1.0,
        })
    }

    /// Send a video frame to FEAGI.
    /// Writes the frame into the sensor cache (vision or segmented_vision), then encodes and sends.
    pub fn send_frame(&mut self, frame: &feagi_sensorimotor::data_types::ImageFrame) -> Result<()> {
        if !self.running.load(Ordering::SeqCst) {
            return Err(anyhow::anyhow!("Video controller is not running"));
        }

        let now = Instant::now();
        if !self.stream_active {
            self.append_log_line(
                Some("VIDEO"),
                &format!(
                    "Streaming started (agent_id={}, endpoint={})",
                    self.agent_id, self.registration_endpoint
                ),
            );
            self.stream_active = true;
        } else if let Some(last_frame_at) = self.last_frame_at {
            let idle_duration = now.saturating_duration_since(last_frame_at);
            if idle_duration > Duration::from_secs(2) {
                self.append_log_line(
                    Some("VIDEO"),
                    &format!(
                        "Streaming resumed after idle {:.2}s (agent_id={}, endpoint={})",
                        idle_duration.as_secs_f64(),
                        self.agent_id,
                        self.registration_endpoint
                    ),
                );
            }
        }
        self.last_frame_at = Some(now);
        // FEAGI ended this session (a genome load, a restart): nothing is sent until the shared
        // supervisor has registered again.
        if !self.embodiment.is_registered() {
            self.recover("session ended");
            if !self.recovery.is_registered() {
                return Ok(());
            }
        }
        self.poll_vision_motors();

        self.write_frame_to_sensor_cache(frame)?;

        if let Err(error) = self
            .embodiment
            .send_encoded_sensor_data()
            .map_err(|e| anyhow::anyhow!("{e}"))
            .context("Failed to send frame to FEAGI")
        {
            // During the post-area-creation warm-up window, FEAGI may not yet have propagated
            // the newly created vision/depth IPU to its ZMQ processing layer. Swallow the
            // failure silently and let the next tick retry, so the user never sees an error on
            // their first frame after connecting a camera to a fresh cortical area.
            if self.warm_up_ticks_remaining > 0 {
                self.warm_up_ticks_remaining -= 1;
                self.append_log_line(
                    Some("VIDEO"),
                    &format!(
                        "send_frame failed during warm-up (ticks_remaining={}, agent_id={}, endpoint={}): {}",
                        self.warm_up_ticks_remaining, self.agent_id, self.registration_endpoint, error
                    ),
                );
                return Ok(());
            }

            let failed_total = self.frames_failed.fetch_add(1, Ordering::SeqCst) + 1;
            if failed_total <= 10 || failed_total % 50 == 0 {
                self.append_log_line(
                    Some("ERR"),
                    &format!(
                        "send_frame failure #{} (agent_id={}, endpoint={}): {}",
                        failed_total, self.agent_id, self.registration_endpoint, error
                    ),
                );
            }
            let rebuilds = self.recovery.rebuilds;
            self.recover("send failed");
            if !self.recovery.is_registered() {
                // FEAGI is away: frames go out again once the agent has registered.
                return Ok(());
            }
            if self.recovery.rebuilds == rebuilds {
                // FEAGI still knows the session: a plain send failure.
                return Err(error);
            }
            self.poll_vision_motors();
            self.write_frame_to_sensor_cache(frame)?;
            self.embodiment
                .send_encoded_sensor_data()
                .map_err(|e| anyhow::anyhow!("{e}"))
                .context("Failed to send frame to FEAGI after reconnect")?;
        }

        self.frames_sent.fetch_add(1, Ordering::SeqCst);
        self.warm_up_ticks_remaining = 0;
        Ok(())
    }

    /// Read one motor packet and apply gaze and image-enhancement samples before the frame
    /// is encoded.
    ///
    /// Registration alone does not move these controls. The motor socket has to be polled or
    /// the decoded neurons never reach the pipeline.
    fn poll_vision_motors(&mut self) {
        if !self.config.vision_control_enabled {
            return;
        }
        let current_gaze = self.last_applied_gaze;
        match self.embodiment.poll_and_decode_motor_data() {
            Ok(true) => {
                if self.config.gaze_motor_depths.is_some() {
                    self.apply_polled_gaze_neurons(current_gaze);
                }
                if self.config.image_enhancement_geometry.is_some() {
                    self.apply_polled_image_enhancement();
                }
            }
            Ok(false) => {}
            Err(error) => {
                self.vision_poll_failures = self.vision_poll_failures.saturating_add(1);
                if self.vision_poll_failures <= 10 || self.vision_poll_failures % 50 == 0 {
                    self.append_log_line(
                        Some("VIDEO"),
                        &format!(
                            "Vision motor poll failure #{}: {error}",
                            self.vision_poll_failures
                        ),
                    );
                }
            }
        }
    }

    /// Gaze decoded from the latest motor packet, if the UI has not consumed it yet.
    pub fn take_motor_gaze_ui(&mut self) -> Option<MotorGazeSample> {
        self.pending_motor_gaze_ui.take()
    }

    fn apply_polled_gaze_neurons(&mut self, current: MotorGazeSample) {
        let Some(geometry) = self.config.gaze_motor_depths else {
            return;
        };
        let ids = gaze_cortical_ids(self.cortical_unit_id);
        let (eccentricity, modulation) = {
            let motor = self.embodiment.get_embodiment().get_motor_cache();
            let neurons = motor.get_neurons();
            (firing_xyz(neurons, ids[0]), firing_xyz(neurons, ids[1]))
        };
        let Some(sample) =
            gaze_sample_from_motor_neurons(&eccentricity, &modulation, geometry, current)
        else {
            return;
        };
        if gaze_samples_match(sample, current) {
            return;
        }
        if let Err(error) = self.apply_gaze_sample(sample) {
            self.append_log_line(
                Some("VIDEO"),
                &format!("Gaze motor failed to apply decoded gaze: {error}"),
            );
            return;
        }
        self.last_applied_gaze = sample;
        self.pending_motor_gaze_ui = Some(sample);
        self.append_log_line(
            Some("VIDEO"),
            &format!(
                "Gaze from motor (x={:.3}, y={:.3}, modulation={:.3})",
                sample.eccentricity_x, sample.eccentricity_y, sample.modulation
            ),
        );
    }

    fn apply_polled_image_enhancement(&mut self) {
        let Some(geometry) = self.config.image_enhancement_geometry else {
            return;
        };
        let cortical_id = image_enhancement_cortical_id(self.cortical_unit_id, geometry.frame);
        let neurons = {
            let motor = self.embodiment.get_embodiment().get_motor_cache();
            firing_xyz(motor.get_neurons(), cortical_id)
        };
        let Some(sample) = image_enhancement_sample_from_motor_neurons(
            &neurons,
            geometry,
            self.last_applied_image_enhancement,
        ) else {
            return;
        };
        if image_enhancement_update_is_redundant(sample, self.last_applied_image_enhancement) {
            return;
        }
        let applied_diff_threshold = match self.apply_image_enhancement_sample(sample) {
            Ok(threshold) => threshold,
            Err(error) => {
                self.append_log_line(
                    Some("VIDEO"),
                    &format!("Image enhancement motor failed to apply: {error}"),
                );
                return;
            }
        };
        let ui = match image_tuning_ui_from_motor_sample(sample) {
            Ok(ui) => ui,
            Err(error) => {
                self.append_log_line(
                    Some("VIDEO"),
                    &format!("Image enhancement motor failed to map knobs: {error}"),
                );
                return;
            }
        };
        if let Some(brightness) = ui.brightness {
            self.manual_brightness_offset = brightness.round() as i32;
            self.config.brightness = brightness;
        }
        if let Some(contrast) = ui.contrast {
            self.manual_contrast_factor = contrast;
            self.config.contrast = contrast;
        }
        let mut ui = ui;
        if let Some(threshold) = applied_diff_threshold {
            ui.diff_threshold = Some(threshold);
            self.diff_threshold = threshold;
        } else if let Some(threshold) = ui.diff_threshold {
            self.diff_threshold = threshold;
        }
        self.last_applied_image_enhancement =
            merge_image_enhancement_sample(self.last_applied_image_enhancement, sample);
        self.pending_motor_image_tuning_ui = Some(ui);
        self.append_log_line(
            Some("VIDEO"),
            &format_image_enhancement_log(sample).as_str(),
        );
    }

    /// Image-enhancement knobs decoded from the latest motor packet, if the UI has not consumed them yet.
    pub fn take_motor_image_tuning_ui(&mut self) -> Option<MotorImageTuningUi> {
        self.pending_motor_image_tuning_ui.take()
    }

    fn apply_image_enhancement_sample(
        &mut self,
        sample: ImageEnhancementMotorSample,
    ) -> Result<Option<u8>> {
        let per_pixel_fired =
            sample.per_pixel_diff_low.is_some() || sample.per_pixel_diff_high.is_some();
        let unit_index = CorticalUnitIndex::from(u16::from(self.cortical_unit_id));
        let channel_index = CorticalChannelIndex::from(0u32);
        let require_quick_diff = !self.static_image_mode;
        let mut sensor_cache = self.embodiment.get_embodiment_mut().get_sensor_cache();
        let stages = match self.encoding_strategy {
            VideoEncodingStrategy::SimpleVision => {
                let mut stages = sensor_cache
                    .vision_get_all_stage_properties(unit_index, channel_index)
                    .map_err(|err| anyhow::anyhow!("{err}"))?;
                apply_image_enhancement_sample_to_stages(&mut stages, sample, require_quick_diff)?;
                let threshold = per_pixel_fired
                    .then(|| per_pixel_diff_lower_bound(&stages))
                    .flatten();
                sensor_cache
                    .vision_update_all_stage_properties(unit_index, channel_index, stages)
                    .map_err(|err| anyhow::anyhow!("{err}"))?;
                threshold
            }
            VideoEncodingStrategy::SegmentedVision => {
                let mut stages = sensor_cache
                    .segmented_vision_get_all_stage_properties(unit_index, channel_index)
                    .map_err(|err| anyhow::anyhow!("{err}"))?;
                apply_image_enhancement_sample_to_stages(&mut stages, sample, require_quick_diff)?;
                let threshold = per_pixel_fired
                    .then(|| per_pixel_diff_lower_bound(&stages))
                    .flatten();
                sensor_cache
                    .segmented_vision_update_all_stage_properties(unit_index, channel_index, stages)
                    .map_err(|err| anyhow::anyhow!("{err}"))?;
                threshold
            }
            VideoEncodingStrategy::DepthMap => {
                return Err(anyhow::anyhow!(
                    "Image enhancements are not supported for depth map encoding"
                ));
            }
        };
        Ok(stages)
    }

    fn apply_gaze_sample(&mut self, sample: MotorGazeSample) -> Result<()> {
        let gaze = GazeProperties::new(
            Percentage2D::new(
                Percentage::new_from_0_1(sample.eccentricity_x)
                    .map_err(|err| anyhow::anyhow!("{err}"))?,
                Percentage::new_from_0_1(sample.eccentricity_y)
                    .map_err(|err| anyhow::anyhow!("{err}"))?,
            ),
            Percentage::new_from_0_1(sample.modulation).map_err(|err| anyhow::anyhow!("{err}"))?,
        );
        let unit_index = CorticalUnitIndex::from(u16::from(self.cortical_unit_id));
        let channel_index = CorticalChannelIndex::from(0u32);
        let mut sensor_cache = self.embodiment.get_embodiment_mut().get_sensor_cache();
        let mut stages = sensor_cache
            .segmented_vision_get_all_stage_properties(unit_index, channel_index)
            .map_err(|err| anyhow::anyhow!("{err}"))?;
        if !apply_decoded_gaze_to_segmented_stages(&mut stages, gaze) {
            return Err(anyhow::anyhow!(
                "Segmented vision pipeline has no segmentator stage"
            ));
        }
        sensor_cache
            .segmented_vision_update_all_stage_properties(unit_index, channel_index, stages)
            .map_err(|err| anyhow::anyhow!("{err}"))?;
        Ok(())
    }

    /// Check if the controller is running
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// The vision encoding this controller was registered with. Used by
    /// `access_control::require_video_slot_access` so an already-started DepthMap
    /// stream on slot 1 (Community-eligible) keeps working across its lifecycle even
    /// though later calls like `send_video_frame`/`stop_video_controller` don't carry
    /// the original `ui_vision_type_key`.
    pub fn encoding_strategy(&self) -> VideoEncodingStrategy {
        self.encoding_strategy
    }

    /// Stop the controller
    ///
    /// Note: EmbodimentAgent will be dropped when this controller is dropped,
    /// which should trigger cleanup on FEAGI's side via Drop trait.
    pub fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        // A stop cancels recovery and never triggers it.
        self.recovery.stop();
        if self.stream_active {
            self.append_log_line(
                Some("VIDEO"),
                &format!(
                    "Streaming stopped (agent_id={}, endpoint={})",
                    self.agent_id, self.registration_endpoint
                ),
            );
        }
        self.stream_active = false;
        self.last_frame_at = None;

        // Explicit deregistration + bounded wait + forced disconnect makes restart deterministic.
        let deregistration_result = self.embodiment.request_deregistration_and_disconnect(
            Some("video controller stop requested".to_string()),
            Some(self.config.feagi_connection_timeout_ms),
        );

        let sent = self.frames_sent.load(Ordering::SeqCst);
        let failed = self.frames_failed.load(Ordering::SeqCst);

        match &deregistration_result {
            Ok(()) => {
                self.append_log_line(
                    Some("VIDEO"),
                    &format!(
                        "Deregistration+disconnect completed (agent_id={}, endpoint={})",
                        self.agent_id, self.registration_endpoint
                    ),
                );
            }
            Err(error) => {
                self.append_log_line(
                    Some("VIDEO"),
                    &format!(
                        "Deregistration failed (agent_id={}, endpoint={}): {}",
                        self.agent_id, self.registration_endpoint, error
                    ),
                );
            }
        }
        self.append_log_line(
            Some("VIDEO"),
            &format!(
                "Stopping (agent_id={}, endpoint={}, sent={}, failed={})",
                self.agent_id, self.registration_endpoint, sent, failed
            ),
        );
        if let Ok(mut file) = self.log_file.lock() {
            let _ = file.flush();
        }

        match deregistration_result {
            Ok(()) => tracing::info!(
                "[VideoController] Stopping controller (agent_id={}, endpoint={}, sent={}, failed={}, deregistration=ok)",
                self.agent_id,
                self.registration_endpoint,
                sent,
                failed
            ),
            Err(error) => tracing::warn!(
                "[VideoController] Stopping controller (agent_id={}, endpoint={}, sent={}, failed={}, deregistration=failed): {}",
                self.agent_id,
                self.registration_endpoint,
                sent,
                failed,
                error
            ),
        }
    }

    /// Apply the brightness knob. `brightness` is an offset in -255..=255.
    pub fn set_brightness(&mut self, brightness: f32) -> Result<()> {
        let offset = brightness_offset_from_slider(brightness)?;
        self.manual_brightness_offset = offset;
        self.apply_manual_image_tuning(Some(offset), None)?;
        self.config.brightness = brightness;
        Ok(())
    }

    /// Apply the contrast knob. `contrast` is a multiplier in 0..=2, where 1.0 is unchanged.
    pub fn set_contrast(&mut self, contrast: f32) -> Result<()> {
        let factor = contrast_factor_from_slider(contrast)?;
        self.manual_contrast_factor = factor;
        self.apply_manual_image_tuning(None, Some(factor))?;
        self.config.contrast = contrast;
        Ok(())
    }

    fn tuning_image_properties(&self) -> Result<ImageFrameProperties> {
        ImageFrameProperties::new(
            ImageXYResolution::new(self.source_width, self.source_height)
                .context("Invalid source dimensions")?,
            ColorSpace::Gamma,
            ColorChannelLayout::RGB,
        )
        .context("Failed to build image properties for brightness and contrast")
    }

    fn apply_manual_image_tuning(
        &mut self,
        brightness_offset: Option<i32>,
        contrast_factor: Option<f32>,
    ) -> Result<()> {
        if self.encoding_strategy == VideoEncodingStrategy::DepthMap {
            return Err(anyhow::anyhow!(
                "Brightness and contrast are not supported for depth map encoding"
            ));
        }
        let image_props = self.tuning_image_properties()?;
        let unit_index = CorticalUnitIndex::from(u16::from(self.cortical_unit_id));
        let channel_index = CorticalChannelIndex::from(0u32);
        let mut sensor_cache = self.embodiment.get_embodiment_mut().get_sensor_cache();
        match self.encoding_strategy {
            VideoEncodingStrategy::SimpleVision => {
                let mut stages = sensor_cache
                    .vision_get_all_stage_properties(unit_index, channel_index)
                    .map_err(|err| anyhow::anyhow!("{err}"))
                    .context("Failed to read simple vision pipeline stages")?;
                let had_processor = stages.iter().any(|stage| {
                    matches!(stage, PipelineStageProperties::ImageFrameProcessor { .. })
                });
                apply_manual_image_tuning_to_stages(
                    &mut stages,
                    image_props,
                    brightness_offset,
                    contrast_factor,
                )?;
                if had_processor {
                    sensor_cache
                        .vision_update_all_stage_properties(unit_index, channel_index, stages)
                        .map_err(|err| anyhow::anyhow!("{err}"))
                        .context("Failed to apply brightness and contrast to simple vision")?;
                } else {
                    sensor_cache
                        .vision_replace_all_stages(unit_index, channel_index, stages)
                        .map_err(|err| anyhow::anyhow!("{err}"))
                        .context(
                            "Failed to install the brightness and contrast stage for simple vision",
                        )?;
                }
            }
            VideoEncodingStrategy::SegmentedVision => {
                let mut stages = sensor_cache
                    .segmented_vision_get_all_stage_properties(unit_index, channel_index)
                    .map_err(|err| anyhow::anyhow!("{err}"))
                    .context("Failed to read segmented vision pipeline stages")?;
                let had_processor = stages.iter().any(|stage| {
                    matches!(stage, PipelineStageProperties::ImageFrameProcessor { .. })
                });
                apply_manual_image_tuning_to_stages(
                    &mut stages,
                    image_props,
                    brightness_offset,
                    contrast_factor,
                )?;
                if had_processor {
                    sensor_cache
                        .segmented_vision_update_all_stage_properties(
                            unit_index,
                            channel_index,
                            stages,
                        )
                        .map_err(|err| anyhow::anyhow!("{err}"))
                        .context("Failed to apply brightness and contrast to segmented vision")?;
                } else {
                    sensor_cache
                        .segmented_vision_replace_all_stages(unit_index, channel_index, stages)
                        .map_err(|err| anyhow::anyhow!("{err}"))
                        .context("Failed to install the brightness and contrast stage for segmented vision")?;
                }
            }
            VideoEncodingStrategy::DepthMap => {}
        }
        Ok(())
    }

    /// Set gaze properties for segmented vision.
    pub fn set_gaze(
        &mut self,
        eccentricity_x: f32,
        eccentricity_y: f32,
        modulation: f32,
    ) -> Result<()> {
        if self.encoding_strategy != VideoEncodingStrategy::SegmentedVision {
            return Err(anyhow::anyhow!(
                "Gaze controls are only supported for SegmentedVision encoding"
            ));
        }

        let unit_index = CorticalUnitIndex::from(u16::from(self.cortical_unit_id));
        let channel_index = CorticalChannelIndex::from(0u32);
        let (normalized_modulation, minimum_required_modulation) = {
            let mut sensor_cache = self.embodiment.get_embodiment_mut().get_sensor_cache();
            let mut stages = sensor_cache
                .segmented_vision_get_all_stage_properties(unit_index, channel_index)
                .map_err(|e| anyhow::anyhow!("{e}"))
                .context("Failed to read segmented vision pipeline stages")?;

            let mut minimum_required_modulation = 0.0_f32;
            for stage in &stages {
                if let PipelineStageProperties::ImageFrameSegmentator {
                    input_image_properties,
                    output_image_properties,
                    ..
                } = stage
                {
                    let source_resolution = input_image_properties.get_image_resolution();
                    let center_resolution = output_image_properties.get_resolutions().center;
                    let (scale_x, scale_y) = Self::segmented_modulation_scale_factors(
                        center_resolution.width,
                        center_resolution.height,
                    );
                    // Ensure center rectangle is at least 1 pixel wide/tall after boundary clamps.
                    let stage_min_x = 2.0_f32 / ((source_resolution.width as f32) * scale_x);
                    let stage_min_y = 2.0_f32 / ((source_resolution.height as f32) * scale_y);
                    minimum_required_modulation =
                        minimum_required_modulation.max(stage_min_x.max(stage_min_y));
                }
            }

            if minimum_required_modulation > 1.0 {
                return Err(anyhow::anyhow!(
                    "Segmented vision pipeline does not support a valid gaze rectangle for current source/center resolutions"
                ));
            }

            let normalized_modulation = modulation.max(minimum_required_modulation).min(1.0);
            if (normalized_modulation - modulation).abs() > f32::EPSILON {
                tracing::debug!(
                    "[VideoController] Adjusted gaze modulation to maintain valid rectangle (requested={}, adjusted={}, min_required={}, x={}, y={})",
                    modulation,
                    normalized_modulation,
                    minimum_required_modulation,
                    eccentricity_x,
                    eccentricity_y
                );
            }
            let gaze = GazeProperties::new(
                (
                    Percentage::new_from_0_1(eccentricity_x)
                        .context("Invalid gaze eccentricity_x: expected value in [0.0, 1.0]")?,
                    Percentage::new_from_0_1(eccentricity_y)
                        .context("Invalid gaze eccentricity_y: expected value in [0.0, 1.0]")?,
                )
                    .into(),
                Percentage::new_from_0_1(normalized_modulation)
                    .context("Invalid gaze modulation: expected value in [0.0, 1.0]")?,
            );

            let mut segmentator_stage_updated = false;
            for stage in &mut stages {
                if let PipelineStageProperties::ImageFrameSegmentator {
                    segmentation_gaze, ..
                } = stage
                {
                    *segmentation_gaze = gaze;
                    segmentator_stage_updated = true;
                }
            }

            if !segmentator_stage_updated {
                return Err(anyhow::anyhow!(
                    "Segmented vision pipeline has no ImageFrameSegmentator stage to update gaze"
                ));
            }

            sensor_cache
                .segmented_vision_update_all_stage_properties(unit_index, channel_index, stages)
                .map_err(|e| anyhow::anyhow!("{e}"))
                .context("Failed to apply updated gaze to segmented vision pipeline")?;
            (normalized_modulation, minimum_required_modulation)
        };
        self.last_applied_gaze = MotorGazeSample {
            eccentricity_x,
            eccentricity_y,
            modulation: normalized_modulation,
        };
        self.append_log_line(
            Some("VIDEO"),
            &format!(
                "Updated gaze (x={:.3}, y={:.3}, modulation={:.3}, requested={:.3}, min={:.3})",
                eccentricity_x,
                eccentricity_y,
                normalized_modulation,
                modulation,
                minimum_required_modulation
            ),
        );
        Ok(())
    }

    /// Connection details used to read motor-area depth before re-registering.
    pub fn vision_control_context(&self) -> Result<(String, u16, u64, u8, VideoEncodingStrategy)> {
        if !matches!(
            self.encoding_strategy,
            VideoEncodingStrategy::SimpleVision | VideoEncodingStrategy::SegmentedVision
        ) {
            return Err(anyhow::anyhow!(
                "Vision control requires simple or segmented vision"
            ));
        }
        Ok((
            self.config.feagi_host.clone(),
            self.config.feagi_api_port,
            self.config.feagi_connection_timeout_ms,
            self.cortical_unit_id,
            self.encoding_strategy,
        ))
    }

    /// Turn vision-motor registration on or off and reconnect so FEAGI receives the new device list.
    ///
    /// Segmented vision also registers the gaze motor. `gaze_depths` is required in that case.
    pub fn set_vision_control(
        &mut self,
        enabled: bool,
        gaze_depths: Option<GazeMotorDepths>,
        image_enhancement_geometry: Option<ImageEnhancementMotorGeometry>,
    ) -> Result<()> {
        if !matches!(
            self.encoding_strategy,
            VideoEncodingStrategy::SimpleVision | VideoEncodingStrategy::SegmentedVision
        ) {
            return Err(anyhow::anyhow!(
                "Vision control requires simple or segmented vision"
            ));
        }
        if enabled && image_enhancement_geometry.is_none() {
            return Err(anyhow::anyhow!(
                "Vision control is enabled but the image enhancement depth was not resolved"
            ));
        }
        if enabled
            && self.encoding_strategy == VideoEncodingStrategy::SegmentedVision
            && gaze_depths.is_none()
        {
            return Err(anyhow::anyhow!(
                "Vision control is enabled but the gaze motor depths were not resolved"
            ));
        }
        self.config.vision_control_enabled = enabled;
        self.config.gaze_motor_depths =
            if enabled && self.encoding_strategy == VideoEncodingStrategy::SegmentedVision {
                gaze_depths
            } else {
                None
            };
        self.config.image_enhancement_geometry = if enabled {
            image_enhancement_geometry
        } else {
            None
        };
        self.append_log_line(
            Some("VIDEO"),
            &format!(
                "Vision control {} (image_enhancement={}, eccentricity_z={}, modulation_z={})",
                if enabled { "enabled" } else { "disabled" },
                self.config
                    .image_enhancement_geometry
                    .map(|geometry| format!("{}x{}", geometry.width, geometry.depth))
                    .unwrap_or_else(|| "none".to_string()),
                self.config
                    .gaze_motor_depths
                    .map(|depths| depths.eccentricity_z.to_string())
                    .unwrap_or_else(|| "none".to_string()),
                self.config
                    .gaze_motor_depths
                    .map(|depths| depths.modulation_z.to_string())
                    .unwrap_or_else(|| "none".to_string())
            ),
        );
        self.reconnect_to_feagi()
    }

    /// Set difference threshold. No-op when in static image mode (threshold used when switching back to video).
    pub fn set_diff_threshold(&mut self, threshold: u8) -> Result<()> {
        self.diff_threshold = threshold;
        if self.static_image_mode {
            return Ok(());
        }
        let unit_index = CorticalUnitIndex::from(u16::from(self.cortical_unit_id));
        let channel_index = CorticalChannelIndex::from(0u32);
        let activity_low = Percentage::new_from_0_1(0.0).context("Invalid activity lower bound")?;
        let activity_high =
            Percentage::new_from_0_1(1.0).context("Invalid activity upper bound")?;
        let quick_diff_stage = PipelineStageProperties::new_image_quick_diff(
            threshold..=u8::MAX,
            activity_low..=activity_high,
            ImageFrameProperties::new(
                ImageXYResolution::new(self.source_width, self.source_height)
                    .context("Invalid source dimensions")?,
                ColorSpace::Gamma,
                ColorChannelLayout::RGB,
            )
            .context("Failed to build image properties for threshold update")?,
        );

        let mut sensor_cache = self.embodiment.get_embodiment_mut().get_sensor_cache();
        match self.encoding_strategy {
            VideoEncodingStrategy::SimpleVision => {
                let mut stages = sensor_cache
                    .vision_get_all_stage_properties(unit_index, channel_index)
                    .map_err(|e| anyhow::anyhow!("{e}"))
                    .context("Failed to read simple vision pipeline stages")?;
                if !replace_quick_diff_stage(&mut stages, quick_diff_stage) {
                    return Err(anyhow::anyhow!(
                        "Simple vision pipeline has no quick-diff stage to update"
                    ));
                }
                sensor_cache
                    .vision_update_all_stage_properties(unit_index, channel_index, stages)
                    .map_err(|e| anyhow::anyhow!("{e}"))
                    .context("Failed to update simple vision quick-diff threshold")?;
            }
            VideoEncodingStrategy::SegmentedVision => {
                let mut stages = sensor_cache
                    .segmented_vision_get_all_stage_properties(unit_index, channel_index)
                    .map_err(|e| anyhow::anyhow!("{e}"))
                    .context("Failed to read segmented vision pipeline stages")?;
                if !replace_quick_diff_stage(&mut stages, quick_diff_stage) {
                    return Err(anyhow::anyhow!(
                        "Segmented vision pipeline has no quick-diff stage to update"
                    ));
                }
                sensor_cache
                    .segmented_vision_update_all_stage_properties(unit_index, channel_index, stages)
                    .map_err(|e| anyhow::anyhow!("{e}"))
                    .context("Failed to update segmented vision quick-diff threshold")?;
            }
            VideoEncodingStrategy::DepthMap => {}
        }
        Ok(())
    }

    /// Set static image mode: when true, removes the diff stage so static images produce
    /// neuron activity. When false, restores the diff stage for video. Call when switching
    /// between image and video sources for stable end-user experience.
    pub fn set_static_image_mode(&mut self, is_static: bool) -> Result<()> {
        if self.static_image_mode == is_static {
            return Ok(());
        }
        self.static_image_mode = is_static;
        self.config.static_image_mode = is_static;

        let unit_index = CorticalUnitIndex::from(u16::from(self.cortical_unit_id));
        let channel_index = CorticalChannelIndex::from(0u32);
        let image_props = ImageFrameProperties::new(
            ImageXYResolution::new(self.source_width, self.source_height)
                .context("Invalid source dimensions")?,
            ColorSpace::Gamma,
            ColorChannelLayout::RGB,
        )
        .context("Failed to build image properties")?;

        {
            let mut sensor_cache = self.embodiment.get_embodiment_mut().get_sensor_cache();
            match self.encoding_strategy {
                VideoEncodingStrategy::SimpleVision => {
                    let stages = if is_static {
                        let processor = ImageFrameProcessor::new(image_props);
                        vec![PipelineStageProperties::new_image_frame_processor(
                            processor,
                        )]
                    } else {
                        let activity_low = Percentage::new_from_0_1(0.0)
                            .context("Invalid activity lower bound")?;
                        let activity_high = Percentage::new_from_0_1(1.0)
                            .context("Invalid activity upper bound")?;
                        vec![PipelineStageProperties::new_image_quick_diff(
                            self.diff_threshold..=u8::MAX,
                            activity_low..=activity_high,
                            image_props,
                        )]
                    };
                    let stages = prepend_identity_image_processor(
                        stages,
                        image_props,
                        self.config.vision_control_enabled,
                    );
                    sensor_cache
                        .vision_replace_all_stages(unit_index, channel_index, stages)
                        .map_err(|e| anyhow::anyhow!("{e}"))
                        .context("Failed to update simple vision pipeline")?;
                }
                VideoEncodingStrategy::SegmentedVision => {
                    let segmented_resolutions = require_segmented_resolutions(&self.config)?;
                    let segmented_props = segmented_image_properties(segmented_resolutions);
                    let gaze = sensor_cache
                        .segmented_vision_get_all_stage_properties(unit_index, channel_index)
                        .ok()
                        .and_then(|stages| {
                            stages.into_iter().find_map(|s| {
                                if let PipelineStageProperties::ImageFrameSegmentator {
                                    segmentation_gaze,
                                    ..
                                } = s
                                {
                                    Some(segmentation_gaze)
                                } else {
                                    None
                                }
                            })
                        })
                        .unwrap_or_else(GazeProperties::create_default_centered);
                    let segmentator_stage = PipelineStageProperties::new_image_frame_segmentator(
                        image_props,
                        segmented_props,
                        gaze,
                    );
                    let stages = if is_static {
                        vec![segmentator_stage]
                    } else {
                        let activity_low = Percentage::new_from_0_1(0.0)
                            .context("Invalid activity lower bound")?;
                        let activity_high = Percentage::new_from_0_1(1.0)
                            .context("Invalid activity upper bound")?;
                        let quick_diff_stage = PipelineStageProperties::new_image_quick_diff(
                            self.diff_threshold..=u8::MAX,
                            activity_low..=activity_high,
                            image_props,
                        );
                        vec![quick_diff_stage, segmentator_stage]
                    };
                    let stages = prepend_identity_image_processor(
                        stages,
                        image_props,
                        self.config.vision_control_enabled,
                    );
                    sensor_cache
                        .segmented_vision_replace_all_stages(unit_index, channel_index, stages)
                        .map_err(|e| anyhow::anyhow!("{e}"))
                        .context("Failed to update segmented vision pipeline")?;
                }
                VideoEncodingStrategy::DepthMap => {}
            }
        }

        self.append_log_line(
            Some("VIDEO"),
            &format!(
                "Static image mode {} (pipeline {} diff stage)",
                if is_static { "enabled" } else { "disabled" },
                if is_static { "without" } else { "with" }
            ),
        );
        tracing::info!(
            "[VideoController] Static image mode {}",
            if is_static { "enabled" } else { "disabled" }
        );
        if self.manual_brightness_offset != 0
            || (self.manual_contrast_factor - 1.0).abs() > f32::EPSILON
        {
            self.apply_manual_image_tuning(
                Some(self.manual_brightness_offset),
                Some(self.manual_contrast_factor),
            )?;
        }
        Ok(())
    }
}

/// Create video encoder config from desktop settings
pub fn build_video_config(
    agent_id: String,
    cortical_unit_id: u8,
    encoding_strategy: VideoEncodingStrategy,
    source_width: u32,
    source_height: u32,
    depth_levels: u32,
    depth_intensity_min: u8,
    depth_intensity_max: u8,
    net_cfg: &crate::feagi_network_config::FeagiNetworkConfig,
    diff_threshold: u8,
    requested_sensory_rate_hz: Option<f64>,
    static_image_mode: bool,
    registration_bundle_id: String,
    registration_bundle_type: String,
    registration_sensor_role: String,
) -> VideoEncoderConfig {
    VideoEncoderConfig {
        agent_id,
        agent_descriptor_manufacturer: net_cfg.agent_descriptor_manufacturer.clone(),
        agent_descriptor_name: net_cfg.video_controller_agent_name.clone(),
        agent_descriptor_version: net_cfg.agent_descriptor_version,
        cortical_unit_id,
        encoding_strategy,
        source_width,
        source_height,
        depth_levels: depth_levels.max(1),
        depth_intensity_min,
        depth_intensity_max,
        feagi_host: net_cfg.feagi_api_host.clone(),
        feagi_api_port: net_cfg.feagi_api_port,
        feagi_zmq_registration_port: net_cfg.feagi_zmq_registration_port,
        feagi_zmq_sensory_port: net_cfg.feagi_zmq_sensory_port,
        feagi_zmq_motor_port: net_cfg.feagi_zmq_motor_port,
        feagi_tick_hz: net_cfg.feagi_tick_hz,
        feagi_heartbeat_interval_s: net_cfg.feagi_heartbeat_interval_s,
        feagi_connection_timeout_ms: net_cfg.feagi_connection_timeout_ms,
        feagi_registration_retries: net_cfg.feagi_registration_retries,
        sensory_send_hwm: net_cfg.feagi_sensory_send_hwm,
        sensory_linger_ms: net_cfg.feagi_sensory_linger_ms,
        sensory_immediate: net_cfg.feagi_sensory_immediate,
        requested_sensory_rate_hz: requested_sensory_rate_hz.or(Some(15.0)),
        sensory_rate_strict: net_cfg.feagi_sensory_rate_strict,
        registration_bundle_id,
        registration_bundle_type,
        registration_sensor_role,
        diff_threshold,
        brightness: 0.5,
        contrast: 0.5,
        static_image_mode,
        segmented_resolutions: None,
        vision_control_enabled: false,
        gaze_motor_depths: None,
        image_enhancement_geometry: None,
    }
}

#[cfg(test)]
mod tests {
    use super::{VideoController, VideoEncodingStrategy};
    use feagi_sensorimotor::data_types::descriptors::{ColorSpace, MemoryOrderLayout};
    use feagi_sensorimotor::data_types::ImageFrame;

    #[test]
    fn to_depth_map_writes_one_layer_quantized_to_requested_levels() {
        let pixels = ndarray::Array3::from_shape_vec(
            (1, 2, 3),
            vec![
                0, 0, 0, // x=0 => level 1
                255, 255, 255, // x=1 => level max
            ],
        )
        .expect("valid test image");
        let frame = ImageFrame::from_array(
            pixels,
            &ColorSpace::Gamma,
            &MemoryOrderLayout::HeightsWidthsChannels,
        )
        .expect("image frame should build");

        let (depth, _current_frame) =
            VideoController::to_depth_map(&frame, 8, 2, 1, 0, 255, 0, None)
                .expect("depth conversion should work");
        let dims = depth.get_dimensions();
        assert_eq!(dims.width, 2);
        assert_eq!(dims.height, 1);
        assert_eq!(dims.depth, 1, "depth rides on potential, not Z");

        let data = depth.get_internal_data();
        assert_eq!(
            data[(0, 0, 0)],
            1.0 / 8.0,
            "nearest level is still a non-zero potential"
        );
        assert_eq!(data[(1, 0, 0)], 1.0);
    }

    #[test]
    fn depth_level_potential_is_quantized_and_never_zero() {
        use super::depth_level_potential;
        assert_eq!(depth_level_potential(0.0, 4), 0.25);
        assert_eq!(depth_level_potential(0.5, 4), 0.75);
        assert_eq!(depth_level_potential(1.0, 4), 1.0);
        assert_eq!(depth_level_potential(0.49, 256), 126.0 / 256.0);
        assert_eq!(
            depth_level_potential(0.7, 0),
            1.0,
            "levels clamp to at least one"
        );
    }

    #[test]
    fn to_depth_map_flips_y_axis_to_match_feagi_coordinates() {
        let pixels = ndarray::Array3::from_shape_vec(
            (2, 1, 3),
            vec![
                255, 255, 255, // top row (image y=0)
                128, 128, 128, // bottom row (image y=1)
            ],
        )
        .expect("valid test image");
        let frame = ImageFrame::from_array(
            pixels,
            &ColorSpace::Gamma,
            &MemoryOrderLayout::HeightsWidthsChannels,
        )
        .expect("image frame should build");

        let (depth, _current_frame) =
            VideoController::to_depth_map(&frame, 8, 1, 2, 0, 255, 0, None)
                .expect("depth conversion should work");
        let data = depth.get_internal_data();

        // Top image row must map to higher cortical Y after Y flip.
        assert_eq!(data[(0, 1, 0)], 1.0);
        // Bottom image row must map to lower cortical Y.
        assert_eq!(data[(0, 0, 0)], 5.0 / 8.0);
    }

    #[test]
    fn to_depth_map_resamples_when_source_resolution_differs_from_target() {
        // Frontend captures depth frames at the paired color stream's resolution (e.g. 256x192
        // for segmented vision) regardless of the DepthMap area's own configured target size, so
        // `to_depth_map` must resample rather than assume `frame` is already `target_width`x
        // `target_height` (see comment on `to_depth_map`).
        let pixels = ndarray::Array3::from_shape_vec(
            (2, 4, 3),
            vec![
                0, 0, 0, 0, 0, 0, 255, 255, 255, 255, 255, 255, // row 0 (image y=0)
                0, 0, 0, 0, 0, 0, 255, 255, 255, 255, 255, 255, // row 1 (image y=1)
            ],
        )
        .expect("valid test image");
        let frame = ImageFrame::from_array(
            pixels,
            &ColorSpace::Gamma,
            &MemoryOrderLayout::HeightsWidthsChannels,
        )
        .expect("image frame should build");

        // Downsample a 4x2 source frame to a 2x1 target.
        let (depth, _current_frame) =
            VideoController::to_depth_map(&frame, 8, 2, 1, 0, 255, 0, None)
                .expect("depth conversion should work");
        let dims = depth.get_dimensions();
        assert_eq!(dims.width, 2);
        assert_eq!(dims.height, 1);
        assert_eq!(dims.depth, 1);

        let data = depth.get_internal_data();
        // Left half of the source (black) should map to the lowest level.
        assert_eq!(data[(0, 0, 0)], 1.0 / 8.0);
        // Right half of the source (white) should map to the highest level.
        assert_eq!(data[(1, 0, 0)], 1.0);
    }

    #[test]
    fn to_depth_map_scales_narrow_intensity_range_to_full_level_range() {
        // Simulates a depth camera whose grayscale output only ever spans 0-127 for the
        // current scene (e.g. near-field indoor distances), instead of the full 0-255 byte range.
        let pixels = ndarray::Array3::from_shape_vec(
            (1, 2, 3),
            vec![
                0, 0, 0, // x=0 => intensity at range min => z=0
                127, 127, 127, // x=1 => intensity at range max => z=max
            ],
        )
        .expect("valid test image");
        let frame = ImageFrame::from_array(
            pixels,
            &ColorSpace::Gamma,
            &MemoryOrderLayout::HeightsWidthsChannels,
        )
        .expect("image frame should build");

        // Without a calibrated range (0-255), intensity 127 would only reach the mid level.
        // With the camera's actual range (0-127) configured, it must reach the top level.
        let (depth, _current_frame) =
            VideoController::to_depth_map(&frame, 8, 2, 1, 0, 127, 0, None)
                .expect("depth conversion should work");
        let data = depth.get_internal_data();
        assert_eq!(data[(0, 0, 0)], 1.0 / 8.0);
        assert_eq!(data[(1, 0, 0)], 1.0);
    }

    #[test]
    fn to_depth_map_rejects_invalid_intensity_range() {
        let pixels =
            ndarray::Array3::from_shape_vec((1, 1, 3), vec![0, 0, 0]).expect("valid test image");
        let frame = ImageFrame::from_array(
            pixels,
            &ColorSpace::Gamma,
            &MemoryOrderLayout::HeightsWidthsChannels,
        )
        .expect("image frame should build");

        let result = VideoController::to_depth_map(&frame, 8, 1, 1, 200, 100, 0, None);
        assert!(result.is_err());
    }

    #[test]
    fn to_depth_map_suppresses_unchanged_pixels_below_diff_threshold() {
        // Two frames with identical depth content: the first pixel is near-black (small
        // fluctuation), the second is fully white. With a diff threshold covering the small
        // fluctuation, only the changed-enough pixel should produce a voxel on the second frame.
        let first_pixels = ndarray::Array3::from_shape_vec(
            (1, 2, 3),
            vec![
                10, 10, 10, // x=0
                255, 255, 255, // x=1
            ],
        )
        .expect("valid test image");
        let first_frame = ImageFrame::from_array(
            first_pixels,
            &ColorSpace::Gamma,
            &MemoryOrderLayout::HeightsWidthsChannels,
        )
        .expect("image frame should build");

        // diff_threshold of 128 (out of 255) => normalized threshold ~0.5.
        let (_first_depth, previous_frame) =
            VideoController::to_depth_map(&first_frame, 8, 2, 1, 0, 255, 128, None)
                .expect("depth conversion should work");

        let second_pixels = ndarray::Array3::from_shape_vec(
            (1, 2, 3),
            vec![
                20, 20, 20, // x=0: small change (10 -> 20), below threshold
                0, 0, 0, // x=1: large change (255 -> 0), above threshold
            ],
        )
        .expect("valid test image");
        let second_frame = ImageFrame::from_array(
            second_pixels,
            &ColorSpace::Gamma,
            &MemoryOrderLayout::HeightsWidthsChannels,
        )
        .expect("image frame should build");

        let (second_depth, _current_frame) = VideoController::to_depth_map(
            &second_frame,
            8,
            2,
            1,
            0,
            255,
            128,
            Some(&previous_frame),
        )
        .expect("depth conversion should work");
        let data = second_depth.get_internal_data();

        // x=0 changed by only ~0.04 normalized (< 0.5 threshold): voxel suppressed (stays 0).
        assert_eq!(data[(0, 0, 0)], 0.0, "unchanged-enough pixel must not fire");
        // x=1 changed from white to black (~1.0 normalized diff, >= 0.5 threshold): voxel fires
        // at the lowest level.
        assert_eq!(data[(1, 0, 0)], 1.0 / 8.0);
    }

    #[test]
    fn to_depth_map_first_frame_always_passes_through_regardless_of_threshold() {
        let pixels = ndarray::Array3::from_shape_vec((1, 1, 3), vec![200, 200, 200])
            .expect("valid test image");
        let frame = ImageFrame::from_array(
            pixels,
            &ColorSpace::Gamma,
            &MemoryOrderLayout::HeightsWidthsChannels,
        )
        .expect("image frame should build");

        // Even with the maximum diff threshold, a `None` previous frame (first frame) must
        // pass through unconditionally.
        let (depth, _current_frame) =
            VideoController::to_depth_map(&frame, 4, 1, 1, 0, 255, u8::MAX, None)
                .expect("depth conversion should work");
        let data = depth.get_internal_data();
        assert!(data[(0, 0, 0)] > 0.0, "first frame must always fire");
    }

    #[test]
    fn build_video_config_clamps_depth_levels_to_minimum() {
        let net_cfg: crate::feagi_network_config::FeagiNetworkConfig =
            serde_json::from_value(serde_json::json!({
                "feagi_api_host": "127.0.0.1",
                "feagi_api_port": 8000,
                "feagi_zmq_sensory_port": 30000,
                "feagi_zmq_agent_sensory_port": 30002,
                "feagi_zmq_motor_port": 30003,
                "feagi_zmq_registration_port": 30001,
                "feagi_motor_poll_interval_s": 0.05,
                "feagi_connection_timeout_ms": 2000,
                "feagi_sensory_send_hwm": 10,
                "feagi_sensory_linger_ms": 0,
                "feagi_sensory_immediate": true,
                "feagi_sensory_rate_strict": false,
                "feagi_registration_retries": 3,
                "feagi_http_timeout_s": 1.0,
                "feagi_heartbeat_interval_s": 1.0,
                "feagi_heartbeat_join_timeout_s": 2.0,
                "feagi_tick_hz": 10,
                "feagi_tick_hz_override": null,
                "agent_descriptor_manufacturer": "neuraville",
                "agent_descriptor_version": 1,
                "video_controller_agent_name": "video-controller",
                "text_controller_agent_name": "text-controller",
                "voxel_controller_agent_name": "voxel-controller",
                "count_controller_agent_name": "count-controller",
                "tabular_controller_agent_name": "tabular-controller",
                "audio_controller_agent_name": "audio-controller",
                "object_segmentation_input_controller_agent_name": "iseg-controller",
                "perception_inspector_agent_name": "perception-inspector",
                "launcher_agent_name": "launcher-agent",
                "trainer_agent_name": "feagi-trainer",
                "perception_inspector_unit_id": 0,
                "perception_inspector_count_output_max": 16,
                "perception_inspector_agent_id": "pi-0",
                "circuit_optimizer_activity_window_s": 2.0,
            }))
            .expect("network config fixture should parse");

        let config = super::build_video_config(
            "agent".to_string(),
            0,
            VideoEncodingStrategy::DepthMap,
            64,
            64,
            0,
            0,
            255,
            &net_cfg,
            5,
            Some(15.0),
            false,
            "bundle".to_string(),
            "rgbd_camera".to_string(),
            "depth".to_string(),
        );
        assert_eq!(config.depth_levels, 1);
        assert_eq!(config.registration_bundle_id, "bundle");
    }

    #[test]
    fn registration_friendly_names_are_human_readable() {
        assert_eq!(
            VideoController::registration_unit_friendly_name("DepthMap", "depth"),
            "Depth Map"
        );
        assert_eq!(
            VideoController::registration_unit_friendly_name("SegmentedVision", "segmented_rgb"),
            "Segmented Vision"
        );
        assert_eq!(
            VideoController::registration_unit_friendly_name("Vision", "rgb"),
            "Vision"
        );
        assert_eq!(
            VideoController::registration_channel_friendly_name("Depth Map", 0),
            "Depth Map Channel 0"
        );
    }

    fn test_net_cfg() -> crate::feagi_network_config::FeagiNetworkConfig {
        serde_json::from_value(serde_json::json!({
            "feagi_api_host": "127.0.0.1",
            "feagi_api_port": 8000,
            "feagi_zmq_sensory_port": 30000,
            "feagi_zmq_agent_sensory_port": 30002,
            "feagi_zmq_motor_port": 30003,
            "feagi_zmq_registration_port": 30001,
            "feagi_motor_poll_interval_s": 0.05,
            "feagi_connection_timeout_ms": 2000,
            "feagi_sensory_send_hwm": 10,
            "feagi_sensory_linger_ms": 0,
            "feagi_sensory_immediate": true,
            "feagi_sensory_rate_strict": false,
            "feagi_registration_retries": 3,
            "feagi_http_timeout_s": 1.0,
            "feagi_heartbeat_interval_s": 1.0,
            "feagi_heartbeat_join_timeout_s": 2.0,
            "feagi_tick_hz": 10,
            "feagi_tick_hz_override": null,
            "agent_descriptor_manufacturer": "neuraville",
            "agent_descriptor_version": 1,
            "video_controller_agent_name": "video-controller",
            "text_controller_agent_name": "text-controller",
            "voxel_controller_agent_name": "voxel-controller",
            "count_controller_agent_name": "count-controller",
            "tabular_controller_agent_name": "tabular-controller",
            "audio_controller_agent_name": "audio-controller",
            "object_segmentation_input_controller_agent_name": "iseg-controller",
            "perception_inspector_agent_name": "perception-inspector",
            "launcher_agent_name": "launcher-agent",
            "trainer_agent_name": "feagi-trainer",
            "perception_inspector_unit_id": 0,
            "perception_inspector_count_output_max": 16,
            "perception_inspector_agent_id": "pi-0",
            "circuit_optimizer_activity_window_s": 2.0,
        }))
        .expect("network config fixture should parse")
    }

    #[test]
    fn cortical_id_resolves_for_simple_vision_and_depth_map_but_not_segmented_vision() {
        let net_cfg = test_net_cfg();

        let vision_config = super::build_video_config(
            "agent".to_string(),
            0,
            VideoEncodingStrategy::SimpleVision,
            64,
            64,
            0,
            0,
            255,
            &net_cfg,
            5,
            Some(15.0),
            false,
            "bundle".to_string(),
            "camera_stream".to_string(),
            "rgb".to_string(),
        );
        assert!(vision_config.cortical_id().is_some());

        let depth_config = super::build_video_config(
            "agent".to_string(),
            0,
            VideoEncodingStrategy::DepthMap,
            64,
            64,
            64,
            0,
            255,
            &net_cfg,
            5,
            Some(15.0),
            false,
            "bundle".to_string(),
            "rgbd_camera".to_string(),
            "depth".to_string(),
        );
        assert!(depth_config.cortical_id().is_some());

        let segmented_config = super::build_video_config(
            "agent".to_string(),
            0,
            VideoEncodingStrategy::SegmentedVision,
            64,
            64,
            0,
            0,
            255,
            &net_cfg,
            5,
            Some(15.0),
            false,
            "bundle".to_string(),
            "camera_stream".to_string(),
            "segmented_rgb".to_string(),
        );
        assert!(segmented_config.cortical_id().is_none());
    }

    #[test]
    fn cortical_id_differs_between_simple_vision_and_depth_map_for_same_unit() {
        let net_cfg = test_net_cfg();

        let vision_config = super::build_video_config(
            "agent".to_string(),
            3,
            VideoEncodingStrategy::SimpleVision,
            64,
            64,
            0,
            0,
            255,
            &net_cfg,
            5,
            Some(15.0),
            false,
            "bundle".to_string(),
            "camera_stream".to_string(),
            "rgb".to_string(),
        );
        let depth_config = super::build_video_config(
            "agent".to_string(),
            3,
            VideoEncodingStrategy::DepthMap,
            64,
            64,
            64,
            0,
            255,
            &net_cfg,
            5,
            Some(15.0),
            false,
            "bundle".to_string(),
            "rgbd_camera".to_string(),
            "depth".to_string(),
        );

        // Same cortical_unit_id (group), different encoding strategies must resolve to distinct
        // cortical areas so RGBD pair mode never writes vision and depth frames into the same
        // cortical area.
        assert_ne!(
            vision_config.cortical_id().unwrap().as_base_64(),
            depth_config.cortical_id().unwrap().as_base_64()
        );
    }

    fn temp_log() -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "video_ctrl_test_{}.log",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        p
    }

    fn minimal_video_config(host: &str, api_port: u16) -> super::VideoEncoderConfig {
        let mut cfg = super::build_video_config(
            "agent".to_string(),
            0,
            VideoEncodingStrategy::SimpleVision,
            64,
            64,
            16,
            0,
            255,
            &test_net_cfg(),
            5,
            Some(15.0),
            false,
            "bundle".to_string(),
            "camera_stream".to_string(),
            "rgb".to_string(),
        );
        cfg.feagi_host = host.to_string();
        cfg.feagi_api_port = api_port;
        cfg.feagi_connection_timeout_ms = 2000;
        cfg
    }

    #[tokio::test]
    async fn ensure_video_uses_id_list_and_skips_create_when_present() {
        let server = httpmock::MockServer::start();
        let cfg = minimal_video_config(&server.host(), server.port());
        let expected_b64 = cfg
            .cortical_id()
            .expect("simple vision has an id")
            .as_base_64();

        server.mock(|when, then| {
            when.method(httpmock::Method::GET)
                .path("/v1/cortical_area/cortical_area_id_list");
            then.status(200)
                .json_body(serde_json::json!({ "cortical_ids": [expected_b64.clone()] }));
        });
        server.mock(|when, then| {
            when.method(httpmock::Method::POST)
                .path("/v1/cortical_area/cortical_area_properties");
            then.status(200).json_body(serde_json::json!({
                "cortical_dimensions": [64, 64, 3],
                "cortical_dimensions_per_device": [64, 64, 3],
                "dev_count": 1
            }));
        });
        let create = server.mock(|when, then| {
            when.method(httpmock::Method::POST)
                .path("/v1/cortical_area/cortical_area");
            then.status(200);
        });
        let resize = server.mock(|when, then| {
            when.method(httpmock::Method::PUT)
                .path("/v1/cortical_area/cortical_area");
            then.status(200);
        });

        let created = super::ensure_video_cortical_area_via_api(&cfg, &temp_log())
            .await
            .expect("present area should succeed");
        assert!(!created);
        create.assert_hits(0);
        resize.assert_hits(0);
    }

    #[tokio::test]
    async fn ensure_video_resizes_when_existing_geometry_differs() {
        let server = httpmock::MockServer::start();
        let cfg = minimal_video_config(&server.host(), server.port());
        let expected_b64 = cfg
            .cortical_id()
            .expect("simple vision has an id")
            .as_base_64();

        server.mock(|when, then| {
            when.method(httpmock::Method::GET)
                .path("/v1/cortical_area/cortical_area_id_list");
            then.status(200)
                .json_body(serde_json::json!({ "cortical_ids": [expected_b64] }));
        });
        server.mock(|when, then| {
            when.method(httpmock::Method::POST)
                .path("/v1/cortical_area/cortical_area_properties");
            then.status(200).json_body(serde_json::json!({
                "cortical_dimensions": [512, 256, 3],
                "cortical_dimensions_per_device": [512, 256, 3],
                "dev_count": 1
            }));
        });
        let create = server.mock(|when, then| {
            when.method(httpmock::Method::POST)
                .path("/v1/cortical_area/cortical_area");
            then.status(200);
        });
        let resize = server.mock(|when, then| {
            when.method(httpmock::Method::PUT)
                .path("/v1/cortical_area/cortical_area");
            then.status(200);
        });

        let changed = super::ensure_video_cortical_area_via_api(&cfg, &temp_log())
            .await
            .expect("mismatched geometry should be aligned");
        assert!(changed);
        create.assert_hits(0);
        resize.assert_hits(1);
    }

    #[test]
    fn video_area_geometry_matches_rejects_partial_records() {
        let expected = (64usize, 64usize, 3usize);
        let matching = serde_json::json!({
            "cortical_dimensions": [64, 64, 3],
            "cortical_dimensions_per_device": [64, 64, 3],
            "dev_count": 1
        });
        assert!(super::video_area_geometry_matches(&matching, expected).unwrap());
        let missing_per_device = serde_json::json!({
            "cortical_dimensions": [64, 64, 3],
            "dev_count": 1
        });
        assert!(!super::video_area_geometry_matches(&missing_per_device, expected).unwrap());
        let missing_dimensions = serde_json::json!({
            "cortical_dimensions_per_device": [64, 64, 3],
            "dev_count": 1
        });
        assert!(super::video_area_geometry_matches(&missing_dimensions, expected).is_err());
    }

    #[tokio::test]
    async fn ensure_video_does_not_create_when_id_list_probe_times_out() {
        let server = httpmock::MockServer::start();
        let mut cfg = minimal_video_config(&server.host(), server.port());
        cfg.feagi_connection_timeout_ms = 150;

        server.mock(|when, then| {
            when.method(httpmock::Method::GET)
                .path("/v1/cortical_area/cortical_area_id_list");
            then.status(200)
                .delay(std::time::Duration::from_secs(2))
                .json_body(serde_json::json!({ "cortical_ids": [] }));
        });
        let create = server.mock(|when, then| {
            when.method(httpmock::Method::POST)
                .path("/v1/cortical_area/cortical_area");
            then.status(200);
        });

        let result = super::ensure_video_cortical_area_via_api(&cfg, &temp_log()).await;
        assert!(result.is_err(), "probe timeout must fail closed");
        let err = result.err().expect("error").to_string();
        assert!(
            err.contains("FEAGI is unresponsive"),
            "timeout must surface as unresponsive, got {err}"
        );
        create.assert_hits(0);
    }

    #[test]
    fn segmented_center_id_addresses_tile_four_of_unit_zero() {
        let ids = super::segmented_vision_cortical_ids(0);
        // Tile index is flag bits 4-7. Bytes 6-7 are the unit index.
        assert_eq!(ids[4].as_bytes(), &[b'i', b's', b'v', b'i', 0x49, 0, 0, 0]);
        assert_eq!(ids[8].as_bytes(), &[b'i', b's', b'v', b'i', 0x89, 0, 0, 0]);
        assert_eq!(&ids[0].as_bytes()[6..], &[0, 0]);
    }

    #[test]
    fn segmented_resolutions_use_each_existing_tile() {
        use super::SegmentedTileGeometry;
        use feagi_sensorimotor::data_types::descriptors::ImageXYResolution;
        let tiles = [
            SegmentedTileGeometry::Present(32, 32),
            SegmentedTileGeometry::Present(8, 8),
            SegmentedTileGeometry::Present(8, 8),
            SegmentedTileGeometry::Present(8, 8),
            SegmentedTileGeometry::Present(64, 64),
            SegmentedTileGeometry::Present(8, 8),
            SegmentedTileGeometry::Present(8, 8),
            SegmentedTileGeometry::Present(8, 8),
            SegmentedTileGeometry::Present(8, 8),
        ];
        let resolutions = super::segmented_resolutions_from_tile_geometry(tiles, None)
            .expect("complete tile set should resolve");
        assert_eq!(
            resolutions.center,
            ImageXYResolution::new(64, 64).expect("center")
        );
        assert_eq!(
            resolutions.lower_left,
            ImageXYResolution::new(32, 32).expect("lower left")
        );
        assert_eq!(
            resolutions.upper_right,
            ImageXYResolution::new(8, 8).expect("upper right")
        );
        assert_eq!(
            resolutions.upper_middle,
            ImageXYResolution::new(8, 8).expect("upper middle")
        );
    }

    #[test]
    fn segmented_resolutions_use_registration_size_for_a_partial_tile_set() {
        use super::SegmentedTileGeometry;
        use feagi_sensorimotor::data_types::descriptors::ImageXYResolution;
        let mut tiles = [SegmentedTileGeometry::Absent; 9];
        tiles[4] = SegmentedTileGeometry::Present(64, 64);
        let err = super::segmented_resolutions_from_tile_geometry(tiles, None)
            .expect_err("a partial tile set without a registration size must fail")
            .to_string();
        assert!(err.contains("incomplete"), "{err}");
        let resolutions =
            super::segmented_resolutions_from_tile_geometry(tiles, Some((128, 128, 32, 32)))
                .expect("a partial tile set uses the registration size");
        assert_eq!(
            resolutions.center,
            ImageXYResolution::new(128, 128).expect("center")
        );
        assert_eq!(
            resolutions.lower_left,
            ImageXYResolution::new(32, 32).expect("lower left")
        );
    }

    #[test]
    fn segmented_resolutions_use_creation_size_only_when_every_tile_is_absent() {
        use super::SegmentedTileGeometry;
        use feagi_sensorimotor::data_types::descriptors::ImageXYResolution;
        let tiles = [SegmentedTileGeometry::Absent; 9];
        assert!(super::segmented_resolutions_from_tile_geometry(tiles, None).is_err());
        let resolutions =
            super::segmented_resolutions_from_tile_geometry(tiles, Some((100, 80, 20, 16)))
                .expect("absent tiles should use the requested creation size");
        assert_eq!(
            resolutions.center,
            ImageXYResolution::new(100, 80).expect("center")
        );
        assert_eq!(
            resolutions.lower_left,
            ImageXYResolution::new(20, 16).expect("lower left")
        );
        assert_eq!(
            resolutions.upper_right,
            ImageXYResolution::new(20, 16).expect("upper right")
        );
    }

    #[tokio::test]
    async fn resolve_segmented_output_uses_each_area_dimension() {
        use feagi_sensorimotor::data_types::descriptors::ImageXYResolution;
        let server = httpmock::MockServer::start();
        let ids = super::segmented_vision_cortical_ids(0);
        let sizes = [
            (32u32, 32u32, 1u32),
            (8, 8, 3),
            (8, 8, 3),
            (8, 8, 3),
            (64, 64, 3),
            (8, 8, 3),
            (8, 8, 3),
            (8, 8, 3),
            (8, 8, 3),
        ];
        let id_list: Vec<String> = ids.iter().map(|id| id.as_base_64()).collect();
        server.mock(|when, then| {
            when.method(httpmock::Method::GET)
                .path("/v1/cortical_area/cortical_area_id_list");
            then.status(200)
                .json_body(serde_json::json!({ "cortical_ids": id_list }));
        });
        for (cortical_id, (width, height, depth)) in ids.iter().zip(sizes) {
            let cortical_id_b64 = cortical_id.as_base_64();
            server.mock(move |when, then| {
                when.method(httpmock::Method::POST)
                    .path("/v1/cortical_area/cortical_area_properties")
                    .json_body(serde_json::json!({ "cortical_id": cortical_id_b64 }));
                then.status(200).json_body(serde_json::json!({
                    "cortical_dimensions": [width, height, depth]
                }));
            });
        }

        let resolutions = super::resolve_segmented_output_resolutions(
            &server.host(),
            server.port(),
            2000,
            0,
            Some((128, 128, 32, 32)),
        )
        .await
        .expect("existing areas should supply tile sizes");
        assert_eq!(
            resolutions.center,
            ImageXYResolution::new(64, 64).expect("center")
        );
        assert_eq!(
            resolutions.lower_left,
            ImageXYResolution::new(32, 32).expect("lower left")
        );
        assert_eq!(
            resolutions.upper_right,
            ImageXYResolution::new(8, 8).expect("upper right")
        );
    }

    #[tokio::test]
    async fn resolve_segmented_output_fails_when_geometry_read_fails() {
        let server = httpmock::MockServer::start();
        let ids = super::segmented_vision_cortical_ids(0);
        let id_list: Vec<String> = ids.iter().map(|id| id.as_base_64()).collect();
        server.mock(|when, then| {
            when.method(httpmock::Method::GET)
                .path("/v1/cortical_area/cortical_area_id_list");
            then.status(200)
                .json_body(serde_json::json!({ "cortical_ids": id_list }));
        });
        server.mock(|when, then| {
            when.method(httpmock::Method::POST)
                .path("/v1/cortical_area/cortical_area_properties");
            then.status(500).body("unavailable");
        });

        let err = super::resolve_segmented_output_resolutions(
            &server.host(),
            server.port(),
            2000,
            0,
            Some((128, 128, 32, 32)),
        )
        .await
        .expect_err("a failed geometry read must not fall back to a default size")
        .to_string();
        assert!(
            err.contains("geometry read failed"),
            "expected a geometry read failure, got {err}"
        );
    }

    #[tokio::test]
    async fn resolve_segmented_output_uses_registration_size_when_the_group_is_partial() {
        use feagi_sensorimotor::data_types::descriptors::ImageXYResolution;
        let server = httpmock::MockServer::start();
        let ids = super::segmented_vision_cortical_ids(0);
        let present = ids[0].as_base_64();
        server.mock(|when, then| {
            when.method(httpmock::Method::GET)
                .path("/v1/cortical_area/cortical_area_id_list");
            then.status(200)
                .json_body(serde_json::json!({ "cortical_ids": [present] }));
        });
        server.mock(|when, then| {
            when.method(httpmock::Method::POST)
                .path("/v1/cortical_area/cortical_area_properties");
            then.status(200)
                .json_body(serde_json::json!({ "cortical_dimensions": [8, 8, 1] }));
        });

        let resolutions = super::resolve_segmented_output_resolutions(
            &server.host(),
            server.port(),
            2000,
            0,
            Some((100, 80, 20, 16)),
        )
        .await
        .expect("a partial group should use the registration size");
        assert_eq!(
            resolutions.center,
            ImageXYResolution::new(100, 80).expect("center")
        );
        assert_eq!(
            resolutions.lower_left,
            ImageXYResolution::new(20, 16).expect("lower left")
        );
    }

    #[tokio::test]
    async fn ensure_segmented_posts_registration_size_for_a_partial_group() {
        use feagi_sensorimotor::data_types::descriptors::{
            ImageXYResolution, SegmentedXYImageResolutions,
        };
        let server = httpmock::MockServer::start();
        let mut cfg = minimal_video_config(&server.host(), server.port());
        cfg.encoding_strategy = VideoEncodingStrategy::SegmentedVision;
        cfg.segmented_resolutions = Some(
            SegmentedXYImageResolutions::create_with_same_sized_peripheral(
                ImageXYResolution::new(100, 80).expect("center"),
                ImageXYResolution::new(20, 16).expect("peripheral"),
            ),
        );
        let present = super::segmented_vision_cortical_ids(0)[0].as_base_64();
        server.mock(|when, then| {
            when.method(httpmock::Method::GET)
                .path("/v1/cortical_area/cortical_area_id_list");
            then.status(200)
                .json_body(serde_json::json!({ "cortical_ids": [present] }));
        });
        server.mock(|when, then| {
            when.method(httpmock::Method::POST)
                .path("/v1/cortical_area/cortical_area_properties");
            then.status(200)
                .json_body(serde_json::json!({ "cortical_dimensions": [8, 8, 1] }));
        });
        let align = server.mock(|when, then| {
            when.method(httpmock::Method::POST)
                .path("/v1/cortical_area/cortical_area")
                .body_contains("\"0\":[20,16,1]")
                .body_contains("\"4\":[100,80,3]")
                .body_contains("\"group_id\":0");
            then.status(200)
                .json_body(serde_json::json!({ "message": "ok" }));
        });

        let changed = super::ensure_segmented_vision_group(&cfg, &temp_log())
            .await
            .expect("partial group should be aligned to the registration size");
        assert!(changed);
        align.assert_hits(1);
    }

    #[test]
    fn decoded_gaze_updates_the_segmentator_and_leaves_quick_diff() {
        use feagi_sensorimotor::data_types::descriptors::{
            ColorChannelLayout, ColorSpace, ImageFrameProperties, ImageXYResolution,
            SegmentedImageFrameProperties, SegmentedXYImageResolutions,
        };
        use feagi_sensorimotor::data_types::{GazeProperties, Percentage, Percentage2D};
        let image = ImageFrameProperties::new(
            ImageXYResolution::new(16, 16).expect("image"),
            ColorSpace::Gamma,
            ColorChannelLayout::RGB,
        )
        .expect("image properties");
        let resolutions = SegmentedXYImageResolutions::create_with_same_sized_peripheral(
            ImageXYResolution::new(8, 8).expect("center"),
            ImageXYResolution::new(4, 4).expect("peripheral"),
        );
        let segmented = SegmentedImageFrameProperties::new(
            resolutions,
            ColorChannelLayout::RGB,
            ColorChannelLayout::GrayScale,
            ColorSpace::Gamma,
        );
        let quick_diff =
            feagi_sensorimotor::data_pipeline::PipelineStageProperties::new_image_quick_diff(
                5..=255,
                Percentage::new_from_0_1(0.0).expect("low")
                    ..=Percentage::new_from_0_1(1.0).expect("high"),
                image,
            );
        let segmentator =
            feagi_sensorimotor::data_pipeline::PipelineStageProperties::new_image_frame_segmentator(
                image,
                segmented,
                GazeProperties::create_default_centered(),
            );
        let mut stages = [quick_diff, segmentator];
        let gaze = GazeProperties::new(
            Percentage2D::new(
                Percentage::new_from_0_1(0.2).expect("x"),
                Percentage::new_from_0_1(0.8).expect("y"),
            ),
            Percentage::new_from_0_1(0.4).expect("modulation"),
        );
        assert!(super::apply_decoded_gaze_to_segmented_stages(
            &mut stages,
            gaze
        ));
        match &stages[0] {
            feagi_sensorimotor::data_pipeline::PipelineStageProperties::ImageQuickDiff {
                ..
            } => {}
            other => panic!("quick diff stage was replaced: {other:?}"),
        }
        match &stages[1] {
            feagi_sensorimotor::data_pipeline::PipelineStageProperties::ImageFrameSegmentator {
                segmentation_gaze,
                ..
            } => assert_eq!(*segmentation_gaze, gaze),
            other => panic!("segmentator stage was replaced: {other:?}"),
        }
    }

    #[test]
    fn gaze_plane_neuron_sets_eccentricity_and_z_bin_sets_modulation() {
        let geometry = super::GazeMotorDepths {
            eccentricity_width: 8,
            eccentricity_height: 8,
            eccentricity_z: 1,
            modulation_width: 1,
            modulation_height: 1,
            modulation_z: 10,
        };
        let current = super::MotorGazeSample {
            eccentricity_x: 0.5,
            eccentricity_y: 0.5,
            modulation: 0.75,
        };
        let corner = super::gaze_sample_from_motor_neurons(&[(0, 0, 0)], &[], geometry, current)
            .expect("corner neuron");
        assert_eq!(corner.eccentricity_x, 0.0);
        assert_eq!(corner.eccentricity_y, 0.0);
        assert_eq!(corner.modulation, 0.75);

        let opposite = super::gaze_sample_from_motor_neurons(&[(7, 7, 0)], &[], geometry, current)
            .expect("opposite corner");
        assert_eq!(opposite.eccentricity_x, 1.0);
        assert_eq!(opposite.eccentricity_y, 1.0);

        let full = super::gaze_sample_from_motor_neurons(&[], &[(0, 0, 0)], geometry, current)
            .expect("modulation z0");
        assert_eq!(full.modulation, 1.0);
        assert_eq!(full.eccentricity_x, 0.5);

        let empty = super::gaze_sample_from_motor_neurons(&[], &[(0, 0, 9)], geometry, current)
            .expect("modulation z max");
        assert_eq!(empty.modulation, 0.0);
        assert!(super::gaze_sample_from_motor_neurons(&[], &[], geometry, current).is_none());
    }

    #[test]
    fn gaze_template_depths_come_from_the_motor_template() {
        let depths = super::gaze_template_depths().expect("template depths");
        assert_eq!(depths.eccentricity_width, 8);
        assert_eq!(depths.eccentricity_height, 8);
        assert!(depths.eccentricity_z > 0);
        assert_eq!(depths.modulation_width, 1);
        assert_eq!(depths.modulation_height, 1);
        assert!(depths.modulation_z > 0);
        assert_ne!(depths.eccentricity_z, depths.modulation_z);
    }

    #[test]
    fn gaze_unit_zero_eccentricity_id_matches_absolute_linear_plane() {
        let ids = super::gaze_cortical_ids(0);
        assert_eq!(ids[0].as_bytes(), &[b'o', b'g', b'a', b'z', 2, 0, 0, 0]);
        assert_ne!(ids[0].as_bytes(), ids[1].as_bytes());
    }

    #[tokio::test]
    async fn resolve_gaze_motor_depths_uses_existing_area_depth() {
        let server = httpmock::MockServer::start();
        let ids = super::gaze_cortical_ids(0);
        let id_list: Vec<String> = ids.iter().map(|id| id.as_base_64()).collect();
        server.mock(|when, then| {
            when.method(httpmock::Method::GET)
                .path("/v1/cortical_area/cortical_area_id_list");
            then.status(200)
                .json_body(serde_json::json!({ "cortical_ids": id_list }));
        });
        let depths_by_id = [(ids[0].as_base_64(), 1u32), (ids[1].as_base_64(), 10u32)];
        for (cortical_id_b64, depth) in depths_by_id {
            server.mock(move |when, then| {
                when.method(httpmock::Method::POST)
                    .path("/v1/cortical_area/cortical_area_properties")
                    .json_body(serde_json::json!({ "cortical_id": cortical_id_b64 }));
                then.status(200).json_body(serde_json::json!({
                    "cortical_dimensions": [1, 1, depth]
                }));
            });
        }

        let depths = super::resolve_gaze_motor_depths(&server.host(), server.port(), 2000, 0)
            .await
            .expect("existing gaze areas should supply depth");
        assert_eq!(depths.eccentricity_width, 1);
        assert_eq!(depths.eccentricity_height, 1);
        assert_eq!(depths.eccentricity_z, 1);
        assert_eq!(depths.modulation_width, 1);
        assert_eq!(depths.modulation_height, 1);
        assert_eq!(depths.modulation_z, 10);
    }

    #[tokio::test]
    async fn resolve_gaze_motor_depths_fails_when_geometry_read_fails() {
        let server = httpmock::MockServer::start();
        let ids = super::gaze_cortical_ids(0);
        let id_list: Vec<String> = ids.iter().map(|id| id.as_base_64()).collect();
        server.mock(|when, then| {
            when.method(httpmock::Method::GET)
                .path("/v1/cortical_area/cortical_area_id_list");
            then.status(200)
                .json_body(serde_json::json!({ "cortical_ids": id_list }));
        });
        server.mock(|when, then| {
            when.method(httpmock::Method::POST)
                .path("/v1/cortical_area/cortical_area_properties");
            then.status(500).body("unavailable");
        });

        let err = super::resolve_gaze_motor_depths(&server.host(), server.port(), 2000, 0)
            .await
            .expect_err("a failed geometry read must not invent a depth")
            .to_string();
        assert!(
            err.contains("geometry read failed"),
            "expected a geometry read failure, got {err}"
        );
    }

    fn test_image_props() -> feagi_sensorimotor::data_types::descriptors::ImageFrameProperties {
        use feagi_sensorimotor::data_types::descriptors::{
            ColorChannelLayout, ColorSpace, ImageFrameProperties, ImageXYResolution,
        };
        ImageFrameProperties::new(
            ImageXYResolution::new(4, 4).expect("resolution"),
            ColorSpace::Gamma,
            ColorChannelLayout::RGB,
        )
        .expect("image properties")
    }

    #[test]
    fn image_enhancement_is_one_area_with_three_slider_columns() {
        let id = super::image_enhancement_cortical_id(
            0,
            feagi_structures::genomic::cortical_area::io_cortical_area_configuration_flag::FrameChangeHandling::Absolute,
        );
        assert_eq!(&id.as_bytes()[0..4], b"oifs");
        assert_eq!(id.io_cortical_sub_unit_index().get(), 0);
        let geometry = super::image_enhancement_template_geometry().expect("template");
        assert_eq!(geometry.width, super::IMAGE_ENHANCEMENT_ABSOLUTE_WIDTH);
        assert_eq!(geometry.depth, 10);
        assert_eq!(
            geometry.frame,
            feagi_structures::genomic::cortical_area::io_cortical_area_configuration_flag::FrameChangeHandling::Absolute
        );
    }

    #[test]
    fn image_enhancement_columns_are_diff_brightness_and_contrast() {
        let geometry = super::ImageEnhancementMotorGeometry {
            width: super::IMAGE_ENHANCEMENT_ABSOLUTE_WIDTH,
            depth: 10,
            frame: feagi_structures::genomic::cortical_area::io_cortical_area_configuration_flag::FrameChangeHandling::Absolute,
        };
        let current = super::ImageEnhancementMotorSample::default();
        let sample = super::image_enhancement_sample_from_motor_neurons(
            &[(0, 0, 0), (1, 0, 9), (2, 0, 0)],
            geometry,
            current,
        )
        .expect("three sliders");
        assert_eq!(sample.per_pixel_diff_low, Some(1.0));
        assert_eq!(sample.per_pixel_diff_high, Some(1.0));
        assert_eq!(sample.brightness, Some(0.0));
        assert_eq!(sample.contrast, Some(1.0));
        assert!(
            super::image_enhancement_sample_from_motor_neurons(&[], geometry, current).is_none()
        );
    }

    #[test]
    fn image_enhancement_incremental_nudges_the_current_slider() {
        let geometry = super::ImageEnhancementMotorGeometry {
            width: super::IMAGE_ENHANCEMENT_INCREMENTAL_WIDTH,
            depth: 10,
            frame: feagi_structures::genomic::cortical_area::io_cortical_area_configuration_flag::FrameChangeHandling::Incremental,
        };
        let current = super::ImageEnhancementMotorSample {
            brightness: Some(0.5),
            ..Default::default()
        };
        // Brightness is slider 1: increase column x=2, decrease column x=3.
        // Z 0 on the increase column is a +1.0 nudge, clamped to 1.0.
        let sample =
            super::image_enhancement_sample_from_motor_neurons(&[(2, 0, 0)], geometry, current)
                .expect("nudge");
        assert_eq!(sample.brightness, Some(1.0));
        assert!(sample.contrast.is_none());
        assert!(sample.per_pixel_diff_low.is_none());
    }

    #[test]
    fn image_enhancement_motor_sample_maps_onto_the_knobs() {
        let sample = super::ImageEnhancementMotorSample {
            brightness: Some(1.0),
            contrast: Some(0.5),
            per_pixel_diff_low: Some(0.2),
            per_pixel_diff_high: None,
            image_diff_low: None,
            image_diff_high: None,
        };
        let ui = super::image_tuning_ui_from_motor_sample(sample).expect("knob map");
        assert_eq!(ui.brightness, Some(255.0));
        assert_eq!(ui.contrast, Some(1.0));
        assert_eq!(ui.diff_threshold, Some(51));
    }

    #[test]
    fn image_enhancement_orders_an_inverted_diff_range() {
        use feagi_sensorimotor::data_pipeline::PipelineStageProperties;
        use feagi_sensorimotor::data_types::Percentage;

        let image = test_image_props();
        let quick_diff = PipelineStageProperties::new_image_quick_diff(
            5..=255,
            Percentage::new_from_0_1(0.0).expect("low")
                ..=Percentage::new_from_0_1(1.0).expect("high"),
            image,
        );
        let mut stages = [quick_diff];
        let sample = super::ImageEnhancementMotorSample {
            per_pixel_diff_low: Some(0.8),
            per_pixel_diff_high: Some(0.2),
            ..Default::default()
        };
        assert!(
            super::apply_image_enhancement_sample_to_stages(&mut stages, sample, true)
                .expect("ordered range")
        );
        match &stages[0] {
            PipelineStageProperties::ImageQuickDiff {
                per_pixel_allowed_range,
                ..
            } => {
                assert_eq!(*per_pixel_allowed_range.start(), 51);
                assert!(*per_pixel_allowed_range.end() >= 51);
            }
            other => panic!("quick diff stage missing: {other:?}"),
        }
    }

    #[test]
    fn image_enhancement_percentage_maps_onto_processor_and_quick_diff() {
        use feagi_sensorimotor::data_pipeline::PipelineStageProperties;
        use feagi_sensorimotor::data_types::processing::ImageFrameProcessor;
        use feagi_sensorimotor::data_types::Percentage;

        assert_eq!(
            super::brightness_offset_from_percentage(0.5).expect("mid brightness"),
            0
        );
        assert_eq!(
            super::brightness_offset_from_percentage(1.0).expect("max brightness"),
            255
        );
        assert_eq!(
            super::contrast_factor_from_percentage(0.5).expect("mid contrast"),
            1.0
        );
        assert_eq!(
            super::contrast_factor_from_percentage(1.0).expect("max contrast"),
            2.0
        );

        let image = test_image_props();
        let mut expected = ImageFrameProcessor::new(image);
        expected
            .set_brightness_offset(255)
            .expect("brightness offset");
        let quick_diff = PipelineStageProperties::new_image_quick_diff(
            5..=255,
            Percentage::new_from_0_1(0.0).expect("low")
                ..=Percentage::new_from_0_1(1.0).expect("high"),
            image,
        );
        let processor =
            PipelineStageProperties::new_image_frame_processor(ImageFrameProcessor::new(image));
        let mut stages = [processor, quick_diff];
        let sample = super::ImageEnhancementMotorSample {
            brightness: Some(1.0),
            contrast: None,
            per_pixel_diff_low: Some(0.2),
            per_pixel_diff_high: None,
            image_diff_low: None,
            image_diff_high: Some(0.25),
            ..Default::default()
        };
        assert!(
            super::apply_image_enhancement_sample_to_stages(&mut stages, sample, true)
                .expect("apply")
        );
        match &stages[0] {
            PipelineStageProperties::ImageFrameProcessor {
                transformer_definition,
            } => assert_eq!(*transformer_definition, expected),
            other => panic!("processor stage was replaced: {other:?}"),
        }
        match &stages[1] {
            PipelineStageProperties::ImageQuickDiff {
                per_pixel_allowed_range,
                acceptable_amount_of_activity_in_image,
                ..
            } => {
                assert_eq!(*per_pixel_allowed_range.start(), 51);
                assert_eq!(*per_pixel_allowed_range.end(), 255);
                assert_eq!(
                    acceptable_amount_of_activity_in_image.start().get_as_0_1(),
                    0.0
                );
                let high = acceptable_amount_of_activity_in_image.end().get_as_0_1();
                assert!((high - 0.25).abs() < 0.000_1, "image diff high was {high}");
            }
            other => panic!("quick diff stage was replaced: {other:?}"),
        }
    }

    #[test]
    fn image_enhancement_without_a_processor_reports_the_missing_stage() {
        use feagi_sensorimotor::data_pipeline::PipelineStageProperties;
        use feagi_sensorimotor::data_types::Percentage;

        let image = test_image_props();
        let quick_diff = PipelineStageProperties::new_image_quick_diff(
            5..=255,
            Percentage::new_from_0_1(0.0).expect("low")
                ..=Percentage::new_from_0_1(1.0).expect("high"),
            image,
        );
        let mut stages = [quick_diff];
        let sample = super::ImageEnhancementMotorSample {
            brightness: Some(0.5),
            ..Default::default()
        };
        let err = super::apply_image_enhancement_sample_to_stages(&mut stages, sample, true)
            .expect_err("brightness needs a processor stage")
            .to_string();
        assert!(
            err.contains("no image processor stage"),
            "expected a missing processor, got {err}"
        );
    }

    #[test]
    fn manual_brightness_and_contrast_update_the_processor_ahead_of_quick_diff() {
        use feagi_sensorimotor::data_pipeline::PipelineStageProperties;
        use feagi_sensorimotor::data_types::processing::ImageFrameProcessor;
        use feagi_sensorimotor::data_types::Percentage;

        let image = test_image_props();
        let quick_diff = PipelineStageProperties::new_image_quick_diff(
            5..=255,
            Percentage::new_from_0_1(0.0).expect("low")
                ..=Percentage::new_from_0_1(1.0).expect("high"),
            image,
        );
        let mut stages = vec![quick_diff];
        super::apply_manual_image_tuning_to_stages(&mut stages, image, Some(40), Some(1.5))
            .expect("apply knobs");
        assert_eq!(stages.len(), 2);
        let mut expected = ImageFrameProcessor::new(image);
        expected.set_brightness_offset(40).expect("offset");
        expected.set_contrast_change(1.5).expect("contrast");
        match &stages[0] {
            PipelineStageProperties::ImageFrameProcessor {
                transformer_definition,
            } => assert_eq!(*transformer_definition, expected),
            other => panic!("processor was not inserted first: {other:?}"),
        }
        assert!(matches!(
            stages[1],
            PipelineStageProperties::ImageQuickDiff { .. }
        ));
        assert!(super::brightness_offset_from_slider(256.0).is_err());
        assert!(super::contrast_factor_from_slider(1.0).is_ok());
    }

    #[tokio::test]
    async fn resolve_image_enhancement_motor_geometry_reads_the_one_area() {
        let server = httpmock::MockServer::start();
        let cortical_id = super::image_enhancement_cortical_id(
            0,
            feagi_structures::genomic::cortical_area::io_cortical_area_configuration_flag::FrameChangeHandling::Absolute,
        )
        .as_base_64();
        server.mock(|when, then| {
            when.method(httpmock::Method::GET)
                .path("/v1/cortical_area/cortical_area_id_list");
            then.status(200).json_body(serde_json::json!({
                "cortical_ids": [cortical_id]
            }));
        });
        server.mock(move |when, then| {
            when.method(httpmock::Method::POST)
                .path("/v1/cortical_area/cortical_area_properties")
                .json_body(serde_json::json!({ "cortical_id": cortical_id }));
            then.status(200).json_body(serde_json::json!({
                "cortical_dimensions": [3, 1, 12]
            }));
        });

        let geometry =
            super::resolve_image_enhancement_motor_geometry(&server.host(), server.port(), 2000, 0)
                .await
                .expect("one image enhancement area");
        assert_eq!(geometry.width, 3);
        assert_eq!(geometry.depth, 12);
    }
}
