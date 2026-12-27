//! A program that links only this crate can name what a controller needs
#![cfg(feature = "zenoh")]
#![allow(unused_imports)]

use feagi_core::io_units::{CorticalUnitSpawnRequest, Frames, MotorUnit, Placement, SensorUnit, Unit};
use feagi_core::pns::agent::{AgentEvent, BurstReport, FeagiAgent, FeagiAgentError, LostReason, NotConfirmed, ValueShape};
use feagi_core::pns::connection::ConnectionError;
use feagi_core::pns::frames::FrameError;
use feagi_core::pns::registration::{FeagiAgentIdentifier, RegistrationRefusal};

#[test]
fn a_motor_can_be_asked_for() {
    let _ = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo))
        .with_frames(Frames::Absolute)
        .with_placement(Placement::Linear);
}
