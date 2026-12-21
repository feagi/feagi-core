//! The voxels one frame carries, area by area.
//!
//! Encoders fill a [`VoxelFrame`] with the strength of every sensor voxel, and decoders read one
//! with the motor voxels that fired. An area is named by the place it has in its unit, not by a
//! genome's cortical ID, so the same frame serves a live brain, a recording and a test.

use feagi_io_units::{Unit, Voxel};

/// Which area of which unit a set of voxels belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AreaPlace {
    /// The kind of sensor or motor.
    pub unit: Unit,
    /// Which of several units of that kind, counted from 0.
    pub group: u16,
    /// The area's row in its unit, counted from 0. Most units have one area.
    pub area: u8,
}

impl AreaPlace {
    /// The first area of a unit. For a unit with one area this is the only one.
    pub const fn first_of(unit: Unit, group: u16) -> Self {
        Self {
            unit,
            group,
            area: 0,
        }
    }
}

/// The voxels of one area. An area without voxels says that it is silent.
#[derive(Debug, Clone, PartialEq)]
struct AreaVoxels {
    place: AreaPlace,
    voxels: Vec<Voxel>,
}

/// The voxels of every area that takes part in one frame, in the order the areas were added.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VoxelFrame {
    areas: Vec<AreaVoxels>,
}

impl VoxelFrame {
    /// A frame without areas.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the voxels of an area, replacing the ones it had.
    pub fn insert(&mut self, place: AreaPlace, voxels: Vec<Voxel>) {
        match self.areas.iter_mut().find(|area| area.place == place) {
            Some(area) => area.voxels = voxels,
            None => self.areas.push(AreaVoxels { place, voxels }),
        }
    }

    /// The voxels of an area, or `None` when the frame doesn't have the area.
    pub fn voxels_of(&self, place: &AreaPlace) -> Option<&[Voxel]> {
        self.areas
            .iter()
            .find(|area| area.place == *place)
            .map(|area| area.voxels.as_slice())
    }

    /// Every area of the frame with its voxels.
    pub fn areas(&self) -> impl Iterator<Item = (&AreaPlace, &[Voxel])> {
        self.areas
            .iter()
            .map(|area| (&area.place, area.voxels.as_slice()))
    }

    /// How many areas the frame has, silent ones included.
    pub fn len(&self) -> usize {
        self.areas.len()
    }

    /// Whether the frame has no areas.
    pub fn is_empty(&self) -> bool {
        self.areas.is_empty()
    }

    /// The same areas without voxels: the frame that says each of them is silent now.
    pub fn silenced(&self) -> Self {
        let areas = self
            .areas
            .iter()
            .map(|area| AreaVoxels {
                place: area.place,
                voxels: Vec::new(),
            })
            .collect();
        Self { areas }
    }
}

#[cfg(test)]
mod tests {
    use feagi_io_units::{MotorUnit, SensorUnit};

    use super::*;

    #[test]
    fn a_silent_area_is_present_and_a_missing_one_is_not() {
        let silent = AreaPlace::first_of(Unit::Sensor(SensorUnit::MiscInput), 0);
        let mut frame = VoxelFrame::new();
        frame.insert(silent, Vec::new());
        assert_eq!(frame.voxels_of(&silent), Some(&[][..]));
        assert_eq!(frame.voxels_of(&AreaPlace { group: 1, ..silent }), None);
        assert_eq!(
            frame.voxels_of(&AreaPlace::first_of(Unit::Motor(MotorUnit::MiscOutput), 0)),
            None
        );
        assert!(!frame.is_empty());
    }

    #[test]
    fn inserting_an_area_again_replaces_its_voxels() {
        let place = AreaPlace::first_of(Unit::Sensor(SensorUnit::CountInput), 3);
        let mut frame = VoxelFrame::new();
        frame.insert(place, vec![Voxel::new(0, 0, 1, 1.0)]);
        frame.insert(place, vec![Voxel::new(0, 0, 2, 0.5)]);
        assert_eq!(frame.len(), 1);
        assert_eq!(
            frame.voxels_of(&place),
            Some(&[Voxel::new(0, 0, 2, 0.5)][..])
        );
        assert_eq!(frame.silenced().voxels_of(&place), Some(&[][..]));
    }
}
