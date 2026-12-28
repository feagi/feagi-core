//! What each sensor and motor unit is: areas, coding, sizes and places. No `alloc`, clock or message channels, so chips can use it.
#![forbid(unsafe_code)]

pub mod coders;
pub mod coding;
pub mod definition;
pub mod agent_uuid;
pub mod unit_set;
mod given_name;
pub mod inspect;
pub mod motors;
pub mod placement;
pub mod request;
pub mod sensors;
pub mod unit_area;

pub use coders::boolean::BooleanLayout;
pub use coders::gaze::{GazeCommands, GazeLayout, GazeState};
pub use coders::grid::GridLayout;
pub use coders::midi::{MidiControl, MidiControls, MidiLayout};
pub use coders::picture::{Colours, PictureLayout, PictureShape};
pub use coders::picture_changes::{ChangedShare, PictureChanges};
pub use coders::pointer::{PointerForm, PointerKind, PointerLayout, PointerState};
pub use coders::pose::{Joint, JointScratch, PoseLayout};
pub use coders::segmentation::{ColourSpace, Segmentation};
pub use coders::servo::{ServoLayout, ServoState};
pub use coders::sliders::{SlidersLayout, SlidersState};
pub use coders::spectrum::{SpectrumColumn, SpectrumLayout};
pub use coders::text::TextLayout;
pub use coders::unit::{AreaCoder, AreaCoders, UnitCoder};
pub use coders::{CoderError, Column, PercentageLayout, SinkFull, Voxel, MAX_DEPTH};
pub use coding::{AreaCoding, Frames, Placement, PoseSchema, ValueCount};
pub use definition::{
    AllowedFrames, AreaDefinition, AreaNameRule, AreaVariant, CoderRule, CodingRule, FramesRule, OwnPlace, SignRule, UnitDefinition,
};
pub use given_name::{check_given_name, GivenName, GivenNameError, MAX_GIVEN_NAME_BYTES};
pub use motors::MotorUnit;
pub use request::{AreaName, CheckedUnit, CorticalUnitSpawnRequest, CreationFailure, NewArea, RequestError, MAX_AREAS};
pub use sensors::SensorUnit;
pub use unit_area::{Unit, UnitArea, UnitAreaError, UnitAreaRole};

#[cfg(test)]
mod tests;
