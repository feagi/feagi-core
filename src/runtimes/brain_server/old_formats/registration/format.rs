//! The shape of the old JSON. Only what is read has a field of its own; all else is kept in `other`. A field of the form
//! `Option<Option<_>>` tells a missing key from one with null, so that both are written out as they came.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub(super) type Other = BTreeMap<String, Value>;
pub(super) type Field<T> = Option<Option<Loose<T>>>;
/// The units of one direction, by the name of their kind
pub(super) type Units = BTreeMap<String, Loose<Vec<Entry>>>;

fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(deserializer: D) -> Result<Option<Option<T>>, D::Error> {
    Option::deserialize(deserializer).map(Some)
}

/// The value of a key, if it is there, not null and of the kind that is read
pub(super) fn known<T>(field: &Field<T>) -> Option<&T> {
    field.as_ref().and_then(Option::as_ref).and_then(Loose::known)
}

/// A value that may be of another kind than the one read, which is then kept and not used
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum Loose<T> {
    Known(T),
    Unknown(Value),
}

impl<T> Loose<T> {
    pub(super) fn known(&self) -> Option<&T> {
        match self {
            Self::Known(known) => Some(known),
            Self::Unknown(_) => None,
        }
    }
}

/// The `device_registrations` of one agent
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LegacyRegistration {
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(super) input_units_and_encoder_properties: Option<Option<Units>>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(super) output_units_and_decoder_properties: Option<Option<Units>>,
    #[serde(flatten)]
    pub(super) other: Other,
}

/// A unit and the settings of its coder
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum Entry {
    Pair((UnitDefinition, Coder)),
    Single((UnitDefinition,)),
    Unknown(Value),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum FrameName {
    Absolute,
    Incremental,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum PositioningName {
    Linear,
    Fractional,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct UnitDefinition {
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(super) friendly_name: Field<String>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(super) cortical_unit_index: Field<u16>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(super) frame_change_handling: Field<FrameName>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(super) percentage_neuron_positioning: Field<PositioningName>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(super) sensory_hold_last_frame: Field<bool>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(super) io_configuration_flags: Field<Flags>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(super) device_grouping: Field<Vec<Channel>>,
    #[serde(flatten)]
    pub(super) other: Other,
}

/// These go before the keys of the same name beside them
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Flags {
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(super) frame_change_handling: Field<FrameName>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(super) percentage_neuron_positioning: Field<PositioningName>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(super) sensory_hold_last_frame: Field<bool>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(super) pose_schema: Field<String>,
    #[serde(flatten)]
    pub(super) other: Other,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Channel {
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(super) friendly_name: Field<String>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(super) device_properties: Field<Properties>,
    /// The number of the channel, if it isn't its place in the list
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(super) channel_index_override: Field<u16>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(super) physical_range: Field<RangeBlock>,
    #[serde(flatten)]
    pub(super) other: Other,
}

/// Of the bundle only plain texts count, as in the old core
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Properties {
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(super) bundle_id: Field<String>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(super) joint_name: Field<TextProperty>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(super) source_entity: Field<TextProperty>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(super) actuator_name: Field<TextProperty>,
    #[serde(flatten)]
    pub(super) other: Other,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum TextProperty {
    Typed { r#type: TextType, value: String },
    Plain(String),
}

impl TextProperty {
    pub(super) fn get(&self) -> &str {
        match self {
            Self::Typed { value, .. } | Self::Plain(value) => value,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum TextType {
    String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct RangeBlock {
    pub(super) value_at_0: f32,
    pub(super) value_at_1: f32,
    /// Of measure. Without one the range is refused for that
    #[serde(default)]
    pub(super) unit: String,
}

/// The settings of an encoder or decoder
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum Coder {
    Tagged(TaggedCoder),
    /// Some programs leave the name of the kind away for these two
    Picture(PictureBlock),
    Segments(SegmentsBlock),
    Unknown(Value),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) enum TaggedCoder {
    CartesianPlane(PictureBlock),
    SegmentedImageFrame(SegmentsBlock),
    AudioSpectrum(SpectrumBlock),
    MiscData(DimensionsBlock),
    PoseEstimation(DimensionsBlock),
    SpatialPointer(PointerBlock),
    AngularPointer(PointerBlock),
    Percentage(Vec<Item>),
    Muscle(Vec<Item>),
    MidiInput(Vec<Item>),
    MidiOutput(Vec<Item>),
    ImageFilteringSettings(Vec<Item>),
    /// The depth of the area for the direction, then of the one for the size, then the positioning
    GazeProperties(Vec<Item>),
    PositionalServo(ServoBlock),
    PositionalServoTargetSpeed(ServoBlock),
}

/// One element of the settings that are written as a list
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum Item {
    Depth(Depth),
    Number(f32),
    Midi(MidiBlock),
    Flag(bool),
    Text(String),
    Unknown(Value),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum Depth {
    Plain(u32),
    Wrapped {
        value: u32,
        #[serde(flatten)]
        other: Other,
    },
}

impl Depth {
    pub(super) fn get(&self) -> u32 {
        match self {
            Self::Plain(value) | Self::Wrapped { value, .. } => *value,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum ServoBlock {
    List(Vec<Item>),
    Named {
        #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
        depth: Field<Depth>,
        #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
        value: Field<Depth>,
        #[serde(flatten)]
        other: Other,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct MidiBlock {
    pub(super) note_columns: u32,
    pub(super) expression_depth: u32,
    #[serde(flatten)]
    pub(super) other: Other,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Resolution {
    pub(super) width: u32,
    pub(super) height: u32,
    #[serde(flatten)]
    pub(super) other: Other,
}

/// As the JSON writes them
#[allow(clippy::upper_case_acronyms)]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum ColorName {
    GrayScale,
    RG,
    RGB,
    RGBA,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum Colors {
    Name(ColorName),
    Count(u32),
}

impl Colors {
    /// None if no layout has as many channels
    pub(super) fn of(count: u32) -> Option<Self> {
        let name = match count {
            1 => ColorName::GrayScale,
            2 => ColorName::RG,
            3 => ColorName::RGB,
            4 => ColorName::RGBA,
            _ => return None,
        };
        Some(Self::Name(name))
    }

    pub(super) fn count(&self) -> Option<u32> {
        match self {
            Self::Name(ColorName::GrayScale) => Some(1),
            Self::Name(ColorName::RG) => Some(2),
            Self::Name(ColorName::RGB) => Some(3),
            Self::Name(ColorName::RGBA) => Some(4),
            Self::Count(count) => Some(*count).filter(|count| (1..=4).contains(count)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct PictureBlock {
    pub(super) image_resolution: Resolution,
    pub(super) color_channel_layout: Colors,
    #[serde(flatten)]
    pub(super) other: Other,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct SegmentsBlock {
    pub(super) segment_xy_resolutions: BTreeMap<String, Resolution>,
    pub(super) center_color_channel: Colors,
    pub(super) peripheral_color_channels: Colors,
    #[serde(flatten)]
    pub(super) other: Other,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct SpectrumBlock {
    pub(super) bin_count: u32,
    pub(super) phase_steps: u32,
    #[serde(flatten)]
    pub(super) other: Other,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct DimensionsBlock {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) depth: u32,
    #[serde(flatten)]
    pub(super) other: Other,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct PointerBlock {
    pub(super) depth: u32,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(super) width: Field<u32>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub(super) height: Field<u32>,
    #[serde(flatten)]
    pub(super) other: Other,
}
