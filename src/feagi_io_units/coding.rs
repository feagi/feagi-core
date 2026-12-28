//! How an area writes values as voxels.

use serde::{Deserialize, Serialize};

/// Whether a value is the state itself or the change since the last frame.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Frames {
    Absolute,
    Incremental,
}

/// Where along the depth of a column a percentage puts its voxels.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Placement {
    /// One voxel, further down for a smaller value
    Linear,
    /// Several voxels that add up to the value
    Fractional,
}

/// How many values one channel of a percentage area carries.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ValueCount {
    One,
    Two,
    Three,
    Four,
}

impl ValueCount {
    /// The number of values as a plain number.
    pub const fn count(self) -> u32 {
        match self {
            Self::One => 1,
            Self::Two => 2,
            Self::Three => 3,
            Self::Four => 4,
        }
    }
}

/// The kind of body a pose area is for. The coder reads every kind the same way. Saved in genome files: new kinds go last
#[non_exhaustive]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PoseSchema {
    HumanBody,
    HumanHand,
    HumanFace,
    Quadruped,
    Avian,
    Arthropod,
    Object6DoF,
    Custom,
}

impl PoseSchema {
    /// The depth of a pose area when the request gives no size: one layer per joint
    pub(in crate::feagi_io_units) const fn default_joints(self) -> u32 {
        match self {
            Self::HumanBody | Self::Custom => 17,
            Self::HumanHand => 21,
            Self::HumanFace => 68,
            Self::Quadruped => 20,
            Self::Avian => 14,
            Self::Arthropod => 18,
            Self::Object6DoF => 9,
        }
    }
}

/// How an area writes values as voxels. Saved in genome files: new kinds go last
#[non_exhaustive]
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AreaCoding {
    Boolean,
    Percentage {
        values: ValueCount,
        signed: bool,
        frames: Frames,
        placement: Placement,
    },
    Picture {
        frames: Frames,
    },
    Grid {
        frames: Frames,
    },
    Pose {
        frames: Frames,
        schema: PoseSchema,
    },
}

impl AreaCoding {
    /// The kind of body a pose unit asked for. Other codings stay as they are
    pub const fn with_pose_schema(self, asked: Option<PoseSchema>) -> Self {
        match (self, asked) {
            (Self::Pose { frames, .. }, Some(schema)) => Self::Pose { frames, schema },
            _ => self,
        }
    }

    /// If the values say what changed since the last frame
    pub(in crate::feagi_io_units) const fn is_change(self) -> bool {
        matches!(
            self,
            Self::Percentage { frames: Frames::Incremental, .. }
                | Self::Picture { frames: Frames::Incremental }
                | Self::Grid { frames: Frames::Incremental }
                | Self::Pose { frames: Frames::Incremental, .. }
        )
    }
}
