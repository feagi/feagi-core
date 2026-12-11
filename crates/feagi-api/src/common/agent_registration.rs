// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

//! Shared registration helpers used across transports.

use super::unit_placement::{unit_sub_area_positions, SubAreaTemplate};
use crate::common::{ApiError, ApiState};
use crate::v1::RegistrationAreaDiff;
use feagi_config::load_config;
use feagi_services::change_ledger::{
    current_change_context, with_change_context, ChangeContext, ChangeSource,
};
use feagi_services::types::CreateCorticalAreaParams;
use feagi_services::ConnectomeService;
use feagi_structures::genomic::cortical_area::descriptors::{
    CorticalSubUnitIndex, CorticalUnitIndex,
};
use feagi_structures::genomic::cortical_area::io_cortical_area_configuration_flag::{
    FrameChangeHandling, PercentageNeuronPositioning,
};
use feagi_structures::genomic::cortical_area::CorticalID;
use feagi_structures::genomic::io_plates::{
    allocate_unit_indexes, io_index_key, parse_io_index_key, DeclaredIoSubArea, DeclaredIoUnit,
    ExistingIoArea, IndexAllocationError, MAX_IO_UNIT_INDEX,
};
use feagi_structures::genomic::{MotorCorticalUnit, SensoryCorticalUnit, UnitTopology};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use tracing::{info, warn};

const SEGMENTED_VISION_GROUP_X_GAP_VOXELS: i32 = 10;
/// When grouped Servo encoder registrations declare ``motor_servo_group_id`` and
/// ``sensor_tag`` (jointpos / jointvel), IPU placement follows the corresponding
/// PositionalServo OPU sub-area (same Y/Z), shifted along X so strips sit beside motors.
const SERVO_ENCODER_X_OFFSET_FROM_MATCHED_MOTOR_VOXELS: i32 = -30;

/// First tuple element of `JSONDecoderProperties::Percentage` as JSON: either a bare
/// positive integer (legacy / hand-written payloads) or `NeuronDepth`'s serde shape
/// `{"value": n}` from `serde_json::to_value`.
fn percentage_tuple_first_depth_u32(depth_json: &Value) -> Option<u32> {
    if let Some(u) = depth_json.as_u64() {
        return u32::try_from(u).ok();
    }
    if let Some(i) = depth_json.as_i64() {
        if i > 0 {
            return u32::try_from(i).ok();
        }
        return None;
    }
    depth_json
        .get("value")
        .and_then(|v| v.as_u64().or_else(|| v.as_i64().map(|i| i as u64)))
        .and_then(|u| u32::try_from(u).ok())
}

/// Per-channel (width, height, depth) for motor registration reconciliation.
///
/// For [`MotorCorticalUnit::CountOutput`], Z depth may be taken from the agent's
/// `JSONDecoderProperties::Percentage` tuple (first element = [`NeuronDepth`]) so the
/// connectome matches the embodiment decoder (e.g. Perception Inspector max count).
/// For [`MotorCorticalUnit::PositionalServo`], Z depth is taken from
/// `PositionalServo` / `PositionalServoTargetSpeed` so absolute and incremental
/// OPUs match the controller's registered servo resolution (xARM shared servo z).
/// For [`MotorCorticalUnit::Muscle`], Z depth is taken from the `Muscle` decoder tuple.
/// For [`MotorCorticalUnit::ObjectSegmentation`], all three dims may be taken from the
/// agent's `JSONDecoderProperties::MiscData` block so the connectome matches whatever
/// grid size the agent registered with (e.g. Vision Lab user-chosen oseg resolution).
/// For [`MotorCorticalUnit::MiscData`] (Miscellaneous Output), all three dims likewise come
/// from the agent's `MiscData` block, clamped to the template min/max.
/// Other motor units keep template `channel_dimensions_default` only.
fn per_channel_motor_dimensions_for_registration(
    motor_unit: MotorCorticalUnit,
    unit_topology: &UnitTopology,
    decoder_properties: Option<&Value>,
) -> (usize, usize, usize) {
    let default_w = unit_topology.channel_dimensions_default[0] as usize;
    let default_h = unit_topology.channel_dimensions_default[1] as usize;
    let default_d = unit_topology.channel_dimensions_default[2] as usize;
    if motor_unit != MotorCorticalUnit::CountOutput
        && motor_unit != MotorCorticalUnit::ObjectSegmentation
        && motor_unit != MotorCorticalUnit::MiscData
        && motor_unit != MotorCorticalUnit::PoseEstimation
        && motor_unit != MotorCorticalUnit::SpatialPointer
        && motor_unit != MotorCorticalUnit::AngularPointer
        && motor_unit != MotorCorticalUnit::PositionalServo
        && motor_unit != MotorCorticalUnit::Muscle
        && motor_unit != MotorCorticalUnit::AudioOutput
    {
        return (default_w, default_h, default_d);
    }
    // AudioOutput: bin_count x phase_steps x 1 from the decoder's AudioSpectrum block.
    if motor_unit == MotorCorticalUnit::AudioOutput {
        return decoder_properties
            .and_then(extract_audio_spectrum_dimensions)
            .map(|dims| clamp_to_unit_topology(dims, unit_topology))
            .unwrap_or((default_w, default_h, default_d));
    }
    if motor_unit == MotorCorticalUnit::CountOutput {
        let z_min = unit_topology.channel_dimensions_min[2].max(1);
        let z_max = unit_topology.channel_dimensions_max[2].max(1);
        let Some(decode) = decoder_properties else {
            return (default_w, default_h, default_d);
        };
        let Some(arr) = decode.get("Percentage").and_then(|v| v.as_array()) else {
            return (default_w, default_h, default_d);
        };
        let Some(depth_json) = arr.first() else {
            return (default_w, default_h, default_d);
        };
        let Some(d32) = percentage_tuple_first_depth_u32(depth_json) else {
            return (default_w, default_h, default_d);
        };
        if d32 == 0 {
            return (default_w, default_h, default_d);
        }
        let clamped = d32.clamp(z_min, z_max);
        return (default_w, default_h, clamped as usize);
    }
    // ObjectSegmentation / MiscData: honor MiscData dimensions declared by the agent decoder.
    if motor_unit == MotorCorticalUnit::ObjectSegmentation
        || motor_unit == MotorCorticalUnit::MiscData
    {
        if let Some(dims) = dims_from_misc_data_decoder(decoder_properties, unit_topology) {
            return dims;
        }
        return (default_w, default_h, default_d);
    }
    // PoseEstimation: honor dimensions from decoder block.
    // Expected: {"PoseEstimation": {"width": N, "height": N, "depth": N}}
    if motor_unit == MotorCorticalUnit::PoseEstimation {
        if let Some(dims) = pose_dims_from_decoder_properties(decoder_properties, unit_topology) {
            return dims;
        }
        return (default_w, default_h, default_d);
    }
    // SpatialPointer: Absolute is 3×1×depth; Incremental is 6×1×depth;
    // speed is 1×1×depth per XYZ channel. Expected:
    // {"SpatialPointer": {"depth": N, "width": 1|3|6}}
    if motor_unit == MotorCorticalUnit::SpatialPointer
        || motor_unit == MotorCorticalUnit::AngularPointer
    {
        if let Some(dims) =
            spatial_pointer_dims_from_decoder_properties(decoder_properties, unit_topology)
        {
            return dims;
        }
        return (default_w, default_h, default_d);
    }
    if motor_unit == MotorCorticalUnit::PositionalServo {
        if let Some(depth) =
            positional_servo_depth_from_decoder_properties(decoder_properties, unit_topology)
        {
            return (default_w, default_h, depth);
        }
        return (default_w, default_h, default_d);
    }
    // Muscle: Z depth from the `Muscle` decoder tuple (first element = NeuronDepth).
    if motor_unit == MotorCorticalUnit::Muscle {
        let depth = decoder_properties
            .and_then(|decode| decode.get("Muscle"))
            .and_then(|payload| payload.as_array())
            .and_then(|items| items.first())
            .and_then(percentage_tuple_first_depth_u32)
            .filter(|depth| *depth > 0)
            .map(|depth| {
                let d_min = unit_topology.channel_dimensions_min[2].max(1);
                let d_max = unit_topology.channel_dimensions_max[2].max(1);
                depth.clamp(d_min, d_max) as usize
            });
        return (default_w, default_h, depth.unwrap_or(default_d));
    }
    (default_w, default_h, default_d)
}

/// Registered PositionalServo Z from `PositionalServo` or `PositionalServoTargetSpeed`.
///
/// Width/height stay on the template so absolute stays 1-wide and incremental stays
/// 2-wide. Returns `None` when the decoder block is missing or the depth is zero.
fn positional_servo_depth_from_decoder_properties(
    decoder_properties: Option<&Value>,
    unit_topology: &UnitTopology,
) -> Option<usize> {
    let decode = decoder_properties?;
    let payload = decode
        .get("PositionalServoTargetSpeed")
        .or_else(|| decode.get("PositionalServo"))?;
    let depth_json = if let Some(items) = payload.as_array() {
        items.first()?
    } else {
        payload.get("depth").or_else(|| payload.get("value"))?
    };
    let depth = percentage_tuple_first_depth_u32(depth_json).filter(|depth| *depth > 0)?;
    let d_min = unit_topology.channel_dimensions_min[2].max(1);
    let d_max = unit_topology.channel_dimensions_max[2].max(1);
    Some(depth.clamp(d_min, d_max) as usize)
}

/// Extracts and clamps (width, height, depth) from a `{"MiscData": {…}}` decoder block.
/// Returns `None` if the block is absent, malformed, or contains any zero dimension.
fn dims_from_misc_data_decoder(
    decoder_properties: Option<&Value>,
    unit_topology: &UnitTopology,
) -> Option<(usize, usize, usize)> {
    let misc = decoder_properties?.get("MiscData")?;
    let w = misc
        .get("width")
        .and_then(|v| v.as_u64())
        .and_then(|u| u32::try_from(u).ok())?;
    let h = misc
        .get("height")
        .and_then(|v| v.as_u64())
        .and_then(|u| u32::try_from(u).ok())?;
    let d = misc
        .get("depth")
        .and_then(|v| v.as_u64())
        .and_then(|u| u32::try_from(u).ok())?;
    if w == 0 || h == 0 || d == 0 {
        return None;
    }
    let w_min = unit_topology.channel_dimensions_min[0].max(1);
    let h_min = unit_topology.channel_dimensions_min[1].max(1);
    let d_min = unit_topology.channel_dimensions_min[2].max(1);
    let w_max = unit_topology.channel_dimensions_max[0].max(1);
    let h_max = unit_topology.channel_dimensions_max[1].max(1);
    let d_max = unit_topology.channel_dimensions_max[2].max(1);
    Some((
        w.clamp(w_min, w_max) as usize,
        h.clamp(h_min, h_max) as usize,
        d.clamp(d_min, d_max) as usize,
    ))
}

/// Extracts and clamps pose estimation (width, height, depth) from a
/// `{"PoseEstimation": {"width": N, "height": N, "depth": N}}` decoder block.
/// Returns `None` if the block is absent, malformed, or contains any zero dimension.
fn pose_dims_from_decoder_properties(
    decoder_properties: Option<&Value>,
    unit_topology: &UnitTopology,
) -> Option<(usize, usize, usize)> {
    let pose = decoder_properties?.get("PoseEstimation")?;
    let w = pose
        .get("width")
        .and_then(|v| v.as_u64())
        .and_then(|u| u32::try_from(u).ok())?;
    let h = pose
        .get("height")
        .and_then(|v| v.as_u64())
        .and_then(|u| u32::try_from(u).ok())?;
    let d = pose
        .get("depth")
        .and_then(|v| v.as_u64())
        .and_then(|u| u32::try_from(u).ok())?;
    if w == 0 || h == 0 || d == 0 {
        return None;
    }
    let w_min = unit_topology.channel_dimensions_min[0].max(1);
    let h_min = unit_topology.channel_dimensions_min[1].max(1);
    let d_min = unit_topology.channel_dimensions_min[2].max(1);
    let w_max = unit_topology.channel_dimensions_max[0].max(1);
    let h_max = unit_topology.channel_dimensions_max[1].max(1);
    let d_max = unit_topology.channel_dimensions_max[2].max(1);
    Some((
        w.clamp(w_min, w_max) as usize,
        h.clamp(h_min, h_max) as usize,
        d.clamp(d_min, d_max) as usize,
    ))
}

/// Extracts and clamps spatial pointer `(width, 1, depth)` from a
/// `{"SpatialPointer": {"depth": N, "width": 1|3|6}}` decoder block.
/// Returns `None` if the block is absent, malformed, or depth is zero.
fn spatial_pointer_dims_from_decoder_properties(
    decoder_properties: Option<&Value>,
    unit_topology: &UnitTopology,
) -> Option<(usize, usize, usize)> {
    let pointer = decoder_properties?
        .get("SpatialPointer")
        .or_else(|| decoder_properties?.get("AngularPointer"))?;
    let d = pointer
        .get("depth")
        .and_then(|v| v.as_u64())
        .and_then(|u| u32::try_from(u).ok())?;
    if d == 0 {
        return None;
    }
    let w_min = unit_topology.channel_dimensions_min[0].max(1);
    let w_max = unit_topology.channel_dimensions_max[0].max(1);
    let requested_w = pointer
        .get("width")
        .and_then(|v| v.as_u64())
        .and_then(|u| u32::try_from(u).ok())
        .unwrap_or(unit_topology.channel_dimensions_default[0]);
    let w = requested_w.clamp(w_min, w_max) as usize;
    let h = unit_topology.channel_dimensions_min[1].max(1) as usize;
    let d_min = unit_topology.channel_dimensions_min[2].max(1);
    let d_max = unit_topology.channel_dimensions_max[2].max(1);
    Some((w, h, d.clamp(d_min, d_max) as usize))
}

/// Reads the registered `{"<key>": [{note_columns, expression_depth}, positioning]}`
/// coder block (the properties are the first tuple element). `key` is `"MidiOutput"` in a
/// decoder block and `"MidiInput"` in an encoder block.
fn midi_properties_from_coder(
    coder_properties: Option<&Value>,
    key: &str,
) -> Option<(usize, usize)> {
    let payload = coder_properties?.get(key)?;
    let properties = payload.as_array().and_then(|items| items.first())?;
    let columns = as_nonzero_usize(properties.get("note_columns"))?;
    let depth = as_nonzero_usize(properties.get("expression_depth"))?;
    Some((columns, depth))
}

/// IPU position of a Servo encoder: the matched PositionalServo OPU sub-area position (same
/// Y/Z), shifted along X so the strip sits beside its motor.
fn servo_encoder_position_from_motor(motor_position: (i32, i32, i32)) -> (i32, i32, i32) {
    (
        motor_position.0 + SERVO_ENCODER_X_OFFSET_FROM_MATCHED_MOTOR_VOXELS,
        motor_position.1,
        motor_position.2,
    )
}

/// Expected dimensions of one sensory sub-area for a registration: encoder properties
/// first, MIDI sizing, then the per-device width expand for grouped scalar strips.
fn sensory_sub_area_dimensions(
    sensory_unit: SensoryCorticalUnit,
    encoder_properties: Option<&Value>,
    sub_index: usize,
    unit_topology: &UnitTopology,
    device_count: usize,
) -> (usize, usize, usize) {
    let template_w = unit_topology.channel_dimensions_default[0] as usize;
    let template_h = unit_topology.channel_dimensions_default[1] as usize;
    let template_d = unit_topology.channel_dimensions_default[2] as usize;
    let mut expected_dimensions = resolve_sensory_dimensions_from_encoder_properties(
        encoder_properties,
        sub_index,
        (template_w, template_h, template_d),
    );
    // MIDI Input: both areas are sized from the registered MIDI properties.
    if sensory_unit == SensoryCorticalUnit::MidiInput {
        expected_dimensions = midi_area_dimensions(
            sub_index,
            unit_topology,
            midi_properties_from_coder(encoder_properties, "MidiInput"),
        );
    }
    // Grouped scalar strips: one X column per device. Percentage
    // encoders only pin Z depth, so a non-template depth (e.g. 50)
    // must not skip the width expand or the IPU collapses to 1
    // device (Servo). The same expand applies to Proximity and
    // MiscData so N-channel encoder IPUs match motor OPU width,
    // and to RawIMU / SmartIMU, whose encoders write channel
    // `c` at `c * channel_width` (6 or 8 columns per site).
    if matches!(
        sensory_unit,
        SensoryCorticalUnit::Servo
            | SensoryCorticalUnit::Force
            | SensoryCorticalUnit::Proximity
            | SensoryCorticalUnit::MiscData
            | SensoryCorticalUnit::RawIMU
            | SensoryCorticalUnit::SmartIMU
    ) {
        let per_channel_x = if sensory_unit == SensoryCorticalUnit::Servo {
            template_w
        } else {
            expected_dimensions.0
        };
        expected_dimensions =
            apply_grouped_scalar_encoder_width(expected_dimensions, per_channel_x, device_count);
    }
    expected_dimensions
}

/// Per-channel dims of one MIDI area (0 Notes, 1 Expression) sized from the registered
/// properties: Notes is `note_columns x 1 x 1`, Expression is `5 x 1 x expression_depth`
/// (5 = number of controls). Without registered properties the template default applies.
fn midi_area_dimensions(
    sub_unit_index: usize,
    unit_topology: &UnitTopology,
    properties: Option<(usize, usize)>,
) -> (usize, usize, usize) {
    let default = (
        unit_topology.channel_dimensions_default[0] as usize,
        unit_topology.channel_dimensions_default[1] as usize,
        unit_topology.channel_dimensions_default[2] as usize,
    );
    let Some((columns, depth)) = properties else {
        return default;
    };
    let dims = if sub_unit_index == 0 {
        (columns, 1, 1)
    } else {
        (default.0, 1, depth)
    };
    clamp_to_unit_topology(dims, unit_topology)
}

/// Per-channel dims of one area of a registered motor unit. MIDI Output (one unit is one
/// instrument) sizes its two areas from the registered properties (see
/// [`midi_area_dimensions`]). Every other unit sizes the same for all its areas.
fn registered_motor_area_dimensions(
    motor_unit: MotorCorticalUnit,
    sub_unit_index: usize,
    unit_topology: &UnitTopology,
    decoder_properties: Option<&Value>,
    frame_handling: Option<&str>,
) -> (usize, usize, usize) {
    if motor_unit == MotorCorticalUnit::MidiOutput {
        return midi_area_dimensions(
            sub_unit_index,
            unit_topology,
            midi_properties_from_coder(decoder_properties, "MidiOutput"),
        );
    }
    registered_motor_channel_dimensions(
        motor_unit,
        unit_topology,
        decoder_properties,
        frame_handling,
    )
}

/// Image Enhancements is one area. Absolute is three slider columns (diff,
/// brightness, contrast). Incremental is six columns (increase, decrease per slider).
/// Z depth follows the decoder when the registration carries one.
fn registered_motor_channel_dimensions(
    motor_unit: MotorCorticalUnit,
    unit_topology: &UnitTopology,
    decoder_properties: Option<&Value>,
    frame_handling: Option<&str>,
) -> (usize, usize, usize) {
    let (width, height, depth) = per_channel_motor_dimensions_for_registration(
        motor_unit,
        unit_topology,
        decoder_properties,
    );
    if motor_unit != MotorCorticalUnit::DynamicImageProcessing {
        return (width, height, depth);
    }
    let slider_width = match frame_handling {
        Some("Incremental") => 6,
        Some("Absolute") => 3,
        _ => width,
    };
    let depth_min = unit_topology.channel_dimensions_min[2].max(1) as usize;
    let depth_max = unit_topology.channel_dimensions_max[2].max(1) as usize;
    let slider_depth = image_filtering_registered_depth(decoder_properties)
        .map(|decoded| decoded.clamp(depth_min, depth_max))
        .unwrap_or(depth);
    (slider_width, height, slider_depth)
}

fn image_filtering_registered_depth(decoder_properties: Option<&Value>) -> Option<usize> {
    let depth_json = decoder_properties?
        .get("ImageFilteringSettings")?
        .as_array()?
        .first()?;
    let depth = percentage_tuple_first_depth_u32(depth_json)?;
    (depth > 0).then_some(depth as usize)
}

fn build_friendly_unit_name(unit_label: &str, group: u16, sub_unit_index: usize) -> String {
    format!("{unit_label}-{}-{}", group, sub_unit_index)
}

/// Incremental SpatialPointer world X. Absolute uses the template
/// `relative_position` `(130, 0, -10)`. Y/Z stay on that template so the
/// Cartesian areas sit on one row: sensor 115, absolute 130, incremental 145,
/// speed 160.
const SPATIAL_POINTER_INCREMENTAL_POSITION_X: i32 = 145;
const SPATIAL_POINTER_SPEED_POSITION_X: i32 = 160;
const ANGULAR_POINTER_ABSOLUTE_POSITION_X: i32 = 175;
const ANGULAR_POINTER_INCREMENTAL_POSITION_X: i32 = 190;
/// Per-axis speed pointer width. Matches `SPATIAL_POINTER_SPEED_CHANNEL_WIDTH`.
const SPATIAL_POINTER_SPEED_WIDTH: u32 = 1;

/// World position for a newly registered SpatialPointer area.
///
/// Absolute pose uses the unit template. Incremental and speed are offset on X
/// only so they do not inherit the motor `group * 20` Y stagger used by
/// multi-limb servos.
fn spatial_pointer_world_position(
    relative_position: [i32; 3],
    frame_handling: Option<&str>,
    decoder_width: Option<u32>,
) -> (i32, i32, i32) {
    let x = match frame_handling {
        Some("Incremental") => SPATIAL_POINTER_INCREMENTAL_POSITION_X,
        Some("Absolute") if decoder_width == Some(SPATIAL_POINTER_SPEED_WIDTH) => {
            SPATIAL_POINTER_SPEED_POSITION_X
        }
        _ => relative_position[0],
    };
    (x, relative_position[1], relative_position[2])
}

/// World position for a newly registered AngularPointer area.
///
/// Absolute attitude uses X=175. Incremental is offset to 190 so it sits
/// on the same Cartesian row after SpatialPointer speed (160).
fn angular_pointer_world_position(
    relative_position: [i32; 3],
    frame_handling: Option<&str>,
) -> (i32, i32, i32) {
    let x = match frame_handling {
        Some("Incremental") => ANGULAR_POINTER_INCREMENTAL_POSITION_X,
        Some("Absolute") => ANGULAR_POINTER_ABSOLUTE_POSITION_X,
        _ => relative_position[0],
    };
    (x, relative_position[1], relative_position[2])
}

/// Builds an unambiguous default name for motor areas created during registration.
///
/// SpatialPointer's frame handling changes its command semantics, so expose that
/// distinction in its name rather than requiring users to infer it from an ID.
/// PositionalServo area 2 is the dedicated per-joint speed strip.
fn build_motor_registration_default_name(
    motor_unit: MotorCorticalUnit,
    group: u16,
    sub_unit_index: usize,
    frame_handling: Option<&str>,
    decoder_width: Option<u32>,
) -> String {
    if motor_unit == MotorCorticalUnit::PositionalServo && sub_unit_index == 2 {
        return "Positional Servo Speed".to_string();
    }
    if let Some(name) = motor_unit.build_sub_unit_area_name(None, sub_unit_index, group) {
        return name;
    }
    let legacy_name =
        build_friendly_unit_name(motor_unit.get_friendly_name(), group, sub_unit_index);
    if motor_unit == MotorCorticalUnit::AngularPointer && sub_unit_index == 0 {
        return match frame_handling {
            Some("Absolute") => "Angular Pointer Absolute".to_string(),
            Some("Incremental") => "Angular Pointer Incremental".to_string(),
            _ => "Angular Pointer".to_string(),
        };
    }
    if motor_unit != MotorCorticalUnit::SpatialPointer || sub_unit_index != 0 {
        return legacy_name;
    }
    match frame_handling {
        Some("Absolute") if decoder_width == Some(SPATIAL_POINTER_SPEED_WIDTH) => {
            "Spatial Pointer Speed".to_string()
        }
        Some("Absolute") => "Spatial Pointer Absolute".to_string(),
        Some("Incremental") => "Spatial Pointer Incremental".to_string(),
        _ => "Spatial Pointer".to_string(),
    }
}

/// Default title for a newly registered CartesianPosition IPU.
fn build_sensory_registration_default_name(
    sensory_unit: SensoryCorticalUnit,
    group: u16,
    sub_unit_index: usize,
) -> String {
    if sensory_unit == SensoryCorticalUnit::CartesianPosition {
        return "Cartesian Position Sensor".to_string();
    }
    build_friendly_unit_name(sensory_unit.get_friendly_name(), group, sub_unit_index)
}

fn non_empty_string(value: Option<&Value>) -> Option<String> {
    value
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn extract_grouping_array(unit_def: &Value) -> &[Value] {
    unit_def
        .get("device_grouping")
        .and_then(|v| v.as_array())
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// Width from a `{"SpatialPointer": {"width": N, ...}}` decoder block.
fn spatial_pointer_decoder_width(decoder_properties: Option<&Value>) -> Option<u32> {
    decoder_properties?
        .get("SpatialPointer")
        .or_else(|| decoder_properties?.get("AngularPointer"))?
        .get("width")
        .and_then(|value| value.as_u64())
        .and_then(|width| u32::try_from(width).ok())
}

/// Returns the number of cortical devices represented by a motor registration.
///
/// Pose/incremental `SpatialPointer` is one `Percentage3D`/`SignedPercentage3D`
/// device. A width-1 speed pointer is one independent device per grouping entry
/// (X, Y, and Z each get a column). Other motor units use one device per
/// grouping entry.
fn motor_registration_device_count(
    motor_unit: MotorCorticalUnit,
    unit_def: &Value,
    decoder_properties: Option<&Value>,
) -> usize {
    let grouping_count = extract_grouping_array(unit_def).len();
    if motor_unit == MotorCorticalUnit::SpatialPointer {
        if spatial_pointer_decoder_width(decoder_properties) == Some(SPATIAL_POINTER_SPEED_WIDTH) {
            return grouping_count;
        }
        return if grouping_count > 0 { 1 } else { 0 };
    }
    if motor_unit == MotorCorticalUnit::AngularPointer {
        return if grouping_count > 0 { 1 } else { 0 };
    }
    grouping_count
}

fn first_grouping_property(unit_def: &Value, key: &str) -> Option<String> {
    extract_grouping_array(unit_def)
        .iter()
        .find_map(|grouping| {
            non_empty_string(
                grouping
                    .get("device_properties")
                    .and_then(|v| v.as_object())
                    .and_then(|props| props.get(key)),
            )
        })
}

/// Reads ``motor_servo_group_id`` from the first channel (grouped strips share one ID).
fn motor_servo_group_id_u8_from_first_channel(unit_def: &Value) -> Option<u16> {
    extract_grouping_array(unit_def)
        .first()
        .and_then(|channel| channel.get("device_properties"))
        .and_then(|props| props.get("motor_servo_group_id"))
        .and_then(|v| v.as_u64().or_else(|| v.as_i64().map(|i| i as u64)))
        .and_then(|u| u16::try_from(u).ok())
}

/// ``sensor_tag`` on the first grouped channel (e.g. ``jointpos`` / ``jointvel`` for Servo).
fn primary_sensor_tag_first_channel(unit_def: &Value) -> Option<String> {
    extract_grouping_array(unit_def)
        .first()
        .and_then(|channel| {
            non_empty_string(
                channel
                    .get("device_properties")
                    .and_then(|props| props.get("sensor_tag")),
            )
        })
}

/// Maps grouped Servo encoder modality to PositionalServo sub-unit index (0 = absolute strip).
fn servo_motor_subunit_index_for_servo_tag(tag: &str) -> Option<u8> {
    match tag {
        "jointpos" => Some(0),
        "jointvel" => Some(1),
        _ => None,
    }
}

/// Label a client gave the unit (unit name, bundle id, or first channel name), if any.
fn registration_unit_label(unit_def: &Value) -> Option<String> {
    non_empty_string(unit_def.get("friendly_name"))
        .or_else(|| first_grouping_property(unit_def, "bundle_id"))
        .or_else(|| {
            non_empty_string(
                extract_grouping_array(unit_def)
                    .first()?
                    .get("friendly_name"),
            )
        })
}

fn resolve_registration_name(unit_def: &Value, default_name: &str) -> String {
    registration_unit_label(unit_def).unwrap_or_else(|| default_name.to_string())
}

/// Like [`resolve_registration_name`], but SDK `{UnitType}_{group}` placeholders
/// do not override the descriptive Cartesian / SpatialPointer default title.
fn resolve_registration_name_with_placeholders(
    unit_def: &Value,
    default_name: &str,
    ignore_generated_unit_titles: bool,
) -> String {
    if !ignore_generated_unit_titles {
        return resolve_registration_name(unit_def, default_name);
    }
    if let Some(name) = non_empty_string(unit_def.get("friendly_name")) {
        if !is_placeholder_cartesian_area_name(&name) {
            return name;
        }
    }
    default_name.to_string()
}

fn should_auto_rename(current_name: &str, cortical_id: &str, legacy_default_name: &str) -> bool {
    current_name == cortical_id
        || current_name == legacy_default_name
        || current_name.starts_with("vsg_rgbd_")
        || is_placeholder_cartesian_area_name(current_name)
}

/// Like [`should_auto_rename`], plus reconnect titles that used to collide.
fn should_auto_rename_motor(
    current_name: &str,
    cortical_id: &str,
    legacy_default_name: &str,
    desired_name: &str,
) -> bool {
    if should_auto_rename(current_name, cortical_id, legacy_default_name) {
        return true;
    }
    (current_name == "Spatial Pointer Absolute" && desired_name == "Spatial Pointer Speed")
        || (current_name == "Positional Servo Speed" && desired_name != current_name)
        || (desired_name == "Positional Servo Speed"
            && current_name.ends_with("-2")
            && (current_name.starts_with("Positional Servo-")
                || current_name.starts_with("PositionalServo_")))
}

/// True when the current name is a generated SpatialPointer or CartesianPosition
/// label, not a user rename.
///
/// Matches SDK `{UnitType}_{group}` placeholders, older `SpatialPointer_abs_n`
/// forms, and `Spatial Pointer-{group}-{sub}` so reconnect can apply the
/// descriptive titles.
fn is_placeholder_cartesian_area_name(current_name: &str) -> bool {
    let name = current_name.trim();
    if name.starts_with("Spatial Pointer-")
        || name.starts_with("Angular Pointer-")
        || name.starts_with("Cartesian Position Sensor-")
    {
        return true;
    }
    const PREFIXES: [&str; 10] = [
        "SpatialPointer_abs_",
        "SpatialPointer_inc_",
        "SpatialPointer_absolute_",
        "SpatialPointer_incremental_",
        "SpatialPointer_",
        "AngularPointer_abs_",
        "AngularPointer_inc_",
        "AngularPointer_",
        "CartesianPosition_",
        "Cartesian Position Sensor_",
    ];
    PREFIXES.iter().any(|prefix| {
        name.strip_prefix(prefix).is_some_and(|suffix| {
            let stem = suffix.split("_ch").next().unwrap_or(suffix);
            !stem.is_empty() && stem.bytes().all(|b| b.is_ascii_digit())
        })
    })
}

/// The hold choice a registered unit declares (`sensory_hold_last_frame`, next to the other
/// per-unit flags in `io_configuration_flags` with a unit-level fallback), if any.
fn declared_sensory_hold(unit_def: &Value) -> Option<bool> {
    let key = feagi_structures::genomic::SENSORY_HOLD_LAST_FRAME_PROPERTY;
    unit_def
        .get("io_configuration_flags")
        .and_then(|flags| flags.get(key))
        .and_then(Value::as_bool)
        .or_else(|| unit_def.get(key).and_then(Value::as_bool))
}

fn build_io_config_map_from_unit_def(
    unit_def: &Value,
) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    let io_flags = unit_def
        .get("io_configuration_flags")
        .and_then(|v| v.as_object());

    let frame_value = io_flags
        .and_then(|flags| flags.get("frame_change_handling"))
        .cloned()
        .or_else(|| unit_def.get("frame_change_handling").cloned())
        .ok_or_else(|| "unit_def missing frame_change_handling".to_string())?;
    let positioning_value = io_flags
        .and_then(|flags| flags.get("percentage_neuron_positioning"))
        .cloned()
        .or_else(|| unit_def.get("percentage_neuron_positioning").cloned())
        // Some legacy registration payloads omit this field on motor units.
        // Use the deterministic default used elsewhere in this module.
        .unwrap_or_else(|| serde_json::json!(PercentageNeuronPositioning::Linear));

    let frame: FrameChangeHandling = serde_json::from_value(frame_value)
        .map_err(|e| format!("Invalid frame_change_handling value: {}", e))?;
    let positioning: PercentageNeuronPositioning = serde_json::from_value(positioning_value)
        .map_err(|e| format!("Invalid percentage_neuron_positioning value: {}", e))?;

    let mut config = serde_json::Map::new();
    config.insert(
        "frame_change_handling".to_string(),
        serde_json::to_value(frame)
            .map_err(|e| format!("Failed to serialize FrameChangeHandling: {}", e))?,
    );
    config.insert(
        "percentage_neuron_positioning".to_string(),
        serde_json::to_value(positioning)
            .map_err(|e| format!("Failed to serialize PercentageNeuronPositioning: {}", e))?,
    );
    if let Some(pose_schema_value) = io_flags.and_then(|flags| flags.get("pose_schema")).cloned() {
        config.insert("pose_schema".to_string(), pose_schema_value);
    }
    Ok(config)
}

fn as_nonzero_usize(value: Option<&Value>) -> Option<usize> {
    value
        .and_then(|v| v.as_u64())
        .map(|v| v as usize)
        .filter(|v| *v > 0)
}

fn color_channel_count_from_value(value: Option<&Value>) -> Option<usize> {
    match value {
        Some(Value::String(layout)) => match layout.as_str() {
            "GrayScale" => Some(1),
            "RG" => Some(2),
            "RGB" => Some(3),
            "RGBA" => Some(4),
            _ => None,
        },
        Some(Value::Number(number)) => number
            .as_u64()
            .map(|v| v as usize)
            .filter(|v| (1..=4).contains(v)),
        _ => None,
    }
}

fn encoder_variant_payload<'a>(encoder_properties: &'a Value, variant: &str) -> Option<&'a Value> {
    let object = encoder_properties.as_object()?;
    if let Some(payload) = object.get(variant) {
        return Some(payload);
    }
    // Accept already-unwrapped payloads when variant tagging is stripped.
    if variant == "CartesianPlane" && object.contains_key("image_resolution") {
        return Some(encoder_properties);
    }
    if variant == "SegmentedImageFrame" && object.contains_key("segment_xy_resolutions") {
        return Some(encoder_properties);
    }
    None
}

fn extract_cartesian_plane_dimensions(encoder_properties: &Value) -> Option<(usize, usize, usize)> {
    let payload = encoder_variant_payload(encoder_properties, "CartesianPlane")?;
    let resolution = payload.get("image_resolution")?;
    let width = as_nonzero_usize(resolution.get("width"))?;
    let height = as_nonzero_usize(resolution.get("height"))?;
    let channels = color_channel_count_from_value(payload.get("color_channel_layout"))?;
    Some((width, height, channels))
}

fn extract_segmented_vision_dimensions(
    encoder_properties: &Value,
    sub_unit_index: usize,
) -> Option<(usize, usize, usize)> {
    let payload = encoder_variant_payload(encoder_properties, "SegmentedImageFrame")?;
    let resolutions = payload.get("segment_xy_resolutions")?.as_object()?;
    let segment_key = match sub_unit_index {
        0 => "lower_left",
        1 => "lower_middle",
        2 => "lower_right",
        3 => "middle_left",
        4 => "center",
        5 => "middle_right",
        6 => "upper_left",
        7 => "upper_middle",
        8 => "upper_right",
        _ => return None,
    };
    let segment_resolution = resolutions.get(segment_key)?;
    let width = as_nonzero_usize(segment_resolution.get("width"))?;
    let height = as_nonzero_usize(segment_resolution.get("height"))?;
    let channels = if sub_unit_index == 4 {
        color_channel_count_from_value(payload.get("center_color_channel"))?
    } else {
        color_channel_count_from_value(payload.get("peripheral_color_channels"))?
    };
    Some((width, height, channels))
}

/// Audio spectrum areas are `bin_count x phase_steps x 1` from the registered
/// `{"AudioSpectrum": {...}}` properties (encoder or decoder).
fn extract_audio_spectrum_dimensions(coder_properties: &Value) -> Option<(usize, usize, usize)> {
    let payload = encoder_variant_payload(coder_properties, "AudioSpectrum")?;
    let columns = as_nonzero_usize(payload.get("bin_count"))?;
    let phase_steps = as_nonzero_usize(payload.get("phase_steps"))?;
    Some((columns, phase_steps, 1))
}

fn clamp_to_unit_topology(
    dims: (usize, usize, usize),
    unit_topology: &UnitTopology,
) -> (usize, usize, usize) {
    let clamp_axis = |value: usize, axis: usize| {
        let min = unit_topology.channel_dimensions_min[axis].max(1) as usize;
        let max = unit_topology.channel_dimensions_max[axis].max(1) as usize;
        value.clamp(min, max)
    };
    (
        clamp_axis(dims.0, 0),
        clamp_axis(dims.1, 1),
        clamp_axis(dims.2, 2),
    )
}

fn extract_misc_dimensions(encoder_properties: &Value) -> Option<(usize, usize, usize)> {
    let payload = encoder_variant_payload(encoder_properties, "MiscData")?;
    let width = as_nonzero_usize(payload.get("width"))?;
    let height = as_nonzero_usize(payload.get("height"))?;
    let depth = as_nonzero_usize(payload.get("depth"))?;
    Some((width, height, depth))
}

/// Extract the registered Z depth from a `JSONEncoderProperties::Percentage` tuple.
///
/// Percentage encoders serialize as `{"Percentage": [NeuronDepth, ...]}`. The
/// cortical area must use this depth because the connector encodes samples using
/// the same value; retaining a template depth would produce out-of-bounds sensory
/// voxel coordinates.
fn extract_percentage_depth(encoder_properties: &Value) -> Option<usize> {
    let payload = encoder_variant_payload(encoder_properties, "Percentage")?;
    if let Some(depth_json) = payload.as_array().and_then(|items| items.first()) {
        return percentage_tuple_first_depth_u32(depth_json)
            .filter(|depth| *depth > 0)
            .map(|depth| depth as usize);
    }
    payload
        .get("depth")
        .or_else(|| payload.get("value"))
        .and_then(percentage_tuple_first_depth_u32)
        .filter(|depth| *depth > 0)
        .map(|depth| depth as usize)
}

/// Per-channel X width of a signed `JSONEncoderProperties::Percentage` encoder.
///
/// The tuple serializes as `[NeuronDepth, positioning, is_signed, dimensionality]`.
/// `PercentageNeuronVoxelXYZPEncoder::channel_width` lays a signed value out as a
/// plus column and a minus column per component, so a `SignedPercentage3D`
/// gyroscope streams 6 columns and a `SignedPercentage4D` quaternion streams 8.
/// The one exception is signed 1D Linear, which carries the sign along Z in a
/// single column. Unsigned encoders return `None` so the template width applies
/// (one column per component, which is what they stream).
///
/// Without this the RawIMU / SmartIMU areas were created at the template width
/// (3 / 4) and FEAGI dropped every minus column: a negative pitch never reached
/// the brain until someone widened the area by hand, and the next agent
/// registration shrank it again.
fn extract_signed_percentage_channel_width(encoder_properties: &Value) -> Option<usize> {
    let payload = encoder_variant_payload(encoder_properties, "Percentage")?;
    let items = payload.as_array()?;
    let is_signed = items.get(2)?.as_bool()?;
    if !is_signed {
        return None;
    }
    let dimensions = match items.get(3)?.as_str()? {
        "D1" => 1usize,
        "D2" => 2,
        "D3" => 3,
        "D4" => 4,
        _ => return None,
    };
    let positioning = items.get(1)?.as_str()?;
    if dimensions == 1 && positioning == "Linear" {
        return Some(1);
    }
    Some(dimensions * 2)
}

/// Scalar IPU width is one per-channel X column per registered device; Y/Z stay
/// on the encoder result (Proximity/Servo depth, MiscData volume Z).
fn apply_grouped_scalar_encoder_width(
    resolved: (usize, usize, usize),
    per_channel_x: usize,
    device_count: usize,
) -> (usize, usize, usize) {
    (
        (per_channel_x * device_count).max(1),
        resolved.1,
        resolved.2,
    )
}

fn resolve_sensory_dimensions_from_encoder_properties(
    encoder_properties: Option<&Value>,
    sub_unit_index: usize,
    fallback: (usize, usize, usize),
) -> (usize, usize, usize) {
    let Some(encoder_properties) = encoder_properties else {
        return fallback;
    };
    extract_cartesian_plane_dimensions(encoder_properties)
        .or_else(|| extract_segmented_vision_dimensions(encoder_properties, sub_unit_index))
        .or_else(|| extract_audio_spectrum_dimensions(encoder_properties))
        .or_else(|| extract_misc_dimensions(encoder_properties))
        .or_else(|| {
            extract_percentage_depth(encoder_properties).map(|depth| {
                let width = extract_signed_percentage_channel_width(encoder_properties)
                    .unwrap_or(fallback.0);
                (width, fallback.1, depth)
            })
        })
        .unwrap_or(fallback)
}

/// Per-channel geometry implied by a registration total and device count.
///
/// IO area width is `per_device_x * dev_count`. Y and Z are not scaled by device
/// count, so a Servo encoder registered as `(6, 1, 20)` with 6 joints is
/// `[1, 1, 20]` per device.
///
/// Width is divided rounding up: the localized rebuild recomputes the total as
/// `per_device_x * dev_count`, so a hand-widened live width that is not a multiple
/// of the device count must never round down (that would shrink the area).
fn registration_per_device_dimensions(
    expected_dimensions: (usize, usize, usize),
    device_count: usize,
) -> (usize, usize, usize) {
    let per_x = expected_dimensions.0.div_ceil(device_count.max(1));
    (per_x.max(1), expected_dimensions.1, expected_dimensions.2)
}

/// Structural update payload so agent registration replaces leftover genome geometry.
///
/// Localized rebuild scales totals from `cortical_dimensions_per_device` whenever
/// `dev_count` is present. Sending only `dimensions` leaves stale per-device Z
/// (xARM Servo encoder stayed at depth 10 after the controller registered 20).
fn registration_dimension_changes(
    expected_dimensions: (usize, usize, usize),
    device_count: usize,
) -> HashMap<String, serde_json::Value> {
    let per_device = registration_per_device_dimensions(expected_dimensions, device_count);
    let mut changes = HashMap::new();
    changes.insert(
        "dimensions".to_string(),
        serde_json::json!([
            expected_dimensions.0,
            expected_dimensions.1,
            expected_dimensions.2
        ]),
    );
    changes.insert(
        "cortical_dimensions_per_device".to_string(),
        serde_json::json!([per_device.0, per_device.1, per_device.2]),
    );
    changes.insert(
        "dev_count".to_string(),
        serde_json::Value::Number(serde_json::Number::from(device_count)),
    );
    changes
}

/// Where a UUID agent's new areas go: relative to its plate, not to the wire index.
#[derive(Debug, Clone, Default)]
struct PlatePlacement {
    /// Plate anchor (root-region space), added to every new area's position.
    anchor: [i32; 3],
    /// `(is_input, unit key, assigned unit index)` -> the unit's ordinal on the plate. The
    /// per-unit stride rule uses it where the wire index was used before.
    ordinals: HashMap<(bool, String, u16), u16>,
}

impl PlatePlacement {
    fn stack_index(&self, is_input: bool, unit_key: &str, assigned: u16) -> u16 {
        self.ordinals
            .get(&(is_input, unit_key.to_string(), assigned))
            .copied()
            .unwrap_or(assigned)
    }
}

/// What a UUID agent's placement needs once its plate exists: the plate anchor if it already
/// existed, the plate's persisted index map, and the declared units.
type PlacementInputs = (Option<[i32; 3]>, BTreeMap<String, u16>, Vec<DeclaredIoUnit>);

fn offset_position(position: (i32, i32, i32), anchor: [i32; 3]) -> (i32, i32, i32) {
    (
        position.0.saturating_add(anchor[0]),
        position.1.saturating_add(anchor[1]),
        position.2.saturating_add(anchor[2]),
    )
}

/// What a pass over device registrations does with each declared area.
enum RegistrationPass<'a> {
    /// Create missing areas and reconcile existing ones (agent registration).
    Apply,
    /// Only report declared vs live geometry; the connectome is not touched.
    Collect(&'a mut Vec<RegistrationAreaDiff>),
}

/// Live area geometry next to what the registration declares (`GET /v1/agent/registration_diff`).
async fn build_registration_area_diff(
    connectome_service: &(dyn ConnectomeService + Send + Sync),
    cortical_id_b64: &str,
    declared_name: &str,
    direction: &str,
    declared_dimensions: (usize, usize, usize),
    device_count: usize,
    exists: bool,
) -> RegistrationAreaDiff {
    let declared_per_device = registration_per_device_dimensions(declared_dimensions, device_count);
    let live = if exists {
        connectome_service
            .get_cortical_area(cortical_id_b64)
            .await
            .ok()
    } else {
        None
    };
    let live_dimensions = live.as_ref().map(|area| area.dimensions);
    let live_per_device_dimensions = live
        .as_ref()
        .and_then(|area| area.cortical_dimensions_per_device);
    let live_device_count = live.as_ref().and_then(|area| {
        area.properties
            .get("dev_count")
            .and_then(|v| v.as_u64())
            .map(|u| u as usize)
            .or(area.dev_count)
    });
    let matches = live_dimensions == Some(declared_dimensions)
        && live_per_device_dimensions == Some(declared_per_device)
        && live_device_count == Some(device_count);
    let triplet = |d: (usize, usize, usize)| [d.0, d.1, d.2];
    RegistrationAreaDiff {
        cortical_id: cortical_id_b64.to_string(),
        name: live
            .map(|area| area.name)
            .unwrap_or_else(|| declared_name.to_string()),
        direction: direction.to_string(),
        declared_dimensions: triplet(declared_dimensions),
        declared_per_device_dimensions: triplet(declared_per_device),
        declared_device_count: device_count,
        live_dimensions: live_dimensions.map(triplet),
        live_per_device_dimensions: live_per_device_dimensions.map(triplet),
        live_device_count,
        matches,
    }
}

/// Declared vs live geometry for every area a device registration resolves to.
///
/// Same derivation as [`auto_create_cortical_areas_from_device_registrations`]
/// (positions, encoder widths, grouped scalar strips); nothing is created or updated.
pub async fn diff_device_registrations(
    state: &ApiState,
    device_registrations: &serde_json::Value,
) -> Vec<RegistrationAreaDiff> {
    let mut areas = Vec::new();
    reconcile_device_registrations(
        state,
        device_registrations,
        RegistrationPass::Collect(&mut areas),
        None,
    )
    .await;
    areas
}

/// Stable error code of the 409 returned when a registration's declared dimensions
/// differ from an existing area's.
pub const REGISTRATION_DEPTH_CONFLICT_CODE: &str = "registration_depth_conflict";

/// True when an existing area's total dimensions differ from the declared ones on any
/// axis, in either direction. A missing area never conflicts (it is created at the
/// declared size).
fn is_dimension_conflict(area: &RegistrationAreaDiff) -> bool {
    area.live_dimensions
        .is_some_and(|live| live != area.declared_dimensions)
}

/// Areas whose live dimensions differ from what the registration declares.
///
/// Read-only. Empty when the registration may proceed, and also when auto-create is
/// disabled (that pass changes nothing, so there is nothing to conflict with).
pub async fn registration_dimension_conflicts(
    state: &ApiState,
    device_registrations: &serde_json::Value,
) -> Vec<RegistrationAreaDiff> {
    match load_config(None, None) {
        Ok(config) if config.agent.auto_create_missing_cortical_areas => {}
        _ => return Vec::new(),
    }
    diff_device_registrations(state, device_registrations)
        .await
        .into_iter()
        .filter(is_dimension_conflict)
        .collect()
}

/// The 409 error for a non-empty conflict list from [`registration_dimension_conflicts`].
pub fn registration_conflict_error(conflicts: &[RegistrationAreaDiff]) -> ApiError {
    ApiError::conflict(format!(
        "Registration declares different dimensions than {} existing area(s); registration does not resize areas",
        conflicts.len()
    ))
    .with_error_code(REGISTRATION_DEPTH_CONFLICT_CODE)
    .with_conflicts(serde_json::to_value(conflicts).unwrap_or(serde_json::Value::Null))
}

/// Stable error code of the 409 returned when a registration declares an IO area that sits
/// on another agent's IO plate (or, for a legacy agent, on any plate).
pub const IO_AREA_ASSIGNED_TO_OTHER_AGENT_CODE: &str = "io_area_assigned_to_other_agent";

/// Stable error code of the 409 returned when a delete, re-index or move touches an area that
/// sits on an IO plate. The plate must be unlocked first.
pub const IO_AREA_ASSIGNED_CODE: &str = "io_area_assigned";

/// Stable error code of the 400 returned when a generic area update writes `io_plate_id`.
pub const IO_PLATE_ID_WRITE_REFUSED_CODE: &str = "io_plate_id_not_writable";

/// One declared area that sits on a plate the registering agent does not own.
#[derive(Debug, Clone, serde::Serialize)]
pub struct IoPlateClash {
    /// Base64 cortical id.
    pub cortical_id: String,
    /// Live area name.
    pub name: String,
    /// UUID of the owner of the plate the area is on.
    pub owner_agent_uuid: String,
    /// Label of that plate (the owner's agent name).
    pub owner_label: String,
    pub plate_id: String,
}

/// Why a registration was refused. Nothing was changed when this is returned.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct RegistrationRefusal {
    pub clashes: Vec<IoPlateClash>,
    pub dimension_conflicts: Vec<RegistrationAreaDiff>,
    /// Units that found no free unit index (UUID agents only).
    pub exhausted: Vec<IoIndexExhausted>,
}

/// A declared unit for which every unit index is taken or in use.
#[derive(Debug, Clone, serde::Serialize)]
pub struct IoIndexExhausted {
    /// `"input"` or `"output"`.
    pub direction: String,
    pub unit: String,
    /// Highest index a unit can have (`CorticalUnitIndex` is a `u16`).
    pub max_index: u16,
}

/// Stable error code of the 409 returned when a UUID agent's unit finds no free unit index.
pub const IO_UNIT_INDEXES_EXHAUSTED_CODE: &str = "io_unit_indexes_exhausted";

/// What an accepted registration left behind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegistrationOutcome {
    /// Plate of the agent (UUID agents only; `None` for legacy agents).
    pub plate_id: Option<String>,
    /// Declared areas that exist after the registration (base64 ids).
    pub area_ids: Vec<String>,
    /// The whole assignment map of the agent's plate (UUID agents only; empty for legacy
    /// agents): `io_index_key(direction, unit, local index)` to the unit index FEAGI assigned.
    /// The agent keeps addressing its device by the local index. Callers store the registration
    /// rewritten by [`remap_registration_indexes`] (see `assigned_registrations`) so routing
    /// and ownership see the assigned indexes, and keep the declared one as allocator input.
    pub index_map: BTreeMap<String, u16>,
    /// Plain developer messages (a declared index could not be taken).
    pub notices: Vec<String>,
}

/// The 409 error for a refused registration. IO plate clashes use
/// [`IO_AREA_ASSIGNED_TO_OTHER_AGENT_CODE`]; a refusal with only dimension conflicts falls back
/// to [`registration_conflict_error`].
pub fn registration_refusal_error(refusal: &RegistrationRefusal) -> ApiError {
    if !refusal.exhausted.is_empty() {
        let list: Vec<String> = refusal
            .exhausted
            .iter()
            .map(|e| format!("{} unit '{}'", e.direction, e.unit))
            .collect();
        return ApiError::conflict(format!(
            "Registration refused, nothing was changed: no free unit index (0..={}) left for {}",
            refusal.exhausted.first().map(|e| e.max_index).unwrap_or(0),
            list.join(", ")
        ))
        .with_error_code(IO_UNIT_INDEXES_EXHAUSTED_CODE)
        .with_conflicts(
            serde_json::to_value(&refusal.exhausted).unwrap_or(serde_json::Value::Null),
        );
    }
    if refusal.clashes.is_empty() {
        return registration_conflict_error(&refusal.dimension_conflicts);
    }
    let list: Vec<String> = refusal
        .clashes
        .iter()
        .map(|c| {
            format!(
                "{} ({}) is owned by '{}'",
                c.name, c.cortical_id, c.owner_label
            )
        })
        .collect();
    ApiError::conflict(format!(
        "Registration refused, nothing was changed: {} declared IO area(s) belong to another agent: {}",
        refusal.clashes.len(),
        list.join("; ")
    ))
    .with_error_code(IO_AREA_ASSIGNED_TO_OTHER_AGENT_CODE)
    .with_conflicts(serde_json::to_value(&refusal.clashes).unwrap_or(serde_json::Value::Null))
}

/// Registration for a legacy agent (no permanent UUID): works on Unassigned areas, never
/// stamps ownership, and is refused when it declares an Assigned area (the refusal is logged;
/// nothing is changed). Prefer [`reconcile_device_registrations_for_agent`].
pub async fn auto_create_cortical_areas_from_device_registrations(
    state: &ApiState,
    device_registrations: &serde_json::Value,
) {
    if let Err(refusal) = reconcile_checked(state, device_registrations, None, false, None).await {
        warn!(
            "[API] Legacy registration refused, nothing changed: {} declared IO area(s) are on an IO plate",
            refusal.clashes.len()
        );
    }
}

/// Registration entry point that knows who is registering.
///
/// Check pass (no mutation): every declared area is classified; a UUID agent is refused when
/// one sits on another owner's plate, a legacy agent when one sits on any plate, and a declared
/// area whose live size differs is a dimension conflict. Any clash refuses the whole
/// registration. Apply pass: create or reuse areas as before, then a UUID agent's declared areas
/// are put on its plate (`label` names the plate).
#[cfg(feature = "feagi-agent")]
pub async fn reconcile_device_registrations_for_agent(
    state: &ApiState,
    identity: &feagi_agent::server::AgentIdentityKey,
    label: &str,
    device_registrations: &serde_json::Value,
) -> Result<RegistrationOutcome, RegistrationRefusal> {
    let owner = identity
        .uuid()
        .map(|uuid| (uuid.to_string(), label.to_string()));
    // The id the agent is connected under: areas it feeds or reads itself never block it.
    let requester: Option<String> = state.agent_handler.as_ref().and_then(|handler| {
        handler
            .lock()
            .ok()
            .and_then(|guard| guard.get_identity_session_ids().get(identity).cloned())
    });
    reconcile_checked(
        state,
        device_registrations,
        owner,
        true,
        requester.as_deref(),
    )
    .await
}

/// Re-apply every connected session's device registrations through its own identity, as done
/// after a genome load: a UUID agent keeps its IO plate and a legacy agent never stamps one.
/// A refused session is skipped (its areas stay as the genome has them) and logged.
#[cfg(feature = "feagi-agent")]
pub async fn reapply_device_registrations_for_connected_agents(state: &ApiState) {
    let Some(handler) = &state.agent_handler else {
        return;
    };
    // Local (declared) blobs are the allocator input; the stored ones carry assigned indexes.
    let sessions: Vec<(
        feagi_io::AgentID,
        feagi_agent::server::AgentIdentityKey,
        String,
        serde_json::Value,
    )> = {
        let mut guard = handler.lock().unwrap();
        let ids: Vec<(feagi_io::AgentID, String)> = guard
            .get_all_registered_agents()
            .iter()
            .map(|(sid, (descriptor, _))| (*sid, descriptor.agent_name().to_string()))
            .collect();
        ids.into_iter()
            .filter_map(|(sid, label)| {
                let regs = guard.declared_registrations_for_session(sid)?.clone();
                let identity = guard.reconcile_identity_for_session(sid)?;
                Some((sid, identity, label, regs))
            })
            .collect()
    };
    for (session_id, identity, label, device_regs) in sessions {
        match reconcile_device_registrations_for_agent(state, &identity, &label, &device_regs).await
        {
            Ok(outcome) => {
                // Same assignments as before (the plate keeps them): the stored blobs are
                // rewritten again and a confirmed session stays confirmed.
                let (assigned, assignments) = assigned_registrations(&device_regs, &outcome);
                handler.lock().unwrap().record_reconcile_success(
                    session_id,
                    assigned,
                    &assignments,
                );
            }
            Err(refusal) => {
                // Registration never resizes areas and never takes another agent's areas:
                // leave this agent's areas as the genome has them.
                warn!(
                    "[API] Skipping device-registration reconcile after genome load for '{}': {} area(s) on another agent's IO plate, {} area(s) differ from the declared dimensions",
                    label,
                    refusal.clashes.len(),
                    refusal.dimension_conflicts.len()
                );
            }
        }
    }
}

/// The `io_index_key` of every `(direction, unit, local index)` a registration declares.
/// Used to pick, from a plate's whole index map, the entries of the units one configuration
/// declared.
pub fn declared_io_index_keys(device_registrations: &Value) -> std::collections::BTreeSet<String> {
    declared_unit_entries(device_registrations)
        .into_iter()
        .map(|(is_input, unit_key, local, _)| {
            feagi_structures::genomic::io_plates::io_index_key(is_input, &unit_key, local)
        })
        .collect()
}

/// Every `(direction, unit, local index)` a registration declares, with the single-entry
/// registration that derives its areas.
fn declared_unit_entries(device_registrations: &Value) -> Vec<(bool, String, u16, Value)> {
    let mut out = Vec::new();
    for (field, is_input) in [
        ("input_units_and_encoder_properties", true),
        ("output_units_and_decoder_properties", false),
    ] {
        let Some(units) = device_registrations.get(field).and_then(|v| v.as_object()) else {
            continue;
        };
        for (unit_key, defs) in units {
            let Some(defs) = defs.as_array() else {
                continue;
            };
            for entry in defs {
                let Some(local) = entry
                    .as_array()
                    .and_then(|pair| pair.first())
                    .and_then(|def| def.get("cortical_unit_index"))
                    .and_then(|v| v.as_u64())
                    .and_then(|v| u16::try_from(v).ok())
                else {
                    continue;
                };
                let single = serde_json::json!({
                    field: { unit_key.clone(): [entry.clone()] }
                });
                out.push((is_input, unit_key.clone(), local, single));
            }
        }
    }
    out
}

/// Key of the motor unit a servo sensor's `motor_servo_group_id` refers to (the grouped servo
/// strips sit beside the positional servo with that unit index).
const SERVO_GROUP_MOTOR_UNIT_KEY: &str = "PositionalServo";

/// Sensor and motor unit keys a feedback registration ties together. Must stay in step with
/// `FeedBackRegistration::get_sensor_motor_cortical_units` in feagi-sensorimotor (a test
/// compares them).
pub fn feedback_unit_keys(variant: &str) -> Option<(&'static str, &'static str)> {
    match variant {
        "SegmentedVisionWithGaze" => Some(("SegmentedVision", "Gaze")),
        "SegmentedVisionWithImageFiltering" => Some(("SegmentedVision", "DynamicImageProcessing")),
        "VisionWithImageFiltering" => Some(("Vision", "DynamicImageProcessing")),
        _ => None,
    }
}

/// The registration with every unit index it holds replaced by the index assigned on the plate
/// (`index_map`, keyed by `io_index_key`). Entries without an assignment are kept.
///
/// Fields rewritten:
/// 1. `cortical_unit_index` of every unit in `input_units_and_encoder_properties` and
///    `output_units_and_decoder_properties`;
/// 2. `motor_servo_group_id` in every channel's `device_properties` of a `Servo` input unit
///    (a reference to the `PositionalServo` output unit with that unit index);
/// 3. `sensor_unit_index` and `motor_unit_index` of every entry of
///    `feedbacks.registered_feedbacks` (the unit types come from the feedback variant).
pub fn remap_registration_indexes(
    device_registrations: &Value,
    index_map: &BTreeMap<String, u16>,
) -> Value {
    let mut out = device_registrations.clone();
    for (field, is_input) in [
        ("input_units_and_encoder_properties", true),
        ("output_units_and_decoder_properties", false),
    ] {
        let Some(units) = out.get_mut(field).and_then(|v| v.as_object_mut()) else {
            continue;
        };
        for (unit_key, defs) in units.iter_mut() {
            let Some(defs) = defs.as_array_mut() else {
                continue;
            };
            for entry in defs {
                let Some(def) = entry.as_array_mut().and_then(|pair| pair.first_mut()) else {
                    continue;
                };
                let Some(local) = def
                    .get("cortical_unit_index")
                    .and_then(|v| v.as_u64())
                    .and_then(|v| u16::try_from(v).ok())
                else {
                    continue;
                };
                if let Some(assigned) = index_map.get(&io_index_key(is_input, unit_key, local)) {
                    def["cortical_unit_index"] = serde_json::json!(*assigned);
                }
            }
        }
    }
    remap_servo_group_references(&mut out, index_map);
    remap_feedback_references(&mut out, index_map);
    out
}

/// Field 2 of [`remap_registration_indexes`].
fn remap_servo_group_references(out: &mut Value, index_map: &BTreeMap<String, u16>) {
    let Some(defs) = out
        .get_mut("input_units_and_encoder_properties")
        .and_then(|v| v.get_mut("Servo"))
        .and_then(|v| v.as_array_mut())
    else {
        return;
    };
    for entry in defs {
        let Some(def) = entry.as_array_mut().and_then(|pair| pair.first_mut()) else {
            continue;
        };
        let Some(channels) = def
            .get_mut("device_grouping")
            .and_then(|v| v.as_array_mut())
        else {
            continue;
        };
        for channel in channels {
            let Some(props) = channel.get_mut("device_properties") else {
                continue;
            };
            let Some(group) = props
                .get("motor_servo_group_id")
                .and_then(|v| v.as_u64())
                .and_then(|v| u16::try_from(v).ok())
            else {
                continue;
            };
            if let Some(assigned) =
                index_map.get(&io_index_key(false, SERVO_GROUP_MOTOR_UNIT_KEY, group))
            {
                props["motor_servo_group_id"] = serde_json::json!(*assigned);
            }
        }
    }
}

/// Field 3 of [`remap_registration_indexes`].
fn remap_feedback_references(out: &mut Value, index_map: &BTreeMap<String, u16>) {
    let Some(feedbacks) = out
        .get_mut("feedbacks")
        .and_then(|v| v.get_mut("registered_feedbacks"))
        .and_then(|v| v.as_array_mut())
    else {
        return;
    };
    for entry in feedbacks {
        let Some(pair) = entry.as_array_mut() else {
            continue;
        };
        let Some((sensor_key, motor_key)) = pair
            .get(1)
            .and_then(|v| v.as_object())
            .and_then(|variant| variant.keys().next())
            .and_then(|name| feedback_unit_keys(name))
        else {
            continue;
        };
        let Some(targets) = pair.first_mut() else {
            continue;
        };
        for (field, is_input, unit_key) in [
            ("sensor_unit_index", true, sensor_key),
            ("motor_unit_index", false, motor_key),
        ] {
            let Some(local) = targets
                .get(field)
                .and_then(|v| v.as_u64())
                .and_then(|v| u16::try_from(v).ok())
            else {
                continue;
            };
            if let Some(assigned) = index_map.get(&io_index_key(is_input, unit_key, local)) {
                targets[field] = serde_json::json!(*assigned);
            }
        }
    }
}

/// What a reconciled session's registrations hold once the allocation is applied: the
/// registration rewritten to assigned indexes and the assignment list of the units the
/// registration declared. One function for every call site (queued pass, auto-create pass,
/// genome reload).
#[cfg(feature = "feagi-agent")]
pub fn assigned_registrations(
    declared: &Value,
    outcome: &RegistrationOutcome,
) -> (
    Value,
    Vec<
        feagi_agent::command_and_control::agent_embodiment_configuration_message::IoIndexAssignment,
    >,
) {
    use feagi_agent::command_and_control::agent_embodiment_configuration_message::IoIndexAssignment;
    let assigned = remap_registration_indexes(declared, &outcome.index_map);
    let assignments =
        IoIndexAssignment::from_index_map(&outcome.index_map, &declared_io_index_keys(declared));
    (assigned, assignments)
}

/// Where a UUID agent's new areas go: the plate anchor, and each unit's ordinal on the plate
/// (entries that were already on the plate first, by assigned index, then new ones in order).
fn plate_placement(
    anchor: [i32; 3],
    persisted: &BTreeMap<String, u16>,
    declared: &[DeclaredIoUnit],
    index_map: &BTreeMap<String, u16>,
) -> PlatePlacement {
    let mut by_unit: HashMap<(bool, String), (Vec<u16>, Vec<u16>)> = HashMap::new();
    for (key, assigned) in persisted {
        if let Some((is_input, unit, _)) = parse_io_index_key(key) {
            by_unit
                .entry((is_input, unit.to_string()))
                .or_default()
                .0
                .push(*assigned);
        }
    }
    let mut sorted: Vec<&DeclaredIoUnit> = declared.iter().collect();
    sorted.sort_by_key(|u| u.local_index);
    for unit in sorted {
        let key = unit.key();
        if persisted.contains_key(&key) {
            continue;
        }
        if let Some(assigned) = index_map.get(&key) {
            by_unit
                .entry((unit.is_input, unit.unit_key.clone()))
                .or_default()
                .1
                .push(*assigned);
        }
    }
    let mut ordinals = HashMap::new();
    for ((is_input, unit), (mut old, new)) in by_unit {
        old.sort_unstable();
        for (n, assigned) in old.into_iter().chain(new).enumerate() {
            ordinals.insert((is_input, unit.clone(), assigned), n as u16);
        }
    }
    PlatePlacement { anchor, ordinals }
}

async fn reconcile_checked(
    state: &ApiState,
    device_registrations: &serde_json::Value,
    owner: Option<(String, String)>,
    include_dimension_conflicts: bool,
    requester: Option<&str>,
) -> Result<RegistrationOutcome, RegistrationRefusal> {
    let connectome_service = state.connectome_service.as_ref();
    let mut refusal = RegistrationRefusal::default();

    // UUID agent: every agent gets its own IO areas. Decide the unit index of each declared
    // unit on its plate first (nothing written), then work on the registration with the
    // assigned indexes.
    let mut remapped: Option<Value> = None;
    let mut placement_inputs: Option<PlacementInputs> = None;
    let mut index_map: BTreeMap<String, u16> = BTreeMap::new();
    let mut notices: Vec<String> = Vec::new();
    if let Some((uuid, _)) = &owner {
        let own_plate = connectome_service
            .get_io_plate_for_owner(uuid)
            .await
            .ok()
            .flatten();
        let persisted = own_plate
            .as_ref()
            .map(|p| p.index_map.clone())
            .unwrap_or_default();
        let mut declared: Vec<DeclaredIoUnit> = Vec::new();
        for (is_input, unit_key, local_index, single) in declared_unit_entries(device_registrations)
        {
            let sub_areas: Vec<DeclaredIoSubArea> = diff_device_registrations(state, &single)
                .await
                .iter()
                .filter_map(|d| {
                    Some(DeclaredIoSubArea {
                        cortical_id: CorticalID::try_from_base_64(&d.cortical_id).ok()?,
                        dimensions: (
                            d.declared_dimensions[0],
                            d.declared_dimensions[1],
                            d.declared_dimensions[2],
                        ),
                    })
                })
                .collect();
            if !sub_areas.is_empty() {
                declared.push(DeclaredIoUnit {
                    is_input,
                    unit_key,
                    local_index,
                    sub_areas,
                });
            }
        }
        let on_plate: HashSet<String> = connectome_service
            .list_io_plates()
            .await
            .unwrap_or_default()
            .into_iter()
            .flat_map(|p| p.area_ids)
            .collect();
        let in_use = connected_agents_using_areas(state, requester);
        let existing: Vec<ExistingIoArea> = connectome_service
            .list_cortical_areas()
            .await
            .unwrap_or_default()
            .iter()
            .filter_map(|a| {
                let id = CorticalID::try_from_base_64(&a.cortical_id).ok()?;
                matches!(id.as_bytes()[0], b'i' | b'o').then(|| ExistingIoArea {
                    cortical_id: id,
                    dimensions: a.dimensions,
                    on_plate: on_plate.contains(&a.cortical_id),
                    in_use: in_use.contains_key(&a.cortical_id),
                })
            })
            .collect();
        match allocate_unit_indexes(&persisted, &declared, &existing) {
            Ok(allocation) => {
                remapped = Some(remap_registration_indexes(
                    device_registrations,
                    &allocation.index_map,
                ));
                placement_inputs = Some((
                    own_plate.as_ref().map(|p| p.anchor),
                    persisted.clone(),
                    declared,
                ));
                index_map = allocation.index_map;
                notices = allocation.notices;
            }
            Err(IndexAllocationError::NoFreeIndex { unit_key, is_input }) => {
                refusal.exhausted.push(IoIndexExhausted {
                    direction: if is_input { "input" } else { "output" }.to_string(),
                    unit: unit_key,
                    max_index: MAX_IO_UNIT_INDEX,
                });
                return Err(refusal);
            }
        }
    }
    let effective_registrations: &Value = remapped.as_ref().unwrap_or(device_registrations);

    let diffs = diff_device_registrations(state, effective_registrations).await;
    for diff in &diffs {
        if diff.live_dimensions.is_none() {
            continue; // R-a: missing, will be created and assigned.
        }
        match connectome_service
            .get_io_plate_for_area(&diff.cortical_id)
            .await
        {
            Ok(Some(plate)) => {
                let mine = owner
                    .as_ref()
                    .is_some_and(|(uuid, _)| *uuid == plate.owner_agent_uuid);
                if !mine {
                    refusal.clashes.push(IoPlateClash {
                        cortical_id: diff.cortical_id.clone(),
                        name: diff.name.clone(),
                        owner_agent_uuid: plate.owner_agent_uuid.clone(),
                        owner_label: plate.label.clone(),
                        plate_id: plate.plate_id.clone(),
                    });
                }
            }
            Ok(None) => {}
            Err(e) => warn!(
                "[API] Could not read the IO plate of area '{}' during registration: {}",
                diff.cortical_id, e
            ),
        }
    }
    if include_dimension_conflicts {
        let enabled = matches!(
            load_config(None, None),
            Ok(config) if config.agent.auto_create_missing_cortical_areas
        );
        if enabled {
            refusal.dimension_conflicts = diffs
                .iter()
                .filter(|d| is_dimension_conflict(d))
                .cloned()
                .collect();
        }
    }
    if !refusal.clashes.is_empty() || !refusal.dimension_conflicts.is_empty() {
        return Err(refusal);
    }

    // A UUID agent's new areas are placed relative to its plate. A first registration creates the
    // plate (empty) now, so its anchor is the next free slot before this agent's areas exist.
    let mut placement: Option<PlatePlacement> = None;
    if let (Some((uuid, label)), Some((anchor, persisted, declared))) = (&owner, placement_inputs) {
        let anchor = match anchor {
            Some(anchor) => Some(anchor),
            None => {
                let created = with_change_context(
                    ChangeContext {
                        source: ChangeSource::DeviceRegistration,
                        ..current_change_context()
                    },
                    connectome_service.assign_io_areas(uuid, label, Vec::new()),
                )
                .await;
                match created {
                    Ok(_) => connectome_service
                        .get_io_plate_for_owner(uuid)
                        .await
                        .ok()
                        .flatten()
                        .map(|p| p.anchor),
                    Err(e) => {
                        warn!(
                            "[API] Could not create the IO plate before placing areas: {}",
                            e
                        );
                        None
                    }
                }
            }
        };
        placement = anchor.map(|anchor| plate_placement(anchor, &persisted, &declared, &index_map));
    }

    // Changes made here are machine-local: tag them so consumers that share genome
    // edits between instances can keep them local. Inherit the caller's attribution.
    let context = ChangeContext {
        source: ChangeSource::DeviceRegistration,
        ..current_change_context()
    };
    with_change_context(
        context,
        reconcile_device_registrations(
            state,
            effective_registrations,
            RegistrationPass::Apply,
            placement.as_ref(),
        ),
    )
    .await;

    let mut outcome = RegistrationOutcome::default();
    for diff in &diffs {
        if connectome_service
            .get_cortical_area(&diff.cortical_id)
            .await
            .is_ok()
        {
            outcome.area_ids.push(diff.cortical_id.clone());
        }
    }
    if let Some((uuid, label)) = owner {
        if !outcome.area_ids.is_empty() {
            let assign = with_change_context(
                ChangeContext {
                    source: ChangeSource::DeviceRegistration,
                    ..current_change_context()
                },
                connectome_service.assign_io_areas(&uuid, &label, outcome.area_ids.clone()),
            )
            .await;
            match assign {
                Ok(plate_id) => {
                    outcome.plate_id = Some(plate_id);
                    if !index_map.is_empty() {
                        let saved = with_change_context(
                            ChangeContext {
                                source: ChangeSource::DeviceRegistration,
                                ..current_change_context()
                            },
                            connectome_service.set_io_plate_index_map(&uuid, index_map.clone()),
                        )
                        .await;
                        if let Err(e) = saved {
                            warn!("[API] Could not save the IO plate index map: {}", e);
                        }
                    }
                }
                Err(e) => warn!(
                    "[API] Could not assign registered IO areas to a plate: {}",
                    e
                ),
            }
        }
    }
    outcome.index_map = index_map;
    outcome.notices = notices;
    Ok(outcome)
}

async fn reconcile_device_registrations(
    state: &ApiState,
    device_registrations: &serde_json::Value,
    mut pass: RegistrationPass<'_>,
    placement: Option<&PlatePlacement>,
) {
    if matches!(pass, RegistrationPass::Apply) {
        let config = match load_config(None, None) {
            Ok(config) => config,
            Err(e) => {
                warn!(
                    "⚠️ [API] Failed to load FEAGI configuration for auto-create: {}",
                    e
                );
                return;
            }
        };

        if !config.agent.auto_create_missing_cortical_areas {
            return;
        }
    }

    let connectome_service = state.connectome_service.as_ref();
    let genome_service = state.genome_service.as_ref();

    // Get root region ID so auto-created OPU/IPU areas appear in root (fixes power area disappearing in BV)
    let root_region_id = connectome_service.get_root_region_id().await.ok().flatten();
    let existing_segmented_vision_yz_by_subunit = connectome_service
        .list_cortical_areas()
        .await
        .ok()
        .and_then(|areas| {
            let mut grouped_yz_by_group: HashMap<u16, HashMap<u8, (i32, i32)>> = HashMap::new();

            for area in areas {
                let Ok(cortical_id) = CorticalID::try_from_base_64(&area.cortical_id) else {
                    continue;
                };
                let bytes = cortical_id.as_bytes();
                if bytes[0] != b'i' || &bytes[1..4] != b"svi" {
                    continue;
                }
                let subunit_index = *cortical_id.io_cortical_sub_unit_index();
                let group_index = *cortical_id.io_cortical_unit_index();
                grouped_yz_by_group
                    .entry(group_index)
                    .or_default()
                    .insert(subunit_index, (area.position.1, area.position.2));
            }

            // Deterministically pick one existing segmented-vision group as alignment anchor:
            // prefer the group with most subunits; ties resolved by lower group index.
            let selected_group = grouped_yz_by_group
                .iter()
                .max_by(|(group_a, map_a), (group_b, map_b)| {
                    map_a
                        .len()
                        .cmp(&map_b.len())
                        .then_with(|| group_b.cmp(group_a))
                })
                .map(|(group_index, _)| *group_index)?;
            let selected_map = grouped_yz_by_group.remove(&selected_group)?;
            if selected_map.len()
                == SensoryCorticalUnit::SegmentedVision.get_number_cortical_areas()
            {
                Some(selected_map)
            } else {
                None
            }
        });

    let output_units = device_registrations
        .get("output_units_and_decoder_properties")
        .and_then(|v| v.as_object());
    let input_units = device_registrations
        .get("input_units_and_encoder_properties")
        .and_then(|v| v.as_object());
    if output_units.is_none() && input_units.is_none() {
        return;
    }

    // For each (limb / motor_servo_group_id, PositionalServo sub-unit): resolved OPU
    // min-corner position (matches grouped Servo motor_servo_group_id + jointpos/jointvel → sub 0/1).
    let mut positional_servo_subarea_world_position: HashMap<(u16, u8), (i32, i32, i32)> =
        HashMap::new();

    // Build creation params for missing OPU areas based on default topologies.
    let mut to_create: Vec<CreateCorticalAreaParams> = Vec::new();

    if let Some(output_units) = output_units {
        for (motor_unit_key, unit_defs) in output_units {
            // MotorCorticalUnit is serde-deserializable from its string representation.
            let motor_unit: MotorCorticalUnit = match serde_json::from_value::<MotorCorticalUnit>(
                serde_json::Value::String(motor_unit_key.clone()),
            ) {
                Ok(v) => v,
                Err(e) => {
                    warn!(
                    "⚠️ [API] Unable to parse MotorCorticalUnit key '{}' from device_registrations: {}",
                    motor_unit_key, e
                );
                    continue;
                }
            };

            let Some(unit_defs_arr) = unit_defs.as_array() else {
                continue;
            };

            for entry in unit_defs_arr {
                // Expected shape: [<unit_definition>, <decoder_properties>]
                let Some(pair) = entry.as_array() else {
                    continue;
                };
                let Some(unit_def) = pair.first() else {
                    continue;
                };
                let decoder_properties = pair.get(1);
                let Some(group_u64) = unit_def.get("cortical_unit_index").and_then(|v| v.as_u64())
                else {
                    continue;
                };
                let group_u16: u16 = match group_u64.try_into() {
                    Ok(v) => v,
                    Err(_) => continue,
                };
                let group: CorticalUnitIndex = group_u16.into();

                let device_count =
                    motor_registration_device_count(motor_unit, unit_def, decoder_properties);
                if device_count == 0 {
                    warn!(
                    "⚠️ [API] device_grouping is empty for motor unit '{}' group {}; skipping auto-create",
                    motor_unit_key, group_u16
                );
                    continue;
                }

                let config_map = match build_io_config_map_from_unit_def(unit_def) {
                    Ok(map) => map,
                    Err(e) => {
                        warn!(
                            "⚠️ [API] Failed to build motor IO config map from registration for '{}' group {}: {}",
                            motor_unit_key, group_u16, e
                        );
                        continue;
                    }
                };
                let frame_handling = config_map
                    .get("frame_change_handling")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let topology = motor_unit.get_unit_default_topology();

                let cortical_ids = match motor_unit
                    .get_cortical_id_vector_from_index_and_serde_io_configuration_flags(
                        group, config_map,
                    ) {
                    Ok(ids) => ids,
                    Err(e) => {
                        warn!(
                            "⚠️ [API] Failed to derive motor cortical IDs for '{}' group {}: {}",
                            motor_unit_key, group_u16, e
                        );
                        continue;
                    }
                };

                // Precompute dimensions and positions for all sub-areas in this
                // motor unit/group. Placement is the shared per-unit rule
                // (`unit_placement`); pointer units then override with their own rule.
                let mut expected_dimensions_by_sub: Vec<Option<(usize, usize, usize)>> =
                    vec![None; cortical_ids.len()];
                let mut sub_templates: Vec<Option<SubAreaTemplate>> =
                    vec![None; cortical_ids.len()];
                let mut sub_widths: Vec<i32> = vec![1; cortical_ids.len()];
                for i in 0..cortical_ids.len() {
                    let sub_index = CorticalSubUnitIndex::from(i as u8);
                    let Some(unit_topology) = topology.get(&sub_index) else {
                        continue;
                    };
                    let (per_channel_width, per_channel_height, per_channel_depth) =
                        registered_motor_area_dimensions(
                            motor_unit,
                            i,
                            unit_topology,
                            decoder_properties,
                            frame_handling.as_deref(),
                        );
                    let expected_dimensions = (
                        (per_channel_width * device_count).max(1),
                        per_channel_height,
                        per_channel_depth,
                    );
                    expected_dimensions_by_sub[i] = Some(expected_dimensions);
                    sub_widths[i] = expected_dimensions.0 as i32;
                    sub_templates[i] = Some(SubAreaTemplate {
                        position: unit_topology.relative_position,
                        height: unit_topology.channel_dimensions_default[1] as i32,
                    });
                }
                let (stack_index, anchor) = match placement {
                    Some(p) => (p.stack_index(false, motor_unit_key, group_u16), p.anchor),
                    None => (group_u16, [0; 3]),
                };
                let shared_positions =
                    unit_sub_area_positions(stack_index, &sub_templates, &sub_widths, true);
                let mut expected_position_by_sub: Vec<Option<(i32, i32, i32)>> =
                    vec![None; cortical_ids.len()];
                for i in 0..cortical_ids.len() {
                    let sub_index = CorticalSubUnitIndex::from(i as u8);
                    let (Some(unit_topology), Some(shared)) =
                        (topology.get(&sub_index), shared_positions[i])
                    else {
                        continue;
                    };
                    expected_position_by_sub[i] = Some(offset_position(
                        if motor_unit == MotorCorticalUnit::SpatialPointer {
                            spatial_pointer_world_position(
                                unit_topology.relative_position,
                                frame_handling.as_deref(),
                                spatial_pointer_decoder_width(decoder_properties),
                            )
                        } else if motor_unit == MotorCorticalUnit::AngularPointer {
                            angular_pointer_world_position(
                                unit_topology.relative_position,
                                frame_handling.as_deref(),
                            )
                        } else {
                            shared
                        },
                        anchor,
                    ));
                }

                if motor_unit == MotorCorticalUnit::PositionalServo {
                    for (sub_i, pos_opt) in expected_position_by_sub.iter().enumerate() {
                        if let Some(pos) = *pos_opt {
                            positional_servo_subarea_world_position
                                .insert((group_u16, sub_i as u8), pos);
                        }
                    }
                }

                for (i, cortical_id) in cortical_ids.iter().enumerate() {
                    let cortical_id_b64 = cortical_id.as_base_64();
                    let legacy_default_name =
                        build_friendly_unit_name(motor_unit.get_friendly_name(), group_u16, i);
                    let registration_default_name = build_motor_registration_default_name(
                        motor_unit,
                        group_u16,
                        i,
                        frame_handling.as_deref(),
                        spatial_pointer_decoder_width(decoder_properties),
                    );
                    let resolved_base_name = resolve_registration_name_with_placeholders(
                        unit_def,
                        &registration_default_name,
                        motor_unit == MotorCorticalUnit::SpatialPointer
                            || motor_unit == MotorCorticalUnit::AngularPointer,
                    );
                    let resolved_name =
                        if motor_unit == MotorCorticalUnit::PositionalServo && i == 2 {
                            match non_empty_string(unit_def.get("friendly_name")) {
                                Some(name) => format!("{name} Speed"),
                                None => "Positional Servo Speed".to_string(),
                            }
                        } else if resolved_base_name == registration_default_name
                            || cortical_ids.len() == 1
                        {
                            resolved_base_name.clone()
                        } else {
                            format!("{}-{}", resolved_base_name, i)
                        };
                    // Types with per-area display names: "<label> (<area>)" or
                    // "<type> (<area>) Unit <n>" so units are told apart.
                    let resolved_name = motor_unit
                        .build_sub_unit_area_name(
                            registration_unit_label(unit_def).as_deref(),
                            i,
                            group_u16,
                        )
                        .unwrap_or(resolved_name);
                    let exists = match connectome_service
                        .cortical_area_exists(&cortical_id_b64)
                        .await
                    {
                        Ok(v) => v,
                        Err(e) => {
                            warn!(
                                "⚠️ [API] Failed to check cortical area existence for '{}': {}",
                                cortical_id_b64, e
                            );
                            continue;
                        }
                    };

                    let sub_index = CorticalSubUnitIndex::from(i as u8);
                    let unit_topology = match topology.get(&sub_index) {
                        Some(t) => t,
                        None => {
                            warn!(
                                "⚠️ [API] Missing unit topology for motor unit '{}' subunit {}; skipping",
                                motor_unit_key, i
                            );
                            continue;
                        }
                    };
                    let expected_position = match expected_position_by_sub.get(i).and_then(|v| *v) {
                        Some(pos) => pos,
                        None => {
                            warn!(
                                "⚠️ [API] Missing precomputed motor position for '{}' subunit {}; skipping",
                                motor_unit_key, i
                            );
                            continue;
                        }
                    };
                    let expected_dimensions = match expected_dimensions_by_sub
                        .get(i)
                        .and_then(|v| *v)
                    {
                        Some(dims) => dims,
                        None => {
                            warn!(
                                "⚠️ [API] Missing precomputed motor dimensions for '{}' subunit {}; skipping",
                                motor_unit_key, i
                            );
                            continue;
                        }
                    };

                    if let RegistrationPass::Collect(out) = &mut pass {
                        out.push(
                            build_registration_area_diff(
                                connectome_service,
                                &cortical_id_b64,
                                &resolved_name,
                                "opu",
                                expected_dimensions,
                                device_count,
                                exists,
                            )
                            .await,
                        );
                        continue;
                    }

                    if exists {
                        // Area exists: reconcile structural properties from registrations.
                        // Preserve user-defined layout by not mutating existing position.
                        // If a genome was loaded with wrong dimensions (e.g. 1 channel per limb),
                        // update to the correct channel count from device_grouping.
                        let current =
                            match connectome_service.get_cortical_area(&cortical_id_b64).await {
                                Ok(v) => v,
                                Err(e) => {
                                    warn!(
                                        "⚠️ [API] Failed to fetch existing cortical area '{}': {}",
                                        cortical_id_b64, e
                                    );
                                    continue;
                                }
                            };

                        let current_dev_count = current
                            .properties
                            .get("dev_count")
                            .and_then(|v| v.as_u64())
                            .map(|u| u as usize)
                            .or(current.dev_count);
                        if current.dimensions != expected_dimensions {
                            // Registration never resizes an existing area; the pre-check
                            // reports this as a conflict, so only a concurrent edit lands here.
                            warn!(
                                "[API] Area '{}' ({}) changed size during registration (live {:?}, declared {:?}); left untouched",
                                current.name, cortical_id_b64, current.dimensions, expected_dimensions
                            );
                            continue;
                        }
                        let expected_per_device =
                            registration_per_device_dimensions(expected_dimensions, device_count);
                        let dev_count_mismatch = current_dev_count != Some(device_count);
                        let per_device_mismatch =
                            current.cortical_dimensions_per_device != Some(expected_per_device);

                        if dev_count_mismatch || per_device_mismatch {
                            let changes =
                                registration_dimension_changes(expected_dimensions, device_count);
                            if let Err(e) = genome_service
                                .update_cortical_area(&cortical_id_b64, changes)
                                .await
                            {
                                warn!(
                                    "⚠️ [API] Failed to update cortical area '{}' dimensions/dev_count: {}",
                                    cortical_id_b64, e
                                );
                            } else {
                                info!(
                                    "[API] Updated cortical area '{}' to {} channels (dimensions {:?})",
                                    cortical_id_b64, device_count, expected_dimensions
                                );
                            }
                        }

                        // Auto-rename if current name is placeholder (== cortical_id).
                        if should_auto_rename_motor(
                            &current.name,
                            &cortical_id_b64,
                            &legacy_default_name,
                            &resolved_name,
                        ) {
                            let desired_name = resolved_name.clone();
                            let mut changes: HashMap<String, serde_json::Value> = HashMap::new();
                            changes.insert(
                                "name".to_string(),
                                serde_json::Value::String(desired_name),
                            );
                            if let Err(e) = genome_service
                                .update_cortical_area(&cortical_id_b64, changes)
                                .await
                            {
                                warn!(
                                    "⚠️ [API] Failed to auto-rename existing motor cortical area '{}': {}",
                                    cortical_id_b64, e
                                );
                            }
                        }
                        continue;
                    }

                    let friendly_name = resolved_name;
                    let (per_channel_width, per_channel_height, per_channel_depth) =
                        registered_motor_area_dimensions(
                            motor_unit,
                            i,
                            unit_topology,
                            decoder_properties,
                            frame_handling.as_deref(),
                        );
                    let dimensions = expected_dimensions;
                    let per_device_dims =
                        (per_channel_width, per_channel_height, per_channel_depth);
                    let position = expected_position;

                    let mut properties = HashMap::new();
                    properties.insert(
                        "dev_count".to_string(),
                        serde_json::Value::Number(serde_json::Number::from(device_count)),
                    );
                    properties.insert(
                        "cortical_dimensions_per_device".to_string(),
                        serde_json::json!([
                            per_device_dims.0,
                            per_device_dims.1,
                            per_device_dims.2
                        ]),
                    );
                    if let Some(unit_name) = non_empty_string(unit_def.get("friendly_name")) {
                        properties.insert(
                            "registration_unit_friendly_name".to_string(),
                            serde_json::Value::String(unit_name),
                        );
                    }
                    if let Some(bundle_id) = first_grouping_property(unit_def, "bundle_id") {
                        properties.insert(
                            "registration_bundle_id".to_string(),
                            serde_json::Value::String(bundle_id),
                        );
                    }
                    if let Some(bundle_type) = first_grouping_property(unit_def, "bundle_type") {
                        properties.insert(
                            "registration_bundle_type".to_string(),
                            serde_json::Value::String(bundle_type),
                        );
                    }
                    if let Some(ref rid) = root_region_id {
                        properties.insert(
                            "parent_region_id".to_string(),
                            serde_json::Value::String(rid.clone()),
                        );
                    }
                    // Creation default only. An existing area keeps the value stored
                    // on it, including off.
                    properties.insert(
                        "mp_driven_psp".to_string(),
                        serde_json::json!(motor_unit.get_default_mp_driven_psp()),
                    );

                    to_create.push(CreateCorticalAreaParams {
                        cortical_id: cortical_id_b64.clone(),
                        name: friendly_name,
                        dimensions,
                        position,
                        area_type: "motor".to_string(),
                        visible: None,
                        sub_group: None,
                        neurons_per_voxel: None,
                        postsynaptic_current: None,
                        plasticity_constant: None,
                        degeneration: None,
                        psp_uniform_distribution: None,
                        firing_threshold_increment: None,
                        firing_threshold_limit: None,
                        consecutive_fire_count: motor_unit.get_default_consecutive_fire_count(),
                        snooze_period: None,
                        refractory_period: None,
                        leak_coefficient: None,
                        leak_variability: None,
                        neuron_constant_leak: None,
                        burst_engine_active: None,
                        properties: Some(properties),
                    });
                }
            }
        }
    }

    // Build creation params for missing IPU areas based on default topologies.
    if let Some(input_units) = input_units {
        for (sensory_unit_key, unit_defs) in input_units {
            let sensory_unit: SensoryCorticalUnit = match serde_json::from_value::<
                SensoryCorticalUnit,
            >(serde_json::Value::String(
                sensory_unit_key.clone(),
            )) {
                Ok(v) => v,
                Err(e) => {
                    warn!(
                            "⚠️ [API] Unable to parse SensoryCorticalUnit key '{}' from device_registrations: {}",
                            sensory_unit_key, e
                        );
                    continue;
                }
            };

            let Some(unit_defs_arr) = unit_defs.as_array() else {
                continue;
            };

            for entry in unit_defs_arr {
                // Expected shape: [<unit_definition>, <encoder_properties>]
                let Some(pair) = entry.as_array() else {
                    continue;
                };
                let Some(unit_def) = pair.first() else {
                    continue;
                };
                let encoder_properties = pair.get(1);
                let Some(group_u64) = unit_def.get("cortical_unit_index").and_then(|v| v.as_u64())
                else {
                    continue;
                };
                let group_u16: u16 = match group_u64.try_into() {
                    Ok(v) => v,
                    Err(_) => continue,
                };
                let group: CorticalUnitIndex = group_u16.into();

                let device_count = unit_def
                    .get("device_grouping")
                    .and_then(|v| v.as_array())
                    .map(|a| a.len())
                    .unwrap_or(0);
                if device_count == 0 {
                    warn!(
                        "⚠️ [API] device_grouping is empty for sensory unit '{}' group {}; skipping auto-create for this entry (SmartIMU/vision/IR need non-empty grouping from connector export)",
                        sensory_unit_key, group_u16
                    );
                    continue;
                }

                let config_map = match build_io_config_map_from_unit_def(unit_def) {
                    Ok(map) => map,
                    Err(e) => {
                        warn!(
                            "⚠️ [API] Failed to build sensory IO config map from registration for '{}' group {}: {}",
                            sensory_unit_key, group_u16, e
                        );
                        continue;
                    }
                };
                let cortical_ids = match sensory_unit
                    .get_cortical_id_vector_from_index_and_serde_io_configuration_flags(
                        group, config_map,
                    ) {
                    Ok(ids) => ids,
                    Err(e) => {
                        warn!(
                            "⚠️ [API] Failed to derive sensory cortical IDs for '{}' group {}: {}",
                            sensory_unit_key, group_u16, e
                        );
                        continue;
                    }
                };
                let topology = sensory_unit.get_unit_default_topology();
                let segmented_group_x_offsets =
                    if sensory_unit == SensoryCorticalUnit::SegmentedVision {
                        // For each segmented-vision group, compute the assembly min/max X bounds based on
                        // template relative positions and effective per-subunit dimensions.
                        let mut bounds_by_group: Vec<(u16, i32, i32)> = Vec::new();
                        for grouped_entry in unit_defs_arr {
                            let Some(grouped_pair) = grouped_entry.as_array() else {
                                continue;
                            };
                            let Some(grouped_def) = grouped_pair.first() else {
                                continue;
                            };
                            let Some(grouped_u64) = grouped_def
                                .get("cortical_unit_index")
                                .and_then(|v| v.as_u64())
                            else {
                                continue;
                            };
                            let Ok(grouped_u16) = u16::try_from(grouped_u64) else {
                                continue;
                            };
                            let grouped_encoder_properties = grouped_pair.get(1);

                            let mut assembly_min_x: Option<i32> = None;
                            let mut assembly_max_x: Option<i32> = None;
                            for (sub_index, unit_topology) in &topology {
                                let sub_idx_usize = sub_index.get() as usize;
                                let dimensions = resolve_sensory_dimensions_from_encoder_properties(
                                    grouped_encoder_properties,
                                    sub_idx_usize,
                                    (
                                        unit_topology.channel_dimensions_default[0] as usize,
                                        unit_topology.channel_dimensions_default[1] as usize,
                                        unit_topology.channel_dimensions_default[2] as usize,
                                    ),
                                );
                                let rel_x = unit_topology.relative_position[0];
                                let right_edge_x = rel_x.saturating_add(dimensions.0 as i32);

                                assembly_min_x = Some(match assembly_min_x {
                                    Some(current) => current.min(rel_x),
                                    None => rel_x,
                                });
                                assembly_max_x = Some(match assembly_max_x {
                                    Some(current) => current.max(right_edge_x),
                                    None => right_edge_x,
                                });
                            }

                            if let (Some(min_x), Some(max_x)) = (assembly_min_x, assembly_max_x) {
                                bounds_by_group.push((grouped_u16, min_x, max_x));
                            }
                        }

                        // Sort by cortical unit index so lower-index segmented assemblies stay left and
                        // higher-index assemblies are shifted to the right with a fixed gap.
                        bounds_by_group.sort_by_key(|(grouped_u16, _, _)| *grouped_u16);

                        let mut offsets: HashMap<u16, i32> = HashMap::new();
                        let mut previous_shifted_max_x: Option<i32> = None;
                        for (grouped_u16, min_x, max_x) in bounds_by_group {
                            let offset_x = if let Some(prev_max_x) = previous_shifted_max_x {
                                prev_max_x + SEGMENTED_VISION_GROUP_X_GAP_VOXELS - min_x
                            } else {
                                0
                            };
                            previous_shifted_max_x = Some(max_x.saturating_add(offset_x));
                            offsets.insert(grouped_u16, offset_x);
                        }
                        offsets
                    } else {
                        HashMap::new()
                    };

                // Shared per-unit placement (`unit_placement`). SegmentedVision units already
                // separate in X (group offsets) and keep their existing Y/Z, so they skip the
                // Y stride.
                let mut sub_templates: Vec<Option<SubAreaTemplate>> =
                    vec![None; cortical_ids.len()];
                let mut sub_widths: Vec<i32> = vec![1; cortical_ids.len()];
                for i in 0..cortical_ids.len() {
                    let Some(unit_topology) = topology.get(&CorticalSubUnitIndex::from(i as u8))
                    else {
                        continue;
                    };
                    let dims = sensory_sub_area_dimensions(
                        sensory_unit,
                        encoder_properties,
                        i,
                        unit_topology,
                        device_count,
                    );
                    sub_widths[i] = dims.0 as i32;
                    sub_templates[i] = Some(SubAreaTemplate {
                        position: unit_topology.relative_position,
                        height: unit_topology.channel_dimensions_default[1] as i32,
                    });
                }
                let (stack_index, anchor) = match placement {
                    Some(p) => (p.stack_index(true, sensory_unit_key, group_u16), p.anchor),
                    None => (group_u16, [0; 3]),
                };
                let shared_positions = unit_sub_area_positions(
                    stack_index,
                    &sub_templates,
                    &sub_widths,
                    sensory_unit != SensoryCorticalUnit::SegmentedVision,
                );

                for (i, cortical_id) in cortical_ids.iter().enumerate() {
                    let cortical_id_b64 = cortical_id.as_base_64();
                    let sub_index = CorticalSubUnitIndex::from(i as u8);
                    let unit_topology = match topology.get(&sub_index) {
                        Some(topology) => topology,
                        None => {
                            warn!(
                                "⚠️ [API] Missing unit topology for sensory unit '{}' subunit {} (agent device_registrations); cannot auto-create/update '{}'",
                                sensory_unit_key, i, cortical_id_b64
                            );
                            continue;
                        }
                    };
                    let expected_dimensions = sensory_sub_area_dimensions(
                        sensory_unit,
                        encoder_properties,
                        i,
                        unit_topology,
                        device_count,
                    );
                    let group_x_offset = *segmented_group_x_offsets.get(&group_u16).unwrap_or(&0);
                    let existing_segmented_yz =
                        if sensory_unit == SensoryCorticalUnit::SegmentedVision {
                            existing_segmented_vision_yz_by_subunit
                                .as_ref()
                                .and_then(|yz_by_subunit| yz_by_subunit.get(&(i as u8)).copied())
                        } else {
                            None
                        };
                    let (shared_x, shared_y, shared_z) = offset_position(
                        shared_positions[i].unwrap_or((
                            unit_topology.relative_position[0],
                            unit_topology.relative_position[1],
                            unit_topology.relative_position[2],
                        )),
                        anchor,
                    );
                    let base_expected_position = (
                        shared_x + group_x_offset,
                        existing_segmented_yz.map(|(y, _)| y).unwrap_or(shared_y),
                        existing_segmented_yz.map(|(_, z)| z).unwrap_or(shared_z),
                    );
                    let mut expected_position = base_expected_position;
                    if sensory_unit == SensoryCorticalUnit::Servo {
                        if let (Some(motor_gid), Some(ref tag)) = (
                            motor_servo_group_id_u8_from_first_channel(unit_def),
                            primary_sensor_tag_first_channel(unit_def),
                        ) {
                            if let Some(motor_sub) = servo_motor_subunit_index_for_servo_tag(tag) {
                                if let Some((mx, my, mz)) = positional_servo_subarea_world_position
                                    .get(&(motor_gid, motor_sub))
                                    .copied()
                                {
                                    expected_position =
                                        servo_encoder_position_from_motor((mx, my, mz));
                                }
                            }
                        }
                    }
                    let legacy_default_name =
                        build_friendly_unit_name(sensory_unit.get_friendly_name(), group_u16, i);
                    let registration_default_name =
                        build_sensory_registration_default_name(sensory_unit, group_u16, i);
                    let resolved_base_name = resolve_registration_name_with_placeholders(
                        unit_def,
                        &registration_default_name,
                        sensory_unit == SensoryCorticalUnit::CartesianPosition,
                    );
                    let resolved_name =
                        if resolved_base_name == legacy_default_name || cortical_ids.len() == 1 {
                            resolved_base_name.clone()
                        } else {
                            format!("{}-{}", resolved_base_name, i)
                        };
                    // Types with per-area display names: "<label> (<area>)" or
                    // "<type> (<area>) Unit <n>" so units are told apart.
                    let resolved_name = sensory_unit
                        .build_sub_unit_area_name(
                            registration_unit_label(unit_def).as_deref(),
                            i,
                            group_u16,
                        )
                        .unwrap_or(resolved_name);
                    let exists = match connectome_service
                        .cortical_area_exists(&cortical_id_b64)
                        .await
                    {
                        Ok(v) => v,
                        Err(e) => {
                            warn!(
                                "⚠️ [API] Failed to check cortical area existence for '{}': {}",
                                cortical_id_b64, e
                            );
                            continue;
                        }
                    };

                    if let RegistrationPass::Collect(out) = &mut pass {
                        out.push(
                            build_registration_area_diff(
                                connectome_service,
                                &cortical_id_b64,
                                &resolved_name,
                                "ipu",
                                expected_dimensions,
                                device_count,
                                exists,
                            )
                            .await,
                        );
                        continue;
                    }

                    if exists {
                        // Area exists: reconcile structural properties from registrations.
                        // Preserve user-defined layout by not mutating existing position.
                        // This keeps pre-existing sensory areas aligned with declared capabilities.
                        let current = match connectome_service
                            .get_cortical_area(&cortical_id_b64)
                            .await
                        {
                            Ok(v) => v,
                            Err(e) => {
                                warn!(
                                    "⚠️ [API] Failed to fetch existing cortical area '{}' for potential rename: {}",
                                    cortical_id_b64, e
                                );
                                continue;
                            }
                        };
                        let current_dev_count = current
                            .properties
                            .get("dev_count")
                            .and_then(|v| v.as_u64())
                            .map(|u| u as usize)
                            .or(current.dev_count);
                        if current.dimensions != expected_dimensions {
                            // Registration never resizes an existing area; the pre-check
                            // reports this as a conflict, so only a concurrent edit lands here.
                            warn!(
                                "[API] Area '{}' ({}) changed size during registration (live {:?}, declared {:?}); left untouched",
                                current.name, cortical_id_b64, current.dimensions, expected_dimensions
                            );
                            continue;
                        }
                        let expected_per_device =
                            registration_per_device_dimensions(expected_dimensions, device_count);
                        let dev_count_mismatch = current_dev_count != Some(device_count);
                        let per_device_mismatch =
                            current.cortical_dimensions_per_device != Some(expected_per_device);
                        if dev_count_mismatch || per_device_mismatch {
                            let changes =
                                registration_dimension_changes(expected_dimensions, device_count);
                            if let Err(e) = genome_service
                                .update_cortical_area(&cortical_id_b64, changes)
                                .await
                            {
                                warn!(
                                    "⚠️ [API] Failed to update sensory cortical area '{}' dimensions/dev_count: {}",
                                    cortical_id_b64, e
                                );
                            } else {
                                info!(
                                    "[API] Updated sensory cortical area '{}' to registration dimensions {:?} (dev_count {})",
                                    cortical_id_b64, expected_dimensions, device_count
                                );
                            }
                        }

                        // DepthMap migration: if an existing area still carries legacy threshold
                        // defaults (or no per-axis increment), reconcile it to the template
                        // defaults so reconnects immediately reflect expected activation.
                        if sensory_unit == SensoryCorticalUnit::DepthMap {
                            let mut changes: HashMap<String, serde_json::Value> = HashMap::new();
                            if let Some(default_firing_threshold) =
                                sensory_unit.get_default_firing_threshold()
                            {
                                // Legacy DepthMap areas may carry historical defaults from
                                // previous templates (e.g., 150.0) or generic sensory defaults
                                // inherited from older runtime state (e.g., 35.0). Reconcile both.
                                let legacy_threshold = current.firing_threshold;
                                const LEGACY_THRESHOLD_TOLERANCE: f64 = 1e-3;
                                let should_migrate_threshold = (legacy_threshold - 150.0).abs()
                                    <= LEGACY_THRESHOLD_TOLERANCE
                                    || (legacy_threshold - 35.0).abs()
                                        <= LEGACY_THRESHOLD_TOLERANCE;
                                if should_migrate_threshold {
                                    changes.insert(
                                        "firing_threshold".to_string(),
                                        serde_json::json!(default_firing_threshold),
                                    );
                                    // A legacy-threshold depth map is the old binned encoding
                                    // (one layer per depth bin), not a user-widened area: move it
                                    // to the registration's single-layer geometry as well.
                                    if current.dimensions != expected_dimensions {
                                        info!(
                                            "[API] Legacy depth map '{}' migrates from {:?} to registration dimensions {:?}",
                                            cortical_id_b64, current.dimensions, expected_dimensions
                                        );
                                        changes.extend(registration_dimension_changes(
                                            expected_dimensions,
                                            device_count,
                                        ));
                                    }
                                }
                            }
                            if let Some(default_firing_threshold_increment) =
                                sensory_unit.get_default_firing_threshold_increment()
                            {
                                let current_increment = current.firing_threshold_increment;
                                const LEGACY_INCREMENT_TOLERANCE: f64 = 1e-6;
                                let is_legacy_zero_increment = current_increment[0].abs()
                                    <= LEGACY_INCREMENT_TOLERANCE
                                    && current_increment[1].abs() <= LEGACY_INCREMENT_TOLERANCE
                                    && current_increment[2].abs() <= LEGACY_INCREMENT_TOLERANCE;
                                if is_legacy_zero_increment {
                                    changes.insert(
                                        "firing_threshold_increment_x".to_string(),
                                        serde_json::json!(default_firing_threshold_increment[0]),
                                    );
                                    changes.insert(
                                        "firing_threshold_increment_y".to_string(),
                                        serde_json::json!(default_firing_threshold_increment[1]),
                                    );
                                    changes.insert(
                                        "firing_threshold_increment_z".to_string(),
                                        serde_json::json!(default_firing_threshold_increment[2]),
                                    );
                                }
                            }
                            if !changes.is_empty() {
                                if let Err(e) = genome_service
                                    .update_cortical_area(&cortical_id_b64, changes)
                                    .await
                                {
                                    warn!(
                                        "⚠️ [API] Failed to migrate existing depth-map cortical area '{}' threshold defaults: {}",
                                        cortical_id_b64, e
                                    );
                                }
                            }
                        }

                        // If the area already exists but still has a placeholder name (often equal to the cortical_id),
                        // update it to a deterministic friendly name so UIs (e.g., Brain Visualizer) show readable labels.
                        // IMPORTANT: We only auto-rename if the current name is clearly a placeholder.
                        if should_auto_rename(&current.name, &cortical_id_b64, &legacy_default_name)
                        {
                            let desired_name = resolved_name.clone();
                            let mut changes: HashMap<String, serde_json::Value> = HashMap::new();
                            changes.insert(
                                "name".to_string(),
                                serde_json::Value::String(desired_name),
                            );
                            if let Err(e) = genome_service
                                .update_cortical_area(&cortical_id_b64, changes)
                                .await
                            {
                                warn!(
                                    "⚠️ [API] Failed to auto-rename existing sensory cortical area '{}': {}",
                                    cortical_id_b64, e
                                );
                            }
                        }
                        continue;
                    }

                    let friendly_name = resolved_name;
                    let dimensions = expected_dimensions;
                    let position = expected_position;
                    let mut properties: HashMap<String, serde_json::Value> = HashMap::new();
                    properties.insert(
                        "cortical_subunit_index".to_string(),
                        serde_json::Value::Number(serde_json::Number::from(sub_index.get())),
                    );
                    properties.insert(
                        "dev_count".to_string(),
                        serde_json::Value::Number(serde_json::Number::from(device_count)),
                    );
                    let per_device =
                        registration_per_device_dimensions(expected_dimensions, device_count);
                    properties.insert(
                        "cortical_dimensions_per_device".to_string(),
                        serde_json::json!([per_device.0, per_device.1, per_device.2]),
                    );
                    if let Some(unit_name) = non_empty_string(unit_def.get("friendly_name")) {
                        properties.insert(
                            "registration_unit_friendly_name".to_string(),
                            serde_json::Value::String(unit_name),
                        );
                    }
                    if let Some(bundle_id) = first_grouping_property(unit_def, "bundle_id") {
                        properties.insert(
                            "registration_bundle_id".to_string(),
                            serde_json::Value::String(bundle_id),
                        );
                    }
                    if let Some(bundle_type) = first_grouping_property(unit_def, "bundle_type") {
                        properties.insert(
                            "registration_bundle_type".to_string(),
                            serde_json::Value::String(bundle_type),
                        );
                    }
                    if let Some(ref rid) = root_region_id {
                        properties.insert(
                            "parent_region_id".to_string(),
                            serde_json::Value::String(rid.clone()),
                        );
                    }
                    if let Some(default_firing_threshold) =
                        sensory_unit.get_default_firing_threshold()
                    {
                        properties.insert(
                            "firing_threshold".to_string(),
                            serde_json::json!(default_firing_threshold),
                        );
                    }
                    if let Some(default_firing_threshold_increment) =
                        sensory_unit.get_default_firing_threshold_increment()
                    {
                        properties.insert(
                            "firing_threshold_increment_x".to_string(),
                            serde_json::json!(default_firing_threshold_increment[0]),
                        );
                        properties.insert(
                            "firing_threshold_increment_y".to_string(),
                            serde_json::json!(default_firing_threshold_increment[1]),
                        );
                        properties.insert(
                            "firing_threshold_increment_z".to_string(),
                            serde_json::json!(default_firing_threshold_increment[2]),
                        );
                    }
                    if let Some(default_mp_charge_accumulation) =
                        sensory_unit.get_default_mp_charge_accumulation()
                    {
                        properties.insert(
                            "mp_charge_accumulation".to_string(),
                            serde_json::json!(default_mp_charge_accumulation),
                        );
                    }
                    // Creation default only. An existing area keeps the value stored
                    // on it, including off.
                    properties.insert(
                        "mp_driven_psp".to_string(),
                        serde_json::json!(sensory_unit.get_default_mp_driven_psp()),
                    );
                    // Sensor cadence hold: scalar sensors hold their last frame for one burst. A
                    // controller may declare the choice per registered unit.
                    properties.insert(
                        feagi_structures::genomic::SENSORY_HOLD_LAST_FRAME_PROPERTY.to_string(),
                        serde_json::json!(declared_sensory_hold(unit_def)
                            .unwrap_or_else(|| sensory_unit.get_default_sensory_hold_last_frame())),
                    );

                    to_create.push(CreateCorticalAreaParams {
                        cortical_id: cortical_id_b64.clone(),
                        name: friendly_name,
                        dimensions,
                        position,
                        area_type: "sensory".to_string(),
                        visible: None,
                        sub_group: None,
                        neurons_per_voxel: None,
                        postsynaptic_current: None,
                        plasticity_constant: None,
                        degeneration: None,
                        psp_uniform_distribution: None,
                        firing_threshold_increment: None,
                        firing_threshold_limit: None,
                        consecutive_fire_count: sensory_unit.get_default_consecutive_fire_count(),
                        snooze_period: None,
                        refractory_period: None,
                        leak_coefficient: None,
                        leak_variability: None,
                        neuron_constant_leak: None,
                        burst_engine_active: None,
                        properties: Some(properties),
                    });
                }
            }
        }
    }

    if matches!(pass, RegistrationPass::Collect(_)) {
        return;
    }

    if to_create.is_empty() {
        sync_connectome_cortical_ids_to_npu();
        return;
    }

    info!(
        "🦀 [API] Auto-creating {} missing cortical areas from device registrations",
        to_create.len()
    );

    if let Err(e) = genome_service.create_cortical_areas(to_create).await {
        warn!(
            "⚠️ [API] Failed to auto-create cortical areas from device registrations: {}",
            e
        );
    }
    sync_connectome_cortical_ids_to_npu();
}

/// Existing areas skip create. Their NPU name-map entries still have to exist
/// before sensory injection addresses them.
fn sync_connectome_cortical_ids_to_npu() {
    let manager = feagi_brain_development::ConnectomeManager::instance();
    let manager = manager.read();
    match manager.sync_cortical_ids_to_npu() {
        Ok(count) => info!(
            "[API] Synced {} cortical IDs into the NPU name map after agent auto-create",
            count
        ),
        Err(error) => warn!(
            "[API] Failed to sync cortical IDs into the NPU name map: {}",
            error
        ),
    }
}

/// One connected agent as the ownership check sees it.
pub struct AgentRegistrationView<'a> {
    /// Every id the agent answers to (its session id, and the id bound to its descriptor).
    pub agent_ids: Vec<String>,
    /// Name used in refusal messages.
    pub label: String,
    /// The agent's device registrations (the same blob area auto-create derives areas from).
    pub registrations: &'a Value,
}

/// Cortical ids (base64) of the IO areas that connected agents other than `requester` feed or
/// read, each with the labels of those agents.
///
/// An agent owns the areas its device registrations derive: sensory units are the areas it
/// feeds and motor units the areas it reads. Registrations that cannot be parsed own nothing.
/// When no agent owns an area, it is absent from the result and may be moved by anyone.
pub fn areas_used_by_other_agents(
    agents: &[AgentRegistrationView<'_>],
    requester: Option<&str>,
) -> HashMap<String, Vec<String>> {
    let mut owners: HashMap<String, Vec<String>> = HashMap::new();
    for agent in agents {
        if let Some(requester) = requester {
            if agent.agent_ids.iter().any(|id| id == requester) {
                continue;
            }
        }
        let mut ids: HashSet<String> = HashSet::new();
        if let Ok(sensory) =
            derive_sensory_cortical_ids_from_device_registrations(agent.registrations)
        {
            ids.extend(sensory);
        }
        if let Ok(motor) = derive_motor_cortical_ids_from_device_registrations(agent.registrations)
        {
            ids.extend(motor);
        }
        for id in ids {
            owners.entry(id).or_default().push(agent.label.clone());
        }
    }
    owners
}

/// [`areas_used_by_other_agents`] over the agents connected to this FEAGI. Without the
/// `feagi-agent` feature or an agent handler no agent is connected, so nothing is owned.
pub fn connected_agents_using_areas(
    state: &ApiState,
    requester: Option<&str>,
) -> HashMap<String, Vec<String>> {
    #[cfg(feature = "feagi-agent")]
    {
        let Some(handler) = state.agent_handler.as_ref() else {
            return HashMap::new();
        };
        let Ok(guard) = handler.lock() else {
            return HashMap::new();
        };
        let by_agent = guard.get_device_registrations_by_agent_store();
        let by_descriptor = guard.get_device_registrations_by_descriptor_store();
        let by_identity = guard.get_device_registrations_by_identity_store();
        let descriptor_sessions = guard.get_descriptor_session_ids();
        let identity_sessions = guard.get_identity_session_ids();
        let mut views: Vec<AgentRegistrationView<'_>> = Vec::new();
        for (session_id, (descriptor, _)) in guard.get_all_registered_agents() {
            let identity = guard.identity_for_session(*session_id);
            let mut agent_ids = vec![session_id.to_base64()];
            let registrations = match identity {
                // UUID agents live in the identity-keyed store, not the descriptor one.
                Some(key @ feagi_agent::server::AgentIdentityKey::Uuid(_)) => {
                    if let Some(bound) = identity_sessions.get(key) {
                        agent_ids.push(bound.clone());
                    }
                    by_identity.get(key).or_else(|| by_agent.get(session_id))
                }
                // Legacy: auto-create prefers the descriptor-scoped store, so ownership does too.
                _ => {
                    if let Some(bound) = descriptor_sessions.get(descriptor) {
                        agent_ids.push(bound.clone());
                    }
                    by_descriptor
                        .get(descriptor)
                        .or_else(|| by_agent.get(session_id))
                }
            };
            let Some(registrations) = registrations else {
                continue;
            };
            views.push(AgentRegistrationView {
                agent_ids,
                label: descriptor.agent_name().to_string(),
                registrations,
            });
        }
        areas_used_by_other_agents(&views, requester)
    }
    #[cfg(not(feature = "feagi-agent"))]
    {
        let _ = (state, requester);
        HashMap::new()
    }
}

/// The one ownership guard for every route that moves IO areas between groups
/// (`POST /v1/cortical_area/move_groups`, and `group_id` changes on
/// `PUT /v1/cortical_area/cortical_area` and `PUT /v1/cortical_area/multi/cortical_area`).
///
/// Returns 409 (`area_used_by_other_agent`) when any of `moved_ids` is fed or read by a connected
/// agent other than `requester`. `requester` is the optional `requester_agent_id` field of the
/// JSON request body, read the same way by all three routes; no header is used.
pub fn refuse_moves_used_by_other_agents(
    state: &ApiState,
    moved_ids: &[String],
    requester: Option<&str>,
) -> Result<(), ApiError> {
    if moved_ids.is_empty() {
        return Ok(());
    }
    let used = connected_agents_using_areas(state, requester);
    let blocked: Vec<String> = moved_ids
        .iter()
        .filter_map(|id| {
            used.get(id)
                .map(|agents| format!("{} (used by {})", id, agents.join(", ")))
        })
        .collect();
    if blocked.is_empty() {
        return Ok(());
    }
    Err(ApiError::conflict(format!(
        "Refusing to move areas used by other connected agents: {}",
        blocked.join("; ")
    ))
    .with_error_code("area_used_by_other_agent"))
}

/// The one lock for IO areas that sit on an IO plate (Assigned): delete, batch delete,
/// `group_id` changes and `move_groups` all call this.
///
/// Returns 409 (`io_area_assigned`) naming the owner label and plate id of each Assigned area
/// in `ids`. It does not look at `requester_agent_id`: that field is caller-supplied and cannot
/// prove ownership, so even the owner must unlock the plate first (the owner agent changes its
/// areas by registering again). Unassigned areas pass; the connected-agent guard
/// ([`refuse_moves_used_by_other_agents`]) still covers them.
pub async fn refuse_changes_to_assigned_io_areas(
    state: &ApiState,
    ids: &[String],
) -> Result<(), ApiError> {
    let mut blocked: Vec<String> = Vec::new();
    let mut plates: Vec<serde_json::Value> = Vec::new();
    for id in ids {
        if let Ok(Some(plate)) = state.connectome_service.get_io_plate_for_area(id).await {
            blocked.push(format!(
                "{} (plate {}, owner '{}')",
                id, plate.plate_id, plate.label
            ));
            plates.push(serde_json::json!({
                "cortical_id": id,
                "plate_id": plate.plate_id,
                "owner_label": plate.label,
                "owner_agent_uuid": plate.owner_agent_uuid,
            }));
        }
    }
    if blocked.is_empty() {
        return Ok(());
    }
    Err(ApiError::conflict(format!(
        "Refusing to change IO areas that belong to an agent's IO plate; unlock the plate first: {}",
        blocked.join("; ")
    ))
    .with_error_code(IO_AREA_ASSIGNED_CODE)
    .with_conflicts(serde_json::Value::Array(plates)))
}

pub fn derive_motor_cortical_ids_from_device_registrations(
    device_registrations: &serde_json::Value,
) -> Result<HashSet<String>, String> {
    let output_units = device_registrations
        .get("output_units_and_decoder_properties")
        .and_then(|v| v.as_object())
        .ok_or_else(|| {
            "device_registrations missing output_units_and_decoder_properties".to_string()
        })?;

    let mut cortical_ids: HashSet<String> = HashSet::new();

    for (motor_unit_key, unit_defs) in output_units {
        let motor_unit: MotorCorticalUnit = serde_json::from_value::<MotorCorticalUnit>(
            serde_json::Value::String(motor_unit_key.clone()),
        )
        .map_err(|e| {
            format!(
                "Unable to parse MotorCorticalUnit key '{}': {}",
                motor_unit_key, e
            )
        })?;

        let unit_defs_arr = unit_defs
            .as_array()
            .ok_or_else(|| "Motor unit definitions must be an array".to_string())?;

        for entry in unit_defs_arr {
            let pair = entry
                .as_array()
                .ok_or_else(|| "Motor unit definition entries must be arrays".to_string())?;
            let unit_def = pair
                .first()
                .ok_or_else(|| "Motor unit definition entry missing unit_def".to_string())?;
            let group_u64 = unit_def
                .get("cortical_unit_index")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| "Motor unit definition missing cortical_unit_index".to_string())?;
            let group_u16: u16 = group_u64
                .try_into()
                .map_err(|_| "Motor unit cortical_unit_index out of range for u16".to_string())?;
            let group: CorticalUnitIndex = group_u16.into();

            let device_count = unit_def
                .get("device_grouping")
                .and_then(|v| v.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            if device_count == 0 {
                return Err(format!(
                    "device_grouping is empty for motor unit '{}' group {}",
                    motor_unit_key, group_u16
                ));
            }

            let config = build_io_config_map_from_unit_def(unit_def).map_err(|e| {
                format!(
                    "Failed to build motor IO config map from registration for '{}' group {}: {}",
                    motor_unit_key, group_u16, e
                )
            })?;
            let unit_cortical_ids = motor_unit
                .get_cortical_id_vector_from_index_and_serde_io_configuration_flags(group, config)
                .map_err(|e| format!("Failed to derive cortical IDs: {}", e))?;
            for cortical_id in unit_cortical_ids {
                cortical_ids.insert(cortical_id.as_base_64());
            }
        }
    }

    Ok(cortical_ids)
}

pub fn derive_sensory_cortical_ids_from_device_registrations(
    device_registrations: &serde_json::Value,
) -> Result<HashSet<String>, String> {
    let input_units = device_registrations
        .get("input_units_and_encoder_properties")
        .and_then(|v| v.as_object())
        .ok_or_else(|| {
            "device_registrations missing input_units_and_encoder_properties".to_string()
        })?;

    let mut cortical_ids: HashSet<String> = HashSet::new();

    for (sensory_unit_key, unit_defs) in input_units {
        let sensory_unit: SensoryCorticalUnit = serde_json::from_value::<SensoryCorticalUnit>(
            serde_json::Value::String(sensory_unit_key.clone()),
        )
        .map_err(|e| {
            format!(
                "Unable to parse SensoryCorticalUnit key '{}': {}",
                sensory_unit_key, e
            )
        })?;

        let unit_defs_arr = unit_defs
            .as_array()
            .ok_or_else(|| "Sensory unit definitions must be an array".to_string())?;

        for entry in unit_defs_arr {
            let pair = entry
                .as_array()
                .ok_or_else(|| "Sensory unit definition entries must be arrays".to_string())?;
            let unit_def = pair
                .first()
                .ok_or_else(|| "Sensory unit definition entry missing unit_def".to_string())?;
            let group_u64 = unit_def
                .get("cortical_unit_index")
                .and_then(|v| v.as_u64())
                .ok_or_else(|| "Sensory unit definition missing cortical_unit_index".to_string())?;
            let group_u16: u16 = group_u64
                .try_into()
                .map_err(|_| "Sensory unit cortical_unit_index out of range for u16".to_string())?;
            let group: CorticalUnitIndex = group_u16.into();

            let device_count = unit_def
                .get("device_grouping")
                .and_then(|v| v.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            if device_count == 0 {
                return Err(format!(
                    "device_grouping is empty for sensory unit '{}' group {}",
                    sensory_unit_key, group_u16
                ));
            }

            let config = build_io_config_map_from_unit_def(unit_def).map_err(|e| {
                format!(
                    "Failed to build sensory IO config map from registration for '{}' group {}: {}",
                    sensory_unit_key, group_u16, e
                )
            })?;
            let unit_cortical_ids = sensory_unit
                .get_cortical_id_vector_from_index_and_serde_io_configuration_flags(group, config)
                .map_err(|e| format!("Failed to derive cortical IDs: {}", e))?;
            for cortical_id in unit_cortical_ids {
                cortical_ids.insert(cortical_id.as_base_64());
            }
        }
    }

    Ok(cortical_ids)
}

#[cfg(test)]
mod count_output_registration_tests {
    use super::{
        build_motor_registration_default_name, build_sensory_registration_default_name,
        midi_area_dimensions, midi_properties_from_coder, motor_registration_device_count,
        per_channel_motor_dimensions_for_registration, registered_motor_area_dimensions,
        registered_motor_channel_dimensions, registration_unit_label, should_auto_rename_motor,
    };
    use feagi_structures::genomic::cortical_area::descriptors::CorticalSubUnitIndex;
    use feagi_structures::genomic::{MotorCorticalUnit, SensoryCorticalUnit};
    use serde_json::json;

    #[test]
    fn servo_encoder_follows_its_stacked_motor() {
        use crate::common::unit_placement::{unit_sub_area_positions, SubAreaTemplate};
        let topo = MotorCorticalUnit::PositionalServo.get_unit_default_topology();
        let t = topo.get(&CorticalSubUnitIndex::from(0u8)).unwrap();
        let templates = vec![Some(SubAreaTemplate {
            position: t.relative_position,
            height: t.channel_dimensions_default[1] as i32,
        })];
        for group in 0..3u16 {
            let motor = unit_sub_area_positions(group, &templates, &[1], true)[0].unwrap();
            let enc = super::servo_encoder_position_from_motor(motor);
            assert_eq!((enc.1, enc.2), (motor.1, motor.2));
            assert_eq!(enc.0, motor.0 - 30);
        }
    }

    #[test]
    fn misc_data_output_uses_registered_dimensions() {
        let motor = MotorCorticalUnit::MiscData;
        let topo = motor.get_unit_default_topology();
        let ut = topo.get(&CorticalSubUnitIndex::from(0u8)).unwrap();
        let dec = json!({"MiscData": {"width": 20u32, "height": 1u32, "depth": 1u32}});
        let dims = per_channel_motor_dimensions_for_registration(motor, ut, Some(&dec));
        assert_eq!(dims, (20, 1, 1));
    }

    #[test]
    fn misc_data_output_without_block_uses_template_default() {
        let motor = MotorCorticalUnit::MiscData;
        let topo = motor.get_unit_default_topology();
        let ut = topo.get(&CorticalSubUnitIndex::from(0u8)).unwrap();
        let expected = (
            ut.channel_dimensions_default[0] as usize,
            ut.channel_dimensions_default[1] as usize,
            ut.channel_dimensions_default[2] as usize,
        );
        assert_eq!(
            per_channel_motor_dimensions_for_registration(motor, ut, None),
            expected
        );
        let other = json!({"Percentage": [10u32, "Linear", false, "D1"]});
        assert_eq!(
            per_channel_motor_dimensions_for_registration(motor, ut, Some(&other)),
            expected
        );
    }

    #[test]
    fn count_output_uses_percentage_tuple_depth_when_present() {
        let motor = MotorCorticalUnit::CountOutput;
        let topo = motor.get_unit_default_topology();
        let ut = topo.get(&CorticalSubUnitIndex::from(0u8)).unwrap();
        let dec = json!({"Percentage": [100u32, "Linear", false, "D1"]});
        let (w, h, d) = per_channel_motor_dimensions_for_registration(motor, ut, Some(&dec));
        assert_eq!((w, h, d), (1, 1, 100));
    }

    #[test]
    fn count_output_reads_neuron_depth_serde_object_in_percentage_tuple() {
        let motor = MotorCorticalUnit::CountOutput;
        let topo = motor.get_unit_default_topology();
        let ut = topo.get(&CorticalSubUnitIndex::from(0u8)).unwrap();
        // Matches `serde_json::to_value(JSONDecoderProperties::Percentage(NeuronDepth::new(100)...))`.
        let dec = json!({"Percentage": [{"value": 100u32}, "Linear", false, "D1"]});
        let (w, h, d) = per_channel_motor_dimensions_for_registration(motor, ut, Some(&dec));
        assert_eq!((w, h, d), (1, 1, 100));
    }

    #[test]
    fn count_output_clamps_depth_to_template_max() {
        let motor = MotorCorticalUnit::CountOutput;
        let topo = motor.get_unit_default_topology();
        let ut = topo.get(&CorticalSubUnitIndex::from(0u8)).unwrap();
        let dec = json!({"Percentage": [5000u32, "Linear", false, "D1"]});
        let (_w, _h, d) = per_channel_motor_dimensions_for_registration(motor, ut, Some(&dec));
        assert_eq!(d, 1024);
    }

    #[test]
    fn count_output_falls_back_to_defaults_when_decoder_missing() {
        let motor = MotorCorticalUnit::CountOutput;
        let topo = motor.get_unit_default_topology();
        let ut = topo.get(&CorticalSubUnitIndex::from(0u8)).unwrap();
        let (w, h, d) = per_channel_motor_dimensions_for_registration(motor, ut, None);
        assert_eq!((w, h, d), (1, 1, 10));
    }

    #[test]
    fn non_count_motor_ignores_decoder() {
        let motor = MotorCorticalUnit::RotaryMotor;
        let topo = motor.get_unit_default_topology();
        let ut = topo.get(&CorticalSubUnitIndex::from(0u8)).unwrap();
        let dec = json!({"Percentage": [99u32, "Linear", false, "D1"]});
        let (w, h, d) = per_channel_motor_dimensions_for_registration(motor, ut, Some(&dec));
        assert_eq!((w, h, d), (1, 1, 9));
    }

    #[test]
    fn positional_servo_absolute_reads_target_speed_depth() {
        let motor = MotorCorticalUnit::PositionalServo;
        let topo = motor.get_unit_default_topology();
        let ut = topo.get(&CorticalSubUnitIndex::from(0u8)).unwrap();
        let dec = json!({
            "PositionalServoTargetSpeed": [{"value": 100u32}, "Linear", [0.2], 0.05]
        });
        let (w, h, d) = per_channel_motor_dimensions_for_registration(motor, ut, Some(&dec));
        assert_eq!((w, h, d), (1, 1, 100));
    }

    #[test]
    fn positional_servo_incremental_keeps_width_two_and_reads_depth() {
        let motor = MotorCorticalUnit::PositionalServo;
        let topo = motor.get_unit_default_topology();
        let ut = topo.get(&CorticalSubUnitIndex::from(1u8)).unwrap();
        let dec = json!({
            "PositionalServoTargetSpeed": [{"value": 100u32}, "Linear", [0.2], 0.05]
        });
        let (w, h, d) = per_channel_motor_dimensions_for_registration(motor, ut, Some(&dec));
        assert_eq!((w, h, d), (2, 1, 100));
    }

    #[test]
    fn positional_servo_reads_legacy_variant_depth() {
        let motor = MotorCorticalUnit::PositionalServo;
        let topo = motor.get_unit_default_topology();
        let ut = topo.get(&CorticalSubUnitIndex::from(0u8)).unwrap();
        let dec = json!({"PositionalServo": [100u32, "Linear"]});
        let (w, h, d) = per_channel_motor_dimensions_for_registration(motor, ut, Some(&dec));
        assert_eq!((w, h, d), (1, 1, 100));
    }

    #[test]
    fn positional_servo_uses_template_depth_when_decoder_missing() {
        let motor = MotorCorticalUnit::PositionalServo;
        let topo = motor.get_unit_default_topology();
        let ut = topo.get(&CorticalSubUnitIndex::from(0u8)).unwrap();
        let (w, h, d) = per_channel_motor_dimensions_for_registration(motor, ut, None);
        assert_eq!((w, h, d), (1, 1, 20));
    }

    #[test]
    fn object_segmentation_uses_misc_data_decoder_dimensions() {
        let motor = MotorCorticalUnit::ObjectSegmentation;
        let topo = motor.get_unit_default_topology();
        let ut = topo.get(&CorticalSubUnitIndex::from(0u8)).unwrap();
        let dec = json!({"MiscData": {"width": 128u32, "height": 96u32, "depth": 1u32}});
        let (w, h, d) = per_channel_motor_dimensions_for_registration(motor, ut, Some(&dec));
        assert_eq!((w, h, d), (128, 96, 1));
    }

    #[test]
    fn object_segmentation_is_one_layer_even_for_a_class_depth_decoder() {
        let motor = MotorCorticalUnit::ObjectSegmentation;
        let topo = motor.get_unit_default_topology();
        let ut = topo.get(&CorticalSubUnitIndex::from(0u8)).unwrap();
        let dec = json!({"MiscData": {"width": 128u32, "height": 96u32, "depth": 12u32}});
        let (w, h, d) = per_channel_motor_dimensions_for_registration(motor, ut, Some(&dec));
        assert_eq!((w, h, d), (128, 96, 1));
    }

    #[test]
    fn object_segmentation_clamps_misc_data_to_template_bounds() {
        let motor = MotorCorticalUnit::ObjectSegmentation;
        let topo = motor.get_unit_default_topology();
        let ut = topo.get(&CorticalSubUnitIndex::from(0u8)).unwrap();
        let dec = json!({"MiscData": {"width": 9999u32, "height": 9999u32, "depth": 9999u32}});
        let (w, h, d) = per_channel_motor_dimensions_for_registration(motor, ut, Some(&dec));
        assert_eq!((w, h, d), (4096, 4096, 1));
    }

    fn audio_spectrum_block(bin_count: u32, phase_steps: u32) -> serde_json::Value {
        json!({"AudioSpectrum": {
            "bin_count": bin_count,
            "phase_steps": phase_steps,
            "sample_rate_hz": 16000u32,
            "window_size": 1024u32,
            "hop_size": 512u32,
            "spacing": "Linear",
            "min_frequency_hz": 0u32,
            "max_frequency_hz": 8000u32,
            "magnitude_floor_db": -80i32,
            "magnitude_ceiling_db": 0i32
        }})
    }

    #[test]
    fn audio_output_uses_registered_columns_and_phase_steps() {
        let motor = MotorCorticalUnit::AudioOutput;
        let topo = motor.get_unit_default_topology();
        let ut = topo.get(&CorticalSubUnitIndex::from(0u8)).unwrap();
        let dec = audio_spectrum_block(1025, 32);
        let dims = per_channel_motor_dimensions_for_registration(motor, ut, Some(&dec));
        assert_eq!(dims, (1025, 32, 1));
    }

    fn midi_output_block(columns: u32, depth: u32) -> serde_json::Value {
        json!({"MidiOutput": [
            {"note_columns": columns, "expression_depth": depth},
            "Linear"
        ]})
    }

    fn midi_area_dims(sub: usize, dec: Option<&serde_json::Value>) -> (usize, usize, usize) {
        let motor = MotorCorticalUnit::MidiOutput;
        let topo = motor.get_unit_default_topology();
        let ut = topo.get(&CorticalSubUnitIndex::from(sub as u8)).unwrap();
        registered_motor_area_dimensions(motor, sub, ut, dec, Some("Absolute"))
    }

    fn midi_input_area_dims(sub: usize, enc: Option<&serde_json::Value>) -> (usize, usize, usize) {
        let sensor = SensoryCorticalUnit::MidiInput;
        let topo = sensor.get_unit_default_topology();
        let ut = topo.get(&CorticalSubUnitIndex::from(sub as u8)).unwrap();
        midi_area_dimensions(sub, ut, midi_properties_from_coder(enc, "MidiInput"))
    }

    #[test]
    fn midi_input_areas_are_sized_from_registration_like_midi_output() {
        let enc = json!({"MidiInput": [
            {"note_columns": 88, "expression_depth": 20},
            "Linear"
        ]});
        assert_eq!(midi_input_area_dims(0, Some(&enc)), (88, 1, 1));
        assert_eq!(midi_input_area_dims(1, Some(&enc)), (5, 1, 20));
        assert_eq!(midi_input_area_dims(0, None), (128, 1, 1));
        assert_eq!(midi_input_area_dims(1, None), (5, 1, 10));
        let huge = json!({"MidiInput": [
            {"note_columns": 9999, "expression_depth": 99999},
            "Linear"
        ]});
        assert_eq!(midi_input_area_dims(0, Some(&huge)), (128, 1, 1));
        assert_eq!(midi_input_area_dims(1, Some(&huge)), (5, 1, 1024));
        // A MidiOutput block is not read as a MidiInput block.
        let output = midi_output_block(88, 20);
        assert_eq!(midi_input_area_dims(0, Some(&output)), (128, 1, 1));
    }

    #[test]
    fn muscle_depth_is_read_from_the_muscle_decoder_block_and_clamped() {
        let unit = MotorCorticalUnit::Muscle;
        let topo = unit.get_unit_default_topology();
        let ut = topo
            .get(&CorticalSubUnitIndex::from(0u8))
            .expect("muscle area 0");
        let dims = |dec: Option<&serde_json::Value>| {
            per_channel_motor_dimensions_for_registration(unit, ut, dec)
        };
        assert_eq!(dims(None), (1, 1, 20));
        let dec = json!({"Muscle": [{"value": 50}, "Linear"]});
        assert_eq!(dims(Some(&dec)), (1, 1, 50));
        let huge = json!({"Muscle": [{"value": 99999}, "Linear"]});
        assert_eq!(dims(Some(&huge)), (1, 1, 1024));
    }

    #[test]
    fn midi_output_areas_are_sized_from_registration() {
        let dec = midi_output_block(88, 20);
        assert_eq!(midi_area_dims(0, Some(&dec)), (88, 1, 1));
        assert_eq!(midi_area_dims(1, Some(&dec)), (5, 1, 20));
    }

    #[test]
    fn midi_output_without_block_uses_template_defaults() {
        assert_eq!(midi_area_dims(0, None), (128, 1, 1));
        assert_eq!(midi_area_dims(1, None), (5, 1, 10));
    }

    #[test]
    fn midi_output_clamps_to_template_bounds() {
        let dec = midi_output_block(9999, 99999);
        assert_eq!(midi_area_dims(0, Some(&dec)), (128, 1, 1));
        assert_eq!(midi_area_dims(1, Some(&dec)), (5, 1, 1024));
    }

    #[test]
    fn midi_output_extra_row_key_is_not_read_as_rows() {
        let dec = json!({"MidiOutput": [
            {"note_columns": 88, "rows": 4, "expression_depth": 20},
            "Linear"
        ]});
        assert_eq!(midi_area_dims(0, Some(&dec)), (88, 1, 1));
        assert_eq!(midi_area_dims(1, Some(&dec)), (5, 1, 20));
    }

    #[test]
    fn midi_output_unlabelled_areas_are_named_by_type_area_and_unit() {
        let type_name = MotorCorticalUnit::MidiOutput.get_friendly_name();
        assert_eq!(
            build_motor_registration_default_name(MotorCorticalUnit::MidiOutput, 2, 0, None, None),
            format!("{type_name} (Notes) Unit 2")
        );
        assert_eq!(
            build_motor_registration_default_name(MotorCorticalUnit::MidiOutput, 2, 1, None, None),
            format!("{type_name} (Expression) Unit 2")
        );
    }

    #[test]
    fn midi_output_labelled_areas_are_named_label_and_area() {
        let unit = MotorCorticalUnit::MidiOutput;
        assert_eq!(
            unit.build_sub_unit_area_name(Some("L"), 0, 0).as_deref(),
            Some("L (Notes)")
        );
        assert_eq!(
            unit.build_sub_unit_area_name(Some("L"), 1, 0).as_deref(),
            Some("L (Expression)")
        );
        // Label passes through unchanged: parentheses, long text.
        let long = format!("A (b) {}", "x".repeat(300));
        assert_eq!(
            unit.build_sub_unit_area_name(Some(&long), 0, 0),
            Some(format!("{long} (Notes)"))
        );
    }

    #[test]
    fn midi_input_areas_are_named_like_midi_output() {
        let unit = SensoryCorticalUnit::MidiInput;
        assert_eq!(
            unit.build_sub_unit_area_name(None, 0, 2).as_deref(),
            Some("MIDI Input (Notes) Unit 2")
        );
        assert_eq!(
            unit.build_sub_unit_area_name(Some("L"), 1, 0).as_deref(),
            Some("L (Expression)")
        );
        // Other sensor units keep the legacy registration name.
        assert_eq!(
            SensoryCorticalUnit::AudioInput.build_sub_unit_area_name(None, 0, 0),
            None
        );
        assert_eq!(
            build_sensory_registration_default_name(SensoryCorticalUnit::AudioInput, 3, 0),
            format!(
                "{}-3-0",
                SensoryCorticalUnit::AudioInput.get_friendly_name()
            )
        );
    }

    #[test]
    fn midi_output_label_is_read_from_unit_friendly_name() {
        let unit_def = json!({"friendly_name": "  Lead  "});
        assert_eq!(registration_unit_label(&unit_def).as_deref(), Some("Lead"));
        assert_eq!(registration_unit_label(&json!({})), None);
    }

    #[test]
    fn unit_without_area_display_names_keeps_its_names() {
        let unit = MotorCorticalUnit::PositionalServo;
        assert_eq!(unit.build_sub_unit_area_name(Some("L"), 0, 0), None);
        assert_eq!(unit.build_sub_unit_area_name(None, 1, 3), None);
        assert_eq!(
            build_motor_registration_default_name(unit, 3, 1, None, None),
            format!("{}-3-1", unit.get_friendly_name())
        );
    }

    #[test]
    fn midi_output_existing_area_name_is_not_renamed_for_a_new_label() {
        let desired = MotorCorticalUnit::MidiOutput
            .build_sub_unit_area_name(Some("Other"), 0, 0)
            .unwrap();
        let legacy = format!("{}-0-0", MotorCorticalUnit::MidiOutput.get_friendly_name());
        assert!(!should_auto_rename_motor(
            "Mine (Notes)",
            "cortical_id_b64",
            &legacy,
            &desired
        ));
        // A placeholder name (the raw cortical id) is still renamed.
        assert!(should_auto_rename_motor(
            "cortical_id_b64",
            "cortical_id_b64",
            &legacy,
            &desired
        ));
    }

    #[test]
    fn audio_output_clamps_to_template_bounds() {
        let motor = MotorCorticalUnit::AudioOutput;
        let topo = motor.get_unit_default_topology();
        let ut = topo.get(&CorticalSubUnitIndex::from(0u8)).unwrap();
        let dec = audio_spectrum_block(9999, 9999);
        let dims = per_channel_motor_dimensions_for_registration(motor, ut, Some(&dec));
        assert_eq!(dims, (4097, 256, 1));
    }

    #[test]
    fn object_segmentation_falls_back_to_template_when_no_misc_data_decoder() {
        let motor = MotorCorticalUnit::ObjectSegmentation;
        let topo = motor.get_unit_default_topology();
        let ut = topo.get(&CorticalSubUnitIndex::from(0u8)).unwrap();
        let (w, h, d) = per_channel_motor_dimensions_for_registration(motor, ut, None);
        assert_eq!((w, h, d), (32, 32, 1));
    }

    #[test]
    fn spatial_pointer_uses_fixed_xy_and_decoder_depth() {
        let motor = MotorCorticalUnit::SpatialPointer;
        let topo = motor.get_unit_default_topology();
        let ut = topo.get(&CorticalSubUnitIndex::from(0u8)).unwrap();
        let dec = json!({"SpatialPointer": {"depth": 32u32}});
        let (w, h, d) = per_channel_motor_dimensions_for_registration(motor, ut, Some(&dec));
        assert_eq!((w, h, d), (3, 1, 32));
    }

    #[test]
    fn spatial_pointer_incremental_honors_six_wide_decoder_width() {
        let motor = MotorCorticalUnit::SpatialPointer;
        let topo = motor.get_unit_default_topology();
        let ut = topo.get(&CorticalSubUnitIndex::from(0u8)).unwrap();
        let dec = json!({"SpatialPointer": {"width": 6u32, "height": 1u32, "depth": 32u32}});
        let (w, h, d) = per_channel_motor_dimensions_for_registration(motor, ut, Some(&dec));
        assert_eq!((w, h, d), (6, 1, 32));
    }

    #[test]
    fn spatial_pointer_axis_entries_are_one_cortical_device() {
        let unit_def = json!({
            "device_grouping": [
                {"friendly_name": "x"},
                {"friendly_name": "y"},
                {"friendly_name": "z"}
            ]
        });
        assert_eq!(
            motor_registration_device_count(MotorCorticalUnit::SpatialPointer, &unit_def, None),
            1
        );
    }

    #[test]
    fn spatial_pointer_speed_uses_one_device_per_axis_group() {
        let unit_def = json!({
            "device_grouping": [
                {"friendly_name": "x"},
                {"friendly_name": "y"},
                {"friendly_name": "z"}
            ]
        });
        let decoder = json!({"SpatialPointer": {"width": 1u32, "height": 1u32, "depth": 100u32}});
        assert_eq!(
            motor_registration_device_count(
                MotorCorticalUnit::SpatialPointer,
                &unit_def,
                Some(&decoder),
            ),
            3
        );
    }

    #[test]
    fn image_enhancement_absolute_is_three_slider_columns() {
        let motor = MotorCorticalUnit::DynamicImageProcessing;
        let topo = motor.get_unit_default_topology();
        let ut = topo.get(&CorticalSubUnitIndex::from(0u8)).unwrap();
        let (w, h, d) = registered_motor_channel_dimensions(motor, ut, None, Some("Absolute"));
        assert_eq!((w, h, d), (3, 1, 10));
    }

    #[test]
    fn image_enhancement_incremental_is_six_slider_columns() {
        let motor = MotorCorticalUnit::DynamicImageProcessing;
        let topo = motor.get_unit_default_topology();
        let ut = topo.get(&CorticalSubUnitIndex::from(0u8)).unwrap();
        let (w, h, d) = registered_motor_channel_dimensions(motor, ut, None, Some("Incremental"));
        assert_eq!((w, h, d), (6, 1, 10));
    }

    #[test]
    fn image_enhancement_depth_follows_the_decoder() {
        let motor = MotorCorticalUnit::DynamicImageProcessing;
        let topo = motor.get_unit_default_topology();
        let ut = topo.get(&CorticalSubUnitIndex::from(0u8)).unwrap();
        let dec = json!({
            "ImageFilteringSettings": [{"value": 12}, {"value": 12}, {"value": 12}, "Linear"]
        });
        let (w, h, d) =
            registered_motor_channel_dimensions(motor, ut, Some(&dec), Some("Absolute"));
        assert_eq!((w, h, d), (3, 1, 12));
    }
}

#[cfg(test)]
mod sensory_registration_frame_mode_tests {
    use super::derive_sensory_cortical_ids_from_device_registrations;
    use feagi_structures::genomic::cortical_area::descriptors::CorticalUnitIndex;
    use feagi_structures::genomic::cortical_area::io_cortical_area_configuration_flag::{
        FrameChangeHandling, PercentageNeuronPositioning,
    };
    use feagi_structures::genomic::SensoryCorticalUnit;
    use serde_json::json;

    #[test]
    fn derive_sensory_ids_honors_incremental_frame_for_servo() {
        let registration = json!({
            "input_units_and_encoder_properties": {
                "Servo": [[
                    {
                        "cortical_unit_index": 60,
                        "io_configuration_flags": {
                            "frame_change_handling": "Incremental",
                            "percentage_neuron_positioning": "Linear"
                        },
                        "device_grouping": [
                            {
                                "friendly_name": "servo_encoder_incremental_right_shoulder",
                                "device_properties": {
                                    "bundle_id": "jointvel_right_shoulder"
                                }
                            }
                        ]
                    },
                    {}
                ]]
            }
        });

        let expected_incremental =
            SensoryCorticalUnit::get_cortical_ids_array_for_servo_with_parameters(
                FrameChangeHandling::Incremental,
                PercentageNeuronPositioning::Linear,
                CorticalUnitIndex::from(60u16),
            )[0]
            .as_base_64();

        let derived = derive_sensory_cortical_ids_from_device_registrations(&registration)
            .expect("derive sensory IDs");

        assert!(
            derived.contains(&expected_incremental),
            "Expected derived sensory IDs to include incremental Servo cortical ID {}",
            expected_incremental
        );
    }

    fn servo_unit(group: u16, frame: &str, bundle: &str) -> serde_json::Value {
        json!([
            {
                "cortical_unit_index": group,
                "io_configuration_flags": {
                    "frame_change_handling": frame,
                    "percentage_neuron_positioning": "Linear"
                },
                "device_grouping": [
                    {
                        "friendly_name": bundle,
                        "device_properties": { "bundle_id": bundle }
                    }
                ]
            },
            {}
        ])
    }

    #[test]
    fn absolute_and_incremental_servo_units_provision_two_distinct_areas() {
        let registration = json!({
            "input_units_and_encoder_properties": {
                "Servo": [
                    servo_unit(60, "Absolute", "position"),
                    servo_unit(61, "Incremental", "velocity")
                ]
            }
        });
        let derived = derive_sensory_cortical_ids_from_device_registrations(&registration)
            .expect("derive sensory IDs");
        assert_eq!(derived.len(), 2, "one area per frame mode: {derived:?}");
        let id_for = |frame, group: u16| {
            SensoryCorticalUnit::get_cortical_ids_array_for_servo_with_parameters(
                frame,
                PercentageNeuronPositioning::Linear,
                CorticalUnitIndex::from(group),
            )[0]
            .as_base_64()
        };
        assert!(derived.contains(&id_for(FrameChangeHandling::Absolute, 60)));
        assert!(derived.contains(&id_for(FrameChangeHandling::Incremental, 61)));
    }

    #[test]
    fn same_index_absolute_and_incremental_servo_ids_differ() {
        let registration = json!({
            "input_units_and_encoder_properties": {
                "Servo": [
                    servo_unit(60, "Absolute", "position"),
                    servo_unit(60, "Incremental", "velocity")
                ]
            }
        });
        let derived = derive_sensory_cortical_ids_from_device_registrations(&registration)
            .expect("derive sensory IDs");
        assert_eq!(
            derived.len(),
            2,
            "frame flag must change the id: {derived:?}"
        );
    }
}

#[cfg(test)]
mod sensory_dimension_extraction_tests {
    use super::{
        apply_grouped_scalar_encoder_width, resolve_sensory_dimensions_from_encoder_properties,
    };
    use serde_json::json;

    #[test]
    fn audio_input_area_follows_encoder_columns_and_phase_steps() {
        let encoder = json!({"AudioSpectrum": {
            "bin_count": 513u32,
            "phase_steps": 16u32,
            "sample_rate_hz": 16000u32,
            "window_size": 1024u32,
            "hop_size": 512u32,
            "spacing": "Linear",
            "min_frequency_hz": 0u32,
            "max_frequency_hz": 8000u32,
            "magnitude_floor_db": -80i32,
            "magnitude_ceiling_db": 0i32
        }});
        let resolved =
            resolve_sensory_dimensions_from_encoder_properties(Some(&encoder), 0, (1, 1, 1));
        assert_eq!(resolved, (513, 16, 1));
    }

    #[test]
    fn resolve_sensory_dimensions_reads_misc_data_encoder_dimensions() {
        let encoder = json!({
            "MiscData": {
                "width": 160,
                "height": 120,
                "depth": 48
            }
        });
        let resolved =
            resolve_sensory_dimensions_from_encoder_properties(Some(&encoder), 0, (64, 64, 64));
        assert_eq!(resolved, (160, 120, 48));
    }

    #[test]
    fn resolve_sensory_dimensions_reads_percentage_encoder_depth() {
        let encoder = json!({
            "Percentage": [{"value": 20}, "Linear", false, "D1"]
        });
        let resolved =
            resolve_sensory_dimensions_from_encoder_properties(Some(&encoder), 0, (6, 1, 10));
        assert_eq!(resolved, (6, 1, 20));
    }

    #[test]
    fn resolve_sensory_dimensions_reads_percentage3d_encoder_depth() {
        let encoder = json!({
            "Percentage": [{"value": 100}, "Linear", false, "D3"]
        });
        let resolved =
            resolve_sensory_dimensions_from_encoder_properties(Some(&encoder), 0, (3, 1, 10));
        assert_eq!(resolved, (3, 1, 100));
    }

    /// RawIMU sub-areas: the signed 3D encoder streams plus/minus per axis.
    #[test]
    fn raw_imu_signed_percentage3d_registers_six_columns() {
        let encoder = json!({
            "Percentage": [{"value": 10}, "Linear", true, "D3"]
        });
        let resolved =
            resolve_sensory_dimensions_from_encoder_properties(Some(&encoder), 0, (3, 1, 10));
        assert_eq!(resolved, (6, 1, 10));
        // Two IMU sites on one unit: the encoder writes site `c` at `c * 6`.
        assert_eq!(
            apply_grouped_scalar_encoder_width(resolved, resolved.0, 2),
            (12, 1, 10)
        );
    }

    /// SmartIMU: the signed 4D quaternion encoder streams plus/minus per component.
    #[test]
    fn smart_imu_signed_percentage4d_registers_eight_columns() {
        let encoder = json!({
            "Percentage": [{"value": 10}, "Linear", true, "D4"]
        });
        let resolved =
            resolve_sensory_dimensions_from_encoder_properties(Some(&encoder), 0, (4, 1, 10));
        assert_eq!(resolved, (8, 1, 10));
        assert_eq!(
            apply_grouped_scalar_encoder_width(resolved, resolved.0, 1),
            (8, 1, 10)
        );
    }

    /// Fractional positioning uses the same plus/minus column layout.
    #[test]
    fn signed_percentage3d_fractional_registers_six_columns() {
        let encoder = json!({
            "Percentage": [{"value": 10}, "Fractional", true, "D3"]
        });
        let resolved =
            resolve_sensory_dimensions_from_encoder_properties(Some(&encoder), 0, (3, 1, 10));
        assert_eq!(resolved, (6, 1, 10));
    }

    /// Signed 1D Linear encodes the sign along Z in one column; width is untouched.
    #[test]
    fn signed_percentage1d_linear_keeps_single_column() {
        let encoder = json!({
            "Percentage": [{"value": 20}, "Linear", true, "D1"]
        });
        let resolved =
            resolve_sensory_dimensions_from_encoder_properties(Some(&encoder), 0, (1, 1, 10));
        assert_eq!(resolved, (1, 1, 20));
    }

    /// A malformed or short tuple falls back to the template width.
    #[test]
    fn signed_percentage_with_unknown_dimensionality_keeps_template_width() {
        let encoder = json!({
            "Percentage": [{"value": 10}, "Linear", true, "D9"]
        });
        let resolved =
            resolve_sensory_dimensions_from_encoder_properties(Some(&encoder), 0, (3, 1, 10));
        assert_eq!(resolved, (3, 1, 10));
        let short = json!({ "Percentage": [{"value": 10}] });
        let resolved =
            resolve_sensory_dimensions_from_encoder_properties(Some(&short), 0, (3, 1, 10));
        assert_eq!(resolved, (3, 1, 10));
    }

    #[test]
    fn servo_encoder_width_follows_joint_count_when_encoder_depth_differs() {
        let template = (1, 1, 20);
        let encoder = json!({
            "Percentage": [{"value": 50}, "Linear", false, "D1"]
        });
        let resolved =
            resolve_sensory_dimensions_from_encoder_properties(Some(&encoder), 0, template);
        assert_eq!(resolved, (1, 1, 50));
        assert_eq!(
            apply_grouped_scalar_encoder_width(resolved, template.0, 6),
            (6, 1, 50)
        );
    }

    #[test]
    fn proximity_encoder_width_follows_channel_count() {
        let template = (1, 1, 10);
        let encoder = json!({
            "Percentage": [{"value": 10}, "Linear", false, "D1"]
        });
        let resolved =
            resolve_sensory_dimensions_from_encoder_properties(Some(&encoder), 0, template);
        assert_eq!(resolved, (1, 1, 10));
        assert_eq!(
            apply_grouped_scalar_encoder_width(resolved, resolved.0, 232),
            (232, 1, 10)
        );
    }

    #[test]
    fn miscdata_encoder_width_follows_channel_count() {
        let encoder = json!({
            "MiscData": {
                "width": 1,
                "height": 1,
                "depth": 1
            }
        });
        let resolved =
            resolve_sensory_dimensions_from_encoder_properties(Some(&encoder), 0, (1, 1, 1));
        assert_eq!(resolved, (1, 1, 1));
        assert_eq!(
            apply_grouped_scalar_encoder_width(resolved, resolved.0, 416),
            (416, 1, 1)
        );
    }

    #[test]
    fn miscdata_volume_width_stays_per_channel_when_single_device() {
        let encoder = json!({
            "MiscData": {
                "width": 160,
                "height": 120,
                "depth": 48
            }
        });
        let resolved =
            resolve_sensory_dimensions_from_encoder_properties(Some(&encoder), 0, (1, 1, 1));
        assert_eq!(resolved, (160, 120, 48));
        assert_eq!(
            apply_grouped_scalar_encoder_width(resolved, resolved.0, 1),
            (160, 120, 48)
        );
    }
}

#[cfg(test)]
mod registration_dimension_change_tests {
    use super::{
        is_dimension_conflict, registration_conflict_error, registration_dimension_changes,
        registration_per_device_dimensions,
    };
    use crate::v1::RegistrationAreaDiff;
    use serde_json::json;

    fn area_diff(declared: [usize; 3], live: Option<[usize; 3]>) -> RegistrationAreaDiff {
        RegistrationAreaDiff {
            cortical_id: "id".to_string(),
            name: "area".to_string(),
            direction: "opu".to_string(),
            declared_dimensions: declared,
            declared_per_device_dimensions: declared,
            declared_device_count: 1,
            live_dimensions: live,
            live_per_device_dimensions: live,
            live_device_count: live.map(|_| 1),
            matches: live == Some(declared),
        }
    }

    #[test]
    fn growing_an_existing_area_conflicts() {
        assert!(is_dimension_conflict(&area_diff(
            [6, 1, 20],
            Some([6, 1, 10])
        )));
    }

    #[test]
    fn shrinking_an_existing_area_conflicts() {
        assert!(is_dimension_conflict(&area_diff(
            [4, 1, 10],
            Some([8, 1, 10])
        )));
        assert!(is_dimension_conflict(&area_diff(
            [6, 1, 10],
            Some([6, 1, 20])
        )));
    }

    #[test]
    fn mixed_axes_conflict() {
        assert!(is_dimension_conflict(&area_diff(
            [4, 1, 20],
            Some([8, 1, 10])
        )));
    }

    #[test]
    fn equal_dimensions_pass() {
        assert!(!is_dimension_conflict(&area_diff(
            [3, 1, 100],
            Some([3, 1, 100])
        )));
    }

    #[test]
    fn missing_area_is_created_not_a_conflict() {
        assert!(!is_dimension_conflict(&area_diff([3, 1, 100], None)));
    }

    #[test]
    fn conflict_error_is_409_with_code_and_areas() {
        let error = registration_conflict_error(&[area_diff([6, 1, 20], Some([6, 1, 10]))]);
        assert_eq!(error.code, 409);
        assert_eq!(
            error.error_code.as_deref(),
            Some("registration_depth_conflict")
        );
        let conflicts = error.conflicts.expect("conflict list");
        assert_eq!(conflicts[0]["declared_dimensions"], json!([6, 1, 20]));
        assert_eq!(conflicts[0]["live_dimensions"], json!([6, 1, 10]));
        assert_eq!(conflicts[0]["direction"], json!("opu"));
    }

    #[test]
    fn dimension_changes_carry_total_and_per_device() {
        let changes = registration_dimension_changes((8, 1, 10), 1);
        assert_eq!(changes.get("dimensions"), Some(&json!([8, 1, 10])));
        assert_eq!(
            changes.get("cortical_dimensions_per_device"),
            Some(&json!([8, 1, 10]))
        );
        assert_eq!(changes.get("dev_count"), Some(&json!(1)));
    }

    #[test]
    fn hand_widened_width_not_divisible_by_device_count_never_rounds_down() {
        // Gyro IPU widened to 8 columns for 3 devices: rebuild recomputes
        // total = per_device_x * dev_count, so per_device_x must round up.
        assert_eq!(
            registration_per_device_dimensions((8, 1, 10), 3),
            (3, 1, 10)
        );
    }

    #[test]
    fn servo_encoder_registration_replaces_stale_per_device_depth() {
        let expected = (6, 1, 20);
        let device_count = 6;
        assert_eq!(
            registration_per_device_dimensions(expected, device_count),
            (1, 1, 20)
        );
        let changes = registration_dimension_changes(expected, device_count);
        assert_eq!(changes.get("dimensions"), Some(&json!([6, 1, 20])));
        assert_eq!(
            changes.get("cortical_dimensions_per_device"),
            Some(&json!([1, 1, 20]))
        );
        assert_eq!(changes.get("dev_count"), Some(&json!(6)));
    }

    #[test]
    fn cartesian_position_registration_keeps_axis_width_on_one_device() {
        let expected = (3, 1, 100);
        assert_eq!(registration_per_device_dimensions(expected, 1), (3, 1, 100));
        let changes = registration_dimension_changes(expected, 1);
        assert_eq!(
            changes.get("cortical_dimensions_per_device"),
            Some(&json!([3, 1, 100]))
        );
    }
}

#[cfg(test)]
mod registration_name_helpers_tests {
    use super::{
        angular_pointer_world_position, build_motor_registration_default_name,
        build_sensory_registration_default_name, resolve_registration_name_with_placeholders,
        should_auto_rename, should_auto_rename_motor, spatial_pointer_world_position,
        ANGULAR_POINTER_ABSOLUTE_POSITION_X, ANGULAR_POINTER_INCREMENTAL_POSITION_X,
        SPATIAL_POINTER_INCREMENTAL_POSITION_X, SPATIAL_POINTER_SPEED_POSITION_X,
    };
    use feagi_structures::genomic::{MotorCorticalUnit, SensoryCorticalUnit};
    use serde_json::json;

    #[test]
    fn should_auto_rename_placeholder_names() {
        assert!(should_auto_rename("abc", "abc", "legacy"));
        assert!(should_auto_rename("legacy", "abc", "legacy"));
    }

    #[test]
    fn should_auto_rename_legacy_generated_rgbd_names() {
        assert!(should_auto_rename(
            "vsg_rgbd_camera_D02B5B0F9957BD6DD450FD3CC7FF6E29CBB78003_g0_depth",
            "aWRwdAoAAAA=",
            "Depth Map"
        ));
    }

    #[test]
    fn spatial_pointer_default_names_include_their_command_semantics() {
        assert_eq!(
            build_motor_registration_default_name(
                MotorCorticalUnit::SpatialPointer,
                0,
                0,
                Some("Absolute"),
                Some(3),
            ),
            "Spatial Pointer Absolute"
        );
        assert_eq!(
            build_motor_registration_default_name(
                MotorCorticalUnit::SpatialPointer,
                1,
                0,
                Some("Incremental"),
                Some(6),
            ),
            "Spatial Pointer Incremental"
        );
        assert_eq!(
            build_motor_registration_default_name(
                MotorCorticalUnit::SpatialPointer,
                3,
                0,
                Some("Absolute"),
                Some(1),
            ),
            "Spatial Pointer Speed"
        );
        assert_eq!(
            build_motor_registration_default_name(
                MotorCorticalUnit::PositionalServo,
                0,
                2,
                Some("Absolute"),
                None,
            ),
            "Positional Servo Speed"
        );
        assert_eq!(
            build_motor_registration_default_name(
                MotorCorticalUnit::AngularPointer,
                0,
                0,
                Some("Absolute"),
                Some(3),
            ),
            "Angular Pointer Absolute"
        );
        assert_eq!(
            build_motor_registration_default_name(
                MotorCorticalUnit::AngularPointer,
                1,
                0,
                Some("Incremental"),
                Some(6),
            ),
            "Angular Pointer Incremental"
        );
    }

    #[test]
    fn should_auto_rename_generated_spatial_pointer_names() {
        assert!(should_auto_rename(
            "SpatialPointer_1",
            "unused",
            "Spatial Pointer-1-0"
        ));
        assert!(should_auto_rename(
            "SpatialPointer_2",
            "unused",
            "Spatial Pointer-2-0"
        ));
        assert!(should_auto_rename(
            "SpatialPointer_incremental_1",
            "unused",
            "Spatial Pointer-1-0"
        ));
        assert!(!should_auto_rename(
            "custom pointer",
            "unused",
            "Spatial Pointer-1-0"
        ));
        assert!(!should_auto_rename(
            "Spatial Pointer Absolute",
            "unused",
            "Spatial Pointer-1-0"
        ));
        assert!(should_auto_rename(
            "CartesianPosition_2",
            "unused",
            "Cartesian Position Sensor-2-0"
        ));
        assert!(!should_auto_rename(
            "Cartesian Position Sensor",
            "unused",
            "Cartesian Position Sensor-2-0"
        ));
        assert!(should_auto_rename_motor(
            "Spatial Pointer Absolute",
            "unused",
            "Spatial Pointer-3-0",
            "Spatial Pointer Speed"
        ));
        assert!(!should_auto_rename_motor(
            "Spatial Pointer Absolute",
            "unused",
            "Spatial Pointer-2-0",
            "Spatial Pointer Absolute"
        ));
        assert!(should_auto_rename_motor(
            "PositionalServo_0-2",
            "unused",
            "Positional Servo-0-2",
            "Positional Servo Speed"
        ));
    }

    #[test]
    fn cartesian_position_default_title_is_descriptive() {
        assert_eq!(
            build_sensory_registration_default_name(SensoryCorticalUnit::CartesianPosition, 2, 0),
            "Cartesian Position Sensor"
        );
    }

    #[test]
    fn spatial_pointer_incremental_sits_right_of_absolute_template() {
        let absolute = spatial_pointer_world_position([130, 0, -10], Some("Absolute"), Some(3));
        let incremental =
            spatial_pointer_world_position([130, 0, -10], Some("Incremental"), Some(6));
        let speed = spatial_pointer_world_position([130, 0, -10], Some("Absolute"), Some(1));
        assert_eq!(absolute, (130, 0, -10));
        assert_eq!(
            incremental,
            (SPATIAL_POINTER_INCREMENTAL_POSITION_X, 0, -10)
        );
        assert_eq!(speed, (SPATIAL_POINTER_SPEED_POSITION_X, 0, -10));
        assert_eq!(incremental.0, 145);
        assert_eq!(speed.0, 160);
    }

    #[test]
    fn angular_pointer_incremental_sits_right_of_absolute() {
        let absolute = angular_pointer_world_position([175, 0, -10], Some("Absolute"));
        let incremental = angular_pointer_world_position([175, 0, -10], Some("Incremental"));
        assert_eq!(absolute, (ANGULAR_POINTER_ABSOLUTE_POSITION_X, 0, -10));
        assert_eq!(
            incremental,
            (ANGULAR_POINTER_INCREMENTAL_POSITION_X, 0, -10)
        );
        assert_eq!(absolute.0, 175);
        assert_eq!(incremental.0, 190);
    }

    #[test]
    fn sdk_placeholder_friendly_names_do_not_override_cartesian_titles() {
        let unit_def = json!({
            "friendly_name": "SpatialPointer_1",
            "device_grouping": [{"friendly_name": "SpatialPointer_1_ch0"}]
        });
        assert_eq!(
            resolve_registration_name_with_placeholders(
                &unit_def,
                "Spatial Pointer Absolute",
                true,
            ),
            "Spatial Pointer Absolute"
        );
        let sensor_def = json!({"friendly_name": "CartesianPosition_2"});
        assert_eq!(
            resolve_registration_name_with_placeholders(
                &sensor_def,
                "Cartesian Position Sensor",
                true,
            ),
            "Cartesian Position Sensor"
        );
        let custom = json!({"friendly_name": "My TCP Pointer"});
        assert_eq!(
            resolve_registration_name_with_placeholders(&custom, "Spatial Pointer Absolute", true),
            "My TCP Pointer"
        );
    }
}

#[cfg(test)]
mod servo_encoder_registration_helpers_tests {
    use super::{
        motor_servo_group_id_u8_from_first_channel, primary_sensor_tag_first_channel,
        servo_motor_subunit_index_for_servo_tag,
    };
    use serde_json::json;

    #[test]
    fn servo_tag_maps_jointpos_jointvel_to_motor_subunits() {
        assert_eq!(servo_motor_subunit_index_for_servo_tag("jointpos"), Some(0));
        assert_eq!(servo_motor_subunit_index_for_servo_tag("jointvel"), Some(1));
        assert_eq!(servo_motor_subunit_index_for_servo_tag("other"), None);
    }

    #[test]
    fn reads_motor_servo_group_id_and_sensor_tag_from_first_channel() {
        let unit_def = json!({
            "device_grouping": [
                {
                    "device_properties": {
                        "motor_servo_group_id": 2,
                        "sensor_tag": "jointpos"
                    }
                }
            ]
        });
        assert_eq!(
            motor_servo_group_id_u8_from_first_channel(&unit_def),
            Some(2)
        );
        assert_eq!(
            primary_sensor_tag_first_channel(&unit_def).as_deref(),
            Some("jointpos")
        );
    }

    #[test]
    fn a_unit_may_declare_its_sensory_hold() {
        use serde_json::json;
        assert_eq!(super::declared_sensory_hold(&json!({})), None);
        assert_eq!(
            super::declared_sensory_hold(&json!({"sensory_hold_last_frame": false})),
            Some(false)
        );
        assert_eq!(
            super::declared_sensory_hold(
                &json!({"io_configuration_flags": {"sensory_hold_last_frame": true}, "sensory_hold_last_frame": false})
            ),
            Some(true),
            "the io flags win over the unit level"
        );
        assert_eq!(
            super::declared_sensory_hold(&json!({"sensory_hold_last_frame": "yes"})),
            None
        );
    }
}

#[cfg(test)]
mod area_ownership_tests {
    use super::{areas_used_by_other_agents, AgentRegistrationView};
    use feagi_structures::genomic::cortical_area::descriptors::CorticalUnitIndex;
    use feagi_structures::genomic::cortical_area::io_cortical_area_configuration_flag::{
        FrameChangeHandling, PercentageNeuronPositioning,
    };
    use feagi_structures::genomic::SensoryCorticalUnit;
    use serde_json::json;

    fn servo_registration(group: u16) -> serde_json::Value {
        json!({
            "input_units_and_encoder_properties": {
                "Servo": [[
                    {
                        "cortical_unit_index": group,
                        "io_configuration_flags": {
                            "frame_change_handling": "Incremental",
                            "percentage_neuron_positioning": "Linear"
                        },
                        "device_grouping": [
                            { "friendly_name": "a", "device_properties": { "bundle_id": "b" } }
                        ]
                    },
                    {}
                ]]
            }
        })
    }

    fn servo_area(group: u16) -> String {
        SensoryCorticalUnit::get_cortical_ids_array_for_servo_with_parameters(
            FrameChangeHandling::Incremental,
            PercentageNeuronPositioning::Linear,
            CorticalUnitIndex::from(group),
        )[0]
        .as_base_64()
    }

    #[test]
    fn another_agents_area_is_refused_and_the_owner_passes() {
        let owner_registration = servo_registration(60);
        let other_registration = servo_registration(61);
        let agents = [
            AgentRegistrationView {
                agent_ids: vec!["owner-session".to_string()],
                label: "owner".to_string(),
                registrations: &owner_registration,
            },
            AgentRegistrationView {
                agent_ids: vec!["other-session".to_string()],
                label: "other".to_string(),
                registrations: &other_registration,
            },
        ];

        // No requester: both agents' areas are in use.
        let used = areas_used_by_other_agents(&agents, None);
        assert_eq!(used.get(&servo_area(60)), Some(&vec!["owner".to_string()]));
        assert_eq!(used.get(&servo_area(61)), Some(&vec!["other".to_string()]));

        // The owner asks: its own area passes, the other agent's stays refused.
        let used = areas_used_by_other_agents(&agents, Some("owner-session"));
        assert!(!used.contains_key(&servo_area(60)));
        assert!(used.contains_key(&servo_area(61)));

        // An area no agent registers is free for anyone.
        assert!(!used.contains_key(&servo_area(99)));
    }

    #[test]
    fn unparseable_registrations_own_nothing() {
        let junk = json!({ "input_units_and_encoder_properties": { "NotAUnit": [] } });
        let agents = [AgentRegistrationView {
            agent_ids: vec!["x".to_string()],
            label: "x".to_string(),
            registrations: &junk,
        }];
        assert!(areas_used_by_other_agents(&agents, None).is_empty());
    }
}
