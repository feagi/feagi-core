//! The values of the old core, read from the fixture, and helpers to find a unit by its old code.
#![allow(dead_code)]

use feagi_io_units::legacy::unit_from_code;
use feagi_io_units::Unit;
use serde::Deserialize;

#[derive(Deserialize)]
pub struct Fixture {
    pub old_commit: String,
    pub units: Vec<OldUnit>,
}

#[derive(Deserialize)]
pub struct OldUnit {
    pub direction: String,
    pub old_variant: String,
    pub code: String,
    pub name: String,
    pub allowed_frames: Option<Vec<String>>,
    pub firing_threshold: Option<f64>,
    pub accumulates: Option<bool>,
    pub holds_last_frame: Option<bool>,
    pub fire_limit: Option<u32>,
    pub potential_drives_output: bool,
    pub areas: Vec<OldArea>,
    pub ids: Vec<OldIds>,
    pub placements: Vec<OldPlacement>,
}

#[derive(Deserialize)]
pub struct OldArea {
    pub position: [i32; 3],
    pub size_default: [u32; 3],
    pub size_smallest: [u32; 3],
    pub size_largest: [u32; 3],
}

#[derive(Deserialize)]
pub struct OldIds {
    pub frames: String,
    pub placement: String,
    pub schema: String,
    pub bytes: Vec<[u8; 8]>,
}

#[derive(Deserialize)]
pub struct OldPlaced {
    pub position: [i32; 3],
    pub name: String,
}

#[derive(Deserialize)]
pub struct OldPlacement {
    pub row: u16,
    pub channels: u16,
    pub frames: String,
    pub sizes: Vec<[u32; 3]>,
    pub areas: Vec<OldPlaced>,
}

pub fn fixture() -> Fixture {
    serde_json::from_str(include_str!("../data/old_definitions.json")).expect("the fixture reads")
}

impl OldUnit {
    /// The unit of the new table with this old unit's code, if it is ported.
    pub fn ported(&self) -> Option<Unit> {
        let direction = if self.direction == "sensor" { b'i' } else { b'o' };
        let code: [u8; 3] = self.code.as_bytes().try_into().expect("codes have three letters");
        unit_from_code(direction, code)
    }
}
