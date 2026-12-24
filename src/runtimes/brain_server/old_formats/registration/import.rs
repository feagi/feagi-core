//! From the old JSON to requests for units, with the sizes and names the old core gave their areas

use super::format::{
    known, Coder, Entry, Field, FrameName, Item, LegacyRegistration, Loose, PositioningName, ServoBlock, TaggedCoder, UnitDefinition, Units,
};
use super::{motor_key, sensor_key, CENTER_SEGMENT, SEGMENTS};
use core::num::NonZeroU16;
use feagi_genome::basis::cortical_unit::{CorticalUnitSpawnRequest, Frames, MotorUnit, Placement, RequestError, SensorUnit, Unit};

/// What the units of a registration ask for: first the motors, then the sensors, as the old core made them
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LegacyImport {
    pub units: Vec<LegacyUnitAreas>,
    pub refused: Vec<LegacyRefusedUnit>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LegacyUnitAreas {
    /// Passed `check`
    pub request: CorticalUnitSpawnRequest,
    /// The name of each area, in the order of their numbers in the unit
    pub names: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LegacyRefusedUnit {
    /// What the JSON calls the kind
    pub key: String,
    pub group: Option<u16>,
    pub reason: LegacyRefusal,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LegacyRefusal {
    #[error("There is no unit of this kind")]
    UnknownKind,
    #[error("The entry is not a unit with its settings")]
    NotAUnit,
    #[error("The unit has no index")]
    NoIndex,
    #[error("The unit has no channels, or too many")]
    Channels,
    #[error("The unit does not say absolute or incremental frames, or says a positioning that does not exist")]
    Frames,
    #[error("Only the pose of a human body can be asked for")]
    PoseSchema,
    /// The old core gave all channels of this kind of sensor the columns of one
    #[error("Several channels of this sensor would share the columns of one")]
    SharedColumns,
    #[error(transparent)]
    Request(#[from] RequestError),
}

impl LegacyRegistration {
    /// What each unit asks for. A unit that can't be asked for is in `refused`, and does not hold back the others
    pub fn units(&self) -> LegacyImport {
        let mut import = LegacyImport::default();
        let motors = self.output_units_and_decoder_properties.as_ref().and_then(Option::as_ref);
        read_entries(&mut import, motors, |key| {
            MotorUnit::ALL
                .iter()
                .find(|motor| motor_key(**motor) == key)
                .map(|motor| Unit::Motor(*motor))
        });
        let sensors = self.input_units_and_encoder_properties.as_ref().and_then(Option::as_ref);
        read_entries(&mut import, sensors, |key| {
            SensorUnit::ALL
                .iter()
                .find(|sensor| sensor_key(**sensor) == key)
                .map(|sensor| Unit::Sensor(*sensor))
        });
        import
    }
}

fn read_entries(import: &mut LegacyImport, units: Option<&Units>, unit_of: impl Fn(&str) -> Option<Unit>) {
    for (key, entries) in units.into_iter().flatten() {
        let mut refuse = |group, reason| {
            import.refused.push(LegacyRefusedUnit {
                key: key.clone(),
                group,
                reason,
            });
        };
        let Some(unit) = unit_of(key) else {
            refuse(None, LegacyRefusal::UnknownKind);
            continue;
        };
        let Some(entries) = entries.known() else {
            refuse(None, LegacyRefusal::NotAUnit);
            continue;
        };
        for entry in entries {
            let (definition, coder) = match entry {
                Entry::Pair((definition, coder)) => (definition, Some(coder)),
                Entry::Single((definition,)) => (definition, None),
                Entry::Unknown(_) => {
                    refuse(None, LegacyRefusal::NotAUnit);
                    continue;
                }
            };
            let Some(group) = known(&definition.cortical_unit_index).copied() else {
                refuse(None, LegacyRefusal::NoIndex);
                continue;
            };
            match read_unit(unit, group, definition, coder) {
                Ok(unit) => import.units.push(unit),
                Err(reason) => refuse(Some(group), reason),
            }
        }
    }
}

fn read_unit(unit: Unit, group: u16, definition: &UnitDefinition, coder: Option<&Coder>) -> Result<LegacyUnitAreas, LegacyRefusal> {
    let flags = known(&definition.io_configuration_flags);
    let frames = match flags
        .and_then(|flags| known(&flags.frame_change_handling))
        .or_else(|| known(&definition.frame_change_handling))
    {
        Some(FrameName::Absolute) => Frames::Absolute,
        Some(FrameName::Incremental) => Frames::Incremental,
        None => return Err(LegacyRefusal::Frames),
    };
    // A positioning that is there but not one of the two is refused, not taken as the default
    let given = |field: &Field<PositioningName>| field.as_ref().and_then(Option::as_ref).cloned();
    let placement = match flags
        .and_then(|flags| given(&flags.percentage_neuron_positioning))
        .or_else(|| given(&definition.percentage_neuron_positioning))
    {
        None | Some(Loose::Known(PositioningName::Linear)) => Placement::Linear,
        Some(Loose::Known(PositioningName::Fractional)) => Placement::Fractional,
        Some(Loose::Unknown(_)) => return Err(LegacyRefusal::Frames),
    };
    let schema = flags.and_then(|flags| known(&flags.pose_schema));
    if unit == Unit::Motor(MotorUnit::PoseEstimation) && schema.is_some_and(|schema| schema != "HumanBody") {
        return Err(LegacyRefusal::PoseSchema);
    }

    let grouped = known(&definition.device_grouping).map_or(0, Vec::len);
    let channels = u16::try_from(channel_count(unit, grouped, coder))
        .ok()
        .and_then(NonZeroU16::new)
        .ok_or(LegacyRefusal::Channels)?;

    let mut request = CorticalUnitSpawnRequest::new(unit)
        .with_group(group)
        .with_channels(channels)
        .with_frames(frames)
        .with_placement(placement);
    if let Unit::Sensor(sensor) = unit {
        if channels.get() > 1 && !has_column_per_channel(sensor) {
            return Err(LegacyRefusal::SharedColumns);
        }
        let hold = flags
            .and_then(|flags| known(&flags.sensory_hold_last_frame))
            .or_else(|| known(&definition.sensory_hold_last_frame));
        if let Some(hold) = hold {
            request = request.with_hold_last_frame(*hold);
        }
    }
    let areas = unit.definition().areas.len();
    for area in 0..areas {
        let size = match unit {
            Unit::Sensor(sensor) => sensor_size(sensor, area, coder),
            Unit::Motor(motor) => motor_size(motor, area, frames, coder),
        };
        request = request.with_channel_size(area as u8, size)?;
    }
    request.check()?;
    Ok(LegacyUnitAreas {
        request,
        names: (0..areas).map(|area| area_name(unit, group, area, frames, definition, coder)).collect(),
    })
}

/// A pointer that gives a position or an attitude is one device, however many axes the channels name
fn channel_count(unit: Unit, grouped: usize, coder: Option<&Coder>) -> usize {
    match unit {
        Unit::Motor(MotorUnit::SpatialPointer) if pointer_width(coder) == Some(1) => grouped,
        Unit::Motor(MotorUnit::SpatialPointer | MotorUnit::AngularPointer) => grouped.min(1),
        _ => grouped,
    }
}

/// The sensors that the old core made as wide as their channels together
fn has_column_per_channel(sensor: SensorUnit) -> bool {
    matches!(
        sensor,
        SensorUnit::ServoEncoder | SensorUnit::Force | SensorUnit::Proximity | SensorUnit::MiscInput | SensorUnit::RawImu | SensorUnit::SmartImu
    )
}

/// The size of a channel if the settings don't say
fn template(unit: Unit, area: usize) -> [u32; 3] {
    match unit {
        // The old core's table differs from the one of the units here
        Unit::Sensor(SensorUnit::AnalogGpio) => [8, 8, 1],
        _ => unit.definition().areas[area].size_default,
    }
}

fn within_limits(unit: Unit, area: usize, size: [u32; 3]) -> [u32; 3] {
    let limits = &unit.definition().areas[area];
    core::array::from_fn(|axis| size[axis].clamp(limits.size_smallest[axis].max(1), limits.size_largest[axis].max(1)))
}

fn non_zero(size: [u32; 3]) -> Option<[u32; 3]> {
    Some(size).filter(|size| !size.contains(&0))
}

fn tagged(coder: Option<&Coder>) -> Option<&TaggedCoder> {
    match coder {
        Some(Coder::Tagged(tagged)) => Some(tagged),
        _ => None,
    }
}

fn first_depth(items: &[Item]) -> Option<u32> {
    depth_at(items, 0)
}

fn depth_at(items: &[Item], place: usize) -> Option<u32> {
    match items.get(place) {
        Some(Item::Depth(depth)) => Some(depth.get()).filter(|depth| *depth > 0),
        _ => None,
    }
}

/// None if the settings give no size for MIDI, or only for the other direction
fn midi_size(unit: Unit, area: usize, coder: Option<&Coder>) -> Option<[u32; 3]> {
    let items = match (unit, tagged(coder)?) {
        (Unit::Sensor(_), TaggedCoder::MidiInput(items)) | (Unit::Motor(_), TaggedCoder::MidiOutput(items)) => items,
        _ => return None,
    };
    let Some(Item::Midi(midi)) = items.first() else { return None };
    non_zero([midi.note_columns, 1, midi.expression_depth])?;
    let size = if area == 0 {
        [midi.note_columns, 1, 1]
    } else {
        [template(unit, area)[0], 1, midi.expression_depth]
    };
    Some(within_limits(unit, area, size))
}

fn sensor_size(sensor: SensorUnit, area: usize, coder: Option<&Coder>) -> [u32; 3] {
    let unit = Unit::Sensor(sensor);
    let template = template(unit, area);
    if sensor == SensorUnit::MidiInput {
        return midi_size(unit, area, coder).unwrap_or(template);
    }
    let mut size = encoder_size(area, coder, template).unwrap_or(template);
    // A servo is read in one column, however many the encoder writes
    if sensor == SensorUnit::ServoEncoder {
        size[0] = template[0];
    }
    size
}

fn picture_size(coder: Option<&Coder>) -> Option<[u32; 3]> {
    let (Coder::Picture(block) | Coder::Tagged(TaggedCoder::CartesianPlane(block))) = coder? else {
        return None;
    };
    let resolution = &block.image_resolution;
    non_zero([resolution.width, resolution.height, block.color_channel_layout.count()?])
}

fn encoder_size(area: usize, coder: Option<&Coder>, template: [u32; 3]) -> Option<[u32; 3]> {
    let segments = match coder? {
        Coder::Picture(_) | Coder::Tagged(TaggedCoder::CartesianPlane(_)) => return picture_size(coder),
        Coder::Segments(block) | Coder::Tagged(TaggedCoder::SegmentedImageFrame(block)) => block,
        Coder::Tagged(TaggedCoder::AudioSpectrum(block)) => return non_zero([block.bin_count, block.phase_steps, 1]),
        Coder::Tagged(TaggedCoder::MiscData(block)) => return non_zero([block.width, block.height, block.depth]),
        Coder::Tagged(TaggedCoder::Percentage(items)) => {
            let depth = first_depth(items)?;
            return Some([signed_width(items).unwrap_or(template[0]), template[1], depth]);
        }
        _ => return None,
    };
    let resolution = segments.segment_xy_resolutions.get(*SEGMENTS.get(area)?)?;
    let colors = if area == CENTER_SEGMENT {
        &segments.center_color_channel
    } else {
        &segments.peripheral_color_channels
    };
    non_zero([resolution.width, resolution.height, colors.count()?])
}

/// A signed value has a column up and one down per part, except a single value placed linearly
fn signed_width(items: &[Item]) -> Option<u32> {
    let [_, Item::Text(positioning), Item::Flag(true), Item::Text(parts), ..] = items else {
        return None;
    };
    let parts = match parts.as_str() {
        "D1" => 1,
        "D2" => 2,
        "D3" => 3,
        "D4" => 4,
        _ => return None,
    };
    Some(if parts == 1 && positioning == "Linear" { 1 } else { parts * 2 })
}

fn pointer_width(coder: Option<&Coder>) -> Option<u32> {
    match tagged(coder)? {
        TaggedCoder::SpatialPointer(block) | TaggedCoder::AngularPointer(block) => known(&block.width).copied(),
        _ => None,
    }
}

/// Only the decoder settings that fit the kind of motor count. As in the old core, that of rotary motors doesn't:
/// programs send 10 for areas that are 9 deep
fn motor_size(motor: MotorUnit, area: usize, frames: Frames, coder: Option<&Coder>) -> [u32; 3] {
    let unit = Unit::Motor(motor);
    let template = template(unit, area);
    let [width, height, _] = template;
    let with_depth = |depth: Option<u32>| depth.map(|depth| within_limits(unit, area, [width, height, depth]));
    let dimensions = |size: [u32; 3]| non_zero(size).map(|size| within_limits(unit, area, size));
    let size = match (motor, tagged(coder)) {
        (MotorUnit::MidiOutput, _) => midi_size(unit, area, coder),
        (MotorUnit::AudioOutput, Some(TaggedCoder::AudioSpectrum(block))) => dimensions([block.bin_count, block.phase_steps, 1]),
        (MotorUnit::CountOutput | MotorUnit::AnalogGpioOutput, Some(TaggedCoder::Percentage(items))) => with_depth(first_depth(items)),
        (MotorUnit::Gaze, Some(TaggedCoder::GazeProperties(items))) => with_depth(depth_at(items, area)),
        (MotorUnit::SimpleVisionOutput, _) => picture_size(coder).and_then(dimensions),
        (MotorUnit::Muscle, Some(TaggedCoder::Muscle(items))) => with_depth(first_depth(items)),
        (MotorUnit::MiscOutput | MotorUnit::TextOutput | MotorUnit::ObjectSegmentationOutput, Some(TaggedCoder::MiscData(block)))
        | (MotorUnit::PoseEstimation, Some(TaggedCoder::PoseEstimation(block))) => dimensions([block.width, block.height, block.depth]),
        (MotorUnit::SpatialPointer | MotorUnit::AngularPointer, Some(TaggedCoder::SpatialPointer(block) | TaggedCoder::AngularPointer(block))) => {
            (block.depth > 0).then(|| {
                let asked = pointer_width(coder).unwrap_or(width);
                let smallest_height = unit.definition().areas[area].size_smallest[1];
                within_limits(unit, area, [asked, smallest_height, block.depth])
            })
        }
        (MotorUnit::PositionalServo, Some(TaggedCoder::PositionalServo(block) | TaggedCoder::PositionalServoTargetSpeed(block))) => {
            with_depth(match block {
                ServoBlock::List(items) => first_depth(items),
                ServoBlock::Named { depth, value, .. } => known(depth).or_else(|| known(value)).map(|depth| depth.get()).filter(|depth| *depth > 0),
            })
        }
        _ => None,
    };
    let mut size = size.unwrap_or(template);
    if motor == MotorUnit::ImageEnhancements {
        size[0] = match frames {
            Frames::Absolute => 3,
            Frames::Incremental => 6,
        };
        if let Some(TaggedCoder::ImageFilteringSettings(items)) = tagged(coder) {
            if let Some(depth) = first_depth(items) {
                size[2] = within_limits(unit, area, [size[0], size[1], depth])[2];
            }
        }
    }
    size
}

fn text(field: &Field<String>) -> Option<&str> {
    known(field).map(|text| text.trim()).filter(|text| !text.is_empty())
}

/// The name a program gave the unit: of the unit, else of its bundle, else of its first channel
fn label(definition: &UnitDefinition) -> Option<&str> {
    let channels = known(&definition.device_grouping).map_or(&[][..], Vec::as_slice);
    text(&definition.friendly_name)
        .or_else(|| {
            channels
                .iter()
                .find_map(|channel| known(&channel.device_properties).and_then(|properties| text(&properties.bundle_id)))
        })
        .or_else(|| channels.first().and_then(|channel| text(&channel.friendly_name)))
}

/// Names that programs make up for pointers and positions, which say less than the names of the old core
fn is_generated_name(name: &str) -> bool {
    const TITLES: [&str; 3] = ["Spatial Pointer-", "Angular Pointer-", "Cartesian Position Sensor-"];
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
    TITLES.iter().any(|title| name.starts_with(title))
        || PREFIXES.iter().any(|prefix| {
            name.strip_prefix(prefix).is_some_and(|rest| {
                let number = rest.split("_ch").next().unwrap_or(rest);
                !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
            })
        })
}

fn area_name(unit: Unit, group: u16, area: usize, frames: Frames, definition: &UnitDefinition, coder: Option<&Coder>) -> String {
    let kind = unit.definition().name;
    if matches!(unit, Unit::Sensor(SensorUnit::MidiInput) | Unit::Motor(MotorUnit::MidiOutput)) {
        let part = if area == 0 { "Notes" } else { "Expression" };
        return match label(definition) {
            Some(label) => format!("{label} ({part})"),
            None => format!("{kind} ({part}) Unit {group}"),
        };
    }
    if unit == Unit::Motor(MotorUnit::PositionalServo) && area == 2 {
        return match text(&definition.friendly_name) {
            Some(name) => format!("{name} Speed"),
            None => "Positional Servo Speed".to_string(),
        };
    }
    let default = match (unit, frames) {
        (Unit::Sensor(SensorUnit::CartesianPosition), _) => "Cartesian Position Sensor".to_string(),
        (Unit::Motor(MotorUnit::SpatialPointer), Frames::Absolute) if pointer_width(coder) == Some(1) => "Spatial Pointer Speed".to_string(),
        (Unit::Motor(MotorUnit::SpatialPointer), Frames::Absolute) => "Spatial Pointer Absolute".to_string(),
        (Unit::Motor(MotorUnit::SpatialPointer), Frames::Incremental) => "Spatial Pointer Incremental".to_string(),
        (Unit::Motor(MotorUnit::AngularPointer), Frames::Absolute) => "Angular Pointer Absolute".to_string(),
        (Unit::Motor(MotorUnit::AngularPointer), Frames::Incremental) => "Angular Pointer Incremental".to_string(),
        _ => format!("{kind}-{group}-{area}"),
    };
    let generated_names_give_way = matches!(
        unit,
        Unit::Sensor(SensorUnit::CartesianPosition) | Unit::Motor(MotorUnit::SpatialPointer | MotorUnit::AngularPointer)
    );
    let base = if generated_names_give_way {
        text(&definition.friendly_name).filter(|name| !is_generated_name(name))
    } else {
        label(definition)
    };
    match base {
        Some(base) if base != default && unit.definition().areas.len() > 1 => format!("{base}-{area}"),
        Some(base) => base.to_string(),
        None => default,
    }
}
