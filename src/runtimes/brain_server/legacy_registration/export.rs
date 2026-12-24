//! From requests for units back to the old JSON, for agents that registered without it. Only settings that a request says
//! in full are written. A unit whose settings need more, such as the colour space of a picture or the sample rate of a
//! sound, is listed as not written instead of getting made up values.

use super::format::{
    Channel, Coder, Depth, DimensionsBlock, Entry, Flags, FrameName, Item, LegacyRegistration, Loose, MidiBlock, Other, PositioningName, ServoBlock,
    TaggedCoder, UnitDefinition, Units,
};
use super::{MOTOR_KEYS, SENSOR_KEYS};
use feagi_genome::basis::cortical_unit::{AreaCoding, CorticalUnitSpawnRequest, Frames, MotorUnit, Placement, RequestError, SensorUnit, Unit};
use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq)]
pub struct LegacyExport {
    pub registration: LegacyRegistration,
    pub unwritten: Vec<UnwrittenUnit>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UnwrittenUnit {
    pub request: CorticalUnitSpawnRequest,
    pub reason: UnwrittenReason,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum UnwrittenReason {
    #[error("The old core had no unit of this kind")]
    NoSuchKind,
    #[error("The settings of this kind need more than the request says")]
    NeedsMore,
    #[error("The areas of the unit differ in a way the old settings can't say")]
    AreasDiffer,
    #[error(transparent)]
    Request(#[from] RequestError),
}

impl LegacyRegistration {
    pub fn from_requests(requests: &[CorticalUnitSpawnRequest]) -> LegacyExport {
        let (mut sensors, mut motors) = (Units::new(), Units::new());
        let mut unwritten = Vec::new();
        for request in requests {
            let (units, key) = match request.unit() {
                Unit::Sensor(sensor) => (&mut sensors, SENSOR_KEYS.iter().find(|(_, unit)| *unit == sensor).map(|(key, _)| *key)),
                Unit::Motor(motor) => (&mut motors, MOTOR_KEYS.iter().find(|(_, unit)| *unit == motor).map(|(key, _)| *key)),
            };
            let written = key.ok_or(UnwrittenReason::NoSuchKind).and_then(|key| Ok((key, entry(request)?)));
            match written {
                Ok((key, entry)) => {
                    if let Loose::Known(entries) = units.entry(key.to_string()).or_insert_with(|| Loose::Known(Vec::new())) {
                        entries.push(entry);
                    }
                }
                Err(reason) => unwritten.push(UnwrittenUnit { request: *request, reason }),
            }
        }
        let mut other = Other::new();
        other.insert("feedbacks".to_string(), json!({ "registered_feedbacks": [] }));
        LegacyExport {
            registration: LegacyRegistration {
                input_units_and_encoder_properties: Some(Some(sensors)),
                output_units_and_decoder_properties: Some(Some(motors)),
                other,
            },
            unwritten,
        }
    }
}

fn value<T>(value: T) -> Option<Option<Loose<T>>> {
    Some(Some(Loose::Known(value)))
}

fn entry(request: &CorticalUnitSpawnRequest) -> Result<Entry, UnwrittenReason> {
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
    let coder = coder(request.unit(), &areas)?;

    // The old programs expect these keys on every channel
    let mut channel = Channel {
        friendly_name: Some(None),
        ..Channel::default()
    };
    channel.other.insert("channel_index_override".to_string(), Value::Null);
    channel.other.insert("pipeline_stages".to_string(), json!([]));
    channel.device_properties = value(Default::default());

    let mut flags = Flags {
        frame_change_handling: value(match request.frames() {
            Frames::Absolute => FrameName::Absolute,
            Frames::Incremental => FrameName::Incremental,
        }),
        percentage_neuron_positioning: value(positioning(request.placement())),
        ..Flags::default()
    };
    if let Some(role) = checked.areas(0).next() {
        if let Unit::Sensor(_) = request.unit() {
            flags.sensory_hold_last_frame = value(role.unit_area().hold_last_frame());
        }
    }
    let definition = UnitDefinition {
        friendly_name: Some(None),
        cortical_unit_index: value(request.group()),
        io_configuration_flags: value(flags),
        device_grouping: value(vec![channel; usize::from(channels)]),
        ..UnitDefinition::default()
    };
    Ok(Entry::Pair((definition, coder)))
}

fn positioning(placement: Placement) -> PositioningName {
    match placement {
        Placement::Linear => PositioningName::Linear,
        Placement::Fractional => PositioningName::Fractional,
    }
}

fn depth(value: u32) -> Item {
    Item::Depth(Depth::Wrapped { value, other: Other::new() })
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

fn coder(unit: Unit, areas: &[([u32; 3], AreaCoding)]) -> Result<Coder, UnwrittenReason> {
    let Some(&([width, height, z], coding)) = areas.first() else {
        return Err(UnwrittenReason::NeedsMore);
    };
    let dimensions = DimensionsBlock {
        width,
        height,
        depth: z,
        other: Other::new(),
    };
    let alike = areas.iter().all(|(size, _)| size[2] == z);
    let placement = match coding {
        AreaCoding::Percentage { placement, .. } => placement,
        _ => Placement::Linear,
    };
    let percentage = || {
        let AreaCoding::Percentage { values, signed, .. } = coding else {
            return Err(UnwrittenReason::NeedsMore);
        };
        if !alike {
            return Err(UnwrittenReason::AreasDiffer);
        }
        Ok(Coder::Tagged(TaggedCoder::Percentage(vec![
            depth(z),
            positioning_item(placement),
            Item::Flag(signed),
            Item::Text(format!("D{}", values.count())),
        ])))
    };
    let midi = || {
        let [_, ([_, _, expression_depth], coding)] = areas else {
            return Err(UnwrittenReason::NeedsMore);
        };
        let placement = match coding {
            AreaCoding::Percentage { placement, .. } => *placement,
            _ => Placement::Linear,
        };
        Ok(vec![
            Item::Midi(MidiBlock {
                note_columns: width,
                expression_depth: *expression_depth,
                other: Other::new(),
            }),
            positioning_item(placement),
        ])
    };
    let tagged = match unit {
        Unit::Sensor(SensorUnit::DigitalGpio) => return Ok(Coder::Unknown(json!("Boolean"))),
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
        | Unit::Motor(MotorUnit::RotaryMotor | MotorUnit::CountOutput) => return percentage(),
        Unit::Sensor(SensorUnit::MiscInput) | Unit::Motor(MotorUnit::MiscOutput) => TaggedCoder::MiscData(dimensions),
        Unit::Motor(MotorUnit::PoseEstimation) => TaggedCoder::PoseEstimation(dimensions),
        Unit::Motor(MotorUnit::Muscle) => TaggedCoder::Muscle(vec![depth(z), positioning_item(placement)]),
        Unit::Motor(MotorUnit::PositionalServo) if alike => {
            TaggedCoder::PositionalServo(ServoBlock::List(vec![depth(z), positioning_item(placement)]))
        }
        Unit::Motor(MotorUnit::PositionalServo) => return Err(UnwrittenReason::AreasDiffer),
        Unit::Sensor(SensorUnit::MidiInput) => TaggedCoder::MidiInput(midi()?),
        Unit::Motor(MotorUnit::MidiOutput) => TaggedCoder::MidiOutput(midi()?),
        _ => return Err(UnwrittenReason::NeedsMore),
    };
    Ok(Coder::Tagged(tagged))
}
