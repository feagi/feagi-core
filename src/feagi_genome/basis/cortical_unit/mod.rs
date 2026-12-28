//! Sensor and motor units. What each unit is, and the request for one, are tables and plain types
//! in `feagi_io_units`; this module re-exports them and holds the answer to a request.

#[cfg(feature = "alloc")]
pub(in crate::feagi_genome) mod new_area;

use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_io_units::AllowedFrames;
use serde::{Deserialize, Serialize};

pub use crate::feagi_io_units::{
    AreaCoding, AreaName, CheckedUnit, CorticalUnitSpawnRequest, CreationFailure, Frames, MotorUnit, NewArea, Placement, RequestError, SensorUnit, Unit, UnitArea,
    UnitAreaError, UnitAreaRole, ValueCount, MAX_AREAS,
};

/// Every choice of frames and placement a request for the unit can make
pub fn choices_of_unit(unit: Unit) -> impl Iterator<Item = (Frames, Placement)> {
    let frames: &'static [Frames] = match unit.definition().frames {
        AllowedFrames::Any => &[Frames::Absolute, Frames::Incremental],
        AllowedFrames::AbsoluteOnly => &[Frames::Absolute],
    };
    frames.iter().flat_map(|&frames| [Placement::Linear, Placement::Fractional].map(|placement| (frames, placement)))
}

/// The choices of [`choices_of_unit`] that some size of the unit has room for. A signed percentage needs two columns per channel if it is
/// fractional, for example, which some units are never wide enough for
pub fn choices_that_fit(unit: Unit) -> impl Iterator<Item = (Frames, Placement)> {
    choices_of_unit(unit).filter(move |&(frames, placement)| {
        let mut request = CorticalUnitSpawnRequest::new(unit).with_frames(frames).with_placement(placement);
        for (number, area) in (0..).zip(unit.definition().areas) {
            match request.with_channel_size(number, area.size_largest) {
                Ok(larger) => request = larger,
                Err(_) => return false,
            }
        }
        !matches!(request.check(), Err(RequestError::TooNarrow { .. }))
    })
}

/// A request that gives an area the coding it has, in its group. None if no request does, such as for an area that came with a coding its
/// unit does not make
pub(in crate::feagi_genome) fn request_of_area(area: &UnitArea) -> Option<CorticalUnitSpawnRequest> {
    let coding = area.unit().definition().areas.get(usize::from(area.area()))?.coding;
    let schema = match area.coding() {
        AreaCoding::Pose { schema, .. } => Some(schema),
        _ => None,
    };
    let (frames, placement) = choices_of_unit(area.unit()).find(|&(frames, placement)| coding.resolve(frames, placement).with_pose_schema(schema) == area.coding())?;
    let request = CorticalUnitSpawnRequest::new(area.unit())
        .with_group(area.group())
        .with_frames(frames)
        .with_placement(placement);
    Some(match schema {
        Some(schema) => request.with_pose_schema(schema),
        None => request,
    })
}

// TODO move to types

pub type CorticalUnitChannelCount = u16;

pub type CorticalUnitChannelIndex = u16;

/// The areas a request for a unit made, in the order of their numbers in the unit
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct CorticalUnitSpawnResponse {
    generated_cortical_identifiers: heapless::Vec<CorticalIdentifier, MAX_AREAS>,
}

impl CorticalUnitSpawnResponse {
    pub(in crate::feagi_genome) fn new(generated_cortical_identifiers: heapless::Vec<CorticalIdentifier, MAX_AREAS>) -> Self {
        Self { generated_cortical_identifiers }
    }

    pub fn generated_cortical_identifiers(&self) -> &[CorticalIdentifier] {
        &self.generated_cortical_identifiers
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feagi_io_units::PoseSchema;

    #[test]
    fn a_pose_area_keeps_its_schema() {
        let unit = Unit::Motor(MotorUnit::PoseEstimation);
        for schema in [PoseSchema::HumanHand, PoseSchema::Custom] {
            let checked = CorticalUnitSpawnRequest::new(unit).with_pose_schema(schema).check().expect("passes");
            let area = checked.areas(0).next().expect("one area").unit_area();
            assert_eq!(request_of_area(&area).expect("a request").pose_schema(), Some(schema));
        }
    }
}
