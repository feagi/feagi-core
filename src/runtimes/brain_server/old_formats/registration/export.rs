//! Unit requests back to old registration JSON. Every kind is written; settings the old JSON can't say are left empty.

use super::format::{
    Channel, Coder, Colors, Depth, DimensionsBlock, Entry, Flags, FrameName, Item, LegacyRegistration, Loose, MidiBlock, Other, PictureBlock,
    PointerBlock, PoseSchemaName, PositioningName, Properties, RangeBlock, Resolution, SegmentsBlock, ServoBlock, SpectrumBlock, TaggedCoder, TextProperty, TextType,
    UnitDefinition, Units,
};
use super::{motor_key, sensor_key, CENTER_SEGMENT, SEGMENTS};
use crate::runtimes::brain_server::agent_unit::{AgentChannel, AgentUnit};
use crate::feagi_genome::basis::cortical_unit::{AreaCoding, Frames, MotorUnit, Placement, RequestError, SensorUnit, Unit};
use crate::feagi_io_units::PoseSchema;
use serde_json::json;

impl LegacyRegistration {
    /// The units of an agent, all of which `check` took. Others are left out
    pub fn from_units(units: &[AgentUnit]) -> LegacyRegistration {
        let (mut sensors, mut motors) = (Units::new(), Units::new());
        for unit in units {
            let Ok(entry) = entry(unit) else { continue };
            let (units, key) = match unit.request.unit() {
                Unit::Sensor(sensor) => (&mut sensors, sensor_key(sensor)),
                Unit::Motor(motor) => (&mut motors, motor_key(motor)),
            };
            if let Loose::Known(entries) = units.entry(key.to_string()).or_insert_with(|| Loose::Known(Vec::new())) {
                entries.push(entry);
            }
        }
        let mut other = Other::new();
        other.insert("feedbacks".to_string(), json!({ "registered_feedbacks": [] }));
        LegacyRegistration {
            input_units_and_encoder_properties: Some(Some(sensors)),
            output_units_and_decoder_properties: Some(Some(motors)),
            other,
        }
    }
}

fn value<T>(value: T) -> Option<Option<Loose<T>>> {
    Some(Some(Loose::Known(value)))
}

fn pose_schema_name(schema: PoseSchema) -> PoseSchemaName {
    match schema {
        PoseSchema::HumanBody => PoseSchemaName::HumanBody,
        PoseSchema::HumanHand => PoseSchemaName::HumanHand,
        PoseSchema::HumanFace => PoseSchemaName::HumanFace,
        PoseSchema::Quadruped => PoseSchemaName::Quadruped,
        PoseSchema::Avian => PoseSchemaName::Avian,
        PoseSchema::Arthropod => PoseSchemaName::Arthropod,
        PoseSchema::Object6DoF => PoseSchemaName::Object6DoF,
        PoseSchema::Custom => PoseSchemaName::Custom,
    }
}

fn entry(unit: &AgentUnit) -> Result<Entry, RequestError> {
    let request = &unit.request;
    let checked = request.check()?;
    let channels = request.channels().get();
    // The sizes of one channel
    let areas: Vec<([u32; 3], AreaCoding)> = checked
        .areas(0)
        .map(|area| {
            let [width, height, depth] = area.size();
            ([width / u32::from(channels), height, depth], area.unit_area().coding())
        })
        .collect();
    let coder = coder(unit, &areas).unwrap_or_else(|| Coder::Unknown(json!({})));

    // The old programs expect these keys on every channel
    let mut channel = Channel {
        friendly_name: Some(None),
        channel_index_override: Some(None),
        ..Channel::default()
    };
    channel.other.insert("pipeline_stages".to_string(), json!([]));
    channel.device_properties = value(Default::default());
    // Each at the place of its number, so that no program has to be told the number
    let mut channel_list = vec![channel; usize::from(channels)];
    for said in &unit.described_channels {
        if let Some(channel) = channel_list.get_mut(usize::from(said.channel)) {
            describe(channel, said);
        }
    }

    let mut flags = Flags {
        frame_change_handling: value(match request.frames() {
            Frames::Absolute => FrameName::Absolute,
            Frames::Incremental => FrameName::Incremental,
        }),
        percentage_neuron_positioning: value(positioning(request.placement())),
        pose_schema: request.pose_schema().and_then(|schema| value(pose_schema_name(schema))),
        ..Flags::default()
    };
    if let Some(role) = checked.areas(0).next() {
        if let Unit::Sensor(_) = request.unit() {
            flags.sensory_hold_last_frame = value(role.unit_area().hold_last_frame());
        }
    }
    let definition = UnitDefinition {
        friendly_name: Some(unit.name.clone().map(Loose::Known)),
        cortical_unit_index: value(request.group()),
        io_configuration_flags: value(flags),
        device_grouping: value(channel_list),
        ..UnitDefinition::default()
    };
    Ok(Entry::Pair((definition, coder)))
}

fn describe(channel: &mut Channel, said: &AgentChannel) {
    let property = |text: &Option<String>| {
        let typed = |text: &String| TextProperty::Typed {
            r#type: TextType::String,
            value: text.clone(),
        };
        text.as_ref().and_then(|text| value(typed(text)))
    };
    channel.friendly_name = Some(said.name.clone().map(Loose::Known));
    channel.device_properties = value(Properties {
        joint_name: property(&said.joint),
        source_entity: property(&said.source),
        actuator_name: property(&said.actuator),
        ..Properties::default()
    });
    let range = said.range.as_ref().map(|range| RangeBlock {
        value_at_0: range.value_at_0,
        value_at_1: range.value_at_1,
        unit: range.unit_of_measure.clone(),
    });
    channel.physical_range = range.and_then(value);
}

fn positioning(placement: Placement) -> PositioningName {
    match placement {
        Placement::Linear => PositioningName::Linear,
        Placement::Fractional => PositioningName::Fractional,
    }
}

fn depth(value: u32) -> Item {
    Item::Depth(Depth::Wrapped { value })
}

fn positioning_item(placement: Placement) -> Item {
    Item::Text(
        match placement {
            Placement::Linear => "Linear",
            Placement::Fractional => "Fractional",
        }
        .to_string(),
    )
}

/// None if the old settings can't say the sizes of the areas
fn coder(unit: &AgentUnit, areas: &[([u32; 3], AreaCoding)]) -> Option<Coder> {
    let (step, placement) = (unit.step, unit.request.placement());
    let unit = unit.request.unit();
    let &(size, coding) = areas.first()?;
    let [width, height, z] = size;
    let are_alike = areas.iter().all(|(size, _)| size[2] == z);
    let dimensions = || DimensionsBlock { width, height, depth: z };
    let pointer = || PointerBlock {
        depth: z,
        width: value(width),
        height: value(height),
    };
    let spectrum = || SpectrumBlock {
        bin_count: width,
        phase_steps: height,
    };
    let percentage = || {
        let AreaCoding::Percentage { values, signed, .. } = coding else {
            return None;
        };
        are_alike.then(|| {
            TaggedCoder::Percentage(vec![
                depth(z),
                positioning_item(placement),
                Item::Flag(signed),
                Item::Text(format!("D{}", values.count())),
            ])
        })
    };
    // The depth is that of the second area, for the controls
    let midi = || {
        let ([_, _, expression_depth], _) = areas.get(1)?;
        let block = MidiBlock {
            note_columns: width,
            expression_depth: *expression_depth,
        };
        Some(vec![Item::Midi(block), positioning_item(placement)])
    };
    let tagged = match unit {
        Unit::Sensor(SensorUnit::DigitalGpio) | Unit::Motor(MotorUnit::DigitalGpioOutput) => return Some(Coder::Unknown(json!("Boolean"))),
        Unit::Sensor(
            SensorUnit::Infrared
            | SensorUnit::Proximity
            | SensorUnit::Shock
            | SensorUnit::Battery
            | SensorUnit::ServoEncoder
            | SensorUnit::Force
            | SensorUnit::AnalogGpio
            | SensorUnit::CountInput
            | SensorUnit::RawImu
            | SensorUnit::SmartImu
            | SensorUnit::CartesianPosition,
        )
        | Unit::Motor(MotorUnit::RotaryMotor | MotorUnit::CountOutput | MotorUnit::AnalogGpioOutput) => percentage()?,
        Unit::Sensor(SensorUnit::MiscInput | SensorUnit::TextInput | SensorUnit::DepthMap | SensorUnit::ObjectSegmentationInput)
        | Unit::Motor(MotorUnit::MiscOutput | MotorUnit::TextOutput | MotorUnit::ObjectSegmentationOutput) => TaggedCoder::MiscData(dimensions()),
        Unit::Sensor(SensorUnit::SimpleVision) | Unit::Motor(MotorUnit::SimpleVisionOutput) => TaggedCoder::CartesianPlane(picture(size)?),
        Unit::Sensor(SensorUnit::SegmentedVision) => TaggedCoder::SegmentedImageFrame(segments(areas)?),
        Unit::Sensor(SensorUnit::AudioInput) | Unit::Motor(MotorUnit::AudioOutput) => TaggedCoder::AudioSpectrum(spectrum()),
        Unit::Sensor(SensorUnit::MidiInput) => TaggedCoder::MidiInput(midi()?),
        Unit::Motor(MotorUnit::MidiOutput) => TaggedCoder::MidiOutput(midi()?),
        Unit::Motor(MotorUnit::PoseEstimation) => TaggedCoder::PoseEstimation(dimensions()),
        Unit::Motor(MotorUnit::Muscle) => TaggedCoder::Muscle(vec![depth(z), positioning_item(placement)]),
        // FEAGI doesn't know the speed of each channel, which comes before the step. Depths that differ are left unsaid
        Unit::Motor(MotorUnit::PositionalServo) => match step {
            None if are_alike => TaggedCoder::PositionalServo(ServoBlock::List(vec![depth(z), positioning_item(placement)])),
            None => return None,
            Some(step) => TaggedCoder::PositionalServoTargetSpeed(ServoBlock::List(vec![
                if are_alike { depth(z) } else { Item::Unknown(json!(null)) },
                positioning_item(placement),
                Item::Unknown(json!([])),
                Item::Number(step),
            ])),
        },
        // The old settings have no place for the width and height of the area for the direction
        Unit::Motor(MotorUnit::Gaze) => {
            let ([_, _, size_depth], _) = areas.get(1)?;
            TaggedCoder::GazeProperties(vec![depth(z), depth(*size_depth), positioning_item(placement)])
        }
        Unit::Motor(MotorUnit::ImageEnhancements) => {
            TaggedCoder::ImageFilteringSettings(vec![depth(z), depth(z), depth(z), positioning_item(placement)])
        }
        Unit::Motor(MotorUnit::SpatialPointer) => TaggedCoder::SpatialPointer(pointer()),
        Unit::Motor(MotorUnit::AngularPointer) => TaggedCoder::AngularPointer(pointer()),
    };
    Some(Coder::Tagged(tagged))
}

fn picture([width, height, colors]: [u32; 3]) -> Option<PictureBlock> {
    Some(PictureBlock {
        image_resolution: resolution(width, height),
        color_channel_layout: Colors::of(colors)?,
    })
}

fn resolution(width: u32, height: u32) -> Resolution {
    Resolution { width, height }
}

/// None if the pictures around the center don't all have the same colors
fn segments(areas: &[([u32; 3], AreaCoding)]) -> Option<SegmentsBlock> {
    let colors_at = |place: usize| areas.get(place).map(|([_, _, colors], _)| *colors);
    let around = colors_at(0)?;
    if !(0..SEGMENTS.len()).all(|place| place == CENTER_SEGMENT || colors_at(place) == Some(around)) {
        return None;
    }
    let sizes = SEGMENTS.iter().zip(areas);
    Some(SegmentsBlock {
        segment_xy_resolutions: sizes
            .map(|(name, ([width, height, _], _))| (name.to_string(), resolution(*width, *height)))
            .collect(),
        center_color_channel: Colors::of(colors_at(CENTER_SEGMENT)?)?,
        peripheral_color_channels: Colors::of(around)?,
    })
}
