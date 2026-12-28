//! A program that links only this crate can name what a controller needs
#![cfg(feature = "zenoh")]
#![allow(unused_imports)]

use feagi::io_units::{CorticalUnitSpawnRequest, Frames, MotorUnit, Placement, SensorUnit, Unit};
use feagi::pns::agent::{AgentEvent, BurstReport, FeagiAgent, FeagiAgentError, LostReason, NotConfirmed, ValueShape};
use feagi::pns::connection::ConnectionError;
use feagi::pns::frames::FrameError;
use feagi::pns::registration::{FeagiAgentIdentifier, RegistrationRefusal};

#[test]
fn a_motor_can_be_asked_for() {
    let _ = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo))
        .with_frames(Frames::Absolute)
        .with_placement(Placement::Linear);
}
