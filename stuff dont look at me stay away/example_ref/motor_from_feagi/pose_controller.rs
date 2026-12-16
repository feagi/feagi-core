// Copyright 2025 Neuraville Inc.
// All Rights Reserved - Proprietary

//! Vision Lab pose estimation mode.

use crate::plugins::vision_lab::shared::{now_ms, VisionLabBaseConfig, VisionLabMode};
use anyhow::{Context, Result};
use feagi_agent::clients::async_helpers::tokio_generic_implementations::TokioEmbodimentAgent;
use feagi_sensorimotor::data_types::descriptors::PoseEstimationProperties;
use feagi_structures::genomic::cortical_area::descriptors::{
    CorticalChannelCount, CorticalChannelIndex, CorticalUnitIndex,
};
use feagi_structures::genomic::cortical_area::io_cortical_area_configuration_flag::{
    FrameChangeHandling, PoseSchema,
};
use feagi_structures::genomic::MotorCorticalUnit;
use serde::Serialize;

#[derive(Debug, Clone)]
pub struct VisionLabPoseConfig {
    pub base: VisionLabBaseConfig,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub pose_schema: PoseSchema,
}

#[derive(Debug, Clone, Serialize)]
pub struct PoseJointPayload {
    pub x: f32,
    pub y: f32,
    pub confidence: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct VisionLabPoseFrame {
    pub timestamp_ms: u64,
    pub width: u32,
    pub height: u32,
    pub joints: Vec<Option<PoseJointPayload>>,
    pub pose_schema: String,
}

#[derive(Debug, Clone)]
pub struct PoseEstimationMode {
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub pose_schema: PoseSchema,
}

impl VisionLabMode for PoseEstimationMode {
    type Frame = VisionLabPoseFrame;

    fn register_decoders(
        mode: &Self,
        embodiment: &mut TokioEmbodimentAgent,
        cortical_unit: CorticalUnitIndex,
    ) -> Result<()> {
        let channel_count =
            CorticalChannelCount::new(1).context("Failed to create channel count for pose")?;
        let pose_props = PoseEstimationProperties::new(mode.width, mode.height, mode.depth)
            .map_err(|e| anyhow::anyhow!("{e}"))
            .context("Failed to create pose estimation properties")?;

        {
            let mut motor_cache = embodiment.get_embodiment_mut().get_motor_cache();
            motor_cache
                .pose_estimation_register(
                    cortical_unit,
                    channel_count,
                    FrameChangeHandling::Absolute,
                    mode.pose_schema,
                    pose_props,
                )
                .map_err(|e| anyhow::anyhow!("{e}"))
                .context("Failed to register pose estimation decoder")?;
        }
        Ok(())
    }

    fn build_frame(
        &self,
        embodiment: &TokioEmbodimentAgent,
        cortical_unit: CorticalUnitIndex,
    ) -> Result<Option<Self::Frame>> {
        let motor_cache = embodiment.get_embodiment().get_motor_cache();
        let pose_data = match motor_cache.pose_estimation_read_postprocessed_cache_value(
            cortical_unit,
            CorticalChannelIndex::from(0u32),
        ) {
            Ok(data) => data,
            Err(_) => return Ok(None),
        };

        let joints: Vec<Option<PoseJointPayload>> = pose_data
            .get_joints()
            .iter()
            .map(|joint_opt| {
                joint_opt.map(|j| PoseJointPayload {
                    x: j.x,
                    y: j.y,
                    confidence: j.confidence,
                })
            })
            .collect();

        if joints.iter().all(|j| j.is_none()) {
            return Ok(None);
        }

        Ok(Some(VisionLabPoseFrame {
            timestamp_ms: now_ms()?,
            width: self.width,
            height: self.height,
            joints,
            pose_schema: format!("{}", self.pose_schema),
        }))
    }

    fn empty_clear_frame(&self, width: u32, height: u32) -> Result<Self::Frame> {
        Ok(VisionLabPoseFrame {
            timestamp_ms: now_ms()?,
            width,
            height,
            joints: vec![None; self.depth as usize],
            pose_schema: format!("{}", self.pose_schema),
        })
    }

    fn frame_dimensions(frame: &Self::Frame) -> (u32, u32) {
        (frame.width, frame.height)
    }

    fn sparse_point_count(frame: &Self::Frame) -> usize {
        frame.joints.iter().filter(|j| j.is_some()).count()
    }

    fn tauri_event_name() -> &'static str {
        "vision-lab-pose-frame"
    }

    fn mode_label() -> &'static str {
        "POSE"
    }
}

pub fn build_pose_config(
    net_cfg: &crate::feagi_network_config::FeagiNetworkConfig,
    width: Option<u32>,
    height: Option<u32>,
    pose_schema: PoseSchema,
) -> Result<VisionLabPoseConfig> {
    let default_dims = get_default_dimensions()?;
    let depth = default_depth_for_schema(pose_schema);
    Ok(VisionLabPoseConfig {
        base: VisionLabBaseConfig {
            agent_descriptor_manufacturer: net_cfg.agent_descriptor_manufacturer.clone(),
            agent_descriptor_name: "vision_lab_pose_controller".to_string(),
            agent_descriptor_version: net_cfg.agent_descriptor_version,
            cortical_unit_id: 0,
            feagi_host: net_cfg.feagi_api_host.clone(),
            feagi_zmq_registration_port: net_cfg.feagi_zmq_registration_port,
            feagi_heartbeat_interval_s: net_cfg.feagi_heartbeat_interval_s,
            feagi_connection_timeout_ms: net_cfg.feagi_connection_timeout_ms,
        },
        width: width.unwrap_or(default_dims[0]).max(1),
        height: height.unwrap_or(default_dims[1]).max(1),
        depth,
        pose_schema,
    })
}

fn get_default_dimensions() -> Result<[u32; 3]> {
    let topology = MotorCorticalUnit::PoseEstimation.get_unit_default_topology();
    let defaults = topology
        .get(
            &feagi_structures::genomic::cortical_area::descriptors::CorticalSubUnitIndex::from(0u8),
        )
        .context("Missing default topology for PoseEstimation")?;
    Ok(defaults.channel_dimensions_default)
}

fn default_depth_for_schema(schema: PoseSchema) -> u32 {
    match schema {
        PoseSchema::HumanBody => 17,
        PoseSchema::HumanHand => 21,
        PoseSchema::HumanFace => 68,
        PoseSchema::Quadruped => 20,
        PoseSchema::Avian => 14,
        PoseSchema::Arthropod => 18,
        PoseSchema::Object6DoF => 9,
        PoseSchema::Custom => 17,
    }
}

pub fn parse_pose_schema(s: &str) -> PoseSchema {
    match s {
        "HumanBody" => PoseSchema::HumanBody,
        "HumanHand" => PoseSchema::HumanHand,
        "HumanFace" => PoseSchema::HumanFace,
        "Quadruped" => PoseSchema::Quadruped,
        "Avian" => PoseSchema::Avian,
        "Arthropod" => PoseSchema::Arthropod,
        "Object6DoF" => PoseSchema::Object6DoF,
        _ => PoseSchema::Custom,
    }
}

pub type VisionLabPoseController =
    crate::plugins::vision_lab::shared::VisionLabController<PoseEstimationMode>;

pub fn build_pose_controller(
    config: VisionLabPoseConfig,
    app_handle: tauri::AppHandle,
) -> Result<VisionLabPoseController> {
    let mode = PoseEstimationMode {
        width: config.width,
        height: config.height,
        depth: config.depth,
        pose_schema: config.pose_schema,
    };
    VisionLabPoseController::new(config.base, mode, app_handle)
}
