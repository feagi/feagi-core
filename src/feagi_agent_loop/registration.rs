//! What an agent and a brain say to each other when the agent registers. Sent as `postcard`, which needs no heap

use crate::feagi_agent_loop::description::ReadDescriptionError;
use crate::feagi_agent_loop::frames::areas_bytes;
use core::num::NonZeroU32;
use crate::feagi_interop::node::agent_uuid::AgentUuidBytes;
use crate::feagi_interop::node::feagi_node_id::FeagiNodeID;
pub use crate::feagi_interop::registration::{FeagiAgentIdentifier, FeagiAgentIdentifierError};
use crate::feagi_io_units::{CorticalUnitSpawnRequest, CreationFailure, RequestError, Unit, MAX_AREAS};
use serde::{Deserialize, Serialize};

/// Changes with the request and the reply, apart from the version of the frames. Lower ones were in use before
pub const REGISTRATION_VERSION: u8 = 7;

pub const MAX_UNITS_OF_AGENT: usize = 32;
pub const MAX_AREAS_OF_AGENT: usize = 96;
/// A set of areas of an agent holds all of them
const _: () = assert!(MAX_AREAS_OF_AGENT <= crate::feagi_agent_loop::frames::AreaSet::NUMBERS as usize);
/// And a [`UnitSet`] all of its units
const _: () = assert!(MAX_UNITS_OF_AGENT <= u32::BITS as usize);

/// How many areas an agent can stimulate besides the ones of its units
pub const MAX_STIMULATED_AREAS_OF_AGENT: usize = 16;

/// Of all areas of an agent together. Keeps a frame below 17 megabytes
pub const MAX_VOXELS_OF_AGENT: u64 = 2_000_000;

/// The same holds with the repeats of a brain frame
const _: () = assert!(
    crate::feagi_agent_loop::frames::brain_area_bytes(MAX_VOXELS_OF_AGENT as u32, u16::MAX)
        + MAX_AREAS_OF_AGENT as u32 * crate::feagi_agent_loop::frames::brain_area_bytes(0, u16::MAX)
        < 17_000_000
);

/// No request, without its description, or reply is longer. A unit takes at most 170 bytes and an area at most 20
pub const MAX_REGISTRATION_BYTES: usize = 6 * 1024;

/// A conflict takes at most 40 bytes, and a refusal has room for every area an agent can have
const _: () = assert!(MAX_REGISTRATION_BYTES > MAX_AREAS_OF_AGENT * (2 + 8 + 2 * 3 * 5) + 16);

const _: () =
    assert!(MAX_REGISTRATION_BYTES > MAX_UNITS_OF_AGENT * (MAX_AREAS * 16 + 26) + MAX_STIMULATED_AREAS_OF_AGENT * size_of::<CorticalIdBytes>() + FeagiAgentIdentifier::MAX_BYTES + 64);

/// The ID of a cortical area, as the brain writes it
pub type CorticalIdBytes = [u8; 8];

pub type StimulatedAreas = heapless::Vec<CorticalIdBytes, MAX_STIMULATED_AREAS_OF_AGENT>;

/// Sent by an agent to register with a brain. After it can come what [`crate::feagi_agent_loop::description`] writes
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AgentRegistrationRequest {
    /// Stays the first field in every version
    pub version: u8,
    /// What the brain keeps for this agent is found by this. Stays the second field, so that zeros can be told apart
    pub agent_uuid: AgentUuidBytes,
    /// A label for people. None for an agent without a name
    pub agent_id: Option<FeagiAgentIdentifier>,
    pub agent_node_id: FeagiNodeID,
    pub units: heapless::Vec<CorticalUnitSpawnRequest, MAX_UNITS_OF_AGENT>,
    /// Areas of any kind that the agent wants to give extra charge now and then, like a reward. What several agents give
    /// the same area adds up
    pub stimulated_areas: StimulatedAreas,
    /// How many brain frames per second the agent wants, at most the burst rate. None for one after every burst. What fired
    /// in the bursts without a frame is not sent
    pub motor_rate_hz: Option<f32>,
}

impl AgentRegistrationRequest {
    pub fn new(
        agent_uuid: AgentUuidBytes,
        agent_id: impl Into<Option<FeagiAgentIdentifier>>,
        agent_node_id: FeagiNodeID,
        units: heapless::Vec<CorticalUnitSpawnRequest, MAX_UNITS_OF_AGENT>,
        stimulated_areas: StimulatedAreas,
    ) -> Self {
        Self {
            version: REGISTRATION_VERSION,
            agent_uuid,
            agent_id: agent_id.into(),
            agent_node_id,
            units,
            stimulated_areas,
            motor_rate_hz: None,
        }
    }

    /// Reads a request that can come from anywhere, and checks all that can be without the brain. Gives the rest too, for
    /// [`crate::feagi_agent_loop::description::Description::read`]
    pub fn read(bytes: &[u8]) -> Result<(Self, &[u8]), RegistrationRefusal> {
        match bytes.first() {
            Some(&REGISTRATION_VERSION) => {}
            Some(_) => {
                return Err(RegistrationRefusal::UnknownVersion {
                    supported: REGISTRATION_VERSION,
                })
            }
            None => return Err(RegistrationRefusal::Unreadable),
        }
        // Zeros are no UUID, so the request couldn't even be read
        if bytes.get(1..17) == Some(&[0; 16][..]) {
            return Err(RegistrationRefusal::NoAgentUuid);
        }
        let (request, description) = postcard::take_from_bytes::<Self>(bytes).map_err(|_| RegistrationRefusal::Unreadable)?;
        // How fast is too fast only the brain knows
        if request.motor_rate_hz.is_some_and(|rate| !is_motor_rate(rate)) {
            return Err(RegistrationRefusal::MotorRateRefused);
        }
        match check_units(&request.units) {
            Ok(_) => Ok((request, description)),
            Err(UnitsError::NoUnits) if !request.stimulated_areas.is_empty() => Ok((request, description)),
            Err(UnitsError::NoUnits) => Err(RegistrationRefusal::NoUnits),
            Err(UnitsError::Unit { unit, reason }) => Err(RegistrationRefusal::UnitRefused { unit, kind: AskedUnit::at(&request.units, unit), reason }),
            Err(UnitsError::TooManyAreas) => Err(RegistrationRefusal::TooManyAreas),
            Err(UnitsError::TooManyVoxels) => Err(RegistrationRefusal::TooManyVoxels),
        }
    }

    pub fn write<'a>(&self, buffer: &'a mut [u8]) -> Result<&'a [u8], postcard::Error> {
        Ok(postcard::to_slice(self, buffer)?)
    }
}

/// If brain frames can be asked for this often per second. Whether a brain is fast enough only it knows
pub fn is_motor_rate(rate_hz: f32) -> bool {
    rate_hz.is_finite() && rate_hz > 0.0
}

/// Why units can't be registered together, whatever the brain
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum UnitsError {
    #[error("There are no units")]
    NoUnits,
    #[error("Unit {unit} asks for something its kind does not allow: {reason}")]
    Unit { unit: u8, reason: RequestError },
    #[error("The units have more than {MAX_AREAS_OF_AGENT} areas")]
    TooManyAreas,
    #[error("The units have more than {MAX_VOXELS_OF_AGENT} voxels")]
    TooManyVoxels,
}

/// Gives how many bytes the largest frame with all areas takes, without its header
pub fn check_units(units: &[CorticalUnitSpawnRequest]) -> Result<u64, UnitsError> {
    if units.is_empty() {
        return Err(UnitsError::NoUnits);
    }
    let mut number_areas = 0;
    let mut number_voxels = 0;
    let mut bytes = 0;
    for (unit, request) in units.iter().enumerate() {
        let checked = request.check().map_err(|reason| UnitsError::Unit { unit: unit as u8, reason })?;
        for area in checked.areas(0) {
            let voxels = area.size().iter().map(|side| u64::from(*side)).product::<u64>();
            number_areas += 1;
            number_voxels += voxels;
            bytes += areas_bytes(core::iter::once(voxels));
        }
    }
    if number_areas > MAX_AREAS_OF_AGENT {
        return Err(UnitsError::TooManyAreas);
    }
    if number_voxels > MAX_VOXELS_OF_AGENT {
        return Err(UnitsError::TooManyVoxels);
    }
    Ok(bytes)
}

/// An area of an accepted agent. Its place in the list is its number in the frames
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisteredArea {
    /// The place of its unit in the request
    pub unit: u8,
    pub area: u8,
    pub size: [u32; 3],
}

/// Units of an agent, by their places in its list
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitSet(u32);

/// What a program's library says it was told, so that the brain stops saying it. Units by kind and the group asked for
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ChangesConfirmed {
    pub agent_uuid: AgentUuidBytes,
    pub motors: heapless::Vec<(Unit, u16), MAX_UNITS_OF_AGENT>,
    pub sensors: heapless::Vec<(Unit, u16), MAX_UNITS_OF_AGENT>,
    pub deleted_units: u8,
}

impl ChangesConfirmed {
    /// Sent to where registrations go, which start with their version and never with this
    pub const START: [u8; 2] = [0, REGISTRATION_VERSION];
    /// The brain's reply
    pub const TAKEN: [u8; 1] = [0];

    pub fn read(bytes: &[u8]) -> Option<Self> {
        postcard::from_bytes(bytes.strip_prefix(&Self::START)?).ok()
    }
}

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcceptedRegistration {
    /// In every frame of this registration
    pub session: NonZeroU32,
    /// The brain's time, as in its frames, so that sensor frames have a time to echo before the first one came
    pub time_ms: u32,
    pub areas: heapless::Vec<RegisteredArea, MAX_AREAS_OF_AGENT>,
    /// The sizes of the stimulated areas, in the order of the request. In the frames their numbers go on after `areas`
    pub stimulated_areas: heapless::Vec<[u32; 3], MAX_STIMULATED_AREAS_OF_AGENT>,
    /// If brain frames say when the Death area fires. So for an agent with a motor, if the brain has that area
    pub has_death_signal: bool,
    /// The parts of the description the brain doesn't know and left out, a bit for the number of each kind
    pub skipped_kinds: u32,
    /// The group each unit has in the brain, in the order of the request. It can differ from the one asked for
    pub groups: heapless::Vec<u16, MAX_UNITS_OF_AGENT>,
    /// The motor units that the brain made, resized, took over or completed for this registration. Their wiring may now
    /// drive other joints than before, so a person should look before motion is allowed
    pub changed_motors: UnitSet,
    /// The same for sensor units: what they report may now reach other places of the brain than before
    pub changed_sensors: UnitSet,
    /// Units that the brain deleted since the agent last showed that it heard, as they were not asked for any more. Their
    /// names are in the log and over REST
    pub deleted_units: u8,
    /// Units whose areas hold no connection while another agent has connected areas of the same kind
    pub units_apart: UnitSet,
}

impl AcceptedRegistration {
    /// The number in the frames of the Death area, if the agent is told about it. It comes after the stimulated areas
    pub fn number_of_death_signal(&self) -> Option<u16> {
        let number = || u16::try_from(self.areas.len() + self.stimulated_areas.len()).ok();
        self.has_death_signal.then(number).flatten()
    }

    /// The number in the frames of a stimulated area, by its place in the request
    pub fn number_of_stimulated_area(&self, place: usize) -> Option<u16> {
        let is_there = place < self.stimulated_areas.len();
        is_there.then(|| u16::try_from(self.areas.len() + place).ok()).flatten()
    }
}

/// How the agent that has a sensor is named to a person
struct AgentInUse<'a>(Option<&'a FeagiAgentIdentifier>);

impl core::fmt::Display for AgentInUse<'_> {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self.0 {
            Some(name) => write!(formatter, "the agent \"{}\"", name.as_str()),
            None => formatter.write_str("an agent without a name"),
        }
    }
}

/// A brain's reply to a registration request
#[allow(clippy::large_enum_variant)] // Without a heap there is nowhere else to put the areas
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AgentRegistrationReply {
    Accepted(AcceptedRegistration),
    Refused(RegistrationRefusal),
}

/// An area that has another size or number of channels in the brain than asked for
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SizeConflict {
    /// The place of its unit in the request
    pub unit: u8,
    pub area: u8,
    pub cortical_id: CorticalIdBytes,
    pub asked: [u32; 3],
    pub found: [u32; 3],
}

/// Every area that does not fit. Without names, so that it always fits in a reply
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SizeConflicts(pub heapless::Vec<SizeConflict, MAX_AREAS_OF_AGENT>);

impl core::fmt::Display for SizeConflicts {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        for (
            place,
            SizeConflict {
                unit, area, asked, found, ..
            },
        ) in self.0.iter().enumerate()
        {
            let separator = if place == 0 { "" } else { "; " };
            write!(f, "{separator}area {area} of unit {unit} is {found:?} instead of {asked:?}")?;
        }
        Ok(())
    }
}

/// A unit as a refusal names it: its kind and the group asked for
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskedUnit {
    pub unit: Unit,
    pub group: u16,
}

impl AskedUnit {
    /// The unit at this place of a request. The place is one of them
    pub(crate) fn at(units: &[CorticalUnitSpawnRequest], place: u8) -> Self {
        let request = units.get(usize::from(place)).or_else(|| units.first()).expect("a request with units");
        Self { unit: request.unit(), group: request.group() }
    }
}

impl core::fmt::Display for AskedUnit {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{} (group {})", self.unit.definition().name, self.group)
    }
}

/// `unit` is the place of the unit in the request
#[non_exhaustive]
#[allow(clippy::large_enum_variant)] // Without a heap there is nowhere else to put the conflicts
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum RegistrationRefusal {
    #[error("This agent and this FEAGI were made for different versions. Update the older one (FEAGI uses registration version {supported})")]
    UnknownVersion { supported: u8 },
    #[error("FEAGI can't read what the agent sent. Check that the versions of the agent library and FEAGI belong together")]
    Unreadable,
    #[error("The request has neither units nor areas to stimulate")]
    NoUnits,
    #[error("No brain is loaded yet, or FEAGI is busy. Load a brain, or try again in a moment")]
    BrainNotReady,
    #[error("The motor rate must be above zero and at most the FEAGI refresh rate")]
    MotorRateRefused,
    #[error("The brain has no room for another agent")]
    TooManyAgents,
    #[error("This agent's UUID is all zeros. Make a UUID once and give it to this agent")]
    NoAgentUuid,
    /// Also for a while after the agent crashed, so asking again helps
    #[error("A program with this agent's UUID is already connected. If this is another embodiment, give it its own UUID. If not, stop the other program, or wait a moment if it just ended")]
    AgentElsewhere,
    #[error("The units have too many areas")]
    TooManyAreas,
    #[error("The areas have too many voxels")]
    TooManyVoxels,
    #[error("{kind} can't be set up as asked: {reason}")]
    UnitRefused { unit: u8, kind: AskedUnit, reason: RequestError },
    #[error("The agent asks for the same unit and group twice. Remove one of them")]
    UnitAskedTwice { unit: u8 },
    #[error("The brain has no area {area} for unit {unit} of this agent (both counted from 0). Add it to the brain, or remove the unit from the agent")]
    AreaMissing { unit: u8, area: u8 },
    #[error("The brain has other sizes or numbers of channels than the agent asks for: {0}. Change one of them so that both match")]
    SizeDiffers(SizeConflicts),
    #[error("{kind} can't be connected yet. Remove it from the agent")]
    NotSupportedYet { unit: u8, area: u8, kind: AskedUnit },
    /// Only one agent at a time can give values to a sensor. Any number can read a motor
    #[error("Area {area} of unit {unit} is a sensor that already gets its values from {}. Disconnect that agent first", AgentInUse(used_by.as_ref()))]
    SensorInUse { unit: u8, area: u8, used_by: Option<FeagiAgentIdentifier> },
    /// `place` is the place of the area in the request
    #[error("The brain has no area with the ID of stimulated area {place}")]
    StimulatedAreaMissing { place: u8 },
    #[error("Stimulated area {place} is of a kind that can't be stimulated")]
    StimulatedAreaNotSupported { place: u8 },
    /// Nothing was made
    #[error("The brain has no area {area} of unit {unit} and could not make it: {reason}")]
    CreationRefused { unit: u8, area: u8, reason: CreationFailure },
    #[error(transparent)]
    Description(ReadDescriptionError),
    #[error("A cortical area where part of {kind} belongs has another size or belongs to another agent. Delete it, or ask for another group")]
    PlaceTaken { unit: u8, kind: AskedUnit },
    #[error("A cortical area that would change is in use by another agent. Stop that agent's program first")]
    AreaInUse,
    #[error("This change would delete a cortical area that the agent asks to stimulate. Take it out of the areas to stimulate")]
    StimulatedAreaDeleted { place: u8 },
    /// Nothing changed
    #[error("The brain could not change the areas of this agent: {reason}")]
    ChangeRefused { reason: CreationFailure },
    #[error("The change was only partly made, and the brain is paused. Make the embodiment safe, then load your last saved brain")]
    ChangedInPart,
    #[error("The brain is paused after an earlier failure and can't be changed. Load the brain again, or restart FEAGI")]
    BrainStaysPaused,
    #[error("No group is free for another {kind}. Delete areas of this kind that you don't need")]
    NoFreeGroup { unit: u8, kind: AskedUnit },
    /// Nothing changed
    #[error("There is no room for this change: {reason}. Ask for smaller sizes or fewer units. Nothing was changed")]
    NoRoom { reason: CreationFailure },
}

/// The same name gives the same agent
#[cfg(test)]
mod refusal_texts {
    use super::*;
    use crate::feagi_io_units::request::Axis;
    use crate::feagi_io_units::SensorUnit;
    use alloc::string::ToString;

    #[test]
    fn every_refusal_of_an_agents_areas_says_its_text() {
        let kind = AskedUnit { unit: Unit::Sensor(SensorUnit::Proximity), group: 2 };
        let name = "Proximity Sensor (group 2)";
        let reason = RequestError::SizeAboveLimit { area: 0, axis: Axis::X, size: 9, largest: 1 };
        let room = CreationFailure::TooLarge;
        let texts = [
            (RegistrationRefusal::NoAgentUuid, "This agent's UUID is all zeros. Make a UUID once and give it to this agent".to_string()),
            (RegistrationRefusal::AgentElsewhere, "A program with this agent's UUID is already connected. If this is another embodiment, give it its own UUID. If not, stop the other program, or wait a moment if it just ended".to_string()),
            (RegistrationRefusal::UnitAskedTwice { unit: 1 }, "The agent asks for the same unit and group twice. Remove one of them".to_string()),
            (RegistrationRefusal::UnitRefused { unit: 0, kind, reason }, alloc::format!("{name} can't be set up as asked: {reason}")),
            (RegistrationRefusal::NotSupportedYet { unit: 0, area: 0, kind }, alloc::format!("{name} can't be connected yet. Remove it from the agent")),
            (RegistrationRefusal::NoFreeGroup { unit: 0, kind }, alloc::format!("No group is free for another {name}. Delete areas of this kind that you don't need")),
            (RegistrationRefusal::PlaceTaken { unit: 0, kind }, alloc::format!("A cortical area where part of {name} belongs has another size or belongs to another agent. Delete it, or ask for another group")),
            (RegistrationRefusal::AreaInUse, "A cortical area that would change is in use by another agent. Stop that agent's program first".to_string()),
            (RegistrationRefusal::StimulatedAreaDeleted { place: 0 }, "This change would delete a cortical area that the agent asks to stimulate. Take it out of the areas to stimulate".to_string()),
            (RegistrationRefusal::NoRoom { reason: room }, alloc::format!("There is no room for this change: {room}. Ask for smaller sizes or fewer units. Nothing was changed")),
            (RegistrationRefusal::ChangedInPart, "The change was only partly made, and the brain is paused. Make the embodiment safe, then load your last saved brain".to_string()),
        ];
        for (refusal, text) in texts {
            assert_eq!(refusal.to_string(), text);
        }
    }
}

#[cfg(test)]
pub(crate) fn test_uuid(name: &str) -> AgentUuidBytes {
    use crate::basis::feagi_id::feagi_id::FeagiID;
    let mut bytes = [1; 16];
    bytes.iter_mut().zip(name.bytes()).for_each(|(byte, letter)| *byte = letter);
    AgentUuidBytes::try_from_id_bytes(bytes).expect("not zeros")
}
