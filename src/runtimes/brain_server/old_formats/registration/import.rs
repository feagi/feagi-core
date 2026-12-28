//! From the old JSON to requests for units, with the sizes the old core gave their areas and what they say about them

use super::format::{
    known, Coder, Entry, Field, FrameName, Item, LegacyRegistration, Loose, PoseSchemaName, PositioningName, Properties, ServoBlock, TaggedCoder, TextProperty,
    UnitDefinition, Units,
};
use super::{motor_key, sensor_key, CENTER_SEGMENT, SEGMENTS};
use crate::runtimes::brain_server::agent_unit::{description_of, AgentChannel, AgentRange, AgentUnit};
use core::num::NonZeroU16;
use crate::feagi_genome::basis::cortical_unit::{CorticalUnitSpawnRequest, Frames, MotorUnit, Placement, RequestError, SensorUnit, Unit};
use crate::feagi_io_units::{GivenName, PoseSchema};
use crate::feagi_agent_loop::description::{DescribedText, DescriptionFault, DescriptionRefused, WriteDescriptionError};
use std::collections::BTreeSet;

/// What the units of a registration ask for: first the motors, then the sensors, as the old core made them
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LegacyImport {
    pub units: Vec<LegacyUnitAreas>,
    pub refused: Vec<LegacyRefusedUnit>,
    pub left_out: Vec<LegacyLeftOut>,
}

/// Something a program said about a unit that can't be used. The unit registers without it, as in the old core
#[derive(Clone, Debug, PartialEq)]
pub struct LegacyLeftOut {
    /// What the JSON calls the kind
    pub key: String,
    pub group: u16,
    /// None for what was said about the whole unit
    pub channel: Option<u16>,
    pub fault: DescriptionFault,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LegacyUnitAreas {
    /// Its request passed `check`
    pub unit: AgentUnit,
    /// Of each area: which sides the JSON doesn't say, so that they are only a default
    pub default_sides: Vec<[bool; 3]>,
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
    #[error("FEAGI doesn't know the kind of body this pose asks for. Use one of these: HumanBody, HumanHand, HumanFace, Quadruped, Avian, Arthropod, Object6DoF or Custom")]
    PoseSchema,
    /// The old core gave all channels of this kind of sensor the columns of one
    #[error("Several channels of this sensor would share the columns of one")]
    SharedColumns,
    #[error("a channel number is not valid for this unit. {}", numbers_to_use(*channels))]
    ChannelNumber { channels: u16 },
    #[error("two channels have the number {channel}. Give each channel its own number. A channel without one takes its place in the list, counted from 0")]
    SameChannelNumber { channel: u16 },
    #[error(transparent)]
    Request(#[from] RequestError),
}

fn numbers_to_use(channels: u16) -> String {
    match channels {
        1 => "It has only one channel, so use 0".to_owned(),
        _ => format!("Use a whole number from 0 to {}", channels - 1),
    }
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
                Ok((unit, left_out)) => {
                    import.units.push(unit);
                    let left_out = left_out.into_iter().map(|(channel, fault)| LegacyLeftOut {
                        key: key.clone(),
                        group,
                        channel,
                        fault,
                    });
                    import.left_out.extend(left_out);
                }
                Err(reason) => refuse(Some(group), reason),
            }
        }
    }
}

fn read_unit(unit: Unit, group: u16, definition: &UnitDefinition, coder: Option<&Coder>) -> Result<(LegacyUnitAreas, Vec<LeftOut>), LegacyRefusal> {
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
    // Only a pose unit reads it. One that is there but names no kind of body is refused, not taken as the default
    let is_pose = unit == Unit::Motor(MotorUnit::PoseEstimation);
    let pose_schema = match flags.and_then(|flags| flags.pose_schema.as_ref().and_then(Option::as_ref)) {
        Some(Loose::Known(name)) if is_pose => Some(pose_schema_of(*name)),
        Some(Loose::Unknown(_)) if is_pose => return Err(LegacyRefusal::PoseSchema),
        _ => None,
    };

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
    if let Some(schema) = pose_schema {
        request = request.with_pose_schema(schema);
    }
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
    let mut default_sides = Vec::new();
    for area in 0..areas {
        let (size, are_default) = match unit {
            Unit::Sensor(sensor) => sensor_size(sensor, area, coder),
            Unit::Motor(motor) => motor_size(motor, area, frames, coder),
        };
        // The default depth of a pose follows its schema, so a size that nothing said is left to the request
        if !is_pose || are_default != [true; 3] {
            request = request.with_channel_size(area as u8, size)?;
        }
        default_sides.push(are_default);
    }
    request.check()?;
    let (described_channels, mut left_out) = described_channels(definition, channels.get())?;
    let mut unit = AgentUnit {
        name: given_name(unit, definition),
        step: step(coder),
        described_channels,
        ..AgentUnit::new(request)
    };
    leave_out_unusable(&mut unit, &mut left_out);
    Ok((LegacyUnitAreas { unit, default_sides }, left_out))
}

/// The channel it was said about, and what is wrong with it
type LeftOut = (Option<u16>, DescriptionFault);

/// Leaves only what can be used. What all units say together may still be too much
fn leave_out_unusable(unit: &mut AgentUnit, left_out: &mut Vec<LeftOut>) {
    while let Err(WriteDescriptionError::Refused(DescriptionRefused { place, fault })) = description_of(core::slice::from_ref(unit)) {
        let said = unit.described_channels.iter_mut().find(|said| Some(said.channel) == place.channel);
        match (fault, said) {
            (DescriptionFault::Text(DescribedText::UnitName, _), _) => unit.name = None,
            (DescriptionFault::StepOutOfRange | DescriptionFault::StepNotForThisUnit, _) => unit.step = None,
            (DescriptionFault::Text(DescribedText::ChannelName, _), Some(said)) => said.name = None,
            (DescriptionFault::Text(DescribedText::JointName, _), Some(said)) => said.joint = None,
            (DescriptionFault::Text(DescribedText::SourceName, _), Some(said)) => said.source = None,
            (DescriptionFault::Text(DescribedText::ActuatorName, _), Some(said)) => said.actuator = None,
            (
                DescriptionFault::Text(DescribedText::UnitOfMeasure, _)
                | DescriptionFault::RangeNotFinite
                | DescriptionFault::RangeEndsEqual
                | DescriptionFault::UnitOfMeasureLength,
                Some(said),
            ) => said.range = None,
            // The numbers of the channels were checked. Anything else is refused when it is registered
            _ => break,
        }
        left_out.push((place.channel, fault));
    }
    unit.described_channels.retain(says_something);
}

fn says_something(said: &AgentChannel) -> bool {
    let nothing = AgentChannel {
        channel: said.channel,
        ..AgentChannel::default()
    };
    *said != nothing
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

/// A size, and which of its sides the settings don't say
type ReadSize = ([u32; 3], [bool; 3]);

const ONLY_DEPTH_SAID: [bool; 3] = [true, true, false];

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
fn midi_size(unit: Unit, area: usize, coder: Option<&Coder>) -> Option<ReadSize> {
    let items = match (unit, tagged(coder)?) {
        (Unit::Sensor(_), TaggedCoder::MidiInput(items)) | (Unit::Motor(_), TaggedCoder::MidiOutput(items)) => items,
        _ => return None,
    };
    let Some(Item::Midi(midi)) = items.first() else { return None };
    non_zero([midi.note_columns, 1, midi.expression_depth])?;
    let (size, are_default) = if area == 0 {
        ([midi.note_columns, 1, 1], [false, true, true])
    } else {
        ([template(unit, area)[0], 1, midi.expression_depth], ONLY_DEPTH_SAID)
    };
    Some((within_limits(unit, area, size), are_default))
}

fn sensor_size(sensor: SensorUnit, area: usize, coder: Option<&Coder>) -> ReadSize {
    let unit = Unit::Sensor(sensor);
    let template = template(unit, area);
    if sensor == SensorUnit::MidiInput {
        return midi_size(unit, area, coder).unwrap_or((template, [true; 3]));
    }
    let (mut size, are_default) = encoder_size(area, coder, template).unwrap_or((template, [true; 3]));
    // A servo is read in one column, however many the encoder writes
    if sensor == SensorUnit::ServoEncoder {
        size[0] = template[0];
    }
    (size, are_default)
}

fn picture_size(coder: Option<&Coder>) -> Option<[u32; 3]> {
    let (Coder::Picture(block) | Coder::Tagged(TaggedCoder::CartesianPlane(block))) = coder? else {
        return None;
    };
    let resolution = &block.image_resolution;
    non_zero([resolution.width, resolution.height, block.color_channel_layout.count()?])
}

fn encoder_size(area: usize, coder: Option<&Coder>, template: [u32; 3]) -> Option<ReadSize> {
    let said = |size| Some((size, [false; 3]));
    let segments = match coder? {
        Coder::Picture(_) | Coder::Tagged(TaggedCoder::CartesianPlane(_)) => return said(picture_size(coder)?),
        Coder::Segments(block) | Coder::Tagged(TaggedCoder::SegmentedImageFrame(block)) => block,
        Coder::Tagged(TaggedCoder::AudioSpectrum(block)) => return said(non_zero([block.bin_count, block.phase_steps, 1])?),
        Coder::Tagged(TaggedCoder::MiscData(block)) => return said(non_zero([block.width, block.height, block.depth])?),
        Coder::Tagged(TaggedCoder::Percentage(items)) => {
            let depth = first_depth(items)?;
            let width = signed_width(items);
            return Some(([width.unwrap_or(template[0]), template[1], depth], [width.is_none(), true, false]));
        }
        _ => return None,
    };
    let resolution = segments.segment_xy_resolutions.get(*SEGMENTS.get(area)?)?;
    let colors = if area == CENTER_SEGMENT {
        &segments.center_color_channel
    } else {
        &segments.peripheral_color_channels
    };
    said(non_zero([resolution.width, resolution.height, colors.count()?])?)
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
fn motor_size(motor: MotorUnit, area: usize, frames: Frames, coder: Option<&Coder>) -> ReadSize {
    let unit = Unit::Motor(motor);
    let template = template(unit, area);
    let [width, height, _] = template;
    let with_depth = |depth: Option<u32>| depth.map(|depth| (within_limits(unit, area, [width, height, depth]), ONLY_DEPTH_SAID));
    let dimensions = |size: [u32; 3]| non_zero(size).map(|size| (within_limits(unit, area, size), [false; 3]));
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
                let asked = pointer_width(coder);
                let smallest_height = unit.definition().areas[area].size_smallest[1];
                let size = [asked.unwrap_or(width), smallest_height, block.depth];
                (within_limits(unit, area, size), [asked.is_none(), true, false])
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
    let (mut size, mut are_default) = size.unwrap_or((template, [true; 3]));
    if motor == MotorUnit::ImageEnhancements {
        size[0] = match frames {
            Frames::Absolute => 3,
            Frames::Incremental => 6,
        };
        if let Some(TaggedCoder::ImageFilteringSettings(items)) = tagged(coder) {
            if let Some(depth) = first_depth(items) {
                size[2] = within_limits(unit, area, [size[0], size[1], depth])[2];
                are_default[2] = false;
            }
        }
    }
    (size, are_default)
}

fn text(field: &Field<String>) -> Option<&str> {
    known(field).map(|text| text.trim()).filter(|text| !text.is_empty())
}

/// The name a program gave the unit: of the unit, else of its bundle, else of its first channel
fn given_name(unit: Unit, definition: &UnitDefinition) -> Option<String> {
    let own = text(&definition.friendly_name);
    if matches!(
        unit,
        Unit::Sensor(SensorUnit::CartesianPosition) | Unit::Motor(MotorUnit::SpatialPointer | MotorUnit::AngularPointer)
    ) {
        return own.filter(|name| !is_generated_name(name)).map(str::to_owned);
    }
    if let Some(own) = own {
        return Some(own.to_owned());
    }
    let channels = known(&definition.device_grouping).map_or(&[][..], Vec::as_slice);
    let bundle = channels
        .iter()
        .find_map(|channel| known(&channel.device_properties).and_then(|properties| text(&properties.bundle_id)));
    let other = bundle.or_else(|| channels.first().and_then(|channel| text(&channel.friendly_name)));
    // The program didn't mean these for the unit, so one that can't be used is no reason to refuse it
    other.filter(|name| GivenName::new(name).is_ok()).map(str::to_owned)
}

/// The step of a servo that is moved in steps comes after the speeds
fn step(coder: Option<&Coder>) -> Option<f32> {
    let TaggedCoder::PositionalServoTargetSpeed(ServoBlock::List(items)) = tagged(coder)? else {
        return None;
    };
    match items.get(3)? {
        Item::Number(step) => Some(*step),
        Item::Depth(whole) => Some(whole.get() as f32),
        _ => None,
    }
}

/// What the program said about the channels, by their numbers. Those of pointers past the only channel are left out.
/// A wrong number is refused, as what is said would be about another joint
fn described_channels(definition: &UnitDefinition, channels: u16) -> Result<(Vec<AgentChannel>, Vec<LeftOut>), LegacyRefusal> {
    let grouped = known(&definition.device_grouping).map_or(&[][..], Vec::as_slice);
    let mut numbers = BTreeSet::new();
    let mut described = Vec::new();
    let mut left_out = Vec::new();
    for (sent, place) in grouped.iter().zip(0..channels) {
        let channel = match sent.channel_index_override.as_ref().and_then(Option::as_ref) {
            None => place,
            Some(Loose::Known(number)) => *number,
            Some(Loose::Unknown(_)) => channels,
        };
        if channel >= channels {
            return Err(LegacyRefusal::ChannelNumber { channels });
        }
        if !numbers.insert(channel) {
            return Err(LegacyRefusal::SameChannelNumber { channel });
        }
        let property = |field: fn(&Properties) -> &Field<TextProperty>| {
            let text = known(field(known(&sent.device_properties)?))?.get().trim();
            (!text.is_empty()).then(|| text.to_owned())
        };
        let range = match sent.physical_range.as_ref().and_then(Option::as_ref) {
            None => None,
            Some(Loose::Known(range)) => Some(AgentRange {
                value_at_0: range.value_at_0,
                value_at_1: range.value_at_1,
                unit_of_measure: range.unit.trim().to_owned(),
            }),
            Some(Loose::Unknown(_)) => {
                left_out.push((Some(channel), DescriptionFault::RangeNotFinite));
                None
            }
        };
        described.push(AgentChannel {
            channel,
            name: text(&sent.friendly_name).map(str::to_owned),
            joint: property(|properties| &properties.joint_name),
            source: property(|properties| &properties.source_entity),
            actuator: property(|properties| &properties.actuator_name),
            range,
        });
    }
    Ok((described, left_out))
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

fn pose_schema_of(name: PoseSchemaName) -> PoseSchema {
    match name {
        PoseSchemaName::HumanBody => PoseSchema::HumanBody,
        PoseSchemaName::HumanHand => PoseSchema::HumanHand,
        PoseSchemaName::HumanFace => PoseSchema::HumanFace,
        PoseSchemaName::Quadruped => PoseSchema::Quadruped,
        PoseSchemaName::Avian => PoseSchema::Avian,
        PoseSchemaName::Arthropod => PoseSchema::Arthropod,
        PoseSchemaName::Object6DoF => PoseSchema::Object6DoF,
        PoseSchemaName::Custom => PoseSchema::Custom,
    }
}
