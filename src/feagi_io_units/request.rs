//! Asking for all areas of one unit, and checking the request.

use crate::feagi_io_units::coders::gaze::is_deep_columns;
use crate::feagi_io_units::coders::unit::columns_needed;
use crate::feagi_io_units::coding::{Frames, Placement, PoseSchema};
use crate::feagi_io_units::definition::{AllowedFrames, AreaNameRule, CoderRule, OwnPlace};
use crate::feagi_io_units::given_name::GivenName;
use crate::feagi_io_units::placement::area_positions;
use crate::feagi_io_units::unit_area::{Unit, UnitArea, UnitAreaRole};
use core::fmt;
use core::num::NonZeroU16;
use serde::{Deserialize, Serialize};

/// The most areas a unit can have.
pub const MAX_AREAS: usize = 9;

/// A side of an area.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Axis {
    X,
    Y,
    Z,
}

impl fmt::Display for Axis {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::X => "x",
            Self::Y => "y",
            Self::Z => "z",
        })
    }
}

/// Why a request was refused.
#[non_exhaustive]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RequestError {
    /// A size for an area the unit does not have
    NoSuchArea {
        area: u8,
        areas_of_unit: u8,
    },
    FramesNotAllowed {
        frames: Frames,
    },
    SizeBelowLimit {
        area: u8,
        axis: Axis,
        size: u32,
        smallest: u32,
    },
    SizeAboveLimit {
        area: u8,
        axis: Axis,
        size: u32,
        largest: u32,
    },
    /// No variant of the area has this width for these frames
    NoVariantWidth {
        area: u8,
        frames: Frames,
        width: u32,
    },
    /// The voxels of the area, over all channels, do not fit in 32 bits
    TooManyVoxels {
        area: u8,
        channels: u16,
        size: [u32; 3],
    },
    /// The area has fewer columns per channel than its coder writes
    TooNarrow {
        area: u8,
        width: u32,
        needed: u32,
    },
    HoldLastFrameOnMotor,
    /// Something the unit's kind has no use for, such as a pose schema outside a pose unit
    PoseSchemaNotAllowed,
}

impl fmt::Display for RequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSuchArea { area, areas_of_unit } => write!(f, "size given for area {area}, but the unit has {areas_of_unit} areas"),
            Self::FramesNotAllowed { .. } => f.write_str("the unit only takes absolute frames"),
            Self::SizeBelowLimit { area, axis, size, smallest } => {
                write!(f, "area {area}: size {size} on {axis} is below the smallest, {smallest}")
            }
            Self::SizeAboveLimit { area, axis, size, largest } => {
                write!(f, "area {area}: size {size} on {axis} is above the largest, {largest}")
            }
            Self::NoVariantWidth { area, width, .. } => write!(f, "area {area}: no form of it has the width {width} for these frames"),
            Self::TooManyVoxels { area, channels, .. } => write!(f, "area {area}: {channels} channels need more voxels than fit in 32 bits"),
            Self::TooNarrow { area, width, needed } => {
                write!(f, "area {area}: {width} columns per channel, but its coder needs {needed}")
            }
            Self::HoldLastFrameOnMotor => f.write_str("a motor does not hold a last frame"),
            Self::PoseSchemaNotAllowed => f.write_str("only a pose unit can have a kind of body. Remove it from this unit, or use a pose unit"),
        }
    }
}

impl core::error::Error for RequestError {}

/// Why a missing area was not made
#[non_exhaustive]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CreationFailure {
    NotEnoughMemory { needed_mb: u32, limit_mb: u32 },
    TooLarge,
    IdTaken,
    /// The neural engine is left paused
    EngineDamaged,
    Failed,
}

impl fmt::Display for CreationFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotEnoughMemory { needed_mb, limit_mb } => write!(f, "it needs {needed_mb} MB of memory and the limit is {limit_mb} MB"),
            Self::TooLarge => f.write_str("it would have more neurons than can be indexed"),
            Self::IdTaken => f.write_str("its ID is taken"),
            Self::EngineDamaged => f.write_str("the neural engine is damaged and stays paused"),
            Self::Failed => f.write_str("the neural engine could not add it"),
        }
    }
}

/// Asks for all areas of one unit. Can come from a robot, so nothing in it is trusted until `check`
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorticalUnitSpawnRequest {
    unit: Unit,
    group: u16,
    channels: NonZeroU16,
    frames: Frames,
    placement: Placement,
    hold_last_frame: Option<bool>,
    /// The size of one channel of each area. None: the default of the table
    channel_sizes: [Option<[u32; 3]>; MAX_AREAS],
    /// None: not chosen, which is a human body for a pose unit
    pose_schema: Option<PoseSchema>,
}

impl CorticalUnitSpawnRequest {
    /// Group 0, one channel, absolute frames, linear placement and the default sizes.
    pub const fn new(unit: Unit) -> Self {
        Self {
            unit,
            group: 0,
            channels: NonZeroU16::MIN,
            frames: Frames::Absolute,
            placement: Placement::Linear,
            hold_last_frame: None,
            channel_sizes: [None; MAX_AREAS],
            pose_schema: None,
        }
    }

    pub const fn with_group(mut self, group: u16) -> Self {
        self.group = group;
        self
    }

    pub const fn with_channels(mut self, channels: NonZeroU16) -> Self {
        self.channels = channels;
        self
    }

    pub const fn with_frames(mut self, frames: Frames) -> Self {
        self.frames = frames;
        self
    }

    pub const fn with_placement(mut self, placement: Placement) -> Self {
        self.placement = placement;
        self
    }

    /// Only sensors can hold their last frame. A sensor of changes never does, as each change is given once
    pub const fn with_hold_last_frame(mut self, hold: bool) -> Self {
        self.hold_last_frame = Some(hold);
        self
    }

    /// Only pose units take one. It also gives the default depth.
    pub const fn with_pose_schema(mut self, schema: PoseSchema) -> Self {
        self.pose_schema = Some(schema);
        self
    }

    /// Sets the size of one channel of an area.
    pub fn with_channel_size(mut self, area: u8, size: [u32; 3]) -> Result<Self, RequestError> {
        let areas_of_unit = self.unit.definition().areas.len() as u8;
        match self.channel_sizes.get_mut(usize::from(area)) {
            Some(slot) if area < areas_of_unit => *slot = Some(size),
            _ => return Err(RequestError::NoSuchArea { area, areas_of_unit }),
        }
        Ok(self)
    }

    pub const fn unit(&self) -> Unit {
        self.unit
    }

    pub const fn group(&self) -> u16 {
        self.group
    }

    pub const fn channels(&self) -> NonZeroU16 {
        self.channels
    }

    pub const fn frames(&self) -> Frames {
        self.frames
    }

    pub const fn placement(&self) -> Placement {
        self.placement
    }

    pub const fn pose_schema(&self) -> Option<PoseSchema> {
        self.pose_schema
    }

    /// Checks everything the request says against the table of its unit.
    pub fn check(self) -> Result<CheckedUnit, RequestError> {
        let definition = self.unit.definition();
        let areas_of_unit = definition.areas.len() as u8;
        if let Some(area) = self
            .channel_sizes
            .iter()
            .enumerate()
            .skip(definition.areas.len())
            .find(|(_, size)| size.is_some())
        {
            return Err(RequestError::NoSuchArea {
                area: area.0 as u8,
                areas_of_unit,
            });
        }
        if matches!(definition.frames, AllowedFrames::AbsoluteOnly) && self.frames == Frames::Incremental {
            return Err(RequestError::FramesNotAllowed { frames: self.frames });
        }
        if self.pose_schema.is_some() && !matches!(definition.coder, CoderRule::Pose) {
            return Err(RequestError::PoseSchemaNotAllowed);
        }
        let mut sizes = [[0u32; 3]; MAX_AREAS];
        let mut places = [None; MAX_AREAS];
        for (index, ((area, requested), (size, place))) in definition
            .areas
            .iter()
            .zip(self.channel_sizes)
            .zip(sizes.iter_mut().zip(places.iter_mut()))
            .enumerate()
        {
            let number = index as u8;
            let first_variant = area.variants.iter().find(|variant| variant.frames == self.frames);
            let default_depth = self.pose_schema.map_or(area.size_default[2], PoseSchema::default_joints);
            let chosen = match (requested, first_variant) {
                (Some(size), _) => size,
                (None, Some(variant)) => [variant.width, area.size_default[1], default_depth],
                (None, None) => [area.size_default[0], area.size_default[1], default_depth],
            };
            // The table bounds a gaze centre that is a plane, so one deeper than that has to be two columns
            let is_deep_centre = matches!(definition.coder, CoderRule::Gaze) && index == 0 && is_deep_columns(chosen);
            for (axis, (value, (smallest, largest))) in [Axis::X, Axis::Y, Axis::Z]
                .into_iter()
                .zip(chosen.iter().zip(area.size_smallest.into_iter().zip(area.size_largest)))
            {
                if *value < smallest {
                    return Err(RequestError::SizeBelowLimit {
                        area: number,
                        axis,
                        size: *value,
                        smallest,
                    });
                }
                if *value > largest && !(is_deep_centre && axis == Axis::Z) {
                    return Err(RequestError::SizeAboveLimit {
                        area: number,
                        axis,
                        size: *value,
                        largest,
                    });
                }
            }
            if !area.variants.is_empty() {
                let [width, ..] = chosen;
                match area
                    .variants
                    .iter()
                    .find(|variant| variant.frames == self.frames && variant.width == width)
                {
                    Some(variant) => *place = variant.own_place,
                    None => {
                        return Err(RequestError::NoVariantWidth {
                            area: number,
                            frames: self.frames,
                            width,
                        })
                    }
                }
            }
            let coding = area.coding.resolve(self.frames, self.placement).with_pose_schema(self.pose_schema);
            let needed = columns_needed(definition, index, coding, self.frames, self.channels, chosen);
            if chosen[0] < needed {
                return Err(RequestError::TooNarrow {
                    area: number,
                    width: chosen[0],
                    needed,
                });
            }
            let [width, height, depth] = chosen;
            let fits = u32::from(self.channels.get())
                .checked_mul(width)
                .and_then(|v| v.checked_mul(height))
                .and_then(|v| v.checked_mul(depth));
            if fits.is_none() {
                return Err(RequestError::TooManyVoxels {
                    area: number,
                    channels: self.channels.get(),
                    size: chosen,
                });
            }
            *size = chosen;
        }
        let hold_last_frame = match (self.unit, self.hold_last_frame) {
            (Unit::Motor(_), Some(_)) => return Err(RequestError::HoldLastFrameOnMotor),
            (Unit::Motor(_), None) => false,
            (Unit::Sensor(_), requested) => self.frames == Frames::Absolute && requested.unwrap_or(definition.holds_last_frame),
        };
        Ok(CheckedUnit {
            unit: self.unit,
            group: self.group,
            channels: self.channels,
            frames: self.frames,
            placement: self.placement,
            hold_last_frame,
            sizes,
            places,
            pose_schema: self.pose_schema,
        })
    }
}

/// A request that was checked against the table.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct CheckedUnit {
    unit: Unit,
    group: u16,
    channels: NonZeroU16,
    frames: Frames,
    placement: Placement,
    hold_last_frame: bool,
    sizes: [[u32; 3]; MAX_AREAS],
    places: [Option<OwnPlace>; MAX_AREAS],
    pose_schema: Option<PoseSchema>,
}

impl CheckedUnit {
    pub const fn unit(&self) -> Unit {
        self.unit
    }

    pub(in crate::feagi_io_units) const fn channels(&self) -> NonZeroU16 {
        self.channels
    }

    pub(in crate::feagi_io_units) const fn frames(&self) -> Frames {
        self.frames
    }

    pub(in crate::feagi_io_units) const fn placement(&self) -> Placement {
        self.placement
    }

    pub(in crate::feagi_io_units) const fn pose_schema(&self) -> Option<PoseSchema> {
        self.pose_schema
    }

    /// The size of one channel of an area, or zeros when the unit has no such area.
    pub(in crate::feagi_io_units) fn channel_size(&self, area: usize) -> [u32; 3] {
        self.sizes.get(area).copied().unwrap_or_default()
    }

    pub const fn group(&self) -> u16 {
        self.group
    }

    /// Whether an area as wide as this one is for the asked channels could also be of another number of channels, with the
    /// kind, frames and placement asked for. Then its size doesn't tell the number
    pub(in crate) fn width_allows_other_channels(&self, area: u8) -> bool {
        let definition = self.unit.definition();
        let index = usize::from(area);
        let Some(limits) = definition.areas.get(index) else { return false };
        let [width, height, depth] = self.channel_size(index);
        let total = width.saturating_mul(u32::from(self.channels.get()));
        let coding = limits.coding.resolve(self.frames, self.placement).with_pose_schema(self.pose_schema);
        (limits.size_smallest[0].max(1)..=limits.size_largest[0].min(total)).any(|other| {
            let Ok(channels) = u16::try_from(total / other) else { return false };
            let Some(channels) = NonZeroU16::new(channels) else { return false };
            other != width
                && total % other == 0
                && (limits.variants.is_empty() || limits.variants.iter().any(|variant| variant.frames == self.frames && variant.width == other))
                && other >= columns_needed(definition, index, coding, self.frames, channels, [other, height, depth])
        })
    }

    /// The columns one channel takes in an area, so that a voxel at `x` is of channel `x / width`
    pub fn channel_width(&self, area: u8) -> u32 {
        let definition = self.unit.definition();
        let index = usize::from(area);
        let size = self.channel_size(index);
        let columns = definition.areas.get(index).map_or(0, |area| {
            let coding = area.coding.resolve(self.frames, self.placement).with_pose_schema(self.pose_schema);
            columns_needed(definition, index, coding, self.frames, self.channels, size)
        });
        // An area whose coder counts no columns gives a channel all of them
        match columns {
            0 => size[0],
            columns => columns,
        }
    }

    /// The areas to create. `row` is the number of this unit among the others of its kind,
    /// and gives its place.
    pub fn areas(&self, row: u16) -> impl Iterator<Item = NewArea> {
        let this = *self;
        let definition = this.unit.definition();
        let mut widths = [0i32; MAX_AREAS];
        for (width, size) in widths.iter_mut().zip(this.sizes) {
            let [x, ..] = size;
            *width = i32::try_from(u64::from(x) * u64::from(this.channels.get())).unwrap_or(i32::MAX);
        }
        let positions = area_positions(definition, row, widths, this.places);
        definition
            .areas
            .iter()
            .zip(this.sizes)
            .zip(positions)
            .zip(this.places)
            .enumerate()
            .filter_map(move |(index, (((area, size), position), place))| {
                let number = index as u8;
                let role = match this.unit {
                    Unit::Sensor(unit) => UnitAreaRole::Sensor {
                        unit,
                        hold_last_frame: this.hold_last_frame,
                    },
                    Unit::Motor(unit) => UnitAreaRole::Motor { unit },
                };
                let coding = area.coding.resolve(this.frames, this.placement).with_pose_schema(this.pose_schema);
                let unit_area = UnitArea::new(role, number, this.group, Some(this.channels), coding).ok()?;
                let [width, height, depth] = size;
                let name = match (place, area.name) {
                    (Some(place), _) => AreaName::Fixed(place.name),
                    (None, AreaNameRule::Fixed(text)) => AreaName::Fixed(text),
                    (None, AreaNameRule::Ending(ending)) => AreaName::Ending { name: definition.name, ending },
                    (None, AreaNameRule::Titled(title)) => AreaName::Titled {
                        unit_name: definition.name,
                        title,
                        group: this.group,
                    },
                    (None, AreaNameRule::Numbered) => AreaName::Numbered {
                        unit_name: definition.name,
                        group: this.group,
                        area: number,
                    },
                };
                Some(NewArea {
                    unit_area,
                    size: [width.saturating_mul(u32::from(this.channels.get())), height, depth],
                    position,
                    firing_threshold: definition.firing_threshold,
                    name,
                })
            })
    }
}

/// The name of a new area: made from the table of units, or from the name an agent gave the unit.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AreaName<'a> {
    Numbered {
        unit_name: &'static str,
        group: u16,
        area: u8,
    },
    Titled {
        unit_name: &'static str,
        title: &'static str,
        group: u16,
    },
    Fixed(&'static str),
    /// The name of the unit or the given name, and what the area is for
    Ending {
        name: &'a str,
        ending: &'static str,
    },
    /// The given name, for the only area of a unit
    Given(&'a str),
    /// The given name and the number of the area
    GivenNumbered {
        given: &'a str,
        area: u8,
    },
    /// The given name and what the area is for
    GivenTitled {
        given: &'a str,
        title: &'static str,
    },
}

impl fmt::Display for AreaName<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Numbered { unit_name, group, area } => write!(f, "{unit_name}-{group}-{area}"),
            Self::Titled { unit_name, title, group } => write!(f, "{unit_name} ({title}) Unit {group}"),
            Self::Fixed(text) => f.write_str(text),
            Self::Ending { name, ending } => write!(f, "{name} {ending}"),
            Self::Given(given) => f.write_str(given),
            Self::GivenNumbered { given, area } => write!(f, "{given}-{area}"),
            Self::GivenTitled { given, title } => write!(f, "{given} ({title})"),
        }
    }
}

/// One area to create for a unit.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct NewArea {
    unit_area: UnitArea,
    size: [u32; 3],
    position: [i32; 3],
    firing_threshold: f32,
    name: AreaName<'static>,
}

impl NewArea {
    pub const fn unit_area(&self) -> UnitArea {
        self.unit_area
    }

    /// The size of the whole area: the width of one channel times the channels.
    pub const fn size(&self) -> [u32; 3] {
        self.size
    }

    pub const fn position(&self) -> [i32; 3] {
        self.position
    }

    pub const fn firing_threshold(&self) -> f32 {
        self.firing_threshold
    }

    /// The name when the agent gave the unit none.
    pub const fn name(&self) -> AreaName<'static> {
        self.name
    }

    /// The name when the agent named the unit `given`.
    pub fn name_from<'a>(&self, given: &'a GivenName) -> AreaName<'a> {
        let given = given.as_str();
        let unit = match self.unit_area.role() {
            UnitAreaRole::Sensor { unit, .. } => Unit::Sensor(unit),
            UnitAreaRole::Motor { unit } => Unit::Motor(unit),
        };
        let area = self.unit_area.area();
        match self.name {
            AreaName::Titled { title, .. } => AreaName::GivenTitled { given, title },
            AreaName::Ending { ending, .. } => AreaName::Ending { name: given, ending },
            _ if unit.definition().areas.len() == 1 => AreaName::Given(given),
            _ => AreaName::GivenNumbered { given, area },
        }
    }
}
