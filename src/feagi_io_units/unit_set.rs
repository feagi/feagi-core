//! A set of the units of an agent

use serde::{Deserialize, Serialize};

/// Units of an agent, by their places in its list
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitSet(u32);

impl UnitSet {
    pub(crate) fn add(&mut self, other: Self) {
        self.0 |= other.0;
    }

    pub(crate) fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }

    /// A place that no unit can have is left out
    pub fn insert(&mut self, unit: u8) {
        self.0 |= 1u32.checked_shl(unit.into()).unwrap_or(0);
    }

    pub fn contains(&self, unit: u8) -> bool {
        self.0 & 1u32.checked_shl(unit.into()).unwrap_or(0) != 0
    }

    pub fn is_empty(&self) -> bool {
        self.0 == 0
    }

    pub fn iter(self) -> impl Iterator<Item = u8> {
        (0..u32::BITS as u8).filter(move |unit| self.contains(*unit))
    }
}
