//! What an agent may add to its registration to describe itself: names of units and channels, ranges and steps.
//! Small records after the request. Each stands alone, and a brain skips the kinds it doesn't know

use core::fmt;
use crate::basis::quantization::quantizable::{PercentageUnsigned, QuantizedUnsignedPercentageTrait};
use crate::feagi_io_units::{check_given_name, CorticalUnitSpawnRequest, GivenNameError, MotorUnit, Unit, MAX_GIVEN_NAME_BYTES};
use serde::{Deserialize, Serialize};

/// Of the whole message, the request included
pub const MAX_DESCRIBED_REGISTRATION_BYTES: usize = 64 * 1024;

pub const MAX_UNIT_OF_MEASURE_BYTES: usize = 16;

/// Four names, a range and the place in it, each with its length
const MAX_CONTENT_BYTES: usize = 4 * (MAX_GIVEN_NAME_BYTES + 2) + (MAX_UNIT_OF_MEASURE_BYTES + 10) + 4;

const UNIT_KIND: u8 = 0;
const CHANNEL_KIND: u8 = 1;

/// Older brains skip kinds below this number. From it on they refuse the agent, for all that limits motion
const FIRST_REQUIRED_KIND: u8 = u32::BITS as u8;

/// One record in the message
#[derive(Serialize, Deserialize)]
struct Record<'a> {
    kind: u8,
    content: &'a [u8],
}

/// What a record is about. In a message they come in this order, each once: a unit, then its channels
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct DescribedPlace {
    /// The place of the unit in the request
    pub unit: u8,
    /// None for the unit itself
    pub channel: Option<u16>,
}

impl fmt::Display for DescribedPlace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.channel {
            Some(channel) => write!(f, "Unit {}, channel {channel} (both counted from 0)", self.unit),
            None => write!(f, "Unit {} (counted from 0)", self.unit),
        }
    }
}

/// The part of the range that one full command moves. Above 0 and at most 1
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct CommandStep(PercentageUnsigned<f32>);

impl CommandStep {
    pub fn new(step: f32) -> Result<Self, DescriptionFault> {
        match PercentageUnsigned::new_checked(step) {
            Ok(step) if step != PercentageUnsigned::ZERO_PERCENT => Ok(Self(step)),
            _ => Err(DescriptionFault::StepOutOfRange),
        }
    }

    pub fn get(self) -> f32 {
        self.0.get_decimal()
    }
}

/// What the values 0 and 1 of a channel are on the body
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct PhysicalRange<'a> {
    value_at_0: f32,
    value_at_1: f32,
    unit_of_measure: &'a str,
}

impl<'a> PhysicalRange<'a> {
    pub fn new(value_at_0: f32, value_at_1: f32, unit_of_measure: &'a str) -> Result<Self, DescriptionFault> {
        if !(value_at_0.is_finite() && value_at_1.is_finite()) {
            return Err(DescriptionFault::RangeNotFinite);
        }
        if value_at_0 == value_at_1 {
            return Err(DescriptionFault::RangeEndsEqual);
        }
        if unit_of_measure.len() > MAX_UNIT_OF_MEASURE_BYTES {
            return Err(DescriptionFault::UnitOfMeasureLength);
        }
        check_given_name(unit_of_measure).map_err(|error| match error {
            GivenNameError::NotShown => DescriptionFault::Text(DescribedText::UnitOfMeasure, error),
            GivenNameError::Empty | GivenNameError::TooLong => DescriptionFault::UnitOfMeasureLength,
        })?;
        // Adding 0 turns -0 into 0, so that equal ranges have equal bits
        Ok(Self {
            value_at_0: value_at_0 + 0.0,
            value_at_1: value_at_1 + 0.0,
            unit_of_measure,
        })
    }

    pub fn value_at_0(&self) -> f32 {
        self.value_at_0
    }

    pub fn value_at_1(&self) -> f32 {
        self.value_at_1
    }

    pub fn unit_of_measure(&self) -> &'a str {
        self.unit_of_measure
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct UnitDescription<'a> {
    pub unit: u8,
    pub name: Option<&'a str>,
    pub step: Option<CommandStep>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct ChannelDescription<'a> {
    pub unit: u8,
    pub channel: u16,
    pub name: Option<&'a str>,
    pub joint: Option<&'a str>,
    pub source: Option<&'a str>,
    pub actuator: Option<&'a str>,
    pub range: Option<PhysicalRange<'a>>,
}

/// [`UnitDescription`] as it arrives, not checked
#[derive(Deserialize)]
struct SentUnit<'a> {
    unit: u8,
    #[serde(borrow)]
    name: Option<&'a str>,
    step: Option<f32>,
}

/// [`ChannelDescription`] as it arrives, not checked
#[derive(Deserialize)]
struct SentChannel<'a> {
    unit: u8,
    channel: u16,
    #[serde(borrow)]
    name: Option<&'a str>,
    joint: Option<&'a str>,
    source: Option<&'a str>,
    actuator: Option<&'a str>,
    range: Option<(f32, f32, &'a str)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DescriptionRecord<'a> {
    Unit(UnitDescription<'a>),
    Channel(ChannelDescription<'a>),
}

impl<'a> DescriptionRecord<'a> {
    pub fn place(&self) -> DescribedPlace {
        match self {
            Self::Unit(unit) => DescribedPlace {
                unit: unit.unit,
                channel: None,
            },
            Self::Channel(channel) => DescribedPlace {
                unit: channel.unit,
                channel: Some(channel.channel),
            },
        }
    }

    /// If nothing is given
    fn is_empty(&self) -> bool {
        match *self {
            Self::Unit(UnitDescription { unit, .. }) => *self == Self::Unit(UnitDescription { unit, ..Default::default() }),
            Self::Channel(ChannelDescription { unit, channel, .. }) => {
                *self
                    == Self::Channel(ChannelDescription {
                        unit,
                        channel,
                        ..Default::default()
                    })
            }
        }
    }

    fn check(&self, units: &[CorticalUnitSpawnRequest]) -> Result<(), DescriptionRefused> {
        let place = self.place();
        check_place(units, place)?;
        let checked = match self {
            // Programs read the step back from servos only
            Self::Unit(unit) if unit.step.is_some() && units[usize::from(unit.unit)].unit() != Unit::Motor(MotorUnit::PositionalServo) => {
                Err(DescriptionFault::StepNotForThisUnit)
            }
            Self::Unit(unit) => check_name(DescribedText::UnitName, unit.name),
            Self::Channel(channel) => check_name(DescribedText::ChannelName, channel.name)
                .and_then(|()| check_name(DescribedText::JointName, channel.joint))
                .and_then(|()| check_name(DescribedText::SourceName, channel.source))
                .and_then(|()| check_name(DescribedText::ActuatorName, channel.actuator)),
        };
        checked.map_err(|fault| DescriptionRefused { place, fault })
    }

    /// Reads what a record holds. None for a kind that may be skipped
    fn read(record: &Record<'a>, at: u32, units: &[CorticalUnitSpawnRequest]) -> Result<Option<Self>, ReadDescriptionError> {
        let unreadable = |place| {
            let kind = Some(record.kind);
            ReadDescriptionError::Unreadable(UnreadablePart { kind, place, at })
        };
        let refused = |place, fault| ReadDescriptionError::Refused(DescriptionRefused { place, fault });
        let read = match record.kind {
            UNIT_KIND => {
                let sent: SentUnit = read_all(record.content).ok_or_else(|| {
                    let unit = postcard::take_from_bytes(record.content).ok();
                    unreadable(unit.map(|(unit, _)| DescribedPlace { unit, channel: None }))
                })?;
                let place = DescribedPlace {
                    unit: sent.unit,
                    channel: None,
                };
                check_place(units, place).map_err(ReadDescriptionError::Refused)?;
                Self::Unit(UnitDescription {
                    unit: sent.unit,
                    name: sent.name,
                    step: sent.step.map(CommandStep::new).transpose().map_err(|fault| refused(place, fault))?,
                })
            }
            CHANNEL_KIND => {
                let place = |unit, channel| DescribedPlace {
                    unit,
                    channel: Some(channel),
                };
                let sent: SentChannel = read_all(record.content).ok_or_else(|| {
                    let start = postcard::take_from_bytes(record.content).ok();
                    unreadable(start.map(|((unit, channel), _)| place(unit, channel)))
                })?;
                let place = place(sent.unit, sent.channel);
                check_place(units, place).map_err(ReadDescriptionError::Refused)?;
                let range = sent
                    .range
                    .map(|(at_0, at_1, unit_of_measure)| PhysicalRange::new(at_0, at_1, unit_of_measure));
                Self::Channel(ChannelDescription {
                    unit: sent.unit,
                    channel: sent.channel,
                    name: sent.name,
                    joint: sent.joint,
                    source: sent.source,
                    actuator: sent.actuator,
                    range: range.transpose().map_err(|fault| refused(place, fault))?,
                })
            }
            FIRST_REQUIRED_KIND.. => return Err(ReadDescriptionError::NeedsNewerFeagi { kind: record.kind }),
            _ => return Ok(None),
        };
        // No agent library sends one that says nothing
        if read.is_empty() {
            return Err(unreadable(Some(read.place())));
        }
        read.check(units).map_err(ReadDescriptionError::Refused)?;
        Ok(Some(read))
    }
}

/// None if it can't be read, or if something is left over
fn read_all<'a, Sent: Deserialize<'a>>(content: &'a [u8]) -> Option<Sent> {
    let (sent, rest) = postcard::take_from_bytes(content).ok()?;
    rest.is_empty().then_some(sent)
}

fn check_place(units: &[CorticalUnitSpawnRequest], place: DescribedPlace) -> Result<(), DescriptionRefused> {
    let fault = match (units.get(usize::from(place.unit)), place.channel) {
        (None, None) => DescriptionFault::NoSuchUnit,
        (None, Some(_)) => DescriptionFault::NoSuchUnitOfChannel,
        (Some(unit), Some(channel)) if channel >= unit.channels().get() => DescriptionFault::NoSuchChannel,
        _ => return Ok(()),
    };
    Err(DescriptionRefused { place, fault })
}

fn check_name(which: DescribedText, name: Option<&str>) -> Result<(), DescriptionFault> {
    name.map_or(Ok(()), check_given_name).map_err(|error| DescriptionFault::Text(which, error))
}

/// Checks the records and writes them into `message` after its first `start` bytes, which hold the request.
/// They can come in any order, and empty ones are left out. Gives how long the message is then
pub fn write_description(
    message: &mut [u8],
    start: usize,
    units: &[CorticalUnitSpawnRequest],
    records: &[DescriptionRecord<'_>],
) -> Result<usize, WriteDescriptionError> {
    let full = match message.len() {
        ..MAX_DESCRIBED_REGISTRATION_BYTES => WriteDescriptionError::BufferTooSmall,
        _ => WriteDescriptionError::TooLarge,
    };
    let end = message.len().min(MAX_DESCRIBED_REGISTRATION_BYTES);
    let mut free = message.get_mut(start..end).ok_or(full)?;
    let mut write = |record: &DescriptionRecord| -> Result<(), WriteDescriptionError> {
        record.check(units)?;
        let mut content = [0; MAX_CONTENT_BYTES];
        let (kind, content) = match record {
            DescriptionRecord::Unit(unit) => (UNIT_KIND, postcard::to_slice(unit, &mut content)),
            DescriptionRecord::Channel(channel) => (CHANNEL_KIND, postcard::to_slice(channel, &mut content)),
        };
        let content = content.map_err(|_| full)?;
        let written = postcard::to_slice(&Record { kind, content }, free).map_err(|_| full)?.len();
        free = &mut core::mem::take(&mut free)[written..];
        Ok(())
    };
    let given = || records.iter().filter(|record| !record.is_empty());
    if given().map(DescriptionRecord::place).is_sorted_by(|one, next| one < next) {
        given().try_for_each(write)?;
    } else {
        // Looks through all of them for each, as sorting them would need a copy
        let mut last = None;
        while let Some(record) = given().filter(|record| Some(record.place()) > last).min_by_key(|record| record.place()) {
            let place = record.place();
            if given().filter(|other| other.place() == place).count() > 1 {
                let fault = DescriptionFault::DescribedTwice;
                return Err(DescriptionRefused { place, fault }.into());
            }
            write(record)?;
            last = Some(place);
        }
    }
    let left = free.len();
    Ok(end - left)
}

/// The records of a message, read and checked
#[derive(Clone, Copy, Debug)]
pub struct Description<'a> {
    records: &'a [u8],
    units: &'a [CorticalUnitSpawnRequest],
    skipped_kinds: u32,
}

impl<'a> Description<'a> {
    /// Reads the rest of a message after the request with these units, which took `start` bytes
    pub fn read(records: &'a [u8], start: usize, units: &'a [CorticalUnitSpawnRequest]) -> Result<Self, ReadDescriptionError> {
        if start.saturating_add(records.len()) > MAX_DESCRIBED_REGISTRATION_BYTES {
            return Err(ReadDescriptionError::TooLarge);
        }
        let mut description = Self {
            records,
            units,
            skipped_kinds: 0,
        };
        let mut last = None;
        let mut rest = records;
        while !rest.is_empty() {
            let at = (start + records.len() - rest.len()) as u32;
            let unreadable = |kind, place| ReadDescriptionError::Unreadable(UnreadablePart { kind, place, at });
            let (record, after) = postcard::take_from_bytes::<Record>(rest).map_err(|_| unreadable(None, None))?;
            rest = after;
            let Some(read) = DescriptionRecord::read(&record, at, units)? else {
                description.skipped_kinds |= 1 << record.kind;
                continue;
            };
            let place = read.place();
            if Some(place) == last {
                let fault = DescriptionFault::DescribedTwice;
                return Err(ReadDescriptionError::Refused(DescriptionRefused { place, fault }));
            }
            if Some(place) < last {
                return Err(unreadable(Some(record.kind), Some(place)));
            }
            last = Some(place);
        }
        Ok(description)
    }

    /// A bit for each kind that this version doesn't know and left out
    pub fn skipped_kinds(&self) -> u32 {
        self.skipped_kinds
    }

    /// Each unit and then its channels, as far as they are described
    pub fn records(&self) -> impl Iterator<Item = DescriptionRecord<'a>> + 'a {
        let Self {
            records: mut rest, units, ..
        } = *self;
        core::iter::from_fn(move || {
            let (record, after) = postcard::take_from_bytes::<Record>(rest).ok()?;
            rest = after;
            Some(record)
        })
        .filter_map(move |record| DescriptionRecord::read(&record, 0, units).ok().flatten())
    }
}

/// A text in a description
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DescribedText {
    UnitName,
    ChannelName,
    JointName,
    SourceName,
    ActuatorName,
    UnitOfMeasure,
}

impl fmt::Display for DescribedText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::UnitName => "the unit's name",
            Self::ChannelName => "the channel's name",
            Self::JointName => "the joint name",
            Self::SourceName => "the source name",
            Self::ActuatorName => "the actuator name",
            Self::UnitOfMeasure => "the range's unit of measure",
        })
    }
}

/// What is wrong with a value that can be read
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum DescriptionFault {
    #[error("the agent has no such unit, but a name or a step was given for it. Add the unit, or remove the name and the step")]
    NoSuchUnit,
    #[error("the agent has no such unit, but a name or a range was given for this channel. Add the unit, or remove the name and the range")]
    NoSuchUnitOfChannel,
    #[error("the unit has no such channel, but a name or a range was given for it. Give the unit more channels, or remove the name and the range")]
    NoSuchChannel,
    #[error("it is described twice. Describe it only once")]
    DescribedTwice,
    #[error("{0} {1}")]
    Text(DescribedText, GivenNameError),
    #[error("both ends of the range must be numbers, and neither can be infinite")]
    RangeNotFinite,
    #[error("the two ends of the range are the same, or too close to tell apart. Enter two values that differ more")]
    RangeEndsEqual,
    #[error("the range's unit of measure is empty or too long. Use 1 to {MAX_UNIT_OF_MEASURE_BYTES} plain letters or signs, for example rad or m/s")]
    UnitOfMeasureLength,
    #[error("the step must be above 0 and at most 1. It is the part of the range that one full command moves")]
    StepOutOfRange,
    #[error("only a Positional Servo can have a step, which is the part of the range that one full command moves. Remove the step")]
    StepNotForThisUnit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{place}: {fault}")]
pub struct DescriptionRefused {
    pub place: DescribedPlace,
    pub fault: DescriptionFault,
}

/// Which part of a message can't be read. For the log, as far as it is known
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnreadablePart {
    pub kind: Option<u8>,
    pub place: Option<DescribedPlace>,
    /// Where the part starts, in bytes from the start of the message
    pub at: u32,
}

/// Why a brain refuses a description
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum ReadDescriptionError {
    #[error("FEAGI refused this agent. {0}")]
    Refused(DescriptionRefused),
    #[error("This agent can't connect to FEAGI, because its description is larger than 64 KiB. Use shorter names, or leave some out")]
    TooLarge,
    #[error("This agent can't connect to FEAGI, because it needs something that this version of FEAGI doesn't have. Update FEAGI")]
    NeedsNewerFeagi { kind: u8 },
    #[error("This agent can't connect to FEAGI, because part of its description can't be read. Update the agent library and FEAGI. If your program writes the description without the library, correct that part")]
    Unreadable(UnreadablePart),
}

/// Why an agent doesn't send its description
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum WriteDescriptionError {
    #[error("This agent did not connect to FEAGI. {0}")]
    Refused(#[from] DescriptionRefused),
    #[error("This agent can't connect to FEAGI, because its description is larger than 64 KiB. Use shorter names, or leave some out")]
    TooLarge,
    #[error("This agent can't connect to FEAGI, because its names and ranges don't fit into the send buffer. Use shorter names, name only the units, or make the buffer larger")]
    BufferTooSmall,
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::num::NonZeroU16;
    use crate::feagi_io_units::{MotorUnit, Unit};

    const LONGEST: &str = "012345678901234567890123456789012345678901234567890123456789012345678901234567890123456789012345";
    /// What stands for the request in these tests
    const START: usize = 3;

    fn units(channels: u16) -> [CorticalUnitSpawnRequest; 2] {
        [CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo)).with_channels(NonZeroU16::new(channels).unwrap()); 2]
    }

    fn unit(unit: u8) -> UnitDescription<'static> {
        UnitDescription {
            unit,
            name: Some("Left arm"),
            ..Default::default()
        }
    }

    fn channel(channel: u16) -> ChannelDescription<'static> {
        ChannelDescription {
            channel,
            name: Some("Elbow"),
            ..Default::default()
        }
    }

    fn write(records: &[DescriptionRecord], size: usize) -> Result<Vec<u8>, WriteDescriptionError> {
        let mut message = vec![7; size];
        let length = write_description(&mut message, START, &units(43), records)?;
        message.truncate(length);
        Ok(message)
    }

    /// A message with one record, whatever it holds
    fn sent(kind: u8, content: &impl Serialize) -> Vec<u8> {
        let content = &*postcard::to_allocvec(content).unwrap();
        [vec![7; START], postcard::to_allocvec(&Record { kind, content }).unwrap()].concat()
    }

    fn read_error(message: &[u8]) -> ReadDescriptionError {
        Description::read(&message[START..], START, &units(43)).unwrap_err()
    }

    #[test]
    fn a_brain_reads_all_that_an_agent_wrote_in_the_order_of_units_and_channels() {
        let range = PhysicalRange::new(-0.0, 1.5, "0123456789 rad/s").unwrap();
        assert!(range.value_at_0().is_sign_positive());
        let texts = Some(LONGEST);
        let joints = |unit| {
            (0..43).map(move |channel| {
                DescriptionRecord::Channel(ChannelDescription {
                    unit,
                    channel,
                    name: texts,
                    joint: texts,
                    source: texts,
                    actuator: texts,
                    range: Some(range),
                })
            })
        };
        let step = Some(CommandStep::new(0.05).unwrap());
        let mut records: Vec<_> = [DescriptionRecord::Unit(UnitDescription {
            unit: 0,
            name: Some("Left arm"),
            step,
        })]
        .into_iter()
        .collect();
        records.extend(joints(0));
        records.push(DescriptionRecord::Unit(unit(1)));
        records.extend(joints(1));
        let mixed: Vec<_> = records.iter().rev().copied().collect();
        let message = write(&mixed, MAX_DESCRIBED_REGISTRATION_BYTES).unwrap();
        assert_eq!(message[..START], [7; START]);
        let units = units(43);
        let read = Description::read(&message[START..], START, &units).unwrap();
        assert_eq!((read.records().collect::<Vec<_>>(), read.skipped_kinds()), (records, 0));

        let nothing = write(&[], START).unwrap();
        assert_eq!(Description::read(&nothing[START..], START, &units).unwrap().records().count(), 0);
    }

    #[test]
    fn each_fault_is_told_with_its_place_by_both_sides() {
        let named = |name| DescriptionRecord::Unit(UnitDescription { name: Some(name), ..unit(1) });
        let long = "é".repeat(49);
        let joint = DescriptionRecord::Channel(ChannelDescription {
            joint: Some(" "),
            ..channel(5)
        });
        let actuator = DescriptionRecord::Channel(ChannelDescription {
            actuator: Some("a\tb"),
            ..channel(5)
        });
        let cases = [
            (
                DescriptionRecord::Unit(unit(2)),
                "Unit 2 (counted from 0): the agent has no such unit, but a name or a step",
            ),
            (
                DescriptionRecord::Channel(ChannelDescription { unit: 2, ..channel(5) }),
                "Unit 2, channel 5 (both counted from 0): the agent has no such unit, but a name or a range",
            ),
            (
                DescriptionRecord::Channel(channel(43)),
                "Unit 0, channel 43 (both counted from 0): the unit has no such channel, but",
            ),
            (
                named(""),
                "Unit 1 (counted from 0): the unit's name is empty. Enter a name or leave it out",
            ),
            (
                named(&long),
                "Unit 1 (counted from 0): the unit's name is too long. Use at most 96 plain letters.",
            ),
            (joint, "Unit 0, channel 5 (both counted from 0): the joint name is empty."),
            (
                actuator,
                "Unit 0, channel 5 (both counted from 0): the actuator name has a line break, a tab or",
            ),
        ];
        for (record, text) in cases {
            let error = write(&[record], 1024).unwrap_err().to_string();
            assert!(error.starts_with(&format!("This agent did not connect to FEAGI. {text}")), "{error}");
            let message = match record {
                DescriptionRecord::Unit(unit) => sent(UNIT_KIND, &unit),
                DescriptionRecord::Channel(channel) => sent(CHANNEL_KIND, &channel),
            };
            let error = read_error(&message).to_string();
            assert!(error.starts_with(&format!("FEAGI refused this agent. {text}")), "{error}");
        }

        let twice = [DescriptionRecord::Channel(channel(5)); 2];
        assert!(write(&twice, 1024).unwrap_err().to_string().contains("it is described twice."));
        let one = sent(CHANNEL_KIND, &channel(5));
        let both = [&one, &one[START..]].concat();
        assert!(read_error(&both).to_string().contains("it is described twice."));
    }

    #[test]
    fn a_brain_refuses_ranges_and_steps_that_no_agent_library_makes() {
        let none = None::<&str>;
        let fault = |message: &[u8]| match read_error(message) {
            ReadDescriptionError::Refused(refused) => refused.fault,
            other => panic!("{other:?}"),
        };
        let range =
            |at_0: f32, at_1: f32, measure: &str| fault(&sent(CHANNEL_KIND, &(0u8, 5u16, none, none, none, none, Some((at_0, at_1, measure)))));
        assert_eq!(range(f32::NAN, 1.0, "rad"), DescriptionFault::RangeNotFinite);
        assert_eq!(range(0.0, f32::INFINITY, "rad"), DescriptionFault::RangeNotFinite);
        assert_eq!(range(0.0, -0.0, "rad"), DescriptionFault::RangeEndsEqual);
        assert_eq!(range(0.0, 1.0, ""), DescriptionFault::UnitOfMeasureLength);
        assert_eq!(range(0.0, 1.0, "12345678901234567"), DescriptionFault::UnitOfMeasureLength);
        assert_eq!(range(0.0, 1.0, "m\n"), DescriptionFault::Text(DescribedText::UnitOfMeasure, GivenNameError::NotShown));
        for step in [0.0, -0.0, -0.5, 1.01, f32::NAN] {
            assert_eq!(fault(&sent(UNIT_KIND, &(0u8, none, Some(step)))), DescriptionFault::StepOutOfRange);
        }
    }

    #[test]
    fn a_step_for_another_unit_than_a_servo_is_refused() {
        let muscle = [CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::Muscle))];
        let step = Some(CommandStep::new(0.1).unwrap());
        let record = UnitDescription { step, ..unit(0) };
        let expected = DescriptionRefused {
            place: DescribedPlace { unit: 0, channel: None },
            fault: DescriptionFault::StepNotForThisUnit,
        };
        let written = write_description(&mut [0; 100], 0, &muscle, &[DescriptionRecord::Unit(record)]);
        assert_eq!(written, Err(WriteDescriptionError::Refused(expected)));
        let read = Description::read(&sent(UNIT_KIND, &record)[START..], 0, &muscle).unwrap_err();
        assert_eq!(read, ReadDescriptionError::Refused(expected));
    }

    #[test]
    fn a_record_that_says_nothing_is_not_sent_and_not_taken() {
        let nothing = UnitDescription {
            unit: 9,
            ..Default::default()
        };
        assert_eq!(write(&[DescriptionRecord::Unit(nothing)], START), Ok(vec![7; START]));
        let nothing = UnitDescription::default();
        assert!(matches!(read_error(&sent(UNIT_KIND, &nothing)), ReadDescriptionError::Unreadable(_)));
    }

    #[test]
    fn unknown_kinds_are_skipped_or_refused_by_their_number() {
        let known = sent(UNIT_KIND, &unit(0));
        let skipped = sent(FIRST_REQUIRED_KIND - 1, &"anything");
        let units = units(43);
        let message = [&skipped, &known[START..]].concat();
        let read = Description::read(&message[START..], START, &units).unwrap();
        assert_eq!((read.skipped_kinds(), read.records().count()), (1 << 31, 1));
        assert_eq!(
            read_error(&sent(FIRST_REQUIRED_KIND, &"anything")),
            ReadDescriptionError::NeedsNewerFeagi { kind: FIRST_REQUIRED_KIND }
        );
    }

    #[test]
    fn a_part_that_cannot_be_read_is_named_for_the_log() {
        let place = |channel| Some(DescribedPlace { unit: 0, channel });
        let unreadable = |kind, place, at| ReadDescriptionError::Unreadable(UnreadablePart { kind, place, at });
        let good = sent(UNIT_KIND, &unit(0));
        // Cut off, too much, and in the wrong order
        assert_eq!(
            read_error(&[&good, &[CHANNEL_KIND][..]].concat()),
            unreadable(None, None, good.len() as u32)
        );
        assert_eq!(
            read_error(&sent(CHANNEL_KIND, &(0u8, 5u16))),
            unreadable(Some(CHANNEL_KIND), place(Some(5)), START as u32)
        );
        assert_eq!(
            read_error(&sent(UNIT_KIND, &(unit(0), 1u8))),
            unreadable(Some(UNIT_KIND), place(None), START as u32)
        );
        let message = [&sent(CHANNEL_KIND, &channel(5)), &good[START..]].concat();
        assert!(matches!(
            read_error(&message),
            ReadDescriptionError::Unreadable(UnreadablePart { kind: Some(UNIT_KIND), .. })
        ));
    }

    #[test]
    fn a_description_that_does_not_fit_is_told_apart_from_one_that_no_agent_may_send() {
        let records: Vec<_> = (0..43)
            .map(|number| {
                DescriptionRecord::Channel(ChannelDescription {
                    joint: Some("knee"),
                    ..channel(number)
                })
            })
            .collect();
        assert_eq!(write(&records, 100), Err(WriteDescriptionError::BufferTooSmall));
        let units = units(1000);
        let texts = Some(LONGEST);
        let records: Vec<_> = (0..1000)
            .map(|number| {
                DescriptionRecord::Channel(ChannelDescription {
                    name: texts,
                    joint: texts,
                    ..channel(number)
                })
            })
            .collect();
        let mut message = vec![0; 2 * MAX_DESCRIBED_REGISTRATION_BYTES];
        assert_eq!(
            write_description(&mut message, START, &units, &records),
            Err(WriteDescriptionError::TooLarge)
        );
        assert_eq!(read_error(&message), ReadDescriptionError::TooLarge);
    }

    /// Half of them random from start to end, half a valid message with some bytes changed
    #[test]
    fn random_descriptions_do_no_harm() {
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut random = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let range = Some(PhysicalRange::new(0.0, 1.0, "rad").unwrap());
        let records = [
            DescriptionRecord::Unit(unit(0)),
            DescriptionRecord::Channel(ChannelDescription {
                joint: Some("knee"),
                range,
                ..channel(1)
            }),
        ];
        let valid = write(&records, 1024).unwrap()[START..].to_vec();
        let units = units(43);
        for round in 0..20_000 {
            let mut message = valid.clone();
            if round % 2 == 0 {
                message = (0..random() % 100).map(|_| random() as u8).collect();
            } else {
                let at = random() as usize % message.len();
                message[at] = random() as u8;
            }
            if let Ok(description) = Description::read(&message, 0, &units) {
                assert!(description.records().all(|record| record.check(&units).is_ok()));
            }
        }
    }
}
