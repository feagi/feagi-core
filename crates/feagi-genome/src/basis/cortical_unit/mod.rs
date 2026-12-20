//! Sensor and motor units. What each unit is, and the request for one, are tables and plain types
//! in `feagi-io-units`; this module re-exports them and holds the answer to a request.

#[cfg(feature = "alloc")]
pub(crate) mod new_area;

use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use serde::{Deserialize, Serialize};

pub use feagi_io_units::{
    AreaCoding, AreaName, CheckedUnit, CorticalUnitSpawnRequest, Frames, MotorUnit, NewArea, Placement, RequestError, SensorUnit, Unit, UnitArea,
    UnitAreaError, UnitAreaRole, ValueCount, MAX_AREAS,
};

// TODO move to types

pub type CorticalUnitChannelCount = u16;

pub type CorticalUnitChannelIndex = u16;

/// The areas a request for a unit made, in the order of their numbers in the unit
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct CorticalUnitSpawnResponse {
    generated_cortical_identifiers: heapless::Vec<CorticalIdentifier, MAX_AREAS>,
}

impl CorticalUnitSpawnResponse {
    pub(crate) fn new(generated_cortical_identifiers: heapless::Vec<CorticalIdentifier, MAX_AREAS>) -> Self {
        Self { generated_cortical_identifiers }
    }

    pub fn generated_cortical_identifiers(&self) -> &[CorticalIdentifier] {
        &self.generated_cortical_identifiers
    }
}
