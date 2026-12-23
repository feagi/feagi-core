//! Whether the brain can be read and edited

use core::sync::atomic::{AtomicU8, Ordering};

/// What the gate of the REST server sees of the genome
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateState {
    /// There is a brain, and it may be edited
    Running,
    /// A new genome is checked. The old brain can be read
    Checking,
    /// The old brain is replaced
    Replacing,
    /// A load failed after the old brain was stopped
    NoBrain,
}

/// One number the genome manager writes and the connections of the REST server read. The program that runs a server keeps
/// it in a `static`, one for each server
#[derive(Debug)]
pub struct GenomeGate(AtomicU8);

/// Closed until the genome manager has a brain
impl Default for GenomeGate {
    fn default() -> Self {
        Self::new()
    }
}

impl GenomeGate {
    /// Closed until the genome manager has a brain
    pub const fn new() -> Self {
        Self(AtomicU8::new(2))
    }

    pub fn look(&self) -> GateState {
        match self.0.load(Ordering::Acquire) {
            0 => GateState::Running,
            1 => GateState::Checking,
            2 => GateState::Replacing,
            _ => GateState::NoBrain,
        }
    }

    pub(crate) fn set(&self, state: GateState) {
        let number = match state {
            GateState::Running => 0,
            GateState::Checking => 1,
            GateState::Replacing => 2,
            GateState::NoBrain => 3,
        };
        self.0.store(number, Ordering::Release);
    }
}
